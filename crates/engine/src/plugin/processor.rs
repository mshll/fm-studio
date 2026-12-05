use super::host::{Changes, raw};
use super::{Instance, Layout, ProcessMode, process_mode};
use crate::{EffectSettings, Planar, RackEffect};
use rtrb::Consumer;
use std::ptr;
use std::sync::Arc;
use vst3::ComWrapper;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::int32;

pub struct PluginProcessor {
    changes: ComWrapper<Changes>,
    outgoing: ComWrapper<Changes>,
    consumer: Consumer<(ParamID, f64)>,
    inputs: Vec<Vec<f32>>,
    mixdown: Vec<Vec<f32>>,
    input_channels: [*mut f32; 2],
    output_channels: [*mut f32; 2],
    input_buses: Vec<AudioBusBuffers>,
    output_buses: Vec<AudioBusBuffers>,
    context: ProcessContext,
    mode: i32,
    channels: usize,
    plugin_channels: usize,
    max_block: usize,
    instance: Arc<Instance>,
}

// SAFETY: the raw pointers point into this value's own buffers or the block being processed, and VST3 allows the audio processor on a thread other than the one that loaded it.
unsafe impl Send for PluginProcessor {}

fn buses(count: usize) -> Vec<AudioBusBuffers> {
    let empty = AudioBusBuffers {
        numChannels: 0,
        silenceFlags: 0,
        __field0: AudioBusBuffers__type0 { channelBuffers32: ptr::null_mut() },
    };
    vec![empty; count]
}

impl PluginProcessor {
    pub(super) fn new(
        instance: Arc<Instance>,
        consumer: Consumer<(ParamID, f64)>,
        layout: &Layout,
        mode: ProcessMode,
        rate: u32,
        channels: usize,
        max_block: usize,
    ) -> PluginProcessor {
        // SAFETY: ProcessContext is a plain C struct of numbers; all zero is a valid "nothing known" context.
        let mut context: ProcessContext = unsafe { std::mem::zeroed() };
        context.sampleRate = f64::from(rate);
        let mixdown = if layout.channels > channels { vec![vec![0.0; max_block]; layout.channels] } else { Vec::new() };
        PluginProcessor {
            changes: Changes::new(),
            outgoing: Changes::new(),
            consumer,
            inputs: vec![vec![0.0; max_block]; if layout.inputs > 0 { layout.channels } else { 0 }],
            mixdown,
            input_channels: [ptr::null_mut(); 2],
            output_channels: [ptr::null_mut(); 2],
            input_buses: buses(layout.inputs),
            output_buses: buses(layout.outputs),
            context,
            mode: process_mode(mode),
            channels,
            plugin_channels: layout.channels,
            max_block,
            instance,
        }
    }

    fn run(&mut self, block: &mut Planar, start: usize, frames: usize) {
        self.changes.drain(&mut self.consumer);
        let last = self.channels - 1;
        for (c, input) in self.inputs.iter_mut().enumerate() {
            input[..frames].copy_from_slice(&block.channel(c.min(last))[start..start + frames]);
            self.input_channels[c] = input.as_mut_ptr();
        }
        if self.mixdown.is_empty() {
            for c in 0..self.plugin_channels {
                self.output_channels[c] = block.channel_mut(c)[start..].as_mut_ptr();
            }
        } else {
            for (c, out) in self.mixdown.iter_mut().enumerate() {
                self.output_channels[c] = out.as_mut_ptr();
            }
        }
        let channels = self.plugin_channels as i32;
        if let Some(bus) = self.input_buses.first_mut() {
            bus.numChannels = channels;
            bus.__field0.channelBuffers32 = self.input_channels.as_mut_ptr();
        }
        if let Some(bus) = self.output_buses.first_mut() {
            bus.numChannels = channels;
            bus.__field0.channelBuffers32 = self.output_channels.as_mut_ptr();
        }
        let mut data = ProcessData {
            processMode: self.mode,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as int32,
            numSamples: frames as i32,
            numInputs: self.input_buses.len() as i32,
            numOutputs: self.output_buses.len() as i32,
            inputs: self.input_buses.as_mut_ptr(),
            outputs: self.output_buses.as_mut_ptr(),
            inputParameterChanges: raw(&self.changes),
            outputParameterChanges: raw(&self.outgoing),
            inputEvents: ptr::null_mut(),
            outputEvents: ptr::null_mut(),
            processContext: &mut self.context,
        };
        // SAFETY: every pointer in `data` stays valid for the call; the plugin may not keep them.
        unsafe { self.instance.processor.process(&mut data) };
        self.changes.clear();
        self.outgoing.clear();
        self.context.projectTimeSamples += frames as i64;
        self.context.continousTimeSamples += frames as i64;
        if let [left, right] = &self.mixdown[..] {
            for (out, (l, r)) in block.channel_mut(0)[start..start + frames].iter_mut().zip(left.iter().zip(right)) {
                *out = (l + r) * 0.5;
            }
        }
    }
}

impl RackEffect for PluginProcessor {
    fn prepare(&mut self, _rate: u32, _channels: usize, _max_block: usize) {}

    fn latency(&self) -> u64 {
        self.instance.latency()
    }

    fn set(&mut self, _settings: &EffectSettings) {}

    fn reset(&mut self) {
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
