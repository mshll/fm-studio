use super::dynamics::{Limiter, Lookahead};
use super::volume::blocks;
use super::{Effect, Planar};
use crate::{DEFAULT_CEILING_DBTP, Session, Span, db_to_gain, gain_to_db};
use std::f64::consts::PI;
use std::sync::atomic::AtomicBool;

const FACTOR: usize = 4;
const HALF: usize = 8;
const TAPS: usize = 2 * HALF;
const KAISER_BETA: f64 = 7.0;
const LOOKAHEAD_MS: f32 = 5.0;
const RELEASE_MS: f32 = 100.0;

type Kernel = [[f32; TAPS]; FACTOR - 1];

fn bessel_i0(x: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..50 {
        term *= (x / (2.0 * k as f64)).powi(2);
        sum += term;
    }
    sum
}

fn kernel() -> Kernel {
    let mut kernel = [[0.0; TAPS]; FACTOR - 1];
    for (p, phase) in kernel.iter_mut().enumerate() {
        let taps: Vec<f64> = (0..TAPS)
            .map(|j| {
                let d = HALF as f64 - 1.0 - j as f64 + (p + 1) as f64 / FACTOR as f64;
                let r = d / HALF as f64;
                let window = bessel_i0(KAISER_BETA * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(KAISER_BETA);
                (PI * d).sin() / (PI * d) * window
            })
            .collect();
        let sum: f64 = taps.iter().sum();
        for (k, t) in phase.iter_mut().zip(&taps) {
            *k = (t / sum) as f32;
        }
    }
    kernel
}

#[derive(Debug, Clone)]
struct Detector {
    history: [f32; 2 * TAPS],
    at: usize,
}

impl Default for Detector {
    fn default() -> Detector {
        Detector { history: [0.0; 2 * TAPS], at: 0 }
    }
}

impl Detector {
    fn push(&mut self, x: f32, kernel: &Kernel) -> f32 {
        self.history[self.at] = x;
        self.history[self.at + TAPS] = x;
        self.at = (self.at + 1) % TAPS;
        let window = &self.history[self.at..self.at + TAPS];
        kernel.iter().fold(window[HALF].abs(), |peak, phase| peak.max(window.iter().zip(phase).map(|(x, k)| x * k).sum::<f32>().abs()))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TruePeakMeter {
    kernel: Kernel,
    detectors: Vec<Detector>,
    peak: f32,
}

impl TruePeakMeter {
    pub(crate) fn new(channels: usize) -> TruePeakMeter {
        TruePeakMeter { kernel: kernel(), detectors: vec![Detector::default(); channels.max(1)], peak: 0.0 }
    }

    pub(crate) fn push(&mut self, interleaved: &[f32]) {
        for frame in interleaved.chunks_exact(self.detectors.len()) {
            for (x, d) in frame.iter().zip(&mut self.detectors) {
                self.peak = self.peak.max(d.push(*x, &self.kernel));
            }
        }
    }

    pub(crate) fn db(mut self) -> f32 {
        let channels = self.detectors.len();
        self.push(&vec![0.0; (HALF - 1) * channels]);
        gain_to_db(self.peak)
    }
}

pub fn true_peak_db(session: &Session, span: Span) -> f32 {
    let mut meter = TruePeakMeter::new(session.channels);
    let measured = blocks(session, span, &AtomicBool::new(false), |block| meter.push(block));
    measured.map_or(f32::NEG_INFINITY, |()| meter.db())
}

pub(crate) const INTER_SAMPLE_DELAY: usize = HALF;

#[derive(Debug, Clone, Default)]
pub(super) struct InterSample {
    kernel: Kernel,
    detectors: Vec<Detector>,
    delay: Vec<[f32; HALF]>,
    at: usize,
    last: f32,
}

impl InterSample {
    pub(super) fn new(channels: usize) -> InterSample {
        InterSample {
            kernel: kernel(),
            detectors: vec![Detector::default(); channels],
            delay: vec![[0.0; HALF]; channels],
            at: 0,
            last: 0.0,
        }
    }

    pub(super) fn clear(&mut self) {
        self.detectors.iter_mut().for_each(|d| *d = Detector::default());
        self.delay.iter_mut().for_each(|d| d.fill(0.0));
        self.at = 0;
        self.last = 0.0;
    }

    pub(super) fn peak(&mut self, block: &mut Planar, i: usize, input: f32) -> f32 {
        let mut peak = 0f32;
        for (c, (detector, delay)) in self.detectors.iter_mut().zip(&mut self.delay).enumerate().take(block.channels()) {
            let v = &mut block.channel_mut(c)[i];
            peak = peak.max(detector.push(*v * input, &self.kernel));
            *v = std::mem::replace(&mut delay[self.at], *v);
        }
        self.at = (self.at + 1) % HALF;
        peak.max(std::mem::replace(&mut self.last, peak))
    }
}

#[derive(Debug, Clone, Default)]
struct State {
    ceiling: f32,
    inter: InterSample,
    lookahead: Lookahead,
}

#[derive(Debug, Clone)]
pub struct TruePeakLimiter {
    pub ceiling_dbtp: f32,
    state: State,
}

impl Default for TruePeakLimiter {
    fn default() -> TruePeakLimiter {
        TruePeakLimiter { ceiling_dbtp: DEFAULT_CEILING_DBTP, state: State::default() }
    }
}

impl Effect for TruePeakLimiter {
    fn name(&self) -> &str {
        "True Peak Limiter"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        let mut limiter = Limiter::default();
        limiter.ceiling_db = self.ceiling_dbtp;
        limiter.lookahead_ms = LOOKAHEAD_MS;
        limiter.release_ms = RELEASE_MS;
        self.state = State {
            ceiling: db_to_gain(self.ceiling_dbtp),
            inter: InterSample::new(channels),
            lookahead: Lookahead::new(&limiter, rate, channels),
        };
    }

    fn latency(&self) -> u64 {
        (HALF + self.state.lookahead.len()) as u64
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let state = &mut self.state;
        for i in 0..block.frames() {
            let around = state.inter.peak(block, i, 1.0);
            let need = if around > state.ceiling { state.ceiling / around } else { 1.0 };
            state.lookahead.limit(need, block, i);
        }
    }
}

#[cfg(test)]
#[path = "true_peak_tests.rs"]
mod tests;
