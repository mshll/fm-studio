use super::mastering_fir::ZeroPhaseHighpass;
use std::f64::consts::FRAC_1_SQRT_2;
use super::{ExciterMode, Planar};

const CUTOFF_HZ: f64 = 5_000.0;
const TAPS: usize = 255;
const RELEASE_S: f32 = 0.4;
const FLOOR: f32 = 1e-20;
const MAX_INPUT: f32 = 1e6;
const RETRO_LIFT: [(f32, f32); 4] = [(0.0, 0.0), (25.0, 0.468), (50.0, 1.211), (100.0, 3.62)];
const TAPE_LIFT: [(f32, f32); 6] = [(0.0, 0.0), (10.0, 0.496), (25.0, 0.784), (50.0, 1.35), (75.0, 2.19), (100.0, 3.277)];
const TUBE_LIFT: [(f32, f32); 4] = [(0.0, 0.0), (25.0, 0.822), (50.0, 1.639), (100.0, 3.37)];
const RETRO_CURVE: [f32; 8] = [0.0, -0.355_897, 0.0, -0.896_242, 0.0, -2.442_09, 0.0, 2.014_23];
const TAPE_CURVE: [f32; 8] = [0.0, 0.0, 0.0, -9.089_55, 0.0, 0.0, 0.0, 0.0];
const TUBE_CURVE: [f32; 8] = [0.000_329, 0.058_676, 0.031_114_4, -0.067_223_1, 0.002_632, -0.013_213_9, 0.0, 0.0];
const RETRO_KNEE: f32 = 0.175_414;
const RETRO_TOP: f32 = 0.1;
const TAPE_TOP: f32 = 1.0 / (3.0 * 9.089_55);
const RETRO_NORM: f32 = 1.284_77;
const TAPE_NORM: f32 = 1.0;
const TUBE_NORM: f32 = 0.960_957;

#[derive(Debug, Clone)]
pub(super) struct Exciter {
    mode: ExciterMode,
    gain: f32,
    filter: ZeroPhaseHighpass,
    envelopes: Vec<f32>,
    release: f32,
}

fn line(points: &[(f32, f32)], x: f32) -> f32 {
    let i = points.iter().skip(1).position(|p| x < p.0).unwrap_or(points.len() - 2).min(points.len() - 2);
    let ((x0, y0), (x1, y1)) = (points[i], points[i + 1]);
    y0 + (x - x0) * (y1 - y0) / (x1 - x0)
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-MAX_INPUT, MAX_INPUT) } else { 0.0 }
}

fn excite(mode: ExciterMode, high: f32, envelope: f32) -> f32 {
    if envelope <= FLOOR {
        return high;
    }
    let (curve, level) = match mode {
        ExciterMode::Retro => (&RETRO_CURVE, envelope.min(RETRO_TOP) / (envelope.min(RETRO_TOP) + RETRO_KNEE)),
        ExciterMode::Tape => (&TAPE_CURVE, (envelope * envelope).min(TAPE_TOP)),
        ExciterMode::Tube => (&TUBE_CURVE, 1.0),
    };
    let z = high / envelope;
    high + level * envelope * curve.iter().rev().fold(0.0, |sum, c| sum * z + c)
}

impl Exciter {
    pub(super) fn new() -> Exciter {
        Exciter {
            mode: ExciterMode::Tube,
            gain: 0.0,
            filter: ZeroPhaseHighpass::default(),
            envelopes: Vec::new(),
            release: 0.0,
        }
    }

    pub(super) fn prepare(&mut self, rate: u32, channels: usize) {
        self.filter = ZeroPhaseHighpass::new(rate, CUTOFF_HZ, FRAC_1_SQRT_2, TAPS, channels);
        self.envelopes = vec![0.0; channels];
        self.release = (-1.0 / (RELEASE_S * rate as f32)).exp();
    }

    pub(super) fn set(&mut self, mode: ExciterMode, amount: f32) {
        self.mode = mode;
        let (lift, norm) = match mode {
            ExciterMode::Retro => (&RETRO_LIFT[..], RETRO_NORM),
            ExciterMode::Tape => (&TAPE_LIFT[..], TAPE_NORM),
            ExciterMode::Tube => (&TUBE_LIFT[..], TUBE_NORM),
        };
        self.gain = if amount > 0.0 { line(lift, amount.min(100.0)) * norm } else { 0.0 };
    }

    pub(super) fn latency(&self) -> usize {
        self.filter.latency()
    }

    pub(super) fn reset(&mut self) {
        self.filter.reset();
        self.envelopes.fill(0.0);
    }

    pub(super) fn process(&mut self, block: &mut Planar) {
        let channels = block.channels().min(self.filter.channels());
        if channels == 0 {
            return;
        }
        if self.gain == 0.0 {
            self.envelopes.fill(0.0);
            for i in 0..block.frames() {
                for c in 0..channels {
                    block.channel_mut(c)[i] = self.filter.write(c, finite(block.channel(c)[i]));
                }
                self.filter.advance();
            }
            return;
        }
        for i in 0..block.frames() {
            for c in 0..channels {
                let (dry, high) = self.filter.push(c, finite(block.channel(c)[i]));
                let level = high.abs().max(self.envelopes[c] * self.release);
                let envelope = if level < FLOOR { 0.0 } else { level };
                self.envelopes[c] = envelope;
                block.channel_mut(c)[i] = dry + self.gain * excite(self.mode, high, envelope);
            }
            self.filter.advance();
        }
    }
}

#[cfg(test)]
#[path = "mastering_exciter_tests.rs"]
mod tests;
