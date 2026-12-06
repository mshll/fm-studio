use super::channels;
use super::host::{Change, Changes, Events, raw};
use super::{Instance, Layout};
use crate::{EffectSettings, Planar, RackEffect};
use rtrb::Consumer;
use std::cell::UnsafeCell;
use std::ops::{Deref, DerefMut};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use vst3::ComWrapper;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::uint32;

const TEMPO: f64 = 120.0;
// NOTE: the flags are i32 on Windows and u32 elsewhere; casting to the field's alias converts on every target.
const TRANSPORT: uint32 = (ProcessContext_::StatesAndFlags_::kPlaying
    | ProcessContext_::StatesAndFlags_::kTempoValid
    | ProcessContext_::StatesAndFlags_::kTimeSigValid
    | ProcessContext_::StatesAndFlags_::kProjectTimeMusicValid
    | ProcessContext_::StatesAndFlags_::kContTimeValid) as uint32;

pub(super) struct Inbox {
    consumer: Consumer<Change>,
    changes: ComWrapper<Changes>,
    outgoing: ComWrapper<Changes>,
    events: ComWrapper<Events>,
}

pub(super) struct Feed {
    busy: AtomicBool,
    inbox: UnsafeCell<Inbox>,
}

impl Feed {
    pub(super) fn new(consumer: Consumer<Change>) -> Feed {
        let inbox =
            Inbox { consumer, changes: Changes::new(), outgoing: Changes::new(), events: ComWrapper::new(Events) };
        Feed { busy: AtomicBool::new(false), inbox: UnsafeCell::new(inbox) }
    }

    fn claim(&self) -> Option<Claimed<'_>> {
        self.busy.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok().then_some(Claimed(self))
    }

    pub(super) fn wait(&self) -> Claimed<'_> {
        loop {
            if let Some(claim) = self.claim() {
                return claim;
            }
            std::thread::yield_now();
        }
    }
}

pub(super) struct Claimed<'a>(&'a Feed);

impl Deref for Claimed<'_> {
    type Target = Inbox;

    fn deref(&self) -> &Inbox {
        // SAFETY: the claim gives this thread sole access to the inbox until it drops.
        unsafe { &*self.0.inbox.get() }
    }
}

impl DerefMut for Claimed<'_> {
    fn deref_mut(&mut self) -> &mut Inbox {
        // SAFETY: as above.
        unsafe { &mut *self.0.inbox.get() }
    }
}

impl Drop for Claimed<'_> {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::Release);
    }
}

impl Instance {
    pub(super) fn flush(&self) {
        if !self.handler.resend() {
            return;
        }
        let Some(mut inbox) = self.feed.claim() else { return };
        let Inbox { consumer, changes, outgoing, events } = &mut *inbox;
        while !consumer.is_empty() {
            changes.drain(consumer, self.handler.epoch());
            let mut data = ProcessData {
                processMode: self.mode,
                symbolicSampleSize: self.sample_size,
                numSamples: 0,
                numInputs: 0,
                numOutputs: 0,
                inputs: ptr::null_mut(),
                outputs: ptr::null_mut(),
                inputParameterChanges: raw(changes),
                outputParameterChanges: raw(outgoing),
                inputEvents: raw(events),
                outputEvents: raw(events),
                processContext: ptr::null_mut(),
            };
            // SAFETY: a zero-sample call with no buses only delivers parameter changes; the claim keeps it off the audio thread's calls.
            unsafe { self.processor.process(&mut data) };
            changes.clear();
            outgoing.clear();
            if !self.handler.resend() {
                return;
            }
        }
    }
}

struct Lanes<T> {
    buffers: Vec<Vec<T>>,
    pointers: Vec<*mut T>,
}

impl<T: Copy + Default> Lanes<T> {
    fn new(width: usize, frames: usize) -> Lanes<T> {
        Lanes { buffers: vec![vec![T::default(); frames]; width], pointers: vec![ptr::null_mut(); width] }
    }

    fn point(&mut self) -> *mut *mut T {
        for (pointer, buffer) in self.pointers.iter_mut().zip(&mut self.buffers) {
            *pointer = buffer.as_mut_ptr();
        }
        self.pointers.as_mut_ptr()
    }
}

struct Aux<T> {
    silence: Vec<T>,
    scratch: Vec<T>,
    pointers: Vec<*mut T>,
    inputs: Vec<usize>,
    outputs: Vec<usize>,
}

impl<T: Copy + Default> Aux<T> {
    fn new(inputs: &[usize], outputs: &[usize], frames: usize) -> Aux<T> {
        let channels = inputs.iter().chain(outputs).sum();
        Aux {
            silence: vec![T::default(); frames],
            scratch: vec![T::default(); frames],
            pointers: vec![ptr::null_mut(); channels],
            inputs: inputs.to_vec(),
            outputs: outputs.to_vec(),
        }
    }

    fn unused() -> Aux<T> {
        Aux::new(&[], &[], 0)
    }

    fn attach(
        &mut self,
        input_buses: &mut [AudioBusBuffers],
        output_buses: &mut [AudioBusBuffers],
        frames: usize,
        set: impl Fn(&mut AudioBusBuffers, *mut *mut T),
    ) {
        self.silence[..frames].fill(T::default());
        let silent: usize = self.inputs.iter().sum();
        let (quiet, spill) = (self.silence.as_mut_ptr(), self.scratch.as_mut_ptr());
        for (i, pointer) in self.pointers.iter_mut().enumerate() {
            *pointer = if i < silent { quiet } else { spill };
        }
        let buses = input_buses.iter_mut().skip(1).zip(&self.inputs).chain(output_buses.iter_mut().skip(1).zip(&self.outputs));
        let mut offset = 0;
        for (bus, &width) in buses {
            bus.numChannels = width as i32;
            set(bus, self.pointers.as_mut_ptr().wrapping_add(offset));
            offset += width;
        }
    }
}

fn convert<A: Copy, B>(from: &Lanes<A>, to: &mut Lanes<B>, frames: usize, cast: impl Fn(A) -> B) {
    for (to, from) in to.buffers.iter_mut().zip(&from.buffers) {
        for (t, &f) in to[..frames].iter_mut().zip(&from[..frames]) {
            *t = cast(f);
        }
    }
}

pub(super) struct Vst3Processor {
    inputs: Lanes<f32>,
    outputs: Lanes<f32>,
    wide_inputs: Lanes<f64>,
    wide_outputs: Lanes<f64>,
    aux: Aux<f32>,
    wide_aux: Aux<f64>,
    input_buses: Vec<AudioBusBuffers>,
    output_buses: Vec<AudioBusBuffers>,
    context: ProcessContext,
    channels: usize,
    max_block: usize,
    bypass: Option<ParamID>,
    bypassed: bool,
    injected: Option<bool>,
    restores: u32,
    instance: Arc<Instance>,
}

// SAFETY: the raw pointers point into this value's own buffers, and VST3 allows the audio processor on a thread other than the one that loaded it.
unsafe impl Send for Vst3Processor {}

fn buses(count: usize) -> Vec<AudioBusBuffers> {
    let empty = AudioBusBuffers {
        numChannels: 0,
        silenceFlags: 0,
        __field0: AudioBusBuffers__type0 { channelBuffers32: ptr::null_mut() },
    };
    vec![empty; count]
}

fn attach(bus: Option<&mut AudioBusBuffers>, lanes: &mut Lanes<f32>, wide: &mut Lanes<f64>, double: bool) {
    let Some(bus) = bus else { return };
    bus.numChannels = lanes.buffers.len() as i32;
    if double {
        bus.__field0.channelBuffers64 = wide.point();
    } else {
        bus.__field0.channelBuffers32 = lanes.point();
    }
}

impl Vst3Processor {
    pub(super) fn new(
        instance: Arc<Instance>,
        layout: &Layout,
        bypass: Option<ParamID>,
        rate: u32,
        channels: usize,
        max_block: usize,
    ) -> Vst3Processor {
        // SAFETY: ProcessContext is a plain C struct of numbers; all zero is a valid "nothing known" context.
        let mut context: ProcessContext = unsafe { std::mem::zeroed() };
        context.sampleRate = f64::from(rate);
        context.state = TRANSPORT;
        context.tempo = TEMPO;
        context.timeSigNumerator = 4;
        context.timeSigDenominator = 4;
        let double = instance.double();
        let wide = |width: usize| Lanes::new(if double { width } else { 0 }, max_block);
        Vst3Processor {
            inputs: Lanes::new(layout.inputs, max_block),
            outputs: Lanes::new(layout.outputs, max_block),
            wide_inputs: wide(layout.inputs),
            wide_outputs: wide(layout.outputs),
            aux: if double { Aux::unused() } else { Aux::new(&layout.aux_inputs, &layout.aux_outputs, max_block) },
            wide_aux: if double { Aux::new(&layout.aux_inputs, &layout.aux_outputs, max_block) } else { Aux::unused() },
            input_buses: buses(layout.input_buses),
            output_buses: buses(layout.output_buses),
            context,
            channels,
            max_block,
            bypass,
            bypassed: false,
            injected: None,
            restores: 0,
            instance,
        }
    }

    fn run(&mut self, block: &mut Planar, start: usize, frames: usize) {
        // WARNING: the UI thread may hold the claim while it flushes parameters; that block then passes through dry.
        let Some(mut inbox) = self.instance.feed.claim() else { return };
        let Inbox { consumer, changes, outgoing, events } = &mut *inbox;
        changes.drain(consumer, self.instance.handler.epoch());
        let restores = self.instance.restores.load(Ordering::Acquire);
        let stale = self.injected != Some(self.bypassed) || restores != self.restores;
        let injected = stale
            && self.bypass.is_some_and(|id| changes.set(id, if self.bypassed { 1.0 } else { 0.0 }));
        channels::feed(block, start, frames, &mut self.inputs.buffers);
        convert(&self.inputs, &mut self.wide_inputs, frames, f64::from);
        let double = self.instance.double();
        attach(self.input_buses.first_mut(), &mut self.inputs, &mut self.wide_inputs, double);
        attach(self.output_buses.first_mut(), &mut self.outputs, &mut self.wide_outputs, double);
        if double {
            self.wide_aux.attach(&mut self.input_buses, &mut self.output_buses, frames, |bus, lanes| {
                bus.__field0.channelBuffers64 = lanes;
            });
        } else {
            self.aux.attach(&mut self.input_buses, &mut self.output_buses, frames, |bus, lanes| {
                bus.__field0.channelBuffers32 = lanes;
            });
        }
        self.context.projectTimeMusic = self.context.projectTimeSamples as f64 / self.context.sampleRate * TEMPO / 60.0;
        let mut data = ProcessData {
            processMode: self.instance.mode,
            symbolicSampleSize: self.instance.sample_size,
            numSamples: frames as i32,
            numInputs: self.input_buses.len() as i32,
            numOutputs: self.output_buses.len() as i32,
            inputs: self.input_buses.as_mut_ptr(),
            outputs: self.output_buses.as_mut_ptr(),
            inputParameterChanges: raw(changes),
            outputParameterChanges: raw(outgoing),
            inputEvents: raw(events),
            outputEvents: raw(events),
            processContext: &mut self.context,
        };
        // SAFETY: every pointer in `data` stays valid for the call; the plugin may not keep them.
        unsafe { self.instance.processor.process(&mut data) };
        changes.clear();
        outgoing.clear();
        drop(inbox);
        if injected {
            self.injected = Some(self.bypassed);
            self.restores = restores;
        }
        self.context.projectTimeSamples += frames as i64;
        self.context.continousTimeSamples += frames as i64;
        convert(&self.wide_outputs, &mut self.outputs, frames, |sample| sample as f32);
        channels::drain(&self.outputs.buffers, frames, block, start);
    }
}

impl RackEffect for Vst3Processor {
    fn prepare(&mut self, _rate: u32, _channels: usize, _max_block: usize) {}

    fn latency(&self) -> u64 {
        self.instance.latency()
    }

    fn set(&mut self, _settings: &EffectSettings) {}

    fn reset(&mut self) {
        let Some(_claim) = self.instance.feed.claim() else { return };
        unsafe {
            self.instance.processor.setProcessing(0);
            self.instance.processor.setProcessing(1);
        }
    }

    fn has_bypass(&self) -> bool {
        self.bypass.is_some()
    }

    fn set_bypass(&mut self, bypassed: bool) {
        self.bypassed = bypassed;
    }

    fn process(&mut self, block: &mut Planar) {
        if block.channels() != self.channels {
            return;
        }
        let frames = block.frames();
        let mut start = 0;
        while start < frames {
            let n = (frames - start).min(self.max_block);
            self.run(block, start, n);
            start += n;
        }
    }
}
