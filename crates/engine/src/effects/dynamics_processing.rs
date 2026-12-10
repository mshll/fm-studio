use super::dynamics::coefficient;
use super::dynamics_sections::flush;
use super::{Effect, Live, Planar, settle};
use crate::{EffectSettings, db_to_gain};
use std::f64::consts::PI;

pub const MAX_POINTS: usize = 7;
pub const MIN_POINTS: usize = 2;
pub const CURVE_MIN_DB: f32 = -100.0;
pub const CURVE_MAX_DB: f32 = 0.0;
pub const DYNAMICS_PROCESSING_VALUES: usize = 15 + 2 * MAX_POINTS;
pub const POINT_COUNT: usize = 14;
pub const FIRST_POINT: usize = 15;
const MAX_LOOKAHEAD_MS: f32 = 500.0;
const SPLIT_MS: f32 = 1.5;
const LOWEST_CUT_HZ: f32 = 20.0;
const FLOOR_DB: f32 = -200.0;
const RMS_MS: f32 = 0.22883;
const RMS_RATE: u32 = 48_000;
const RMS_CALIBRATION_DB: f32 = 1.28657;
const LEVEL_ATTACK_SCALE: f32 = 4.8751;
const LEVEL_RELEASE_SCALE: f32 = 4.1273;
const GAIN_ATTACK_SCALE: f32 = 2.9518;
const GAIN_RELEASE_SCALE: f32 = 7.5541;
const SPLINE_STEPS: usize = 32;
const TABLE: usize = (MAX_POINTS + 1) * SPLINE_STEPS + 1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DynamicsProcessingParams {
    pub detector_attack_ms: f32,
    pub detector_release_ms: f32,
    pub gain_attack_ms: f32,
    pub gain_release_ms: f32,
    pub lookahead_ms: f32,
    pub input_gain_db: f32,
    pub output_gain_db: f32,
    pub low_cut_hz: f32,
    pub high_cut_hz: f32,
    pub link: bool,
    pub rms: bool,
    pub spline: bool,
    pub noise_gating: bool,
    pub makeup_db: f32,
    pub count: usize,
    pub points: [(f32, f32); MAX_POINTS],
}

impl Default for DynamicsProcessingParams {
    fn default() -> DynamicsProcessingParams {
        let mut points = [(0.0, 0.0); MAX_POINTS];
        points[..3].copy_from_slice(&[(-100.0, -100.0), (-20.0, -20.0), (0.0, 0.0)]);
        DynamicsProcessingParams {
            detector_attack_ms: 1.0,
            detector_release_ms: 100.0,
            gain_attack_ms: 24.0,
            gain_release_ms: 100.0,
            lookahead_ms: 3.0,
            input_gain_db: 0.0,
            output_gain_db: 0.0,
            low_cut_hz: 20.0,
            high_cut_hz: 24_000.0,
            link: false,
            rms: true,
            spline: false,
            noise_gating: false,
            makeup_db: 0.0,
            count: 3,
            points,
        }
    }
}

impl DynamicsProcessingParams {
    pub fn values(self) -> [f32; DYNAMICS_PROCESSING_VALUES] {
        let flag = |b: bool| f32::from(u8::from(b));
        let mut v = [0.0; DYNAMICS_PROCESSING_VALUES];
        v[..FIRST_POINT].copy_from_slice(&[
            self.detector_attack_ms,
            self.detector_release_ms,
            self.gain_attack_ms,
            self.gain_release_ms,
            self.lookahead_ms,
            self.input_gain_db,
            self.output_gain_db,
            self.low_cut_hz,
            self.high_cut_hz,
            flag(self.link),
            flag(self.rms),
            flag(self.spline),
            flag(self.noise_gating),
            self.makeup_db,
            self.count as f32,
        ]);
        for (k, (x, y)) in self.points.iter().enumerate() {
            v[FIRST_POINT + 2 * k] = *x;
            v[FIRST_POINT + 2 * k + 1] = *y;
        }
        v
    }

    pub fn from_values(v: impl Fn(usize) -> f32) -> DynamicsProcessingParams {
        let flag = |i| v(i) >= 0.5;
        let mut p = DynamicsProcessingParams {
            detector_attack_ms: v(0),
            detector_release_ms: v(1),
            gain_attack_ms: v(2),
            gain_release_ms: v(3),
            lookahead_ms: v(4),
            input_gain_db: v(5),
            output_gain_db: v(6),
            low_cut_hz: v(7),
            high_cut_hz: v(8),
            link: flag(9),
            rms: flag(10),
            spline: flag(11),
            noise_gating: flag(12),
            makeup_db: v(13),
            count: (v(POINT_COUNT).round().max(0.0) as usize).clamp(MIN_POINTS, MAX_POINTS),
            points: std::array::from_fn(|k| (v(FIRST_POINT + 2 * k), v(FIRST_POINT + 2 * k + 1))),
        };
        p.points[..p.count].sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        p
    }

    pub fn curve_points(&self) -> &[(f32, f32)] {
        &self.points[..self.count]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    table: [(f32, f32); TABLE],
    len: usize,
}

impl Curve {
    pub fn new(points: &[(f32, f32)], spline: bool) -> Curve {
        let points = &points[..points.len().min(MAX_POINTS)];
        let mut curve = Curve { table: [(0.0, 0.0); TABLE], len: 0 };
        let mut push = |(x, y): (f64, f64)| {
            curve.table[curve.len] = (x as f32, (y - x) as f32);
            curve.len += 1;
        };
        let n = points.len();
        let point = |i: usize| (f64::from(points[i].0), f64::from(points[i].1));
        if spline && n >= MIN_POINTS {
            let control = |i: usize| point(i.saturating_sub(2).min(n - 1));
            for j in 0..=n {
                let [a, b, c, d] = [0, 1, 2, 3].map(|k| control(j + k));
                for s in 0..SPLINE_STEPS {
                    let t = s as f64 / SPLINE_STEPS as f64;
                    let w =
                        [(1.0 - t).powi(3), 3.0 * t.powi(3) - 6.0 * t * t + 4.0, -3.0 * t.powi(3) + 3.0 * t * t + 3.0 * t + 1.0, t.powi(3)];
                    let blend = |f: fn((f64, f64)) -> f64| (w[0] * f(a) + w[1] * f(b) + w[2] * f(c) + w[3] * f(d)) / 6.0;
                    push((blend(|p| p.0), blend(|p| p.1)));
                }
            }
            push(point(n - 1));
        } else {
            (0..n).for_each(|i| push(point(i)));
        }
        curve
    }

    pub fn out_db(&self, in_db: f32) -> f32 {
        in_db + self.offset_db(in_db)
    }

    fn offset_db(&self, in_db: f32) -> f32 {
        let table = &self.table[..self.len];
        let at = table.partition_point(|&(x, _)| x < in_db);
        match (at.checked_sub(1).map(|i| table[i]), table.get(at)) {
            (_, None) => table.last().map_or(0.0, |&(x, d)| x + d - in_db),
            (None, Some(&(_, d))) => d,
            (Some((xa, da)), Some(&(xb, db))) => {
                if xb > xa {
                    da + (in_db - xa) * (db - da) / (xb - xa)
                } else {
                    db
                }
            }
        }
    }
}

fn split_frames(rate: u32) -> usize {
    (SPLIT_MS * 0.001 * rate as f32).round() as usize
}

fn lookahead_frames(ms: f32, rate: u32) -> usize {
    (ms.clamp(0.0, MAX_LOOKAHEAD_MS) * 0.001 * rate as f32).round() as usize
}

pub(crate) fn dynamics_processing_latency(settings: &EffectSettings, rate: u32) -> u64 {
    (split_frames(rate) + lookahead_frames(settings.dynamics_processing().params.lookahead_ms, rate)) as u64
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Split {
    Whole,
    Band,
    Silent,
}

fn windowed_sinc(k: usize, taps: usize, cutoff: f64) -> f64 {
    let span = (taps - 1) as f64;
    let x = k as f64 - span / 2.0;
    let phase = 2.0 * PI * k as f64 / span;
    let window = 0.42 - 0.5 * phase.cos() + 0.08 * (2.0 * phase).cos();
    let sinc = if x == 0.0 { 2.0 * cutoff } else { (2.0 * PI * cutoff * x).sin() / (PI * x) };
    window * sinc
}

fn add_lowpass(taps: &mut [f32], hz: f32, rate: u32, sign: f64) {
    let (n, cutoff) = (taps.len(), f64::from(hz) / f64::from(rate));
    let sum: f64 = (0..n).map(|k| windowed_sinc(k, n, cutoff)).sum();
    for (k, tap) in taps.iter_mut().enumerate() {
        *tap += (sign * windowed_sinc(k, n, cutoff) / sum) as f32;
    }
}

#[derive(Debug, Clone, Copy)]
struct Channel {
    power: f32,
    level: f32,
    gain: f32,
    detected: f32,
    band: f32,
    rest: f32,
}

impl Default for Channel {
    fn default() -> Channel {
        Channel { power: 0.0, level: FLOOR_DB, gain: 0.0, detected: FLOOR_DB, band: 0.0, rest: 0.0 }
    }
}

#[derive(Debug, Clone)]
pub struct DynamicsProcessing {
    pub params: DynamicsProcessingParams,
    curve: Curve,
    input: f32,
    output: f32,
    smoothing: f32,
    level_attack: f32,
    level_release: f32,
    gain_attack: f32,
    gain_release: f32,
    split: Split,
    delay: usize,
    taps: Vec<f32>,
    history: Vec<Vec<f32>>,
    at: usize,
    lookahead: usize,
    lines: Vec<Vec<(f32, f32)>>,
    line_at: usize,
    channels: Vec<Channel>,
}

impl DynamicsProcessing {
    pub fn new(params: DynamicsProcessingParams) -> DynamicsProcessing {
        DynamicsProcessing {
            params,
            curve: Curve::new(params.curve_points(), params.spline),
            input: 1.0,
            output: 1.0,
            smoothing: 0.0,
            level_attack: 0.0,
            level_release: 0.0,
            gain_attack: 0.0,
            gain_release: 0.0,
            split: Split::Whole,
            delay: 0,
            taps: Vec::new(),
            history: Vec::new(),
            at: 0,
            lookahead: 0,
            lines: Vec::new(),
            line_at: 0,
            channels: Vec::new(),
        }
    }

    fn tune(&mut self, rate: u32) {
        let p = &self.params;
        self.curve = Curve::new(p.curve_points(), p.spline);
        self.input = db_to_gain(p.input_gain_db);
        self.output = self.input * self.input * db_to_gain(p.output_gain_db + p.makeup_db);
        self.smoothing = coefficient(RMS_MS, RMS_RATE);
        self.level_attack = coefficient(p.gain_attack_ms / LEVEL_ATTACK_SCALE, rate);
        self.level_release = coefficient(p.gain_release_ms / LEVEL_RELEASE_SCALE, rate);
        self.gain_attack = coefficient(p.detector_attack_ms / GAIN_ATTACK_SCALE, rate);
        self.gain_release = coefficient(p.detector_release_ms / GAIN_RELEASE_SCALE, rate);
        self.lookahead = lookahead_frames(p.lookahead_ms, rate).min(self.lines.first().map_or(1, Vec::len) - 1);
        let nyquist = rate as f32 / 2.0;
        let (low, high) = (p.low_cut_hz > LOWEST_CUT_HZ, p.high_cut_hz < nyquist);
        self.split = if p.low_cut_hz >= p.high_cut_hz.min(nyquist) {
            Split::Silent
        } else if low || high {
            Split::Band
        } else {
            Split::Whole
        };
        self.taps.fill(0.0);
        if self.split == Split::Band && !self.taps.is_empty() {
            if high {
                add_lowpass(&mut self.taps, p.high_cut_hz, rate, 1.0);
            } else {
                self.taps[self.delay] = 1.0;
            }
            if low {
                add_lowpass(&mut self.taps, p.low_cut_hz, rate, -1.0);
            }
        }
    }

    fn divide(&mut self, c: usize, x: f32) -> (f32, f32) {
        let n = self.taps.len();
        let history = &mut self.history[c];
        (history[self.at], history[self.at + n]) = (x, x);
        let window = &history[self.at + 1..=self.at + n];
        let delayed = window[n - 1 - self.delay];
        match self.split {
            Split::Whole => (delayed, 0.0),
            Split::Silent => (0.0, delayed),
            Split::Band => {
                let band = self.taps.iter().zip(window).map(|(t, v)| t * v).sum::<f32>();
                (band, delayed - band)
            }
        }
    }

    fn detect(&self, channel: &mut Channel) -> f32 {
        let s = channel.band * self.input;
        let level = if self.params.rms {
            let power = s * s;
            channel.power = flush(power + self.smoothing * (channel.power - power));
            10.0 * channel.power.log10() + RMS_CALIBRATION_DB
        } else {
            20.0 * s.abs().log10()
        };
        level.max(FLOOR_DB)
    }

    fn follow(&self, channel: &mut Channel, detected: f32) -> f32 {
        let rise = if detected > channel.level { self.level_attack } else { self.level_release };
        channel.level = flush(detected + rise * (channel.level - detected));
        let target = self.curve.offset_db(channel.level);
        let fall = if target < channel.gain { self.gain_attack } else { self.gain_release };
        channel.gain = flush(target + fall * (channel.gain - target));
        db_to_gain(channel.gain)
    }
}

impl Effect for DynamicsProcessing {
    fn name(&self) -> &str {
        "Dynamics Processing"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.delay = split_frames(rate);
        let taps = 2 * self.delay + 1;
        self.taps = vec![0.0; taps];
        self.history = vec![vec![0.0; 2 * taps]; channels];
        self.lines = vec![vec![(0.0, 0.0); lookahead_frames(self.params.lookahead_ms, rate) + 1]; channels];
        self.channels = vec![Channel::default(); channels];
        self.tune(rate);
        self.clear();
    }

    fn latency(&self) -> u64 {
        (self.delay + self.lookahead) as u64
    }

    fn preroll(&self, rate: u32) -> u64 {
        let p = &self.params;
        let times = [
            p.gain_attack_ms / LEVEL_ATTACK_SCALE,
            p.gain_release_ms / LEVEL_RELEASE_SCALE,
            p.detector_attack_ms / GAIN_ATTACK_SCALE,
            p.detector_release_ms / GAIN_RELEASE_SCALE,
        ];
        times.into_iter().map(|ms| settle(f64::from(coefficient(ms, rate)))).max().unwrap_or(0)
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let count = block.channels().min(self.channels.len());
        let size = self.lines.first().map_or(1, Vec::len);
        let read = (self.line_at + size - self.lookahead) % size;
        for i in 0..block.frames() {
            for c in 0..count {
                let x = block.channel(c)[i];
                let (band, rest) = self.divide(c, if x.is_finite() { x } else { 0.0 });
                let mut channel = self.channels[c];
                (channel.band, channel.rest) = (band, rest);
                channel.detected = self.detect(&mut channel);
                self.channels[c] = channel;
            }
            self.at = (self.at + 1) % self.taps.len();
            let linked = self.params.link.then(|| {
                let loudest = self.channels[..count].iter().map(|c| c.detected).fold(FLOOR_DB, f32::max);
                let mut shared = self.channels[0];
                let gain = self.follow(&mut shared, loudest);
                self.channels[0] = shared;
                gain
            });
            let at = (self.line_at + i) % size;
            let from = (read + i) % size;
            for c in 0..count {
                let mut channel = self.channels[c];
                let detected = channel.detected;
                let gain = linked.unwrap_or_else(|| self.follow(&mut channel, detected));
                self.channels[c] = channel;
                let line = &mut self.lines[c];
                line[at] = (channel.rest, channel.band);
                let (rest, band) = line[from];
                block.channel_mut(c)[i] = (rest + band * gain) * self.output;
            }
        }
        self.line_at = (self.line_at + block.frames()) % size;
    }
}

impl Live for DynamicsProcessing {
    fn retune(&mut self, settings: &EffectSettings, rate: u32) {
        self.params = settings.dynamics_processing().params;
        self.tune(rate);
    }

    fn clear(&mut self) {
        self.history.iter_mut().for_each(|h| h.fill(0.0));
        self.lines.iter_mut().for_each(|l| l.fill((0.0, 0.0)));
        self.channels.fill(Channel::default());
        (self.at, self.line_at) = (0, 0);
    }
}

#[cfg(test)]
#[path = "dynamics_processing_tests.rs"]
mod tests;
