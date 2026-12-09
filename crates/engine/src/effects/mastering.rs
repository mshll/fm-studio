use super::biquad::Biquad;
use super::dynamics::{coefficient, lookahead_frames};
use super::dynamics_sections::flush;
use super::mastering_exciter::Exciter;
use super::mastering_fir::ZeroPhaseHighpass;
use super::mastering_reverb::MasteringReverb;
use super::{Effect, Live, Planar};
use crate::{EffectSettings, db_to_gain, gain_to_db};

const BANDS: usize = 3;
const MAX_FREQ_SHARE: f32 = 0.49;
const MIN_Q: f32 = 0.2;
const Q_SPAN: f32 = 11.8;
const MIN_SLOPE: f32 = 0.1;
const WIDENER_CUTOFF_HZ: f64 = 2_099.5;
const WIDENER_Q: f64 = 0.746;
const WIDENER_TAPS: usize = 511;
const GAIN_DB_PER_PERCENT: f32 = 0.185;
const CEILING_DB_PER_PERCENT: f32 = -0.015;
const LOOKAHEAD_MS: f32 = 1.0;
const PEAK_RELEASE_MS: f32 = 3.59;
const HOLD_CHARGE_MS: f32 = 51.7;
const HOLD_RELEASE_MS: f32 = 11.61;
const RESIDUE_CHARGE_MS: f32 = 36.65;
const RESIDUE_RELEASE_MS: f32 = 92.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExciterMode {
    Retro,
    Tape,
    Tube,
}

impl ExciterMode {
    pub const ALL: [ExciterMode; 3] = [ExciterMode::Retro, ExciterMode::Tape, ExciterMode::Tube];
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MasteringBand {
    pub on: bool,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
}

#[derive(Debug, Clone)]
pub struct Mastering {
    pub low_shelf: MasteringBand,
    pub peak: MasteringBand,
    pub high_shelf: MasteringBand,
    pub reverb: f32,
    pub exciter_mode: ExciterMode,
    pub exciter: f32,
    pub widener: f32,
    pub maximizer: f32,
    pub output_db: f32,
    stages: Stages,
}

impl Default for Mastering {
    fn default() -> Mastering {
        Mastering {
            low_shelf: MasteringBand { on: false, freq: 30.0, gain_db: 0.0, q: 6.0 },
            peak: MasteringBand { on: true, freq: 780.0, gain_db: 0.0, q: 1.0 },
            high_shelf: MasteringBand { on: true, freq: 12_000.0, gain_db: 0.0, q: 6.0 },
            reverb: 0.0,
            exciter_mode: ExciterMode::Tube,
            exciter: 0.0,
            widener: 0.0,
            maximizer: 0.0,
            output_db: 0.0,
            stages: Stages::default(),
        }
    }
}

#[derive(Debug, Clone)]
struct Stages {
    eq: [Option<Biquad>; BANDS],
    filters: Vec<[Biquad; BANDS]>,
    reverb: MasteringReverb,
    exciter: Exciter,
    widener: Widener,
    maximizer: Maximizer,
    output: f32,
}

impl Default for Stages {
    fn default() -> Stages {
        Stages {
            eq: [None; BANDS],
            filters: Vec::new(),
            reverb: MasteringReverb::new(),
            exciter: Exciter::new(),
            widener: Widener::default(),
            maximizer: Maximizer::default(),
            output: 1.0,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Lag {
    lines: Vec<Vec<f32>>,
    len: usize,
    at: usize,
}

impl Lag {
    fn new(channels: usize, len: usize) -> Lag {
        Lag { lines: vec![vec![0.0; len]; channels], len, at: 0 }
    }

    fn swap(&mut self, channel: usize, x: f32) -> f32 {
        std::mem::replace(&mut self.lines[channel][self.at], x)
    }

    fn advance(&mut self) {
        self.at = (self.at + 1) % self.len;
    }

    fn clear(&mut self) {
        self.lines.iter_mut().for_each(|l| l.fill(0.0));
        self.at = 0;
    }
}

#[derive(Debug, Clone, Default)]
struct Widener {
    width: f32,
    high: ZeroPhaseHighpass,
    lag: Lag,
}

impl Widener {
    fn new(rate: u32, channels: usize) -> Widener {
        let high = ZeroPhaseHighpass::new(rate, WIDENER_CUTOFF_HZ, WIDENER_Q, WIDENER_TAPS, 1);
        Widener { width: 0.0, lag: Lag::new(channels, high.latency()), high }
    }

    fn latency(&self) -> usize {
        self.high.latency()
    }

    fn clear(&mut self) {
        self.high.reset();
        self.lag.clear();
    }

    fn process(&mut self, block: &mut Planar) {
        let channels = block.channels().min(self.lag.lines.len());
        let stereo = channels >= 2;
        for i in 0..block.frames() {
            let high = if stereo {
                self.high.write(0, (block.channel(0)[i] - block.channel(1)[i]) * 0.5);
                let high = if self.width != 0.0 { self.high.high(0) } else { 0.0 };
                self.high.advance();
                high
            } else {
                0.0
            };
            for c in 0..channels {
                let v = &mut block.channel_mut(c)[i];
                *v = self.lag.swap(c, *v);
            }
            self.lag.advance();
            if stereo && self.width != 0.0 {
                let lift = self.width * high;
                block.channel_mut(0)[i] += lift;
                block.channel_mut(1)[i] -= lift;
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Envelope {
    peak: f32,
    hold: f32,
    residue: f32,
}

#[derive(Debug, Clone, Default)]
struct Releases {
    peak: f32,
    hold_charge: f32,
    hold: f32,
    residue_charge: f32,
    residue: f32,
}

impl Releases {
    fn new(rate: u32) -> Releases {
        Releases {
            peak: coefficient(PEAK_RELEASE_MS, rate),
            hold_charge: 1.0 - coefficient(HOLD_CHARGE_MS, rate),
            hold: coefficient(HOLD_RELEASE_MS, rate),
            residue_charge: 1.0 - coefficient(RESIDUE_CHARGE_MS, rate),
            residue: coefficient(RESIDUE_RELEASE_MS, rate),
        }
    }
}

impl Envelope {
    fn level(&mut self, need: f32, k: &Releases) -> f32 {
        let releasing = self.peak > need;
        self.peak = if releasing { need + (self.peak - need) * k.peak } else { need };
        self.hold = if need > self.hold { self.hold + (need - self.hold) * k.hold_charge } else { need + (self.hold - need) * k.hold };
        if releasing && self.peak > self.residue {
            self.residue += (self.peak - self.residue) * k.residue_charge;
        } else {
            let floor = self.peak.min(self.residue);
            self.residue = floor + (self.residue - floor) * k.residue;
        }
        (self.peak, self.hold, self.residue) = (flush(self.peak), flush(self.hold), flush(self.residue));
        need.max(self.hold).max(self.residue)
    }
}

#[derive(Debug, Clone, Default)]
struct Maximizer {
    input: f32,
    ceiling: f32,
    releases: Releases,
    envelope: Envelope,
    needs: Vec<f32>,
    levels: Vec<f32>,
    window: Vec<f32>,
    frame: usize,
    lag: Lag,
}

fn hann(len: usize) -> Vec<f32> {
    let raw: Vec<f64> = (0..len).map(|k| (std::f64::consts::PI * (k as f64 + 0.5) / len as f64).sin().powi(2)).collect();
    let sum: f64 = raw.iter().sum();
    raw.into_iter().map(|w| (w / sum) as f32).collect()
}

impl Maximizer {
    fn new(rate: u32, channels: usize) -> Maximizer {
        let len = lookahead_frames(LOOKAHEAD_MS, rate);
        Maximizer {
            input: 1.0,
            ceiling: 1.0,
            releases: Releases::new(rate),
            envelope: Envelope::default(),
            needs: vec![0.0; len + 1],
            levels: vec![0.0; 2 * (len + 1)],
            window: hann(len + 1),
            frame: 0,
            lag: Lag::new(channels, len),
        }
    }

    fn latency(&self) -> usize {
        self.lag.len
    }

    fn tune(&mut self, amount: f32) {
        self.input = db_to_gain(GAIN_DB_PER_PERCENT * amount);
        self.ceiling = db_to_gain(CEILING_DB_PER_PERCENT * amount);
    }

    fn clear(&mut self) {
        self.envelope = Envelope::default();
        self.needs.fill(0.0);
        self.levels.fill(0.0);
        self.frame = 0;
        self.lag.clear();
    }

    fn reduction_db(&mut self, peak: f32) -> f32 {
        let len = self.needs.len();
        let at = self.frame % len;
        self.needs[at] = if peak > self.ceiling { gain_to_db(peak / self.ceiling) } else { 0.0 };
        let need = self.needs.iter().copied().fold(0.0, f32::max);
        let level = self.envelope.level(need, &self.releases);
        (self.levels[at], self.levels[at + len]) = (level, level);
        self.frame += 1;
        self.window.iter().zip(&self.levels[at + 1..=at + len]).map(|(w, l)| w * l).sum()
    }

    fn process(&mut self, block: &mut Planar) {
        let channels = block.channels().min(self.lag.lines.len());
        for i in 0..block.frames() {
            let peak = (0..channels).map(|c| (block.channel(c)[i] * self.input).abs()).fold(0.0, f32::max);
            let reduction = self.reduction_db(peak);
            let gain = if reduction > 0.0 { db_to_gain(-reduction) } else { 1.0 };
            for c in 0..channels {
                let v = &mut block.channel_mut(c)[i];
                *v = (self.lag.swap(c, *v * self.input) * gain).clamp(-self.ceiling, self.ceiling);
            }
            self.lag.advance();
        }
    }
}

fn shelf_q(gain_db: f32, q: f32) -> f32 {
    let a = db_to_gain(gain_db);
    let slope = MIN_SLOPE + (1.0 - MIN_SLOPE) * (q - MIN_Q) / Q_SPAN;
    1.0 / ((a + 1.0 / a) * (1.0 / slope - 1.0) + 2.0).sqrt()
}

impl Mastering {
    fn designs(&self, rate: u32) -> [Option<Biquad>; BANDS] {
        let top = MAX_FREQ_SHARE * rate as f32;
        let active = |b: &MasteringBand| b.on && b.gain_db != 0.0;
        let shelf = |b: &MasteringBand, design: fn(u32, f32, f32, f32) -> Biquad| {
            active(b).then(|| design(rate, b.freq.min(top), shelf_q(b.gain_db, b.q), 2.0 * b.gain_db))
        };
        let p = &self.peak;
        [
            shelf(&self.low_shelf, Biquad::low_shelf),
            active(p).then(|| Biquad::peaking(rate, p.freq.min(top), p.q, p.gain_db)),
            shelf(&self.high_shelf, Biquad::high_shelf),
        ]
    }

    pub fn eq_gain_db(&self, rate: u32, freq: f32) -> f32 {
        self.designs(rate).iter().flatten().map(|b| 20.0 * b.gain_at(rate, freq).log10()).sum::<f64>() as f32
    }

    fn tune(&mut self, rate: u32) {
        let designs = self.designs(rate);
        let stages = &mut self.stages;
        for filters in &mut stages.filters {
            for ((filter, design), was) in filters.iter_mut().zip(&designs).zip(&stages.eq) {
                if let Some(design) = design {
                    filter.retune(design);
                    if was.is_none() {
                        filter.reset();
                    }
                }
            }
        }
        stages.eq = designs;
        stages.reverb.set(self.reverb);
        stages.exciter.set(self.exciter_mode, self.exciter);
        stages.widener.width = self.widener / 100.0;
        stages.maximizer.tune(self.maximizer);
        stages.output = db_to_gain(self.output_db);
    }

    fn equalize(&mut self, block: &mut Planar) {
        let stages = &mut self.stages;
        for (c, filters) in stages.filters.iter_mut().enumerate().take(block.channels()) {
            for (filter, _) in filters.iter_mut().zip(&stages.eq).filter(|(_, design)| design.is_some()) {
                block.channel_mut(c).iter_mut().for_each(|v| *v = filter.process(*v));
            }
        }
    }
}

pub(crate) fn mastering_latency(rate: u32) -> u64 {
    let mut exciter = Exciter::new();
    exciter.prepare(rate, 1);
    let widener = ZeroPhaseHighpass::new(rate, WIDENER_CUTOFF_HZ, WIDENER_Q, WIDENER_TAPS, 1);
    (exciter.latency() + widener.latency() + lookahead_frames(LOOKAHEAD_MS, rate)) as u64
}

impl Effect for Mastering {
    fn name(&self) -> &str {
        "Mastering"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        let stages = &mut self.stages;
        stages.filters = vec![[Biquad::identity(); BANDS]; channels];
        stages.eq = [None; BANDS];
        stages.reverb.prepare(rate, channels);
        stages.exciter.prepare(rate, channels);
        stages.widener = Widener::new(rate, channels);
        stages.maximizer = Maximizer::new(rate, channels);
        self.tune(rate);
        self.clear();
    }

    fn latency(&self) -> u64 {
        let stages = &self.stages;
        (stages.exciter.latency() + stages.widener.latency() + stages.maximizer.latency()) as u64
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        self.equalize(block);
        let stages = &mut self.stages;
        stages.reverb.process(block);
        stages.exciter.process(block);
        stages.widener.process(block);
        stages.maximizer.process(block);
        if self.output_db != 0.0 {
            for c in 0..block.channels() {
                block.channel_mut(c).iter_mut().for_each(|v| *v *= stages.output);
            }
        }
    }
}

impl Live for Mastering {
    fn retune(&mut self, settings: &EffectSettings, rate: u32) {
        let from = settings.mastering();
        (self.low_shelf, self.peak, self.high_shelf) = (from.low_shelf, from.peak, from.high_shelf);
        (self.reverb, self.exciter_mode, self.exciter) = (from.reverb, from.exciter_mode, from.exciter);
        (self.widener, self.maximizer, self.output_db) = (from.widener, from.maximizer, from.output_db);
        self.tune(rate);
    }

    fn clear(&mut self) {
        let stages = &mut self.stages;
        stages.filters.iter_mut().flatten().for_each(Biquad::reset);
        stages.reverb.reset();
        stages.exciter.reset();
        stages.widener.clear();
        stages.maximizer.clear();
    }
}

#[cfg(test)]
#[path = "mastering_tests.rs"]
mod tests;
