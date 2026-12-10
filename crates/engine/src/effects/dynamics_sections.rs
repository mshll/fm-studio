use super::dynamics::{coefficient, lookahead_frames};
use super::{Effect, Live, Planar, settle};
use crate::{EffectSettings, db_to_gain, gain_to_db};

const GATE_LOOKAHEAD_MS: f32 = 10.0;
const GATE_CLOSED_SLOPE: f32 = 99.0;
const GATE_DETECTOR_MS: f32 = 0.0625;
const COMPRESSOR_LOOKAHEAD_MS: f32 = 1.0;
const COMPRESSOR_PEAK_RELEASE_MS: f32 = 14.29;
const COMPRESSOR_LEVEL_SCALE: f32 = 0.238;
const COMPRESSOR_ATTACK_SCALE: f32 = 0.53;
const COMPRESSOR_FLOOR_DB: f32 = -60.0;
const EXPANDER_WINDOW_MS: f32 = 10.0;
const EXPANDER_SMOOTHING_MS: f32 = 5.0;
const LIMITER_LOOKAHEAD_MS: f32 = 7.1;
const LIMITER_RELEASE_SCALE: f32 = 0.527;
const LIMITER_MAX_OVER: f32 = 1e12;
const QUIET: f32 = 1e-10;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateSection {
    pub on: bool,
    pub threshold_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub hold_ms: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompressorSection {
    pub on: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExpanderSection {
    pub on: bool,
    pub threshold_db: f32,
    pub ratio: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LimiterSection {
    pub on: bool,
    pub threshold_db: f32,
    pub release_ms: f32,
}

#[derive(Debug, Clone)]
pub struct Dynamics {
    pub gate: GateSection,
    pub compressor: CompressorSection,
    pub expander: ExpanderSection,
    pub limiter: LimiterSection,
    stages: Stages,
}

impl Default for Dynamics {
    fn default() -> Dynamics {
        Dynamics::new(
            GateSection { on: false, threshold_db: -20.0, attack_ms: 1.0, release_ms: 100.0, hold_ms: 1.0 },
            CompressorSection { on: false, threshold_db: -20.0, ratio: 1.0, attack_ms: 1.0, release_ms: 50.0, makeup_db: 0.0 },
            ExpanderSection { on: false, threshold_db: -20.0, ratio: 1.0 },
            LimiterSection { on: false, threshold_db: -1.0, release_ms: 50.0 },
        )
    }
}

impl Dynamics {
    pub fn new(gate: GateSection, compressor: CompressorSection, expander: ExpanderSection, limiter: LimiterSection) -> Dynamics {
        Dynamics { gate, compressor, expander, limiter, stages: Stages::default() }
    }
}

pub(crate) fn compressor_latency(rate: u32) -> u64 {
    lookahead_frames(COMPRESSOR_LOOKAHEAD_MS, rate) as u64
}

pub(crate) fn dynamics_latency(rate: u32) -> u64 {
    [GATE_LOOKAHEAD_MS, LIMITER_LOOKAHEAD_MS].into_iter().map(|ms| lookahead_frames(ms, rate) as u64).sum::<u64>()
        + compressor_latency(rate)
}

fn level(block: &Planar, i: usize) -> f32 {
    (0..block.channels()).map(|c| block.channel(c)[i].abs()).filter(|v| v.is_finite()).fold(0.0, f32::max)
}

fn mean_power(block: &Planar, i: usize) -> f32 {
    let sum =
        (0..block.channels()).map(|c| block.channel(c)[i]).filter(|v| v.is_finite()).map(|v| f64::from(v) * f64::from(v)).sum::<f64>();
    (sum / block.channels().max(1) as f64) as f32
}

pub(super) fn flush(value: f32) -> f32 {
    if value.abs() < f32::MIN_POSITIVE { 0.0 } else { value }
}

fn level_db(level: f32) -> f32 {
    gain_to_db(level.max(QUIET))
}

fn toward(from: f32, target: f32, coefficient: f32) -> f32 {
    target + coefficient * (from - target)
}

#[derive(Debug, Clone, Default)]
struct Line {
    lines: Vec<Vec<f32>>,
    at: usize,
}

impl Line {
    fn new(channels: usize, len: usize) -> Line {
        Line { lines: vec![vec![0.0; len]; channels], at: 0 }
    }

    fn len(&self) -> usize {
        self.lines.first().map_or(0, Vec::len)
    }

    fn clear(&mut self) {
        self.lines.iter_mut().for_each(|l| l.fill(0.0));
        self.at = 0;
    }

    fn pass(&mut self, block: &mut Planar, i: usize, gain: f32) {
        for (c, line) in self.lines.iter_mut().enumerate().take(block.channels()) {
            let v = &mut block.channel_mut(c)[i];
            *v = std::mem::replace(&mut line[self.at], *v) * gain;
        }
        self.at = (self.at + 1) % self.len();
    }
}

#[derive(Debug, Clone, Default)]
struct Gate {
    line: Line,
    threshold: f32,
    detector: f32,
    attack: f32,
    release: f32,
    hold: u32,
    held: u32,
    power: f32,
    gain: f32,
}

impl Gate {
    fn new(channels: usize, rate: u32) -> Gate {
        Gate { line: Line::new(channels, lookahead_frames(GATE_LOOKAHEAD_MS, rate)), ..Gate::default() }
    }

    fn tune(&mut self, s: &GateSection, rate: u32) {
        self.threshold = db_to_gain(s.threshold_db).powi(2);
        self.detector = coefficient(GATE_DETECTOR_MS, rate);
        self.attack = coefficient(s.attack_ms / 2.0, rate);
        self.release = coefficient(s.release_ms / 2.0, rate);
        self.hold = (s.hold_ms.max(0.0) * 0.001 * rate as f32).round() as u32;
    }

    fn clear(&mut self) {
        self.line.clear();
        (self.held, self.power, self.gain) = (0, 0.0, 0.0);
    }

    fn frame(&mut self, on: bool, block: &mut Planar, i: usize) {
        if !on {
            self.line.pass(block, i, 1.0);
            return;
        }
        let power = mean_power(block, i).min(f32::MAX);
        self.line.pass(block, i, self.gain);
        self.power = flush(power + self.detector * (self.power - power));
        if self.power >= self.threshold {
            self.held = self.hold;
            self.gain = toward(self.gain, 1.0, self.attack);
        } else if self.held > 0 {
            self.held -= 1;
        } else {
            self.gain = toward(self.gain, (self.power / self.threshold).powf(GATE_CLOSED_SLOPE / 2.0), self.release);
        }
        self.gain = flush(self.gain);
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Compression {
    line: Line,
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

impl Compression {
    pub(super) fn new(channels: usize, rate: u32) -> Compression {
        Compression {
            line: Line::new(channels, compressor_latency(rate) as usize),
            peak_release: coefficient(COMPRESSOR_PEAK_RELEASE_MS, rate),
            level_db: COMPRESSOR_FLOOR_DB,
            gain: 1.0,
            makeup: 1.0,
            ..Compression::default()
        }
    }

    fn coefficients(s: &CompressorSection, rate: u32) -> [f32; 3] {
        [s.attack_ms * COMPRESSOR_LEVEL_SCALE, s.attack_ms * COMPRESSOR_ATTACK_SCALE, s.release_ms / 2.0].map(|ms| coefficient(ms, rate))
    }

    pub(super) fn preroll(s: &CompressorSection, rate: u32) -> u64 {
        let peak_release = coefficient(COMPRESSOR_PEAK_RELEASE_MS, rate);
        Compression::coefficients(s, rate).into_iter().chain([peak_release]).map(|c| settle(f64::from(c))).sum()
    }

    pub(super) fn len(&self) -> usize {
        self.line.len()
    }

    pub(super) fn tune(&mut self, s: &CompressorSection, rate: u32) {
        self.threshold_db = s.threshold_db;
        self.slope = 1.0 - 1.0 / s.ratio.max(1.0);
        self.makeup = db_to_gain(s.makeup_db);
        [self.smoothing, self.attack, self.release] = Compression::coefficients(s, rate);
    }

    pub(super) fn clear(&mut self) {
        self.line.clear();
        (self.peak, self.level_db, self.gain) = (0.0, COMPRESSOR_FLOOR_DB, 1.0);
    }

    pub(super) fn frame(&mut self, on: bool, block: &mut Planar, i: usize) {
        if !on {
            self.line.pass(block, i, 1.0);
            return;
        }
        self.peak = flush(level(block, i).max(self.peak * self.peak_release));
        self.level_db = toward(self.level_db, level_db(self.peak).max(COMPRESSOR_FLOOR_DB), self.smoothing);
        let target = db_to_gain(-(self.level_db - self.threshold_db).max(0.0) * self.slope);
        self.gain = flush(if target < self.gain {
            toward(self.gain, target, self.attack)
        } else {
            toward(self.gain, 1.0, self.release).min(target)
        });
        self.line.pass(block, i, self.makeup * self.gain);
    }
}

#[derive(Debug, Clone, Default)]
struct WindowMax {
    window: Vec<(u64, f32)>,
    front: usize,
    count: usize,
    frame: u64,
}

impl WindowMax {
    fn new(len: usize) -> WindowMax {
        WindowMax { window: vec![(0, 0.0); len], front: 0, count: 0, frame: 0 }
    }

    fn clear(&mut self) {
        (self.front, self.count, self.frame) = (0, 0, 0);
    }

    fn push(&mut self, level: f32) -> f32 {
        let cap = self.window.len();
        let oldest = (self.frame + 1).saturating_sub(cap as u64);
        while self.count > 0 && self.window[self.front].0 < oldest {
            self.front = (self.front + 1) % cap;
            self.count -= 1;
        }
        while self.count > 0 && self.window[(self.front + self.count - 1) % cap].1 <= level {
            self.count -= 1;
        }
        self.window[(self.front + self.count) % cap] = (self.frame, level);
        self.count += 1;
        self.frame += 1;
        self.window[self.front].1
    }
}

#[derive(Debug, Clone, Default)]
struct Expansion {
    peak: WindowMax,
    threshold_db: f32,
    slope: f32,
    smoothing: f32,
    gain: f32,
}

impl Expansion {
    fn new(rate: u32) -> Expansion {
        Expansion {
            peak: WindowMax::new(lookahead_frames(EXPANDER_WINDOW_MS, rate)),
            smoothing: coefficient(EXPANDER_SMOOTHING_MS, rate),
            gain: 1.0,
            ..Expansion::default()
        }
    }

    fn tune(&mut self, s: &ExpanderSection) {
        self.threshold_db = s.threshold_db;
        self.slope = s.ratio.max(1.0) - 1.0;
    }

    fn clear(&mut self) {
        self.peak.clear();
        self.gain = 1.0;
    }

    fn frame(&mut self, on: bool, block: &mut Planar, i: usize) {
        if !on {
            return;
        }
        let peak = self.peak.push(level(block, i));
        let target = db_to_gain((level_db(peak) - self.threshold_db).min(0.0) * self.slope);
        self.gain = flush(toward(self.gain, target, self.smoothing));
        for c in 0..block.channels() {
            block.channel_mut(c)[i] *= self.gain;
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Rising {
    from: i64,
    over: f32,
}

impl Rising {
    fn at(self, frame: i64) -> f64 {
        f64::from(self.over) * (frame - self.from) as f64
    }
}

fn hidden(a: Rising, b: Rising, c: Rising) -> bool {
    let (sa, sb, sc) = (f64::from(a.over), f64::from(b.over), f64::from(c.over));
    let (ia, ib, ic) = (-sa * a.from as f64, -sb * b.from as f64, -sc * c.from as f64);
    (ia - ib) * (sc - sb) >= (ib - ic) * (sb - sa)
}

#[derive(Debug, Clone, Default)]
struct Ramp {
    overs: Vec<f32>,
    at: usize,
    since: usize,
    batch: Vec<f32>,
    hull: Vec<Rising>,
    head: usize,
    tail: usize,
}

impl Ramp {
    fn new(len: usize) -> Ramp {
        Ramp { overs: vec![0.0; len + 1], batch: vec![0.0; len + 1], hull: vec![Rising::default(); len + 1], ..Ramp::default() }
    }

    fn clear(&mut self) {
        self.overs.fill(0.0);
        self.batch.fill(0.0);
        (self.at, self.since, self.head, self.tail) = (0, 0, 0, 0);
    }

    fn value(&self, line: Rising, frame: i64) -> f32 {
        line.over * (frame - line.from) as f32 / (self.overs.len() - 1) as f32
    }

    fn push(&mut self, over: f32) -> f32 {
        let n = self.overs.len();
        self.overs[self.at] = over;
        self.at = (self.at + 1) % n;
        self.since += 1;
        if self.since == n {
            self.since = 0;
            self.flip();
        } else if over > 0.0 {
            self.rise(Rising { from: self.since as i64, over });
        }
        let now = self.since as i64;
        while self.tail - self.head >= 2 && self.hull[self.head].at(now) <= self.hull[self.head + 1].at(now) {
            self.head += 1;
        }
        let newer = if self.tail > self.head { self.value(self.hull[self.head], now) } else { 0.0 };
        self.batch[self.since].max(newer)
    }

    fn rise(&mut self, line: Rising) {
        if self.tail > self.head && self.hull[self.tail - 1].over >= line.over {
            return;
        }
        while self.tail - self.head >= 2 && hidden(self.hull[self.tail - 2], self.hull[self.tail - 1], line) {
            self.tail -= 1;
        }
        self.hull[self.tail] = line;
        self.tail += 1;
    }

    fn flip(&mut self) {
        let n = self.overs.len();
        let (mut head, mut tail) = (n, n);
        for d in (0..n).rev() {
            let age = n - 1 - d;
            let over = self.overs[(self.at + n - 1 - age) % n];
            if over > 0.0 {
                let line = Rising { from: -(age as i64), over };
                while tail > head && self.hull[head].over <= over {
                    head += 1;
                }
                while tail - head >= 2 && hidden(line, self.hull[head], self.hull[head + 1]) {
                    head += 1;
                }
                head -= 1;
                self.hull[head] = line;
            }
            let at = d as i64;
            while tail - head >= 2 && self.hull[tail - 2].at(at) >= self.hull[tail - 1].at(at) {
                tail -= 1;
            }
            self.batch[d] = if tail > head { self.value(self.hull[tail - 1], at) } else { 0.0 };
        }
        (self.head, self.tail) = (0, 0);
    }
}

#[derive(Debug, Clone, Default)]
struct Ceiling {
    line: Line,
    ramp: Ramp,
    threshold: f32,
    release: f32,
    over: f32,
}

impl Ceiling {
    fn new(channels: usize, rate: u32) -> Ceiling {
        let len = lookahead_frames(LIMITER_LOOKAHEAD_MS, rate);
        Ceiling { line: Line::new(channels, len), ramp: Ramp::new(len), ..Ceiling::default() }
    }

    fn tune(&mut self, s: &LimiterSection, rate: u32) {
        self.threshold = db_to_gain(s.threshold_db);
        self.release = coefficient(s.release_ms * LIMITER_RELEASE_SCALE, rate);
    }

    fn clear(&mut self) {
        self.line.clear();
        self.ramp.clear();
        self.over = 0.0;
    }

    fn frame(&mut self, on: bool, block: &mut Planar, i: usize) {
        let over = if on { (level(block, i) / self.threshold - 1.0).clamp(0.0, LIMITER_MAX_OVER) } else { 0.0 };
        self.over = flush(self.ramp.push(over).max(self.over * self.release));
        self.line.pass(block, i, 1.0 / (1.0 + self.over));
        if on {
            for c in 0..block.channels() {
                let v = &mut block.channel_mut(c)[i];
                *v = v.clamp(-self.threshold, self.threshold);
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Stages {
    gate: Gate,
    compression: Compression,
    expansion: Expansion,
    ceiling: Ceiling,
}

impl Dynamics {
    fn tune(&mut self, rate: u32) {
        let s = &mut self.stages;
        s.gate.tune(&self.gate, rate);
        s.compression.tune(&self.compressor, rate);
        s.expansion.tune(&self.expander);
        s.ceiling.tune(&self.limiter, rate);
    }
}

impl Effect for Dynamics {
    fn name(&self) -> &str {
        "Dynamics"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.stages = Stages {
            gate: Gate::new(channels, rate),
            compression: Compression::new(channels, rate),
            expansion: Expansion::new(rate),
            ceiling: Ceiling::new(channels, rate),
        };
        self.tune(rate);
    }

    fn latency(&self) -> u64 {
        let s = &self.stages;
        (s.gate.line.len() + s.compression.len() + s.ceiling.line.len()) as u64
    }

    fn preroll(&self, rate: u32) -> u64 {
        let time = |ms: f32| settle(f64::from(coefficient(ms, rate)));
        time(self.compressor.release_ms / 2.0)
            .max(time(self.gate.release_ms / 2.0))
            .max(time(self.limiter.release_ms * LIMITER_RELEASE_SCALE))
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let s = &mut self.stages;
        for i in 0..block.frames() {
            s.gate.frame(self.gate.on, block, i);
            s.compression.frame(self.compressor.on, block, i);
            s.expansion.frame(self.expander.on, block, i);
            s.ceiling.frame(self.limiter.on, block, i);
        }
    }
}

impl Live for Dynamics {
    fn retune(&mut self, settings: &EffectSettings, rate: u32) {
        let from = settings.dynamics();
        (self.gate, self.compressor, self.expander, self.limiter) = (from.gate, from.compressor, from.expander, from.limiter);
        self.tune(rate);
    }

    fn clear(&mut self) {
        let s = &mut self.stages;
        s.gate.clear();
        s.compression.clear();
        s.expansion.clear();
        s.ceiling.clear();
    }
}

#[cfg(test)]
#[path = "dynamics_sections_tests.rs"]
mod tests;
