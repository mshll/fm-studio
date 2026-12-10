use super::{Biquad, Effect, Live, Planar};
use crate::EffectSettings;
use std::f32::consts::FRAC_1_SQRT_2;

const LINES: usize = 16;
const LINE_MS: [f32; LINES] = [23.1, 25.7, 30.3, 31.9, 37.6, 41.3, 42.9, 48.4, 50.1, 56.3, 57.9, 64.2, 67.1, 70.9, 77.4, 79.1];
const OUT_A: usize = 3;
const OUT_B: usize = 12;
const INTO: usize = 15;
const SMALLEST_ROOM: f32 = 0.3;
const DIFFUSERS: usize = 4;
const DIFFUSER_MS: [f32; DIFFUSERS] = [4.3, 3.1, 7.7, 5.9];
const MAX_DIFFUSION: f32 = 0.75;
const RT_SIZES: [f32; 9] = [10.0, 25.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0];
const RT_DECAYS: [f32; 11] = [500.0, 1_000.0, 2_000.0, 3_000.0, 4_000.0, 5_000.0, 6_000.0, 6_500.0, 6_993.0, 8_000.0, 10_000.0];
const RT_S: [[f32; 11]; 9] = [
    [0.236, 0.402, 0.747, 1.22, 2.19, 5.11, 8.01, 7.97, 8.00, 8.00, 8.00],
    [0.248, 0.419, 0.769, 1.23, 1.98, 3.85, 9.00, 9.00, 9.00, 9.00, 9.00],
    [0.279, 0.451, 0.797, 1.22, 1.90, 3.23, 6.91, 10.18, 10.19, 10.19, 10.19],
    [0.295, 0.476, 0.847, 1.23, 1.90, 2.97, 5.44, 8.38, 11.07, 11.07, 11.07],
    [0.319, 0.515, 0.874, 1.25, 1.88, 2.81, 4.61, 6.38, 9.60, 12.35, 12.35],
    [0.330, 0.542, 0.911, 1.31, 1.88, 2.67, 4.12, 5.30, 7.09, 13.92, 13.92],
    [0.368, 0.587, 0.988, 1.37, 1.91, 2.65, 3.81, 4.71, 5.96, 10.89, 15.92],
    [0.416, 0.658, 1.07, 1.50, 2.02, 2.70, 3.67, 4.37, 5.22, 8.24, 18.66],
    [0.486, 0.763, 1.20, 1.67, 2.21, 2.80, 3.68, 4.26, 4.91, 6.99, 20.41],
];
const DAMPING_8K_DB_S: [(f32, f32); 2] = [(10.0, 137.0), (100.0, 51.0)];
const DAMPING_WEIGHT: [(f32, f32); 5] = [(0.0, 0.0), (25.0, 0.145), (50.0, 0.35), (75.0, 0.6), (100.0, 1.0)];
const DAMPING_DECAY: [(f32, f32); 4] = [(500.0, 1.3), (1_000.0, 1.14), (2_000.0, 1.0), (6_993.0, 0.916)];
const LATE_DECAY_DB: [(f32, f32); 3] = [(500.0, -1.85), (2_000.0, -0.75), (10_000.0, -0.4)];
const SIZE_LEVEL_DB: [(f32, f32); 5] = [(10.0, -1.3), (40.0, -0.33), (60.0, -0.22), (80.0, -0.49), (100.0, -0.8)];
const SIZE_RAMP_DB: [(f32, f32); 7] = [(10.0, -0.9), (30.0, -0.8), (60.0, -0.45), (70.0, -0.6), (80.0, -0.9), (90.0, -1.0), (100.0, -1.1)];
const DAMPING_CORNER_HZ: f32 = 5_000.0;
const SHELF_HZ: [f64; 2] = [5_000.0, 22_000.0];
const DAMPING_REFERENCE_RATE: f64 = 48_000.0;
const MAX_SHELF: f32 = 1.0;
const ONSET_MS_SIZE: [f32; 2] = [2_500.0, 150.0];
const EARLY_GAP_MS: [(f32, f32); 3] = [(0.0, 24.5), (20.0, 22.4), (40.0, 17.4)];
const GAP_SCALE: [(f32, f32); 3] = [(0.0, 0.665), (0.5, 1.0), (1.0, 1.996)];
const RAMP_TAPS: usize = 96;
const RAMP_START_DB: [f32; 2] = [-16.0, -22.0];
const RAMP_ATTACK_MS: f32 = 3.0;
const RAMP_KNEE_DB: [f32; 2] = [-15.0, -8.0];
const RAMP_STEP_MS: f32 = 2.0;
const RAMP_RISE_MS: [(f32, f32); 3] = [(60.0, 10.0), (90.0, 15.0), (100.0, 22.0)];
const RAMP_HOLD_MS: f32 = 15.0;
const RAMP_FALL_MS: f32 = 30.0;
const RAMP_END_DB: f32 = -12.0;
const RAMP_LOW_CUT_HZ: f32 = 120.0;
const FEED_TILT: f32 = 0.7;
const LATE_CROSS: f32 = 0.04;
const RAMP_LEVEL: f32 = 0.212;
const LATE_LEVEL: f32 = 0.81;
const EARLY_RAMP_DB: [(f32, f32); 7] = [(0.0, 0.35), (10.0, 0.67), (20.0, 1.4), (30.0, 2.2), (50.0, 3.93), (70.0, 5.72), (100.0, 7.82)];
const EARLY_LATE_DB: [(f32, f32); 7] = [(0.0, -0.2), (10.0, 0.85), (20.0, 1.81), (30.0, 2.84), (50.0, 5.29), (70.0, 8.22), (100.0, 13.86)];
const EARLY_LATE_DECAY: [(f32, f32); 2] = [(2_000.0, 1.0), (6_993.0, 0.92)];
const REFERENCE_DIFFUSION: f32 = 70.0;
const DIFFUSION_LOSS: f32 = 0.5;
const PLATEAU_FLOOR_DB: [f32; 2] = [-40.0, -21.0];
const EARLY_FLOOR: (f32, f32) = (20.0, -8.0);
const LOW_KNEE_DB_S: f32 = 125.0;
const LOW_LIFT: f32 = 0.85;
const LOW_SHELF_HZ: f32 = 150.0;
const FLOOR: f32 = 1e-20;
const MAX_INPUT: f32 = 1e6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReverbParams {
    pub low_cut_hz: f32,
    pub high_cut_hz: f32,
    pub room_size: f32,
    pub width: f32,
    pub diffusion: f32,
    pub damping: f32,
    pub decay_ms: f32,
    pub early: f32,
    pub early_delay: f32,
    pub dry: f32,
    pub wet: f32,
}

impl Default for ReverbParams {
    fn default() -> ReverbParams {
        ReverbParams {
            low_cut_hz: 880.0,
            high_cut_hz: 13_800.0,
            room_size: 70.0,
            width: 25.0,
            diffusion: 50.0,
            damping: 50.0,
            decay_ms: 2_500.0,
            early: 52.0,
            early_delay: 0.5,
            dry: 75.0,
            wet: 25.0,
        }
    }
}

impl ReverbParams {
    pub fn values(self) -> [f32; 11] {
        [
            self.low_cut_hz,
            self.high_cut_hz,
            self.room_size,
            self.width,
            self.diffusion,
            self.damping,
            self.decay_ms,
            self.early,
            self.early_delay,
            self.dry,
            self.wet,
        ]
    }

    pub fn from_values(v: impl Fn(usize) -> f32) -> ReverbParams {
        ReverbParams {
            low_cut_hz: v(0),
            high_cut_hz: v(1),
            room_size: v(2),
            width: v(3),
            diffusion: v(4),
            damping: v(5),
            decay_ms: v(6),
            early: v(7),
            early_delay: v(8),
            dry: v(9),
            wet: v(10),
        }
    }

    fn size(self) -> f32 {
        self.room_size.clamp(1.0, 100.0)
    }

    fn decay(self) -> f32 {
        self.decay_ms.clamp(200.0, 10_000.0)
    }

    fn diffusion(self) -> f32 {
        self.diffusion.clamp(0.0, 100.0) / 100.0
    }

    fn rt(self) -> f32 {
        let last = RT_SIZES.len() - 1;
        let size = self.size().clamp(RT_SIZES[0], RT_SIZES[last]);
        let i = RT_SIZES[1..].iter().position(|&s| size <= s).unwrap_or(last - 1);
        let rate = |row: &[f32; 11]| line(&std::array::from_fn::<_, 11, _>(|j| (RT_DECAYS[j].ln(), row[j].recip())), self.decay().ln());
        let at = (size - RT_SIZES[i]) / (RT_SIZES[i + 1] - RT_SIZES[i]);
        (rate(&RT_S[i]) + at * (rate(&RT_S[i + 1]) - rate(&RT_S[i]))).recip()
    }

    fn damping_db_s(self) -> f32 {
        let decay = clamped_log(&DAMPING_DECAY, self.decay());
        clamped(&DAMPING_8K_DB_S, self.size()) * decay * clamped(&DAMPING_WEIGHT, self.damping) / damping_shape(8_000.0) as f32
    }

    fn diffusion_gain(self) -> f32 {
        (1.0 - DIFFUSION_LOSS * self.diffusion()) / (1.0 - DIFFUSION_LOSS * REFERENCE_DIFFUSION / 100.0)
    }

    fn plateau_db(self) -> f32 {
        let spread = |d: f32| d / (1.0 - DIFFUSION_LOSS * d);
        20.0 * (spread(self.diffusion()) / spread(REFERENCE_DIFFUSION / 100.0)).log10()
    }

    fn onset_ms(self) -> f32 {
        ONSET_MS_SIZE[0] / (ONSET_MS_SIZE[1] - self.size())
    }

    fn strong_ms(self) -> f32 {
        self.onset_ms() + clamped(&EARLY_GAP_MS, self.early) * line(&GAP_SCALE, self.early_delay.clamp(0.0, 1.0))
    }

    fn ramp_db(self) -> [(f32, f32); 7] {
        let (onset, strong) = (self.onset_ms(), self.strong_ms());
        let (peak, plateau) = (strong + clamped(&RAMP_RISE_MS, self.size()), self.plateau_db());
        let floor = |i: usize| clamped(&[(0.0, PLATEAU_FLOOR_DB[i]), EARLY_FLOOR], self.early);
        [
            (onset, RAMP_START_DB[0] + plateau.max(floor(0))),
            (onset + RAMP_ATTACK_MS, RAMP_START_DB[1] + plateau.max(floor(1))),
            (strong - RAMP_STEP_MS, RAMP_KNEE_DB[0]),
            (strong, RAMP_KNEE_DB[1]),
            (peak, 0.0),
            (peak + RAMP_HOLD_MS, 0.0),
            (peak + RAMP_HOLD_MS + RAMP_FALL_MS, RAMP_END_DB),
        ]
    }
}

fn line(points: &[(f32, f32)], x: f32) -> f32 {
    let i = points.iter().skip(1).position(|p| x < p.0).unwrap_or(points.len() - 2).min(points.len() - 2);
    let ((x0, y0), (x1, y1)) = (points[i], points[i + 1]);
    y0 + (x - x0) * (y1 - y0) / (x1 - x0)
}

fn clamped(points: &[(f32, f32)], x: f32) -> f32 {
    line(points, x.clamp(points[0].0, points[points.len() - 1].0))
}

fn clamped_log<const N: usize>(points: &[(f32, f32); N], x: f32) -> f32 {
    clamped(&points.map(|(px, py)| (px.ln(), py)), x.ln())
}

fn frames(ms: f32, rate: u32) -> usize {
    (ms * rate as f32 / 1000.0).round() as usize
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn flushed(v: f32) -> f32 {
    if v.abs() < FLOOR { 0.0 } else { v }
}

fn ring<T: Copy>(len: usize, zero: T) -> Vec<T> {
    vec![zero; (len + 1).next_power_of_two()]
}

fn hadamard(v: &mut [f32; LINES]) {
    let mut h = 1;
    while h < LINES {
        for i in (0..LINES).step_by(h * 2) {
            for j in i..i + h {
                let (a, b) = (v[j], v[j + h]);
                (v[j], v[j + h]) = (a + b, a - b);
            }
        }
        h *= 2;
    }
    let norm = (LINES as f32).sqrt().recip();
    v.iter_mut().for_each(|x| *x *= norm);
}

fn sign(row: usize, i: usize) -> f32 {
    let gain = (LINES as f32).sqrt().recip();
    if (row & i).count_ones().is_multiple_of(2) { gain } else { -gain }
}

fn scatter() -> [(f32, f32, f32); RAMP_TAPS] {
    let mut state = 0x3c6e_f372_fe94_f82a_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1u64 << 24) as f32
    };
    let mut out = [(0.0, 0.0, 0.0); RAMP_TAPS];
    for (k, v) in out.iter_mut().enumerate() {
        let jitter = if k == 0 { 0.0 } else { next() };
        let a = if next() < 0.5 { 1.0 } else { -1.0 };
        let b = if next() < 0.5 { 1.0 } else { -1.0 };
        *v = (jitter, a, b);
    }
    out
}

#[derive(Debug, Clone, Copy, Default)]
struct Shelf {
    b0: f32,
    b1: f32,
    a1: f32,
}

fn det(m: [[f64; 3]; 3]) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

fn unit_root(rho: f64) -> f64 {
    rho - rho.signum() * (rho * rho - 1.0).max(0.0).sqrt()
}

fn shelf(alpha: f32) -> Shelf {
    if alpha <= 1e-6 {
        return Shelf { b0: 1.0, b1: 0.0, a1: 0.0 };
    }
    let fs = DAMPING_REFERENCE_RATE;
    let at = [0.0, SHELF_HZ[0], SHELF_HZ[1]];
    let rows = at.map(|f| {
        let r = 10f64.powf(f64::from(alpha) * damping_shape(f) / 10.0);
        let c = (std::f64::consts::TAU * f / fs).cos();
        [1.0, c, -r * c, r]
    });
    let m = rows.map(|r| [r[0], r[1], r[2]]);
    let solved = |j: usize| {
        let mut m = m;
        for (i, r) in rows.iter().enumerate() {
            m[i][j] = r[3];
        }
        det(m)
    };
    let (n0, n1, m1) = (solved(0), solved(1), solved(2));
    let (a, b) = (unit_root(n0 / n1), unit_root(det(m) / m1));
    let g = (1.0 + a) / (1.0 + b);
    Shelf { b0: g as f32, b1: (g * b) as f32, a1: a as f32 }
}

fn damping_shape(f: f64) -> f64 {
    10.0 * (1.0 + (f / f64::from(DAMPING_CORNER_HZ)).powi(2)).log10()
}

#[derive(Debug, Clone, Copy)]
struct Tuning {
    lens: [usize; LINES],
    gains: [f32; LINES],
    shelves: [Shelf; LINES],
    diffuser_lens: [usize; DIFFUSERS],
    diffusion: f32,
    taps: [[usize; 2]; RAMP_TAPS],
    tap_gains: [[f32; 3]; RAMP_TAPS],
    ramp: f32,
    late: f32,
    width: f32,
    dry: f32,
    wet: f32,
}

impl Default for Tuning {
    fn default() -> Tuning {
        Tuning {
            lens: [1; LINES],
            gains: [0.0; LINES],
            shelves: [Shelf::default(); LINES],
            diffuser_lens: [1; DIFFUSERS],
            diffusion: 0.0,
            taps: [[0; 2]; RAMP_TAPS],
            tap_gains: [[0.0; 3]; RAMP_TAPS],
            ramp: 0.0,
            late: 0.0,
            width: 0.0,
            dry: 0.0,
            wet: 0.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Reverb {
    pub params: ReverbParams,
    mono: bool,
    rate: u32,
    channels: usize,
    tuning: Tuning,
    input: Vec<f32>,
    diffusers: Vec<[f32; DIFFUSERS]>,
    lines: Vec<[f32; LINES]>,
    lows: [Biquad; LINES],
    absorbed: [[f32; 3]; LINES],
    cuts: [[Biquad; 2]; 2],
    ramp_cuts: [Biquad; 2],
    at: usize,
}

impl Default for Reverb {
    fn default() -> Reverb {
        Reverb::new(ReverbParams::default())
    }
}

impl Reverb {
    pub fn new(params: ReverbParams) -> Reverb {
        Reverb {
            params,
            mono: false,
            rate: 0,
            channels: 0,
            tuning: Tuning::default(),
            input: Vec::new(),
            diffusers: Vec::new(),
            lines: Vec::new(),
            lows: [Biquad::identity(); LINES],
            absorbed: [[0.0; 3]; LINES],
            cuts: [[Biquad::identity(); 2]; 2],
            ramp_cuts: [Biquad::identity(); 2],
            at: 0,
        }
    }

    pub(crate) fn narrowed(self, width: usize) -> Reverb {
        Reverb { mono: width == 1, ..self }
    }

    fn tune(&mut self) {
        let (p, rate) = (self.params, self.rate);
        let fs = rate as f32;
        let room = SMALLEST_ROOM + (1.0 - SMALLEST_ROOM) * p.size() / 100.0;
        let rt = p.rt();
        let damping = p.damping_db_s();
        let t = &mut self.tuning;
        t.lens = LINE_MS.map(|ms| frames(ms * room, rate).max(1));
        t.gains = t.lens.map(|len| 10f32.powf(-3.0 * len as f32 / fs / rt));
        let low_lift = LOW_LIFT * (60.0 / rt - LOW_KNEE_DB_S).max(0.0);
        for (low, len) in self.lows.iter_mut().zip(t.lens) {
            low.retune(&Biquad::low_shelf(rate, LOW_SHELF_HZ, FRAC_1_SQRT_2, low_lift * len as f32 / fs));
        }
        t.shelves = t.lens.map(|len| shelf((0.5 * damping * len as f32 / fs).min(MAX_SHELF)));
        t.diffuser_lens = DIFFUSER_MS.map(|ms| frames(ms, rate).max(1));
        t.diffusion = MAX_DIFFUSION * p.diffusion();
        let envelope = p.ramp_db();
        let (start, end) = (envelope[0].0, envelope[6].0);
        let fixed = ReverbParams { early_delay: 0.5, ..p };
        let reference = ReverbParams { diffusion: REFERENCE_DIFFUSION, ..p }.ramp_db();
        let (shift, span) = (p.strong_ms() - fixed.strong_ms(), fixed.ramp_db()[6].0 - start);
        let (mut total, mut fed) = (0.0, 0.0);
        for (k, (jitter, a, b)) in scatter().into_iter().enumerate() {
            let at = (k as f32 + jitter) / RAMP_TAPS as f32;
            let ms = start + (end - start) * at;
            let gain = 10f32.powf(line(&envelope, ms) / 20.0);
            t.taps[k] = [frames(ms, rate), frames(start + shift + span * at, rate)];
            let feed = 1.0 - FEED_TILT * k as f32 / RAMP_TAPS as f32;
            t.tap_gains[k] = [a * gain, b * gain, a * b * feed];
            total += 10f32.powf(line(&reference, ms) / 10.0);
            fed += feed * feed;
        }
        let (norm, feed) = (total.sqrt().recip(), fed.sqrt().recip());
        for [a, b, f] in &mut t.tap_gains {
            (*a, *b, *f) = (*a * norm, *b * norm, *f * feed);
        }
        let shared: f32 = t.tap_gains.iter().map(|[a, b, _]| a * b).sum();
        let apart = (1.0 - shared * shared).max(1e-6).sqrt().recip();
        for [a, b, _] in &mut t.tap_gains {
            *b = (*b - shared * *a) * apart;
        }
        let ramp_db = clamped(&SIZE_RAMP_DB, p.size()) + clamped(&EARLY_RAMP_DB, p.early);
        t.ramp = RAMP_LEVEL * 10f32.powf(ramp_db / 20.0) * p.diffusion_gain();
        let late_db = clamped(&SIZE_LEVEL_DB, p.size())
            + clamped_log(&LATE_DECAY_DB, p.decay())
            + clamped(&EARLY_LATE_DB, p.early) * clamped_log(&EARLY_LATE_DECAY, p.decay());
        t.late = LATE_LEVEL * 10f32.powf(late_db / 20.0) * p.diffusion_gain();
        t.width = if self.mono || self.channels < 2 { 0.0 } else { p.width.clamp(0.0, 100.0) / 100.0 };
        t.dry = p.dry / 100.0;
        t.wet = p.wet / 100.0;
        let nyquist = 0.49 * fs;
        let low = Biquad::high_pass(rate, p.low_cut_hz.clamp(1.0, nyquist), FRAC_1_SQRT_2);
        let high = Biquad::low_pass(rate, p.high_cut_hz.clamp(1.0, nyquist), FRAC_1_SQRT_2);
        let ramp_cut = Biquad::high_pass(rate, RAMP_LOW_CUT_HZ.min(nyquist), FRAC_1_SQRT_2);
        self.ramp_cuts.iter_mut().for_each(|c| c.retune(&ramp_cut));
        for [l, h] in &mut self.cuts {
            l.retune(&low);
            h.retune(&high);
        }
    }

    fn tick(&mut self, x: f32) -> (f32, f32) {
        let t = &self.tuning;
        let at = self.at;
        let input_mask = self.input.len() - 1;
        self.input[at & input_mask] = x;
        let (mut ramp_a, mut ramp_b, mut diffused) = (0.0, 0.0, 0.0);
        for ([ramp, feed], [ga, gb, gf]) in t.taps.iter().zip(&t.tap_gains) {
            let v = self.input[at.wrapping_sub(*ramp) & input_mask];
            ramp_a += ga * v;
            ramp_b += gb * v;
            diffused += gf * self.input[at.wrapping_sub(*feed) & input_mask];
        }
        let diffuser_mask = self.diffusers.len() - 1;
        let mut written = [0.0; DIFFUSERS];
        for (d, w) in written.iter_mut().enumerate() {
            let delayed = self.diffusers[at.wrapping_sub(t.diffuser_lens[d]) & diffuser_mask][d];
            let v = flushed(diffused + t.diffusion * delayed);
            *w = v;
            diffused = delayed - t.diffusion * v;
        }
        self.diffusers[at & diffuser_mask] = written;
        let line_mask = self.lines.len() - 1;
        let (mut late_a, mut late_b) = (0.0, 0.0);
        let mut s = [0.0; LINES];
        for (i, v) in s.iter_mut().enumerate() {
            let y = self.lines[at.wrapping_sub(t.lens[i]) & line_mask][i] * t.gains[i];
            let f = t.shelves[i];
            let [u1, m1, o1] = self.absorbed[i];
            let u = flushed(self.lows[i].process(y));
            let m = flushed(f.b0 * u + f.b1 * u1 - f.a1 * m1);
            *v = flushed(f.b0 * m + f.b1 * m1 - f.a1 * o1);
            self.absorbed[i] = [u, m, *v];
            late_a += sign(OUT_A, i) * *v;
            late_b += sign(OUT_B, i) * *v;
        }
        hadamard(&mut s);
        s.rotate_left(1);
        for (i, v) in s.iter_mut().enumerate() {
            *v = flushed(*v + sign(INTO, i) * diffused);
        }
        self.lines[at & line_mask] = s;
        self.at = at.wrapping_add(1);
        let a = t.ramp * self.ramp_cuts[0].process(ramp_a) + t.late * late_a;
        let b = t.ramp * self.ramp_cuts[1].process(ramp_b) + t.late * (late_b - LATE_CROSS * late_a);
        let (mid, side) = ((a + b) * 0.5, (a - b) * 0.5 * t.width);
        (mid + side, mid - side)
    }

    fn cut(&mut self, channel: usize, v: f32) -> f32 {
        let [low, high] = &mut self.cuts[channel];
        high.process(low.process(v))
    }
}

impl Effect for Reverb {
    fn name(&self) -> &str {
        "Studio Reverb"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        (self.rate, self.channels) = (rate, channels);
        let largest = ReverbParams { room_size: 100.0, early_delay: 1.0, early: 0.0, ..self.params };
        self.input = ring(frames(largest.ramp_db()[6].0, rate) + 1, 0.0);
        self.diffusers = ring(DIFFUSER_MS.map(|ms| frames(ms, rate)).into_iter().max().unwrap_or(1), [0.0; DIFFUSERS]);
        self.lines = ring(LINE_MS.map(|ms| frames(ms, rate)).into_iter().max().unwrap_or(1), [0.0; LINES]);
        self.tune();
        self.clear();
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let channels = block.channels();
        let stereo = channels >= 2;
        let (dry, wet) = (self.tuning.dry, self.tuning.wet);
        for i in 0..block.frames() {
            let left = finite(block.channel(0)[i]);
            let right = if stereo { finite(block.channel(1)[i]) } else { left };
            let x = if self.mono || !stereo { left } else { 0.5 * left + 0.5 * right }.clamp(-MAX_INPUT, MAX_INPUT);
            let (l, r) = self.tick(x);
            let (l, r) = if stereo { (self.cut(0, l), self.cut(1, r)) } else { (self.cut(0, l), 0.0) };
            block.channel_mut(0)[i] = dry * left + wet * l;
            if stereo {
                block.channel_mut(1)[i] = dry * right + wet * r;
            }
        }
        for c in 2..channels {
            for v in block.channel_mut(c) {
                *v = dry * finite(*v);
            }
        }
    }
}

impl Live for Reverb {
    fn retune(&mut self, settings: &EffectSettings, _rate: u32) {
        self.params = settings.reverb().params;
        self.tune();
    }

    fn clear(&mut self) {
        self.input.fill(0.0);
        self.diffusers.fill([0.0; DIFFUSERS]);
        self.lines.fill([0.0; LINES]);
        self.absorbed = [[0.0; 3]; LINES];
        self.cuts.iter_mut().flatten().chain(&mut self.ramp_cuts).chain(&mut self.lows).for_each(Biquad::reset);
        self.at = 0;
    }
}

#[cfg(test)]
#[path = "reverb_tests.rs"]
mod tests;
