use super::biquad::Biquad;
use super::dynamics::{Limiter, Lookahead, Onset, coefficient, lookahead_frames};
use super::{Effect, Live, Planar, SETTLED, settle};
use crate::{EffectSettings, db_to_gain, gain_to_db};
use std::f32::consts::{FRAC_1_SQRT_2, PI};

const LIMITER_LOOKAHEAD_MS: f32 = 4.041_667;
const CROSSOVER_WARP: f32 = 1.5;
const RELEASE_SCALE: f32 = 0.5;
const PEAK_RELEASE_MS: f32 = 14.29;
const LEVEL_SCALE: f32 = 0.066;
const ATTACK_SCALE: f32 = 0.53;
const FLOOR_DB: f32 = -100.0;
const QUIET: f32 = 1e-5;
const BANDS: usize = 4;
const MIN_CROSSOVER_HZ: f32 = 20.0;
const MAX_CROSSOVER_SHARE: f32 = 0.45;
const SILENT_FRAMES: u32 = 64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MultibandBand {
    pub on: bool,
    pub solo: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub gain_db: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MultibandLimiter {
    pub on: bool,
    pub threshold_db: f32,
    pub margin_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub brickwall: bool,
}

#[derive(Debug, Clone)]
pub struct Multiband {
    pub crossovers_hz: [f32; 3],
    pub bands: [MultibandBand; BANDS],
    pub output_db: f32,
    pub limiter: MultibandLimiter,
    stages: Stages,
}

impl Default for Multiband {
    fn default() -> Multiband {
        let band = MultibandBand { on: true, solo: false, threshold_db: 0.0, ratio: 2.0, attack_ms: 10.0, release_ms: 100.0, gain_db: 0.0 };
        let limiter = MultibandLimiter { on: true, threshold_db: 0.0, margin_db: 0.0, attack_ms: 4.0, release_ms: 500.0, brickwall: false };
        Multiband::new([120.0, 2000.0, 10000.0], [band; BANDS], 0.0, limiter)
    }
}

impl Multiband {
    pub fn new(crossovers_hz: [f32; 3], bands: [MultibandBand; BANDS], output_db: f32, limiter: MultibandLimiter) -> Multiband {
        Multiband { crossovers_hz, bands, output_db, limiter, stages: Stages::default() }
    }
}

pub(crate) fn multiband_latency(rate: u32) -> u64 {
    lookahead_frames(LIMITER_LOOKAHEAD_MS, rate) as u64
}

fn release(ms: f32, rate: u32) -> f32 {
    coefficient(ms * RELEASE_SCALE, rate)
}

fn warped(hz: f32, rate: u32) -> f32 {
    let scale = CROSSOVER_WARP * rate as f32 / PI;
    scale * (hz / scale).atan()
}

fn toward(from: f32, target: f32, coefficient: f32) -> f32 {
    target + coefficient * (from - target)
}

fn settle_twice(radius: f64) -> u64 {
    let mut frames = settle(radius);
    if frames > 0 {
        for _ in 0..4 {
            frames = ((SETTLED.ln() - (frames as f64 + 1.0).ln()) / radius.ln()).ceil() as u64;
        }
    }
    frames
}

fn flush(value: f32) -> f32 {
    if value.abs() < f32::MIN_POSITIVE { 0.0 } else { value }
}

#[derive(Debug, Clone, Default)]
struct BandCompressor {
    threshold_db: f32,
    slope: f32,
    makeup: f32,
    peak_release: f32,
    smoothing: f32,
    attack: f32,
    release: f32,
    peak: f32,
    level_db: f32,
    gain: f32,
}

impl BandCompressor {
    fn coefficients(band: &MultibandBand, rate: u32) -> [f32; 4] {
        let [peak, smoothing, attack] =
            [PEAK_RELEASE_MS, band.attack_ms * LEVEL_SCALE, band.attack_ms * ATTACK_SCALE].map(|ms| coefficient(ms, rate));
        [peak, smoothing, attack, release(band.release_ms, rate)]
    }

    fn tune(&mut self, band: &MultibandBand, rate: u32) {
        self.threshold_db = band.threshold_db;
        self.slope = 1.0 - 1.0 / band.ratio.max(1.0);
        self.makeup = db_to_gain(band.gain_db);
        [self.peak_release, self.smoothing, self.attack, self.release] = BandCompressor::coefficients(band, rate);
    }

    fn clear(&mut self) {
        (self.peak, self.level_db, self.gain) = (0.0, FLOOR_DB, 1.0);
    }

    fn gain(&mut self, level: f32) -> f32 {
        self.peak = flush(level.max(self.peak * self.peak_release));
        self.level_db = toward(self.level_db, gain_to_db(self.peak.max(QUIET)), self.smoothing);
        let target = db_to_gain(-(self.level_db - self.threshold_db).max(0.0) * self.slope);
        self.gain = flush(if target < self.gain {
            toward(self.gain, target, self.attack)
        } else {
            toward(self.gain, 1.0, self.release).min(target)
        });
        self.gain * self.makeup
    }
}

#[derive(Debug, Clone, Copy)]
struct Split {
    low: [Biquad; 2],
    high: [Biquad; 2],
    low_phase: Biquad,
    high_phase: Biquad,
    bands: [[Biquad; 2]; BANDS],
    silent: u32,
}

impl Split {
    fn new() -> Split {
        let identity = Biquad::identity();
        Split {
            low: [identity; 2],
            high: [identity; 2],
            low_phase: identity,
            high_phase: identity,
            bands: [[identity; 2]; BANDS],
            silent: 0,
        }
    }

    fn tune(&mut self, rate: u32, [low, mid, high]: [f32; 3]) {
        let q = FRAC_1_SQRT_2;
        let [a, b, c, d] = &mut self.bands;
        let pairs = [
            (&mut self.low, Biquad::low_pass(rate, mid, q)),
            (&mut self.high, Biquad::high_pass(rate, mid, q)),
            (a, Biquad::low_pass(rate, low, q)),
            (b, Biquad::high_pass(rate, low, q)),
            (c, Biquad::low_pass(rate, high, q)),
            (d, Biquad::high_pass(rate, high, q)),
        ];
        for (filters, design) in pairs {
            filters.iter_mut().for_each(|f| f.retune(&design));
        }
        self.low_phase.retune(&Biquad::all_pass(rate, high, q));
        self.high_phase.retune(&Biquad::all_pass(rate, low, q));
    }

    fn reset(&mut self) {
        let filters = self.low.iter_mut().chain(&mut self.high).chain([&mut self.low_phase, &mut self.high_phase]);
        filters.chain(self.bands.iter_mut().flatten()).for_each(Biquad::reset);
        self.silent = 0;
    }

    fn split(&mut self, x: f32) -> [f32; BANDS] {
        let cascade = |filters: &mut [Biquad; 2], x: f32| filters.iter_mut().fold(x, |v, f| f.process(v));
        let low = self.low_phase.process(cascade(&mut self.low, x));
        let high = self.high_phase.process(cascade(&mut self.high, x));
        let [a, b, c, d] = &mut self.bands;
        let out = [cascade(a, low), cascade(b, low), cascade(c, high), cascade(d, high)].map(flush);
        self.silent = if x == 0.0 && out.iter().all(|v| *v == 0.0) { self.silent + 1 } else { 0 };
        if self.silent == SILENT_FRAMES {
            self.reset();
        }
        out
    }
}

#[derive(Debug, Clone, Default)]
struct Stages {
    splits: Vec<Split>,
    split: Vec<[f32; BANDS]>,
    compressors: [BandCompressor; BANDS],
    limiter: Lookahead,
    boost: f32,
}

impl Stages {
    fn new(m: &Multiband, rate: u32, channels: usize) -> Stages {
        Stages {
            splits: vec![Split::new(); channels],
            split: vec![[0.0; BANDS]; channels],
            compressors: Default::default(),
            limiter: Lookahead::new(&m.limiter_stage(), rate, channels),
            boost: 1.0,
        }
    }

    fn clear(&mut self) {
        self.splits.iter_mut().for_each(Split::reset);
        self.compressors.iter_mut().for_each(BandCompressor::clear);
        self.limiter.clear();
    }
}

impl Multiband {
    fn limiter_stage(&self) -> Limiter {
        let l = &self.limiter;
        let mut stage = Limiter::default();
        stage.ceiling_db = l.margin_db;
        stage.lookahead_ms = LIMITER_LOOKAHEAD_MS;
        stage.release_ms = l.release_ms * RELEASE_SCALE;
        stage
    }

    fn boost(&self) -> f32 {
        let l = &self.limiter;
        if l.on { db_to_gain(l.margin_db - l.threshold_db) } else { 1.0 }
    }

    fn crossovers(&self, rate: u32) -> [f32; 3] {
        let top = MAX_CROSSOVER_SHARE * rate as f32;
        let mut hz = self.crossovers_hz.map(|f| warped(f.clamp(MIN_CROSSOVER_HZ, top), rate));
        hz.sort_unstable_by(f32::total_cmp);
        hz
    }

    fn tune(&mut self, rate: u32) {
        let crossovers = self.crossovers(rate);
        let (limiter, boost) = (self.limiter_stage(), self.boost());
        let s = &mut self.stages;
        s.splits.iter_mut().for_each(|split| split.tune(rate, crossovers));
        for (compressor, band) in s.compressors.iter_mut().zip(&self.bands) {
            compressor.tune(band, rate);
        }
        s.limiter.retune(&limiter, rate);
        s.boost = boost;
    }

    fn gains(&mut self) -> [f32; BANDS] {
        let soloing = self.bands.iter().any(|b| b.solo);
        let s = &mut self.stages;
        std::array::from_fn(|b| {
            let band = &self.bands[b];
            let level = s.split.iter().map(|bands| bands[b].abs()).fold(0.0, f32::max);
            let gain = if band.on { s.compressors[b].gain(level) } else { 1.0 };
            if soloing && !band.solo { 0.0 } else { gain }
        })
    }
}

impl Effect for Multiband {
    fn name(&self) -> &str {
        "Multiband Compressor"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.stages = Stages::new(self, rate, channels);
        self.stages.clear();
        self.tune(rate);
    }

    fn latency(&self) -> u64 {
        self.stages.limiter.len() as u64
    }

    fn preroll(&self, rate: u32) -> u64 {
        let settled = |c: f32| settle(f64::from(c));
        let poles = self.crossovers(rate).map(|hz| Biquad::all_pass(rate, hz, FRAC_1_SQRT_2).radius());
        let crossovers: u64 = poles.into_iter().map(settle_twice).sum();
        let band = |b: &MultibandBand| BandCompressor::coefficients(b, rate).into_iter().map(settled).sum::<u64>();
        crossovers + self.bands.iter().map(band).max().unwrap_or(0) + settled(release(self.limiter.release_ms, rate))
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let channels = block.channels().min(self.stages.splits.len());
        let output = db_to_gain(self.output_db) * self.stages.boost;
        let limiting = self.limiter.on;
        let onset = if self.limiter.brickwall { Onset::Hold } else { Onset::Ramp };
        for i in 0..block.frames() {
            for c in 0..channels {
                let x = block.channel(c)[i];
                self.stages.split[c] = self.stages.splits[c].split(if x.is_finite() { x } else { 0.0 });
            }
            let gains = self.gains();
            let s = &mut self.stages;
            for c in 0..channels {
                let sum: f32 = s.split[c].iter().zip(&gains).map(|(v, gain)| v * gain).sum();
                let v = sum * output;
                block.channel_mut(c)[i] = v;
                s.limiter.peaks[c] = if limiting { v.abs() } else { 0.0 };
            }
            s.limiter.limit(onset, block, i);
        }
    }
}

impl Live for Multiband {
    fn retune(&mut self, settings: &EffectSettings, rate: u32) {
        let from = settings.multiband();
        (self.crossovers_hz, self.bands, self.output_db, self.limiter) = (from.crossovers_hz, from.bands, from.output_db, from.limiter);
        self.tune(rate);
    }

    fn clear(&mut self) {
        self.stages.clear();
    }
}

#[cfg(test)]
#[path = "multiband_tests.rs"]
mod tests;
