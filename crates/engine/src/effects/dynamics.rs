use super::dynamics_sections::{Compression, CompressorSection};
use super::true_peak::{INTER_SAMPLE_DELAY, InterSample};
use super::{Effect, Live, Planar};
use crate::{EffectSettings, db_to_gain};

pub(crate) const MAX_LOOKAHEAD_MS: f32 = 20.0;

#[derive(Debug, Clone)]
pub struct Compressor {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
    stage: Compression,
}

impl Default for Compressor {
    fn default() -> Compressor {
        Compressor { threshold_db: 0.0, ratio: 1.0, attack_ms: 10.0, release_ms: 100.0, makeup_db: 0.0, stage: Compression::default() }
    }
}

#[derive(Debug, Clone)]
pub struct Limiter {
    pub ceiling_db: f32,
    pub input_gain_db: f32,
    pub lookahead_ms: f32,
    pub release_ms: f32,
    pub true_peak: bool,
    pub link: bool,
    lookahead: Lookahead,
    inter: InterSample,
}

impl Default for Limiter {
    fn default() -> Limiter {
        Limiter {
            ceiling_db: -0.1,
            input_gain_db: 0.0,
            lookahead_ms: 7.0,
            release_ms: 100.0,
            true_peak: false,
            link: true,
            lookahead: Lookahead::default(),
            inter: InterSample::default(),
        }
    }
}

pub(super) fn coefficient(ms: f32, rate: u32) -> f32 {
    let frames = ms.max(0.0) * 0.001 * rate as f32;
    if frames < 1e-3 { 0.0 } else { (-1.0 / frames).exp() }
}

impl Compressor {
    fn section(&self) -> CompressorSection {
        CompressorSection {
            on: true,
            threshold_db: self.threshold_db,
            ratio: self.ratio,
            attack_ms: self.attack_ms,
            release_ms: self.release_ms,
            makeup_db: self.makeup_db,
        }
    }
}

impl Effect for Compressor {
    fn name(&self) -> &str {
        "Compressor"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.stage = Compression::new(channels, rate);
        self.stage.tune(&self.section(), rate);
    }

    fn latency(&self) -> u64 {
        self.stage.len() as u64
    }

    fn preroll(&self, rate: u32) -> u64 {
        Compression::preroll(&self.section(), rate)
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        for i in 0..block.frames() {
            self.stage.frame(true, block, i);
        }
    }
}

impl Live for Compressor {
    fn retune(&mut self, settings: &EffectSettings, rate: u32) {
        let from = settings.compressor();
        (self.threshold_db, self.ratio, self.attack_ms, self.release_ms, self.makeup_db) =
            (from.threshold_db, from.ratio, from.attack_ms, from.release_ms, from.makeup_db);
        self.stage.tune(&self.section(), rate);
    }

    fn clear(&mut self) {
        self.stage.clear();
    }
}

pub(crate) fn lookahead_frames(ms: f32, rate: u32) -> usize {
    ((ms.max(0.0) * 0.001 * rate as f32).round() as usize).max(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Onset {
    Clamp,
    Ramp,
    Hold,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Gate {
    gain: f32,
    frame: u64,
    needs: Vec<f32>,
    minima: Vec<f32>,
    sum: f64,
    window: Vec<(u64, f32)>,
    front: usize,
    count: usize,
}

impl Gate {
    fn new(capacity: usize, len: usize) -> Gate {
        let mut gate =
            Gate { needs: vec![1.0; capacity], minima: vec![1.0; capacity], window: vec![(0, 0.0); capacity + 1], ..Gate::default() };
        gate.clear(len);
        gate
    }

    fn clear(&mut self, len: usize) {
        self.gain = 1.0;
        self.frame = 0;
        self.needs.fill(1.0);
        self.minima.fill(1.0);
        self.sum = len as f64;
        self.front = 0;
        self.count = 0;
    }

    fn minimum(&mut self, need: f32, len: usize) -> f32 {
        let cap = self.window.len();
        let oldest = self.frame.saturating_sub(len as u64);
        while self.count > 0 && self.window[self.front].0 < oldest {
            self.front = (self.front + 1) % cap;
            self.count -= 1;
        }
        while self.count > 0 && self.window[(self.front + self.count - 1) % cap].1 >= need {
            self.count -= 1;
        }
        self.window[(self.front + self.count) % cap] = (self.frame, need);
        self.count += 1;
        self.window[self.front].1
    }

    fn step(&mut self, need: f32, onset: Onset, len: usize, at: usize, release: f32) -> f32 {
        let minimum = self.minimum(need, len);
        self.frame += 1;
        self.sum += f64::from(minimum) - f64::from(self.minima[at]);
        self.minima[at] = minimum;
        let delayed = std::mem::replace(&mut self.needs[at], need);
        let target = if onset == Onset::Hold { minimum } else { (self.sum / len as f64) as f32 };
        self.gain = if target < self.gain { target } else { target + release * (self.gain - target) };
        if onset == Onset::Clamp { self.gain.min(delayed) } else { self.gain }
    }
}

const LINK_FADE_MS: f32 = 10.0;

#[derive(Debug, Clone, Default)]
pub(super) struct Lookahead {
    pub(super) ceiling: f32,
    release: f32,
    onset: Option<Onset>,
    at: usize,
    lines: Vec<Vec<f32>>,
    history: Vec<Vec<f32>>,
    written: usize,
    gates: Vec<Gate>,
    gains: Vec<f32>,
    offsets: Vec<f32>,
    fade: usize,
    fade_len: usize,
    pub(super) peaks: Vec<f32>,
    linked: bool,
    len: usize,
}

impl Lookahead {
    pub(super) fn new(limiter: &Limiter, rate: u32, channels: usize) -> Lookahead {
        Lookahead::with_capacity(limiter, rate, channels, lookahead_frames(limiter.lookahead_ms, rate))
    }

    pub(super) fn with_capacity(limiter: &Limiter, rate: u32, channels: usize, capacity: usize) -> Lookahead {
        let len = lookahead_frames(limiter.lookahead_ms, rate).min(capacity);
        let capacity = capacity.max(len);
        Lookahead {
            ceiling: db_to_gain(limiter.ceiling_db),
            release: coefficient(limiter.release_ms, rate),
            onset: None,
            at: 0,
            lines: vec![vec![0.0; capacity]; channels],
            history: vec![vec![0.0; 2 * capacity]; channels],
            written: 0,
            gates: vec![Gate::new(capacity, len); channels.max(1)],
            gains: vec![1.0; channels.max(1)],
            offsets: vec![0.0; channels.max(1)],
            fade: 0,
            fade_len: lookahead_frames(LINK_FADE_MS, rate),
            peaks: vec![0.0; channels],
            linked: limiter.link,
            len,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn retune(&mut self, limiter: &Limiter, rate: u32) {
        let ceiling = db_to_gain(limiter.ceiling_db);
        let lower = ceiling < self.ceiling;
        self.ceiling = ceiling;
        self.release = coefficient(limiter.release_ms, rate);
        self.fade_len = lookahead_frames(LINK_FADE_MS, rate);
        let len = lookahead_frames(limiter.lookahead_ms, rate).min(self.lines.first().map_or(self.len, Vec::len));
        if len != self.len {
            (self.len, self.linked) = (len, limiter.link);
            self.clear();
        } else if limiter.link != self.linked {
            for c in 0..self.offsets.len() {
                self.offsets[c] = self.shown(c);
            }
            self.linked = limiter.link;
            self.fade = self.fade_len;
            self.replay();
            if self.linked {
                let held = self.offsets.iter().fold(1.0, |m: f32, g| m.min(*g));
                self.gates[0].gain = self.gates[0].gain.min(held);
            } else {
                for (gate, held) in self.gates.iter_mut().zip(&self.offsets) {
                    gate.gain = gate.gain.min(*held);
                }
            }
            for c in 0..self.offsets.len() {
                self.offsets[c] -= self.gates[if self.linked { 0 } else { c }].gain;
            }
        } else if lower {
            self.replay();
            for (gate, held) in self.gates.iter_mut().zip(&self.gains) {
                gate.gain = gate.gain.min(*held);
            }
        }
    }

    pub(super) fn clear(&mut self) {
        self.at = 0;
        self.written = 0;
        self.fade = 0;
        self.lines.iter_mut().for_each(|l| l.fill(0.0));
        self.history.iter_mut().for_each(|h| h.fill(0.0));
        self.gates.iter_mut().for_each(|g| g.clear(self.len));
    }

    fn need(&self, peak: f32) -> f32 {
        if peak > self.ceiling { self.ceiling / peak } else { 1.0 }
    }

    fn peak_at(&self, c: usize, back: usize) -> f32 {
        let h = &self.history[c];
        h[if self.written >= back { self.written - back } else { self.written + h.len() - back }]
    }

    fn linked_need(&self, channels: usize, back: usize) -> f32 {
        self.need((0..channels).fold(0.0, |m: f32, c| m.max(self.peak_at(c, back))))
    }

    fn replay(&mut self) {
        let Some(onset) = self.onset else { return };
        let channels = self.history.len();
        let frames = (2 * self.len).min(self.history.first().map_or(0, Vec::len));
        let gates = if self.linked { 1 } else { channels };
        for g in 0..gates {
            self.gates[g].clear(self.len);
        }
        for k in 0..frames {
            let back = frames - k;
            let at = (self.at + self.len - frames % self.len + k) % self.len;
            if self.linked {
                let need = self.linked_need(channels, back);
                self.gates[0].step(need, onset, self.len, at, self.release);
            } else {
                for c in 0..channels {
                    let need = self.need(self.peak_at(c, back));
                    self.gates[c].step(need, onset, self.len, at, self.release);
                }
            }
        }
    }

    fn shown(&self, c: usize) -> f32 {
        let gain = self.gains[if self.linked { 0 } else { c }];
        if self.fade == 0 {
            return gain;
        }
        (gain + self.offsets[c] * self.fade as f32 / self.fade_len as f32).min(1.0)
    }

    pub(super) fn limit(&mut self, onset: Onset, block: &mut Planar, i: usize) {
        self.onset = Some(onset);
        let channels = block.channels().min(self.lines.len());
        for c in 0..channels {
            self.history[c][self.written] = self.peaks[c];
        }
        self.written += 1;
        if self.written == self.history.first().map_or(0, Vec::len) {
            self.written = 0;
        }
        if self.linked {
            let need = self.need(self.peaks[..channels].iter().fold(0.0, |m: f32, p| m.max(*p)));
            self.gains[0] = self.gates[0].step(need, onset, self.len, self.at, self.release);
        } else {
            for c in 0..channels {
                let need = self.need(self.peaks[c]);
                self.gains[c] = self.gates[c].step(need, onset, self.len, self.at, self.release);
            }
        }
        for c in 0..channels {
            let mut gain = self.shown(c);
            if self.fade > 0 && onset == Onset::Clamp {
                gain = gain.min(self.need(self.peak_at(c, self.len + 1)));
            }
            let v = &mut block.channel_mut(c)[i];
            *v = std::mem::replace(&mut self.lines[c][self.at], *v) * gain;
        }
        self.fade = self.fade.saturating_sub(1);
        self.at = (self.at + 1) % self.len;
    }
}

impl Effect for Limiter {
    fn name(&self) -> &str {
        "Hard Limiter"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.lookahead = Lookahead::new(self, rate, channels);
        self.inter = InterSample::new(channels);
    }

    fn latency(&self) -> u64 {
        (self.lookahead.len() + if self.true_peak { INTER_SAMPLE_DELAY } else { 0 }) as u64
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let input = db_to_gain(self.input_gain_db);
        let state = &mut self.lookahead;
        let channels = block.channels().min(state.peaks.len());
        for i in 0..block.frames() {
            for c in 0..channels {
                block.channel_mut(c)[i] *= input;
            }
            if self.true_peak {
                self.inter.peaks(block, i, &mut state.peaks);
            } else {
                for (c, peak) in state.peaks.iter_mut().enumerate().take(channels) {
                    *peak = block.channel(c)[i].abs();
                }
            }
            state.limit(Onset::Clamp, block, i);
        }
    }
}

impl Live for Limiter {
    fn prepare_live(&mut self, rate: u32, channels: usize, _max_block: usize) {
        let capacity = lookahead_frames(MAX_LOOKAHEAD_MS, rate);
        self.lookahead = Lookahead::with_capacity(self, rate, channels, capacity);
        self.inter = InterSample::new(channels);
    }

    fn retune(&mut self, settings: &EffectSettings, rate: u32) {
        let from = settings.limiter();
        (self.ceiling_db, self.input_gain_db, self.lookahead_ms, self.release_ms, self.link) =
            (from.ceiling_db, from.input_gain_db, from.lookahead_ms, from.release_ms, from.link);
        self.lookahead.retune(&from, rate);
        if from.true_peak != self.true_peak {
            self.true_peak = from.true_peak;
            self.inter.clear();
        }
    }

    fn clear(&mut self) {
        self.lookahead.clear();
        self.inter.clear();
    }
}

#[cfg(test)]
#[path = "dynamics_tests.rs"]
mod tests;
