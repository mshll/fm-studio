use super::super::PluginInfo;
use super::super::channels::{drain, feed};
use super::abi::{Process, ProcessWide, op, precision};
use super::callback::processing;
use super::effect::Effect;
use crate::Planar;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Instance {
    pub(super) effect: Effect,
    pub(super) info: PluginInfo,
    busy: AtomicBool,
}

// SAFETY: VST2 lets the audio thread process while the UI thread calls the dispatcher; `busy` keeps state restores and resets off the audio thread's calls.
unsafe impl Send for Instance {}
// SAFETY: as above.
unsafe impl Sync for Instance {}

pub(super) struct Claim<'a>(&'a AtomicBool);

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Instance {
    pub(super) fn new(effect: Effect, info: PluginInfo) -> Instance {
        Instance { effect, info, busy: AtomicBool::new(false) }
    }

    pub(super) fn claim(&self) -> Option<Claim<'_>> {
        self.busy
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
            .then_some(Claim(&self.busy))
    }

    pub(super) fn wait(&self) -> Claim<'_> {
        loop {
            if let Some(claim) = self.claim() {
                return claim;
            }
            std::thread::yield_now();
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Method {
    Single(Process),
    Wide(ProcessWide),
    Accumulate(Process),
}

impl Method {
    pub(super) fn of(effect: &Effect) -> Option<Method> {
        effect
            .process_replacing()
            .map(Method::Single)
            .or_else(|| effect.process_wide().map(Method::Wide))
            .or_else(|| effect.process().map(Method::Accumulate))
    }

    pub(super) fn precision(self) -> isize {
        match self {
            Method::Wide(_) => precision::DOUBLE,
            Method::Single(_) | Method::Accumulate(_) => precision::SINGLE,
        }
    }
}

struct Buffers<T> {
    data: Vec<Vec<T>>,
    pointers: Vec<*mut T>,
}

impl<T: Copy + Default> Buffers<T> {
    fn new(count: usize, frames: usize) -> Buffers<T> {
        Buffers { data: vec![vec![T::default(); frames]; count], pointers: vec![ptr::null_mut(); count] }
    }

    fn pointers(&mut self) -> *mut *mut T {
        for (pointer, buffer) in self.pointers.iter_mut().zip(&mut self.data) {
            *pointer = buffer.as_mut_ptr();
        }
        self.pointers.as_mut_ptr()
    }
}

pub(in super::super) struct Processor {
    instance: Arc<Instance>,
    method: Method,
    inputs: Buffers<f32>,
    outputs: Buffers<f32>,
    wide_inputs: Buffers<f64>,
    wide_outputs: Buffers<f64>,
    channels: usize,
    max_block: usize,
    position: u64,
}

// SAFETY: the raw pointers point into this value's own buffers, and VST2 allows processing on a thread other than the one that opened the effect.
unsafe impl Send for Processor {}

impl Processor {
    pub(super) fn new(instance: Arc<Instance>, method: Method, channels: usize, max_block: usize) -> Processor {
        let (ins, outs) = (instance.effect.inputs(), instance.effect.outputs());
        let wide = |count| Buffers::new(if matches!(method, Method::Wide(_)) { count } else { 0 }, max_block);
        Processor {
            method,
            inputs: Buffers::new(ins, max_block),
            outputs: Buffers::new(outs, max_block),
            wide_inputs: wide(ins),
            wide_outputs: wide(outs),
            channels,
            max_block,
            position: 0,
            instance,
        }
    }

    pub(in super::super) fn latency(&self) -> u64 {
        self.instance.effect.shared().latency()
    }

    pub(in super::super) fn reset(&mut self) {
        let Some(_claim) = self.instance.claim() else { return };
        let effect = &self.instance.effect;
        processing(|| {
            effect.call(op::STOP);
            effect.call(op::START);
        });
        self.position = 0;
    }

    pub(in super::super) fn process(&mut self, block: &mut Planar) {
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

    fn run(&mut self, block: &mut Planar, start: usize, frames: usize) {
        // WARNING: the UI thread may hold the claim while it restores a state; that block then passes through dry.
        let Some(_claim) = self.instance.claim() else { return };
        let fed = self.inputs.data.len().min(2);
        feed(block, start, frames, &mut self.inputs.data[..fed]);
        for silent in &mut self.inputs.data[fed..] {
            silent[..frames].fill(0.0);
        }
        let effect = &self.instance.effect;
        effect.shared().advance(self.position);
        let raw = effect.raw();
        let count = i32::try_from(frames).unwrap_or(i32::MAX);
        match self.method {
            Method::Single(process) => {
                let (inputs, outputs) = (self.inputs.pointers(), self.outputs.pointers());
                // SAFETY: every pointer names a buffer of at least `frames` samples, one per plugin input and output.
                processing(|| unsafe { process(raw, inputs, outputs, count) });
            }
            Method::Accumulate(process) => {
                for output in &mut self.outputs.data {
                    output[..frames].fill(0.0);
                }
                let (inputs, outputs) = (self.inputs.pointers(), self.outputs.pointers());
                // SAFETY: as above; the outputs start silent because this call adds to them.
                processing(|| unsafe { process(raw, inputs, outputs, count) });
            }
            Method::Wide(process) => {
                for (wide, input) in self.wide_inputs.data.iter_mut().zip(&self.inputs.data) {
                    for (w, &s) in wide[..frames].iter_mut().zip(&input[..frames]) {
                        *w = f64::from(s);
                    }
                }
                let (inputs, outputs) = (self.wide_inputs.pointers(), self.wide_outputs.pointers());
                // SAFETY: as above, with the 64-bit buffers.
                processing(|| unsafe { process(raw, inputs, outputs, count) });
                for (output, wide) in self.outputs.data.iter_mut().zip(&self.wide_outputs.data) {
                    for (s, &w) in output[..frames].iter_mut().zip(&wide[..frames]) {
                        *s = w as f32;
                    }
                }
            }
        }
        let drained = self.outputs.data.len().min(2);
        drain(&self.outputs.data[..drained], frames, block, start);
        self.position += frames as u64;
    }
}
