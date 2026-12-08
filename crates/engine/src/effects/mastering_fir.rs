use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use std::f64::consts::PI;

const BASE_RATE: f64 = 48_000.0;
const GRID: usize = 64;

#[derive(Debug, Clone, Default)]
pub(super) struct ZeroPhaseHighpass {
    taps: Vec<f32>,
    lines: Vec<Vec<f32>>,
    at: usize,
}

impl ZeroPhaseHighpass {
    pub(super) fn new(rate: u32, cutoff_hz: f64, q: f64, taps_at_48k: usize, channels: usize) -> ZeroPhaseHighpass {
        let len = (taps_at_48k as f64 * f64::from(rate) / BASE_RATE).round() as usize | 1;
        let taps = design(f64::from(rate), cutoff_hz, q, len);
        ZeroPhaseHighpass { taps, lines: vec![vec![0.0; 2 * len]; channels], at: 0 }
    }

    pub(super) fn latency(&self) -> usize {
        self.taps.len() / 2
    }

    pub(super) fn channels(&self) -> usize {
        self.lines.len()
    }

    pub(super) fn reset(&mut self) {
        for line in &mut self.lines {
            line.fill(0.0);
        }
        self.at = 0;
    }

    pub(super) fn push(&mut self, channel: usize, x: f32) -> (f32, f32) {
        let delayed = self.write(channel, x);
        (delayed, self.high(channel))
    }

    pub(super) fn write(&mut self, channel: usize, x: f32) -> f32 {
        let len = self.taps.len();
        let line = &mut self.lines[channel];
        line[self.at] = x;
        line[self.at + len] = x;
        line[self.at + 1 + len / 2]
    }

    pub(super) fn high(&self, channel: usize) -> f32 {
        let len = self.taps.len();
        self.lines[channel][self.at + 1..self.at + 1 + len].iter().zip(&self.taps).map(|(v, t)| v * t).sum()
    }

    pub(super) fn advance(&mut self) {
        self.at = (self.at + 1) % self.taps.len();
    }
}

pub(super) fn squared_high_pass(f: f64, cutoff_hz: f64, q: f64) -> f64 {
    let f2 = f * f;
    f2 * f2 / ((cutoff_hz * cutoff_hz - f2).powi(2) + (f * cutoff_hz / q).powi(2))
}

fn design(rate: f64, cutoff_hz: f64, q: f64, len: usize) -> Vec<f32> {
    let grid = GRID * len;
    let inverse = RealFftPlanner::<f64>::new().plan_fft_inverse(grid);
    let mut spectrum: Vec<Complex<f64>> = (0..=grid / 2)
        .map(|k| {
            let f = k as f64 * rate / grid as f64;
            Complex::new(squared_high_pass(f, cutoff_hz, q), 0.0)
        })
        .collect();
    let mut impulse = vec![0.0; grid];
    if inverse.process(&mut spectrum, &mut impulse).is_err() {
        return vec![0.0; len];
    }
    let center = len / 2;
    (0..len)
        .map(|n| {
            let ideal = impulse[(n + grid - center) % grid] / grid as f64;
            let x = 2.0 * PI * n as f64 / (len - 1) as f64;
            (ideal * (0.42 - 0.5 * x.cos() + 0.08 * (2.0 * x).cos())) as f32
        })
        .collect()
}

#[cfg(test)]
#[path = "mastering_fir_tests.rs"]
mod tests;
