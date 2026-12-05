use super::{Effect, Planar, settle};
use crate::{db_to_gain, gain_to_db};

#[derive(Debug, Clone)]
pub struct Compressor {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
    detector: Detector,
}

impl Default for Compressor {
    fn default() -> Compressor {
        Compressor {
            threshold_db: -20.0,
            ratio: 4.0,
            attack_ms: 10.0,
            release_ms: 100.0,
            makeup_db: 0.0,
            detector: Detector::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Limiter {
    pub ceiling_db: f32,
    pub input_gain_db: f32,
    pub lookahead_ms: f32,
    pub release_ms: f32,
    lookahead: Lookahead,
}

impl Default for Limiter {
    fn default() -> Limiter {
        Limiter {
            ceiling_db: -1.0,
            input_gain_db: 0.0,
            lookahead_ms: 5.0,
            release_ms: 50.0,
            lookahead: Lookahead::default(),
        }
    }
}

fn coefficient(ms: f32, rate: u32) -> f32 {
    let frames = ms.max(0.0) * 0.001 * rate as f32;
    if frames < 1e-3 {
        0.0
    } else {
        (-1.0 / frames).exp()
    }
}

#[derive(Debug, Clone, Default)]
struct Detector {
    attack: f32,
    release: f32,
    peak: f32,
    envelope: f32,
}

impl Detector {
    fn follow(&mut self, level: f32) -> f32 {
        self.peak = level.max(level + self.release * (self.peak - level));
        self.envelope = self.peak + self.attack * (self.envelope - self.peak);
        self.envelope
    }
}

impl Compressor {
    fn gain(&self, envelope: f32) -> f32 {
        let level = gain_to_db(envelope);
        let over = (level - self.threshold_db).max(0.0);
        db_to_gain(self.makeup_db - over * (1.0 - 1.0 / self.ratio.max(1.0)))
    }
}

impl Effect for Compressor {
    fn name(&self) -> &str {
        "Compressor"
    }

    fn prepare(&mut self, rate: u32, _channels: usize, _len: u64, _max_block: usize) {
        self.detector = Detector {
            attack: coefficient(self.attack_ms, rate),
            release: coefficient(self.release_ms, rate),
            peak: 0.0,
            envelope: 0.0,
        };
    }

    fn preroll(&self, rate: u32) -> u64 {
        settle(f64::from(coefficient(self.attack_ms, rate))) + settle(f64::from(coefficient(self.release_ms, rate)))
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        for i in 0..block.frames() {
            let level = (0..block.channels())
                .map(|c| block.channel(c)[i].abs())
                .fold(0.0, f32::max);
            let envelope = self.detector.follow(level);
            let gain = self.gain(envelope);
            for c in 0..block.channels() {
                block.channel_mut(c)[i] *= gain;
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Lookahead {
    input: f32,
    ceiling: f32,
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
}

impl Lookahead {
    pub(super) fn new(limiter: &Limiter, rate: u32, channels: usize) -> Lookahead {
        let len = ((limiter.lookahead_ms.max(0.0) * 0.001 * rate as f32).round() as usize).max(1);
        Lookahead {
            input: db_to_gain(limiter.input_gain_db),
            ceiling: db_to_gain(limiter.ceiling_db),
            release: coefficient(limiter.release_ms, rate),
            gain: 1.0,
            frame: 0,
            at: 0,
            lines: vec![vec![0.0; len]; channels],
            needs: vec![1.0; len],
            minima: vec![1.0; len],
            sum: len as f64,
            window: vec![(0, 0.0); len + 1],
            front: 0,
            count: 0,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.needs.len()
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
        for (c, line) in self.lines.iter_mut().enumerate().take(block.channels()) {
            let v = &mut block.channel_mut(c)[i];
            *v = std::mem::replace(&mut line[self.at], *v * self.input) * gain;
        }
        self.at = (self.at + 1) % self.needs.len();
    }
}

impl Effect for Limiter {
    fn name(&self) -> &str {
        "Hard Limiter"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.lookahead = Lookahead::new(self, rate, channels);
    }

    fn latency(&self) -> u64 {
        self.lookahead.len() as u64
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let state = &mut self.lookahead;
        for i in 0..block.frames() {
            let peak = (0..block.channels())
                .map(|c| (block.channel(c)[i] * state.input).abs())
                .fold(0.0, f32::max);
            let need = if peak > state.ceiling {
                state.ceiling / peak
            } else {
                1.0
            };
            state.limit(need, block, i);
        }
    }
}

#[cfg(test)]
#[path = "dynamics_tests.rs"]
mod tests;
