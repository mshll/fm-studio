use super::volume::blocks;
use crate::{Session, Span};
use std::f64::consts::PI;
use std::io;
use std::sync::atomic::AtomicBool;

const ABSOLUTE_GATE: f64 = -70.0;
const RELATIVE_GATE: f64 = -10.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Stage {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Stage {
    fn new(b: [f64; 3], a: [f64; 2]) -> Stage {
        Stage { b, a, z: [0.0; 2] }
    }

    fn process(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

fn shelf(rate: u32) -> Stage {
    let f0 = 1_681.974_450_955_533;
    let q = 0.707_175_236_955_419_6;
    let vh = 10f64.powf(3.999_843_853_973_347 / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let k = (PI * f0 / f64::from(rate)).tan();
    let a0 = 1.0 + k / q + k * k;
    Stage::new(
        [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
        [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    )
}

fn high_pass(rate: u32) -> Stage {
    let f0 = 38.135_470_876_024_44;
    let q = 0.500_327_037_323_877_3;
    let k = (PI * f0 / f64::from(rate)).tan();
    let a0 = 1.0 + k / q + k * k;
    Stage::new([1.0, -2.0, 1.0], [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0])
}

fn to_lufs(power: f64) -> f64 {
    -0.691 + 10.0 * power.log10()
}

fn mean(powers: &[f64]) -> f64 {
    powers.iter().sum::<f64>() / powers.len() as f64
}

pub fn loudness(session: &Session, span: Span) -> f64 {
    measure(session, span, &AtomicBool::new(false)).unwrap_or(f64::NEG_INFINITY)
}

pub(super) fn measure(session: &Session, span: Span, cancel: &AtomicBool) -> io::Result<f64> {
    let mut meter = LoudnessMeter::new(session.rate, session.channels);
    blocks(session, span, cancel, |block| meter.push(block))?;
    Ok(meter.lufs())
}

#[derive(Debug, Clone)]
pub(crate) struct LoudnessMeter {
    step: usize,
    filters: Vec<(Stage, Stage)>,
    segments: Vec<f64>,
    sum: f64,
    filled: usize,
}

impl LoudnessMeter {
    pub(crate) fn new(rate: u32, channels: usize) -> LoudnessMeter {
        LoudnessMeter {
            step: (f64::from(rate) / 10.0).round().max(1.0) as usize,
            filters: vec![(shelf(rate), high_pass(rate)); channels.max(1)],
            segments: Vec::new(),
            sum: 0.0,
            filled: 0,
        }
    }

    pub(crate) fn push(&mut self, interleaved: &[f32]) {
        for frame in interleaved.chunks_exact(self.filters.len()) {
            for (x, (s, h)) in frame.iter().zip(&mut self.filters) {
                let y = h.process(s.process(f64::from(*x)));
                self.sum += y * y;
            }
            self.filled += 1;
            if self.filled == self.step {
                self.segments.push(self.sum);
                (self.sum, self.filled) = (0.0, 0);
            }
        }
    }

    pub(crate) fn lufs(&self) -> f64 {
        let step = self.step;
        let powers: Vec<f64> = self.segments.windows(4).map(|w| w.iter().sum::<f64>() / (4 * step) as f64).collect();
        let loud: Vec<f64> = powers.iter().copied().filter(|&p| to_lufs(p) > ABSOLUTE_GATE).collect();
        if loud.is_empty() {
            return f64::NEG_INFINITY;
        }
        let gate = to_lufs(mean(&loud)) + RELATIVE_GATE;
        let gated: Vec<f64> = loud.into_iter().filter(|&p| to_lufs(p) > gate).collect();
        if gated.is_empty() { f64::NEG_INFINITY } else { to_lufs(mean(&gated)) }
    }
}

#[cfg(test)]
#[path = "loudness_tests.rs"]
mod tests;
