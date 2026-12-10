use std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

struct Design {
    a: f64,
    cos: f64,
    alpha: f64,
}

impl Design {
    fn new(rate: u32, freq: f32, q: f32, gain_db: f32) -> Design {
        let w0 = TAU * f64::from(freq) / f64::from(rate.max(1));
        Design { a: 10f64.powf(f64::from(gain_db) / 40.0), cos: w0.cos(), alpha: w0.sin() / (2.0 * f64::from(q)) }
    }
}

impl Biquad {
    fn new(b: [f64; 3], a: [f64; 3]) -> Biquad {
        Biquad { b0: b[0] / a[0], b1: b[1] / a[0], b2: b[2] / a[0], a1: a[1] / a[0], a2: a[2] / a[0], z1: 0.0, z2: 0.0 }
    }

    pub fn peaking(rate: u32, freq: f32, q: f32, gain_db: f32) -> Biquad {
        let Design { a, cos, alpha } = Design::new(rate, freq, q, gain_db);
        Biquad::new([1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a], [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a])
    }

    pub fn low_shelf(rate: u32, freq: f32, q: f32, gain_db: f32) -> Biquad {
        let Design { a, cos, alpha } = Design::new(rate, freq, q, gain_db);
        let sq = 2.0 * a.sqrt() * alpha;
        Biquad::new(
            [a * ((a + 1.0) - (a - 1.0) * cos + sq), 2.0 * a * ((a - 1.0) - (a + 1.0) * cos), a * ((a + 1.0) - (a - 1.0) * cos - sq)],
            [(a + 1.0) + (a - 1.0) * cos + sq, -2.0 * ((a - 1.0) + (a + 1.0) * cos), (a + 1.0) + (a - 1.0) * cos - sq],
        )
    }

    pub fn high_shelf(rate: u32, freq: f32, q: f32, gain_db: f32) -> Biquad {
        let Design { a, cos, alpha } = Design::new(rate, freq, q, gain_db);
        let sq = 2.0 * a.sqrt() * alpha;
        Biquad::new(
            [a * ((a + 1.0) + (a - 1.0) * cos + sq), -2.0 * a * ((a - 1.0) + (a + 1.0) * cos), a * ((a + 1.0) + (a - 1.0) * cos - sq)],
            [(a + 1.0) - (a - 1.0) * cos + sq, 2.0 * ((a - 1.0) - (a + 1.0) * cos), (a + 1.0) - (a - 1.0) * cos - sq],
        )
    }

    pub fn notch(rate: u32, freq: f32, q: f32) -> Biquad {
        let Design { cos, alpha, .. } = Design::new(rate, freq, q, 0.0);
        Biquad::new([1.0, -2.0 * cos, 1.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub fn low_pass(rate: u32, freq: f32, q: f32) -> Biquad {
        let Design { cos, alpha, .. } = Design::new(rate, freq, q, 0.0);
        let b = (1.0 - cos) / 2.0;
        Biquad::new([b, 1.0 - cos, b], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub fn high_pass(rate: u32, freq: f32, q: f32) -> Biquad {
        let Design { cos, alpha, .. } = Design::new(rate, freq, q, 0.0);
        let b = (1.0 + cos) / 2.0;
        Biquad::new([b, -(1.0 + cos), b], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub fn all_pass(rate: u32, freq: f32, q: f32) -> Biquad {
        let Design { cos, alpha, .. } = Design::new(rate, freq, q, 0.0);
        Biquad::new([1.0 - alpha, -2.0 * cos, 1.0 + alpha], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub fn low_pass_1(rate: u32, freq: f32) -> Biquad {
        let k = (std::f64::consts::PI * f64::from(freq) / f64::from(rate.max(1))).tan();
        Biquad::new([k, k, 0.0], [1.0 + k, k - 1.0, 0.0])
    }

    pub fn high_pass_1(rate: u32, freq: f32) -> Biquad {
        let k = (std::f64::consts::PI * f64::from(freq) / f64::from(rate.max(1))).tan();
        Biquad::new([1.0, -1.0, 0.0], [1.0 + k, k - 1.0, 0.0])
    }

    pub(crate) fn identity() -> Biquad {
        Biquad::new([1.0, 0.0, 0.0], [1.0, 0.0, 0.0])
    }

    pub(crate) fn retune(&mut self, to: &Biquad) {
        (self.b0, self.b1, self.b2, self.a1, self.a2) = (to.b0, to.b1, to.b2, to.a1, to.a2);
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let x = f64::from(x);
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y as f32
    }

    pub fn gain_at(&self, rate: u32, freq: f32) -> f64 {
        let w = TAU * f64::from(freq) / f64::from(rate.max(1));
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let num = (self.b0 + self.b1 * c1 + self.b2 * c2).hypot(self.b1 * s1 + self.b2 * s2);
        let den = (1.0 + self.a1 * c1 + self.a2 * c2).hypot(self.a1 * s1 + self.a2 * s2);
        num / den
    }

    pub fn radius(&self) -> f64 {
        let disc = self.a1 * self.a1 - 4.0 * self.a2;
        if disc < 0.0 { self.a2.sqrt() } else { (self.a1.abs() + disc.sqrt()) / 2.0 }
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    fn between(from: &Biquad, to: &Biquad, w: f64, state: &Biquad) -> Biquad {
        let mix = |a: f64, b: f64| a + (b - a) * w;
        Biquad {
            b0: mix(from.b0, to.b0),
            b1: mix(from.b1, to.b1),
            b2: mix(from.b2, to.b2),
            a1: mix(from.a1, to.a1),
            a2: mix(from.a2, to.a2),
            z1: state.z1,
            z2: state.z2,
        }
    }
}

pub(crate) fn s_curve(done: u32, of: u32) -> f64 {
    0.5 - 0.5 * (std::f64::consts::PI * f64::from(done) / f64::from(of.max(1))).cos()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Glide {
    filter: Biquad,
    from: Biquad,
    to: Biquad,
    done: u32,
    frames: u32,
    leaving: bool,
}

impl Glide {
    pub(crate) fn new(filter: Biquad) -> Glide {
        Glide { filter, from: filter, to: filter, done: 0, frames: 0, leaving: false }
    }

    pub(crate) fn retune(&mut self, to: &Biquad, frames: u32) {
        (self.from, self.to, self.done, self.frames, self.leaving) = (self.filter, *to, 0, frames, false);
        if frames == 0 {
            self.filter.retune(to);
        }
    }

    pub(crate) fn leave(&mut self, frames: u32) {
        if self.leaving {
            return;
        }
        (self.from, self.to, self.done, self.frames, self.leaving) = (self.filter, Biquad::identity(), 0, frames, true);
        if frames == 0 {
            self.reset();
        }
    }

    pub(crate) fn is_settled(&self) -> bool {
        self.done == self.frames
    }

    pub(crate) fn process(&mut self, x: f32) -> f32 {
        if self.done == self.frames {
            return self.filter.process(x);
        }
        self.done += 1;
        if self.leaving {
            let y = self.filter.process(x);
            if self.done == self.frames {
                self.reset();
                return x;
            }
            return y + (x - y) * s_curve(self.done, self.frames) as f32;
        }
        self.filter = if self.done == self.frames {
            Biquad { z1: self.filter.z1, z2: self.filter.z2, ..self.to }
        } else {
            Biquad::between(&self.from, &self.to, s_curve(self.done, self.frames), &self.filter)
        };
        self.filter.process(x)
    }

    pub(crate) fn reset(&mut self) {
        self.filter.retune(&self.to);
        self.filter.reset();
        self.done = self.frames;
        self.leaving = false;
    }
}

#[cfg(test)]
#[path = "biquad_tests.rs"]
mod tests;
