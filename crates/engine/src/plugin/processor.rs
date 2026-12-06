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
use vst3::Steinberg::int32;

const TEMPO: f64 = 120.0;
const TRANSPORT: u32 = (ProcessContext_::StatesAndFlags_::kPlaying
    | ProcessContext_::StatesAndFlags_::kTempoValid
    | ProcessContext_::StatesAndFlags_::kTimeSigValid
    | ProcessContext_::StatesAndFlags_::kProjectTimeMusicValid
    | ProcessContext_::StatesAndFlags_::kContTimeValid) as u32;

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
}

struct Claimed<'a>(&'a Feed);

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
                symbolicSampleSize: SymbolicSampleSizes_::kSample32 as int32,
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

pub(super) struct Vst3Processor {
    inputs: Vec<Vec<f32>>,
    outputs: Vec<Vec<f32>>,
    input_channels: Vec<*mut f32>,
    output_channels: Vec<*mut f32>,
    input_buses: Vec<AudioBusBuffers>,
    output_buses: Vec<AudioBusBuffers>,
    context: ProcessContext,
    channels: usize,
    max_block: usize,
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

fn point(pointers: &mut [*mut f32], buffers: &mut [Vec<f32>], bus: Option<&mut AudioBusBuffers>) {
    for (pointer, buffer) in pointers.iter_mut().zip(buffers.iter_mut()) {
        *pointer = buffer.as_mut_ptr();
    }
    if let Some(bus) = bus {
        bus.numChannels = buffers.len() as i32;
        bus.__field0.channelBuffers32 = pointers.as_mut_ptr();
    }
}

impl Vst3Processor {
    pub(super) fn new(
        instance: Arc<Instance>,
        layout: &Layout,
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
        Vst3Processor {
            inputs: vec![vec![0.0; max_block]; layout.inputs],
            outputs: vec![vec![0.0; max_block]; layout.outputs],
            input_channels: vec![ptr::null_mut(); layout.inputs],
            output_channels: vec![ptr::null_mut(); layout.outputs],
            input_buses: buses(layout.input_buses),
            output_buses: buses(layout.output_buses),
            context,
            channels,
            max_block,
            instance,
        }
    }

    fn run(&mut self, block: &mut Planar, start: usize, frames: usize) {
        // WARNING: the UI thread may hold the claim while it flushes parameters; that block then passes through dry.
        let Some(mut inbox) = self.instance.feed.claim() else { return };
        let Inbox { consumer, changes, outgoing, events } = &mut *inbox;
        changes.drain(consumer, self.instance.handler.epoch());
        channels::feed(block, start, frames, &mut self.inputs);
        point(&mut self.input_channels, &mut self.inputs, self.input_buses.first_mut());
        point(&mut self.output_channels, &mut self.outputs, self.output_buses.first_mut());
        self.context.projectTimeMusic = self.context.projectTimeSamples as f64 / self.context.sampleRate * TEMPO / 60.0;
        let mut data = ProcessData {
            processMode: self.instance.mode,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as int32,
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
        self.context.projectTimeSamples += frames as i64;
        self.context.continousTimeSamples += frames as i64;
        channels::drain(&self.outputs, frames, block, start);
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
