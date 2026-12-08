use super::biquad::Biquad;
use super::dynamics::{Limiter, Lookahead, MAX_LOOKAHEAD_MS, coefficient, lookahead_frames};
use super::{Effect, Live, Planar, SETTLED, settle};
use crate::{EffectSettings, db_to_gain};
use std::f32::consts::FRAC_1_SQRT_2;

const BAND_LOOKAHEAD_MS: f32 = 4.583_333;
const SIXTY_DB_TIME_CONSTANTS: f32 = 6.907_755;
const LIMITER_LOOKAHEAD_SCALE: f32 = 2.0;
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
        let limiter = MultibandLimiter { on: true, threshold_db: 0.0, margin_db: 0.0, attack_ms: 4.0, release_ms: 500.0 };
        Multiband::new([120.0, 2000.0, 10000.0], [band; BANDS], 0.0, limiter)
    }
}

impl Multiband {
    pub fn new(crossovers_hz: [f32; 3], bands: [MultibandBand; BANDS], output_db: f32, limiter: MultibandLimiter) -> Multiband {
        Multiband { crossovers_hz, bands, output_db, limiter, stages: Stages::default() }
    }
}

pub(crate) fn multiband_latency(limiter_attack_ms: f32, rate: u32) -> u64 {
    (band_lookahead(rate) + limiter_lookahead(limiter_attack_ms, rate)) as u64
}

fn band_lookahead(rate: u32) -> usize {
    lookahead_frames(BAND_LOOKAHEAD_MS, rate)
}

fn limiter_lookahead_ms(attack_ms: f32) -> f32 {
    LIMITER_LOOKAHEAD_SCALE * attack_ms.min(MAX_LOOKAHEAD_MS)
}

fn limiter_lookahead(attack_ms: f32, rate: u32) -> usize {
    lookahead_frames(limiter_lookahead_ms(attack_ms), rate)
}

fn sixty_db(ms: f32, rate: u32) -> f32 {
    coefficient(ms / SIXTY_DB_TIME_CONSTANTS, rate)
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
    threshold: f32,
    slope: f32,
    makeup: f32,
    release: f32,
    gain: f32,
}

impl BandCompressor {
    fn tune(&mut self, band: &MultibandBand, rate: u32) {
        self.threshold = db_to_gain(band.threshold_db);
        self.slope = 1.0 - 1.0 / band.ratio.max(1.0);
        self.makeup = db_to_gain(band.gain_db);
        self.release = sixty_db(band.release_ms, rate);
    }

    fn clear(&mut self) {
        self.gain = 1.0;
    }

    fn gain(&mut self, level: f32) -> f32 {
        let over = level / self.threshold;
        let target = if over > 1.0 { over.powf(-self.slope) } else { 1.0 };
        self.gain = if target < self.gain { target } else { flush(target + self.release * (self.gain - target)) };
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
    lines: Vec<f32>,
    len: usize,
    at: usize,
    limiter: Lookahead,
}

impl Stages {
    fn new(m: &Multiband, rate: u32, channels: usize, limiter_capacity: usize) -> Stages {
        let len = band_lookahead(rate);
        Stages {
            splits: vec![Split::new(); channels],
            split: vec![[0.0; BANDS]; channels],
            compressors: Default::default(),
            lines: vec![0.0; BANDS * channels * len],
            len,
            at: 0,
            limiter: Lookahead::with_capacity(&m.limiter_stage(), rate, channels, limiter_capacity),
        }
    }

    fn clear(&mut self) {
        self.splits.iter_mut().for_each(Split::reset);
        self.compressors.iter_mut().for_each(BandCompressor::clear);
        self.lines.fill(0.0);
        self.at = 0;
        self.limiter.clear();
    }
}

impl Multiband {
    fn limiter_stage(&self) -> Limiter {
        let l = &self.limiter;
        let mut stage = Limiter::default();
        stage.ceiling_db = l.margin_db;
        stage.input_gain_db = if l.on { l.margin_db - l.threshold_db } else { 0.0 };
        stage.lookahead_ms = limiter_lookahead_ms(l.attack_ms);
        stage.release_ms = l.release_ms / SIXTY_DB_TIME_CONSTANTS;
        stage
    }

    fn crossovers(&self, rate: u32) -> [f32; 3] {
        let top = MAX_CROSSOVER_SHARE * rate as f32;
        let mut hz = self.crossovers_hz.map(|f| f.clamp(MIN_CROSSOVER_HZ, top));
        hz.sort_unstable_by(f32::total_cmp);
        hz
    }

    fn prepare_with(&mut self, rate: u32, channels: usize, limiter_capacity: usize) {
        self.stages = Stages::new(self, rate, channels, limiter_capacity);
        self.stages.clear();
        self.tune(rate);
    }

    fn tune(&mut self, rate: u32) {
        let crossovers = self.crossovers(rate);
        let limiter = self.limiter_stage();
        let s = &mut self.stages;
        s.splits.iter_mut().for_each(|split| split.tune(rate, crossovers));
        for (compressor, band) in s.compressors.iter_mut().zip(&self.bands) {
            compressor.tune(band, rate);
        }
        s.limiter.retune(&limiter, rate);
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
        self.prepare_with(rate, channels, limiter_lookahead(self.limiter.attack_ms, rate));
    }

    fn latency(&self) -> u64 {
        (self.stages.len + self.stages.limiter.len()) as u64
    }

    fn preroll(&self, rate: u32) -> u64 {
        let release = |ms: f32| settle(f64::from(sixty_db(ms, rate)));
        let poles = self.crossovers(rate).map(|hz| Biquad::all_pass(rate, hz, FRAC_1_SQRT_2).radius());
        let crossovers: u64 = poles.into_iter().map(settle_twice).sum();
        let bands = self.bands.iter().map(|b| release(b.release_ms)).max().unwrap_or(0);
        crossovers + bands + release(self.limiter.release_ms)
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let channels = block.channels().min(self.stages.splits.len());
        let output = db_to_gain(self.output_db);
        let limiting = self.limiter.on;
        for i in 0..block.frames() {
            for c in 0..channels {
                let x = block.channel(c)[i];
                self.stages.split[c] = self.stages.splits[c].split(if x.is_finite() { x } else { 0.0 });
            }
            let gains = self.gains();
            let s = &mut self.stages;
            for c in 0..channels {
                let mut sum = 0.0;
                for (b, gain) in gains.iter().enumerate() {
                    let at = (b * channels + c) * s.len + s.at;
                    sum += std::mem::replace(&mut s.lines[at], s.split[c][b]) * gain;
                }
                block.channel_mut(c)[i] = sum * output;
            }
            s.at = (s.at + 1) % s.len;
            let limiter = &mut s.limiter;
            let peak = (0..channels).map(|c| (block.channel(c)[i] * limiter.input).abs()).fold(0.0, f32::max);
            let need = if limiting && peak > limiter.ceiling { limiter.ceiling / peak } else { 1.0 };
            limiter.hold(need, block, i);
        }
    }
}

impl Live for Multiband {
    fn prepare_live(&mut self, rate: u32, channels: usize, _max_block: usize) {
        self.prepare_with(rate, channels, limiter_lookahead(MAX_LOOKAHEAD_MS, rate));
    }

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
