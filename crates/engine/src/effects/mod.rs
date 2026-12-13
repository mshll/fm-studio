mod biquad;
mod deesser;
mod delay;
mod dereverb;
mod dynamics;
mod dynamics_processing;
mod dynamics_sections;
mod eq;
mod fade;
mod loudness;
mod mastering;
mod mastering_exciter;
mod mastering_fir;
mod mastering_reverb;
mod multiband;
mod noise;
mod repair;
mod reverb;
mod spectral_edit;
mod true_peak;
mod volume;

pub use biquad::Biquad;
pub use deesser::{DeEssMode, DeEsser};
pub use delay::{Delay, MAX_DELAY_MS, Tap};
pub use dereverb::{DEREVERB_AMOUNT, DEREVERB_GAIN_DB, DeReverb, DeReverbFocus};
pub(crate) use dereverb::{dereverb_latency, dereverb_preroll};
pub use dynamics::{Compressor, Limiter};
pub(crate) use dynamics::{MAX_LOOKAHEAD_MS, lookahead_frames};
pub(crate) use dynamics_processing::dynamics_processing_latency;
pub use dynamics_processing::{
    CURVE_MAX_DB, CURVE_MIN_DB, Curve, DYNAMICS_PROCESSING_VALUES, DynamicsProcessing, DynamicsProcessingParams, FIRST_POINT, MAX_POINTS,
    MIN_POINTS, POINT_COUNT,
};
pub use dynamics_sections::{CompressorSection, Dynamics, ExpanderSection, GateSection, LimiterSection};
pub(crate) use dynamics_sections::{compressor_latency, dynamics_latency};
pub use eq::{BandKind, Eq, EqBand, FIRST_ORDER, MAX_SLOPE, SECOND_ORDER};
pub use fade::{FadeIn, FadeOut};
pub(crate) use loudness::LoudnessMeter;
pub use loudness::loudness;
pub(crate) use mastering::mastering_latency;
pub use mastering::{ExciterMode, Mastering, MasteringBand};
pub(crate) use multiband::multiband_latency;
pub use multiband::{Multiband, MultibandBand, MultibandLimiter};
pub(crate) use noise::NOISE_LATENCY;
pub use noise::{NoisePrint, NoiseReduction};
pub(crate) use repair::dc_offset_cancellable;
pub use repair::{DcRemove, HumRemoval, Mains, dc_offset};
pub use reverb::{Reverb, ReverbParams};
pub use spectral_edit::{Band, MAX_HEAL_SECONDS, band_only, spectral_delete, spectral_extract, spectral_heal, spectral_restrict};
pub(crate) use true_peak::{INTER_SAMPLE_DELAY, TruePeakMeter};
pub use true_peak::{TruePeakLimiter, true_peak_db};
pub(crate) use volume::normalize_cancellable;
pub use volume::{Amplify, NormalizeTarget, normalize, peak_db};

use crate::chain::cancelled;
use crate::mix::Mixdown;
use crate::{Clip, EffectSettings, PeakBuilder, Peaks, SampleWriter, Session, Span, Track};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const BLOCK: usize = 4096;
const SETTLED: f64 = 1e-3;
pub const MAX_PREROLL_SECONDS: u64 = 5;

fn settle(radius: f64) -> u64 {
    if radius > 0.0 && radius < 1.0 { (SETTLED.ln() / radius.ln()).ceil() as u64 } else { 0 }
}

#[derive(Debug, Clone)]
pub struct Planar {
    data: Vec<Vec<f32>>,
    frames: usize,
}

impl Planar {
    pub fn new(channels: usize, frames: usize) -> Planar {
        Planar { data: vec![vec![0.0; frames]; channels], frames }
    }

    pub fn channels(&self) -> usize {
        self.data.len()
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    pub fn set_frames(&mut self, frames: usize) {
        self.frames = frames.min(self.data.first().map_or(0, Vec::len));
    }

    pub fn channel(&self, c: usize) -> &[f32] {
        &self.data[c][..self.frames]
    }

    pub fn channel_mut(&mut self, c: usize) -> &mut [f32] {
        &mut self.data[c][..self.frames]
    }

    fn deinterleave(&mut self, interleaved: &[f32], live: usize) {
        let channels = self.channels();
        for (c, ch) in self.data.iter_mut().enumerate() {
            for (i, v) in ch[..live].iter_mut().enumerate() {
                *v = interleaved[i * channels + c];
            }
            ch[live..self.frames].fill(0.0);
        }
    }

    pub(crate) fn load(&mut self, interleaved: &[f32], stride: usize) {
        self.set_frames(interleaved.len() / stride);
        for (c, ch) in self.data.iter_mut().enumerate() {
            for (v, frame) in ch[..self.frames].iter_mut().zip(interleaved.chunks_exact(stride)) {
                *v = frame[c];
            }
        }
    }

    pub(crate) fn store(&self, interleaved: &mut [f32], stride: usize) {
        for (c, ch) in self.data.iter().enumerate() {
            for (v, frame) in ch[..self.frames].iter().zip(interleaved.chunks_exact_mut(stride)) {
                frame[c] = *v;
            }
        }
    }

    fn slices(&self, from: usize) -> Vec<&[f32]> {
        self.data.iter().map(|c| &c[from..self.frames]).collect()
    }
}

pub trait Effect: Send {
    fn name(&self) -> &str;
    fn prepare(&mut self, rate: u32, channels: usize, len: u64, max_block: usize);
    fn latency(&self) -> u64 {
        0
    }
    fn preroll(&self, _rate: u32) -> u64 {
        0
    }
    fn process(&mut self, pos: u64, block: &mut Planar);
}

pub(crate) trait Live: Effect {
    fn prepare_live(&mut self, rate: u32, channels: usize, max_block: usize) {
        self.prepare(rate, channels, 0, max_block);
    }
    fn retune(&mut self, settings: &EffectSettings, rate: u32);
    fn clear(&mut self);
}

#[derive(Debug, Clone, Default)]
pub struct Invert;

impl Effect for Invert {
    fn name(&self) -> &str {
        "Invert"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {}

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        for c in 0..block.channels() {
            for v in block.channel_mut(c) {
                *v = -*v;
            }
        }
    }
}

impl Live for Invert {
    fn retune(&mut self, _settings: &EffectSettings, _rate: u32) {}

    fn clear(&mut self) {}
}

pub fn apply(session: &Session, span: Span, effect: &mut dyn Effect) -> io::Result<(Session, Span)> {
    apply_cancellable(session, span, effect, &AtomicBool::new(false))
}

pub fn apply_cancellable(session: &Session, span: Span, effect: &mut dyn Effect, cancel: &AtomicBool) -> io::Result<(Session, Span)> {
    let span = target(session, span);
    if span.is_empty() {
        return Ok((session.clone(), span));
    }
    let peaks = run(session, span, effect, span.len(), cancel)?;
    Ok((replace(session, span, peaks), span))
}

pub fn preview(session: &Session, span: Span, effect: &mut dyn Effect, max_frames: u64) -> io::Result<Session> {
    let span = target(session, span);
    let frames = span.len().min(max_frames);
    if frames == 0 {
        let mut empty = Session::empty(session.rate, session.channels);
        empty.tracks.push(Track::new("Preview"));
        return Ok(empty);
    }
    let peaks = run(session, span, effect, frames, &AtomicBool::new(false))?;
    Ok(Session::single(Arc::new(peaks), "Preview"))
}

pub fn reverse(session: &Session, span: Span) -> io::Result<(Session, Span)> {
    reverse_cancellable(session, span, &AtomicBool::new(false))
}

pub fn reverse_cancellable(session: &Session, span: Span, cancel: &AtomicBool) -> io::Result<(Session, Span)> {
    let span = target(session, span);
    if span.is_empty() {
        return Ok((session.clone(), span));
    }
    let channels = session.channels.max(1);
    let mix = Mixdown::new(session);
    let mut sink = Sink::new(session.rate, channels)?;
    let mut interleaved = vec![0.0; BLOCK * channels];
    let mut reversed = vec![0.0; BLOCK * channels];
    let mut end = span.end;
    while end > span.start {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let n = (end - span.start).min(BLOCK as u64) as usize;
        end -= n as u64;
        let block = &mut interleaved[..n * channels];
        mix.render_all(end, block, channels);
        for (dst, src) in reversed.chunks_exact_mut(channels).zip(block.chunks_exact(channels).rev()) {
            dst.copy_from_slice(src);
        }
        sink.write_interleaved(&reversed[..n * channels])?;
    }
    Ok((replace(session, span, sink.finish()?), span))
}

fn target(session: &Session, span: Span) -> Span {
    let frames = session.frames();
    if span.is_empty() { Span::between(0, frames) } else { Span::between(span.start.min(frames), span.end.min(frames)) }
}

fn replace(session: &Session, span: Span, peaks: Peaks) -> Session {
    let source = Arc::new(peaks);
    let mut next = session.clone();
    for track in 0..next.tracks.len() {
        next.place(track, Clip::whole(source.clone(), span.start));
    }
    next
}

fn run(session: &Session, span: Span, effect: &mut dyn Effect, frames: u64, cancel: &AtomicBool) -> io::Result<Peaks> {
    let channels = session.channels.max(1);
    let mix = Mixdown::new(session);
    let len = span.len();
    effect.prepare(session.rate, channels, len, BLOCK);
    let latency = effect.latency();
    let total = frames + latency;
    let mut sink = Sink::new(session.rate, channels)?;
    let mut block = Planar::new(channels, BLOCK);
    let mut interleaved = vec![0.0; BLOCK * channels];
    let preroll = effect.preroll(session.rate).min(MAX_PREROLL_SECONDS * u64::from(session.rate));
    let mut at = span.start - preroll.min(span.start);
    while at < span.start {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let n = (span.start - at).min(BLOCK as u64) as usize;
        mix.render_all(at, &mut interleaved[..n * channels], channels);
        block.set_frames(n);
        block.deinterleave(&interleaved, n);
        effect.process(0, &mut block);
        at += n as u64;
    }
    let mut skip = latency;
    let mut pos = 0;
    while pos < total {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let n = (total - pos).min(BLOCK as u64) as usize;
        let live = len.saturating_sub(pos).min(n as u64) as usize;
        mix.render_all(span.start + pos, &mut interleaved[..live * channels], channels);
        block.set_frames(n);
        block.deinterleave(&interleaved, live);
        effect.process(pos, &mut block);
        let dropped = skip.min(n as u64) as usize;
        skip -= dropped as u64;
        sink.write_planar(&block.slices(dropped))?;
        pos += n as u64;
    }
    sink.finish()
}

struct Sink {
    writer: SampleWriter,
    peaks: PeakBuilder,
}

impl Sink {
    fn new(rate: u32, channels: usize) -> io::Result<Sink> {
        Ok(Sink { writer: SampleWriter::new(rate, channels)?, peaks: PeakBuilder::new(channels) })
    }

    fn write_planar(&mut self, channels: &[&[f32]]) -> io::Result<()> {
        self.writer.write_planar(channels)?;
        self.peaks.push_planar(channels);
        Ok(())
    }

    fn write_interleaved(&mut self, samples: &[f32]) -> io::Result<()> {
        self.writer.write_interleaved(samples)?;
        self.peaks.push_interleaved(samples);
        Ok(())
    }

    fn finish(self) -> io::Result<Peaks> {
        let data = self.writer.finish()?;
        Ok(self.peaks.finish(Arc::new(data)))
    }
}

#[cfg(test)]
#[path = "effects_tests.rs"]
mod tests;
