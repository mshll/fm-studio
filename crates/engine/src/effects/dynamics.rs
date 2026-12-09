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
        Compressor {
            threshold_db: -20.0,
            ratio: 4.0,
            attack_ms: 10.0,
            release_ms: 100.0,
            makeup_db: 0.0,
            stage: Compression::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Limiter {
    pub ceiling_db: f32,
    pub input_gain_db: f32,
    pub lookahead_ms: f32,
    pub release_ms: f32,
    pub true_peak: bool,
    lookahead: Lookahead,
    inter: InterSample,
}

impl Default for Limiter {
    fn default() -> Limiter {
        Limiter {
            ceiling_db: -1.0,
            input_gain_db: 0.0,
            lookahead_ms: 5.0,
            release_ms: 50.0,
            true_peak: false,
            lookahead: Lookahead::default(),
            inter: InterSample::default(),
        }
    }
}

pub(super) fn coefficient(ms: f32, rate: u32) -> f32 {
    let frames = ms.max(0.0) * 0.001 * rate as f32;
    if frames < 1e-3 {
        0.0
    } else {
        (-1.0 / frames).exp()
    }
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

#[derive(Debug, Clone, Default)]
pub(super) struct Lookahead {
    pub(super) input: f32,
    pub(super) ceiling: f32,
    release: f32,
    gain: f32,
    frame: u64,
    at: usize,
    lines: Vec<Vec<f32>>,
    needs: Vec<f32>,
    minima: Vec<f32>,
    sum: f64,
    window: Vec<(u64, f32)>,
    front: usize,
    count: usize,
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
            input: db_to_gain(limiter.input_gain_db),
            ceiling: db_to_gain(limiter.ceiling_db),
            release: coefficient(limiter.release_ms, rate),
            gain: 1.0,
            frame: 0,
            at: 0,
            lines: vec![vec![0.0; capacity]; channels],
            needs: vec![1.0; capacity],
            minima: vec![1.0; capacity],
            sum: len as f64,
            window: vec![(0, 0.0); capacity + 1],
            front: 0,
            count: 0,
            len,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn retune(&mut self, limiter: &Limiter, rate: u32) {
        self.input = db_to_gain(limiter.input_gain_db);
        self.ceiling = db_to_gain(limiter.ceiling_db);
        self.release = coefficient(limiter.release_ms, rate);
        let len = lookahead_frames(limiter.lookahead_ms, rate).min(self.needs.len());
        if len != self.len {
            self.len = len;
            self.clear();
        }
    }

    pub(super) fn clear(&mut self) {
        self.gain = 1.0;
        self.frame = 0;
        self.at = 0;
        self.lines.iter_mut().for_each(|l| l.fill(0.0));
        self.needs.fill(1.0);
        self.minima.fill(1.0);
        self.sum = self.len as f64;
        self.front = 0;
        self.count = 0;
    }

    fn minimum(&mut self, need: f32) -> f32 {
        let cap = self.window.len();
        let oldest = self.frame.saturating_sub(self.len() as u64);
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

    fn step(&mut self, need: f32) -> f32 {
        let minimum = self.minimum(need);
        self.sum += f64::from(minimum) - f64::from(self.minima[self.at]);
        self.minima[self.at] = minimum;
        let target = (self.sum / self.len() as f64) as f32;
        self.gain = if target < self.gain {
            target
        } else {
            target + self.release * (self.gain - target)
        };
        let delayed = std::mem::replace(&mut self.needs[self.at], need);
        self.frame += 1;
        self.gain.min(delayed)
    }

    pub(super) fn limit(&mut self, need: f32, block: &mut Planar, i: usize) {
        let gain = self.step(need);
        self.pass(gain, block, i);
    }

    pub(super) fn hold(&mut self, need: f32, block: &mut Planar, i: usize) {
        let hold = self.minimum(need);
        self.gain = if hold < self.gain { hold } else { hold + self.release * (self.gain - hold) };
        self.frame += 1;
        self.pass(self.gain, block, i);
    }

    fn pass(&mut self, gain: f32, block: &mut Planar, i: usize) {
        for (c, line) in self.lines.iter_mut().enumerate().take(block.channels()) {
            let v = &mut block.channel_mut(c)[i];
            *v = std::mem::replace(&mut line[self.at], *v * self.input) * gain;
        }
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
        let state = &mut self.lookahead;
        for i in 0..block.frames() {
            let peak = if self.true_peak {
                self.inter.peak(block, i, state.input)
            } else {
                (0..block.channels()).map(|c| (block.channel(c)[i] * state.input).abs()).fold(0.0, f32::max)
            };
            let need = if peak > state.ceiling {
                state.ceiling / peak
            } else {
                1.0
            };
            state.limit(need, block, i);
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
        (self.ceiling_db, self.input_gain_db, self.lookahead_ms, self.release_ms) =
            (from.ceiling_db, from.input_gain_db, from.lookahead_ms, from.release_ms);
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
