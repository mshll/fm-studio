use super::dynamics::coefficient;
use super::{Biquad, Effect, Live, Planar, settle};
use crate::{EffectSettings, db_to_gain, gain_to_db};
use std::f32::consts::FRAC_1_SQRT_2;

const SLOPE: f32 = 0.875;
const HOLD_MS: f32 = 1.0;
const DECAY_CYCLES: f32 = 8.0;
const ATTACK_MS: f32 = 50.0;
const RELEASE_MS: f32 = 50.0;
const LOW_SPREAD: f32 = 1.0823;
const HIGH_SPREAD: f32 = 0.9725;
const LOW_BAND_SCALE: f32 = 1.1242;
const HIGH_BAND_SCALE: f32 = 1.0848;
const HIGH_NOTCH_Q: f32 = 1.174;
const DEPTH_DB: f32 = -0.1476;
const SIBILANCE_DB: f32 = 0.2485;
const MIN_EDGE_HZ: f32 = 20.0;
const MAX_EDGE: f32 = 0.49;
const QUIET: f32 = 1e-10;
const MAX_SAMPLE: f32 = 1e30;
const MAX_LEVEL: f32 = 4.0;
const SECTIONS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeEssMode {
    Broadband,
    Multiband,
}

#[derive(Debug, Clone)]
pub struct DeEsser {
    pub threshold_db: f32,
    pub center_hz: f32,
    pub bandwidth_hz: f32,
    pub sibilance_only: bool,
    pub mode: DeEssMode,
    lanes: Vec<Lane>,
    norm: f32,
    hold: u32,
    decay: f32,
    attack: f32,
    release: f32,
    held: u32,
    level: f32,
    smooth: f32,
}

impl Default for DeEsser {
    fn default() -> DeEsser {
        DeEsser {
            threshold_db: -30.0,
            center_hz: 5000.0,
            bandwidth_hz: 3000.0,
            sibilance_only: false,
            mode: DeEssMode::Multiband,
            lanes: Vec::new(),
            norm: 1.0,
            hold: 0,
            decay: 0.0,
            attack: 0.0,
            release: 0.0,
            held: 0,
            level: 0.0,
            smooth: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Cascade {
    sections: [Biquad; SECTIONS],
    on: [bool; SECTIONS],
}

impl Default for Cascade {
    fn default() -> Cascade {
        Cascade { sections: [Biquad::identity(); SECTIONS], on: [false; SECTIONS] }
    }
}

impl Cascade {
    fn active(&self) -> impl Iterator<Item = &Biquad> {
        self.sections.iter().zip(self.on).filter_map(|(s, on)| on.then_some(s))
    }

    fn active_mut(&mut self) -> impl Iterator<Item = &mut Biquad> {
        self.sections.iter_mut().zip(self.on).filter_map(|(s, on)| on.then_some(s))
    }

    fn process(&mut self, x: f32) -> f32 {
        self.active_mut().fold(x, |v, s| s.process(v))
    }

    fn all_pass(&mut self, x: f32) -> f32 {
        self.active_mut().fold(x, |v, s| 2.0 * s.process(v) - v)
    }

    fn reset(&mut self) {
        self.sections.iter_mut().for_each(Biquad::reset);
    }

    fn tune(&mut self, design: &Cascade) {
        for (k, to) in design.sections.iter().enumerate().filter(|&(k, _)| design.on[k]) {
            self.sections[k].retune(to);
            if !self.on[k] {
                self.sections[k].reset();
            }
        }
        self.on = design.on;
    }

    fn set(&mut self, k: usize, section: Biquad) {
        (self.sections[k], self.on[k]) = (section, true);
    }

    fn gain_at(&self, rate: u32, freq: f32) -> f32 {
        self.active().map(|s| s.gain_at(rate, freq)).product::<f64>() as f32
    }

    fn settle(&self) -> u64 {
        self.active().map(|s| settle(s.radius())).max().unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Lane {
    phase: Cascade,
    band: Cascade,
    sibilance: f32,
    recent: [f32; 2],
}

impl Lane {
    fn parts(&mut self) -> [&mut Cascade; 2] {
        [&mut self.phase, &mut self.band]
    }

    fn crest(&mut self) -> f32 {
        let ([y0, y1], y2) = (self.recent, self.sibilance);
        self.recent = [y1, y2];
        let vertex = if (y1 - y0) * (y1 - y2) > 0.0 {
            let offset = 0.5 * (y0 - y2) / (y0 - 2.0 * y1 + y2);
            (y1 - 0.25 * (y0 - y2) * offset).abs()
        } else {
            0.0
        };
        y2.abs().max(vertex)
    }

    fn reset(&mut self) {
        self.parts().into_iter().for_each(Cascade::reset);
        self.recent = [0.0; 2];
    }
}

fn finite(value: f32) -> f32 {
    if value.is_finite() { value.clamp(-MAX_SAMPLE, MAX_SAMPLE) } else { 0.0 }
}

fn flush(value: f32) -> f32 {
    if value.abs() < f32::MIN_POSITIVE { 0.0 } else { value }
}

impl DeEsser {
    fn edges(&self) -> (f32, f32) {
        let half = self.bandwidth_hz.max(0.0) / 2.0;
        (self.center_hz - half * LOW_SPREAD, self.center_hz + half * HIGH_SPREAD)
    }

    fn decay_ms(&self) -> f32 {
        1000.0 * DECAY_CYCLES / self.center_hz.max(MIN_EDGE_HZ)
    }

    fn reachable(&self, rate: u32) -> bool {
        self.edges().0 * LOW_BAND_SCALE < MAX_EDGE * rate as f32
    }

    fn design(&self, rate: u32) -> Lane {
        let (low, high) = self.edges();
        let mut lane = Lane::default();
        if !self.reachable(rate) {
            return lane;
        }
        if low * LOW_BAND_SCALE >= MIN_EDGE_HZ {
            lane.phase.set(0, Biquad::notch(rate, low, FRAC_1_SQRT_2));
            for k in 0..2 {
                lane.band.set(k, Biquad::high_pass(rate, low * LOW_BAND_SCALE, FRAC_1_SQRT_2));
            }
        }
        if high * HIGH_BAND_SCALE < MAX_EDGE * rate as f32 {
            lane.phase.set(1, Biquad::notch(rate, high, HIGH_NOTCH_Q));
            for k in 2..4 {
                lane.band.set(k, Biquad::low_pass(rate, high * HIGH_BAND_SCALE, FRAC_1_SQRT_2));
            }
        }
        lane
    }

    fn tune(&mut self, rate: u32) {
        let mut design = self.design(rate);
        let center = self.center_hz.min(MAX_EDGE * rate as f32);
        self.norm = if self.reachable(rate) { 1.0 / design.band.gain_at(rate, center).max(QUIET) } else { 0.0 };
        for lane in &mut self.lanes {
            for (part, to) in lane.parts().into_iter().zip(design.parts()) {
                part.tune(to);
            }
        }
        self.hold = (HOLD_MS * 0.001 * rate as f32).round() as u32;
        self.decay = coefficient(self.decay_ms(), rate);
        (self.attack, self.release) = (coefficient(ATTACK_MS, rate), coefficient(RELEASE_MS, rate));
    }

    fn follow(&mut self, peak: f32) {
        let peak = peak.min(MAX_LEVEL);
        if peak >= self.level {
            (self.level, self.held) = (peak, self.hold);
        } else if self.held > 0 {
            self.held -= 1;
        } else {
            self.level = flush(peak.max(self.level * self.decay));
        }
    }

    fn gain(&mut self) -> f32 {
        let target = db_to_gain(-SLOPE * (gain_to_db(self.level.max(QUIET)) - self.threshold_db).max(0.0));
        let toward = if target < self.smooth { self.attack } else { self.release };
        self.smooth = target + (self.smooth - target) * toward;
        self.smooth
    }
}

impl Effect for DeEsser {
    fn name(&self) -> &str {
        "DeEsser"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.lanes = vec![Lane::default(); channels];
        self.tune(rate);
        self.clear();
    }

    fn preroll(&self, rate: u32) -> u64 {
        let mut design = self.design(rate);
        let filters = design.parts().iter().map(|c| c.settle()).max().unwrap_or(0);
        let detector =
            settle(f64::from(coefficient(self.decay_ms(), rate))) + settle(f64::from(coefficient(ATTACK_MS.max(RELEASE_MS), rate)));
        filters + (HOLD_MS * 0.001 * rate as f32).round() as u64 + detector
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let channels = block.channels().min(self.lanes.len());
        let (depth, sibilance) = (db_to_gain(DEPTH_DB), db_to_gain(SIBILANCE_DB));
        for i in 0..block.frames() {
            let mut peak = 0.0f32;
            for (c, lane) in self.lanes.iter_mut().enumerate().take(channels) {
                lane.sibilance = lane.band.process(finite(block.channel(c)[i])) * self.norm;
                peak = peak.max(lane.crest());
            }
            self.follow(peak);
            let gain = self.gain();
            for (c, lane) in self.lanes.iter_mut().enumerate().take(channels) {
                let v = &mut block.channel_mut(c)[i];
                let x = finite(*v);
                let band = lane.sibilance;
                let shifted = lane.phase.all_pass(x);
                *v = match (self.sibilance_only, self.mode) {
                    (true, _) => band * sibilance,
                    (false, DeEssMode::Broadband) => x * gain,
                    (false, DeEssMode::Multiband) => shifted - (1.0 - gain) * depth * band,
                };
            }
        }
    }
}

impl Live for DeEsser {
    fn retune(&mut self, settings: &EffectSettings, rate: u32) {
        let from = settings.deesser();
        (self.threshold_db, self.center_hz, self.bandwidth_hz) = (from.threshold_db, from.center_hz, from.bandwidth_hz);
        (self.sibilance_only, self.mode) = (from.sibilance_only, from.mode);
        self.tune(rate);
    }

    fn clear(&mut self) {
        self.lanes.iter_mut().for_each(Lane::reset);
        (self.held, self.level, self.smooth) = (0, 0.0, 1.0);
    }
}

#[cfg(test)]
#[path = "deesser_tests.rs"]
mod tests;
