use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FadeShape {
    #[default]
    Linear,
    Logarithmic,
    SCurve,
}

impl FadeShape {
    fn curve(self, x: f64) -> f64 {
        match self {
            FadeShape::Linear => x,
            FadeShape::Logarithmic => (1.0 + 9.0 * x).log10(),
            FadeShape::SCurve => (1.0 - (std::f64::consts::PI * x).cos()) / 2.0,
        }
    }

    fn gain(self, x: f64) -> f32 {
        self.curve(x) as f32
    }
}

pub fn crossfade_gain(shape: FadeShape, i: u64, n: u64, rising: bool) -> f64 {
    let x = (i + 1) as f64 / (n + 1) as f64;
    shape.curve(if rising { x } else { 1.0 - x })
}

fn position(i: u64, n: u64, single: f64) -> f64 {
    match n {
        0 | 1 => single,
        n => (i as f64 / (n - 1) as f64).clamp(0.0, 1.0),
    }
}

pub fn fade_in_gain(shape: FadeShape, i: u64, n: u64) -> f32 {
    shape.gain(position(i, n, 1.0))
}

pub fn fade_out_gain(shape: FadeShape, i: u64, n: u64) -> f32 {
    shape.gain(1.0 - position(i, n, 0.0))
}

pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn gain_to_db(gain: f32) -> f32 {
    20.0 * gain.log10()
}

#[cfg(test)]
#[path = "fade_tests.rs"]
mod tests;
