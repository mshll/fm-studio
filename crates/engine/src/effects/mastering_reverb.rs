use super::{Biquad, Planar};
use std::f64::consts::TAU;

const LINES: usize = 8;
const LINE_MS: [f32; LINES] = [17.3, 21.1, 25.7, 29.9, 33.1, 37.7, 41.9, 45.3];
const DIFFUSERS: usize = 4;
const DIFFUSER_MS: [f32; DIFFUSERS] = [4.7, 3.6, 2.9, 1.9];
const DIFFUSION: f32 = 0.6;
const OUT_A: usize = 1;
const OUT_B: usize = 2;
const INTO: usize = 5;
const ONSET_MS: f32 = 23.25;
const DIRECT_LOSS: f32 = 0.0015;
const AMOUNTS: [f32; 5] = [10.0, 25.0, 50.0, 75.0, 100.0];
const WET: [f32; 5] = [0.126_2, 0.310_1, 0.687_7, 1.108_2, 1.624_5];
const DECAY_S: [f32; 5] = [0.705_4, 0.827_3, 1.066_8, 1.582_5, 2.624_8];
const CORRELATION: [f32; 5] = [0.94, 0.69, 0.49, -0.23, -0.48];
const DAMPING_HZ: f64 = 8_000.0;
const DAMPING: f64 = 1.0;
const TOP_HZ: f32 = 12_000.0;
const TOP_Q: [f32; 2] = [0.541_196, 1.306_563];
const TONE_PEAKS: [(f32, f32, f32); 3] = [(6_428.29, 1.708_35, 5.356_67), (2_537.6, 0.241_41, -4.487_12), (135.36, 0.595_56, -6.994_55)];
const TONE_LOW_PASS: (f32, f32) = (7_974.51, 0.976_55);
const TONE: usize = 6;
const EARLY: [(f32, f32, f32); 3] = [(63.99, 2.0, 51.27), (1_695.94, 1.5, 28.66), (4_732.15, 1.5, 35.07)];
const EARLY_GAIN: [[f32; 5]; 3] = [
    [-0.042_84, -0.123_24, -0.238_48, -0.081_91, -2.127_54],
    [-0.007_41, -0.018_53, 0.002_28, -0.001_28, -0.014_3],
    [0.006_85, 0.017_12, 0.007_79, 0.008_68, 0.014_78],
];
const FLOOR: f32 = 1e-20;
const MAX_INPUT: f32 = 1e6;

#[derive(Debug, Clone)]
pub(super) struct MasteringReverb {
    amount: f32,
    rate: u32,
    direct: f32,
    mid: f32,
    side: f32,
    lens: [usize; LINES],
    gains: [f32; LINES],
    damping: [f32; LINES],
    diffuser_lens: [usize; DIFFUSERS],
    predelay: usize,
    early_lens: [usize; 3],
    early_gains: [f32; 3],
    early: [Biquad; 3],
    input: Vec<f32>,
    diffusers: Vec<[f32; DIFFUSERS]>,
    lines: Vec<[f32; LINES]>,
    absorbed: [f32; LINES],
    tone: [[Biquad; TONE]; 2],
    at: usize,
}

fn frames(ms: f32, rate: u32) -> usize {
    (ms * rate as f32 / 1000.0).round() as usize
}

fn ring<T: Copy>(len: usize, zero: T) -> Vec<T> {
    vec![zero; (len + 1).next_power_of_two()]
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-MAX_INPUT, MAX_INPUT) } else { 0.0 }
}

fn flushed(v: f32) -> f32 {
    if v.abs() < FLOOR { 0.0 } else { v }
}

fn by_amount(values: [f32; 5], amount: f32) -> f32 {
    let a = amount.clamp(AMOUNTS[0], AMOUNTS[4]);
    let i = AMOUNTS.iter().skip(1).position(|&x| a <= x).unwrap_or(3);
    values[i] + (a - AMOUNTS[i]) * (values[i + 1] - values[i]) / (AMOUNTS[i + 1] - AMOUNTS[i])
}

fn sign(row: usize, i: usize) -> f32 {
    let gain = (LINES as f32).sqrt().recip();
    if (row & i).count_ones().is_multiple_of(2) { gain } else { -gain }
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

fn one_pole(loss_db: f64, rate: u32) -> f32 {
    let q = 4.0 * (0.5 * TAU * DAMPING_HZ.min(0.45 * f64::from(rate)) / f64::from(rate)).sin().powi(2);
    let c = (10f64.powf(loss_db / 10.0) - 1.0) / q;
    if c < 1e-12 { 0.0 } else { (((2.0 * c + 1.0) - (4.0 * c + 1.0).sqrt()) / (2.0 * c)) as f32 }
}

impl MasteringReverb {
    pub(super) fn new() -> MasteringReverb {
        MasteringReverb {
            amount: 0.0,
            rate: 0,
            direct: 1.0,
            mid: 0.0,
            side: 0.0,
            lens: [1; LINES],
            gains: [0.0; LINES],
            damping: [0.0; LINES],
            diffuser_lens: [1; DIFFUSERS],
            predelay: 0,
            early_lens: [0; 3],
            early_gains: [0.0; 3],
            early: [Biquad::identity(); 3],
            input: Vec::new(),
            diffusers: Vec::new(),
            lines: Vec::new(),
            absorbed: [0.0; LINES],
            tone: [[Biquad::identity(); TONE]; 2],
            at: 0,
        }
    }

    pub(super) fn prepare(&mut self, rate: u32, _channels: usize) {
        self.rate = rate;
        self.lens = LINE_MS.map(|ms| frames(ms, rate).max(1));
        self.diffuser_lens = DIFFUSER_MS.map(|ms| frames(ms, rate).max(1));
        self.predelay = frames(ONSET_MS, rate).saturating_sub(self.lens[0]);
        self.early_lens = EARLY.map(|(_, _, ms)| frames(ms, rate));
        self.early = EARLY.map(|(hz, q, _)| Biquad::notch(rate, hz.min(0.45 * rate as f32), q));
        self.input = ring(self.early_lens.into_iter().fold(self.predelay, usize::max), 0.0);
        self.diffusers = ring(self.diffuser_lens.into_iter().max().unwrap_or(1), [0.0; DIFFUSERS]);
        self.lines = ring(self.lens.into_iter().max().unwrap_or(1), [0.0; LINES]);
        let fit = |hz: f32| hz.min(0.45 * rate as f32);
        let [top_a, top_b] = TOP_Q.map(|q| Biquad::low_pass(rate, fit(TOP_HZ), q));
        let [lift, dip, low] = TONE_PEAKS.map(|(hz, q, db)| Biquad::peaking(rate, fit(hz), q, db));
        let tone = [top_a, top_b, lift, dip, low, Biquad::low_pass(rate, fit(TONE_LOW_PASS.0), TONE_LOW_PASS.1)];
        self.tone = [tone, tone];
        self.set(self.amount);
        self.reset();
    }

    pub(super) fn set(&mut self, amount: f32) {
        self.amount = if amount > 0.0 { amount.min(100.0) } else { 0.0 };
        self.direct = 1.0 - DIRECT_LOSS * self.amount;
        if self.rate == 0 {
            return;
        }
        let fs = self.rate as f32;
        let decay = by_amount(DECAY_S, self.amount);
        self.gains = self.lens.map(|len| 10f32.powf(-3.0 * len as f32 / fs / decay));
        self.damping = self.lens.map(|len| one_pole(DAMPING * 60.0 * len as f64 / f64::from(fs) / f64::from(decay), self.rate));
        let level = by_amount(WET, self.amount) * (self.amount / AMOUNTS[0]).min(1.0);
        self.early_gains = EARLY_GAIN.map(|g| by_amount(g, self.amount) * (self.amount / AMOUNTS[0]).min(1.0));
        let angle = 0.5 * by_amount(CORRELATION, self.amount).clamp(-1.0, 1.0).acos();
        (self.mid, self.side) = (level * angle.cos(), level * angle.sin());
    }

    pub(super) fn reset(&mut self) {
        self.input.fill(0.0);
        self.diffusers.fill([0.0; DIFFUSERS]);
        self.lines.fill([0.0; LINES]);
        self.absorbed = [0.0; LINES];
        self.tone.iter_mut().flatten().chain(&mut self.early).for_each(Biquad::reset);
        self.at = 0;
    }

    fn tick(&mut self, x: f32) -> (f32, f32) {
        let at = self.at;
        let input_mask = self.input.len() - 1;
        self.input[at & input_mask] = x;
        let mut diffused = self.input[at.wrapping_sub(self.predelay) & input_mask];
        let mut early = 0.0;
        for ((len, gain), notch) in self.early_lens.iter().zip(self.early_gains).zip(&mut self.early) {
            let v = self.input[at.wrapping_sub(*len) & input_mask];
            early += gain * flushed(v - notch.process(v));
        }
        let diffuser_mask = self.diffusers.len() - 1;
        let mut written = [0.0; DIFFUSERS];
        for (d, w) in written.iter_mut().enumerate() {
            let delayed = self.diffusers[at.wrapping_sub(self.diffuser_lens[d]) & diffuser_mask][d];
            let v = flushed(diffused + DIFFUSION * delayed);
            *w = v;
            diffused = delayed - DIFFUSION * v;
        }
        self.diffusers[at & diffuser_mask] = written;
        let line_mask = self.lines.len() - 1;
        let (mut a, mut b) = (0.0, 0.0);
        let mut s = [0.0; LINES];
        for (i, v) in s.iter_mut().enumerate() {
            let y = self.lines[at.wrapping_sub(self.lens[i]) & line_mask][i] * self.gains[i];
            *v = flushed(y + self.damping[i] * (self.absorbed[i] - y));
            self.absorbed[i] = *v;
            a += sign(OUT_A, i) * *v;
            b += sign(OUT_B, i) * *v;
        }
        hadamard(&mut s);
        s.rotate_left(1);
        for (i, v) in s.iter_mut().enumerate() {
            *v = flushed(*v + sign(INTO, i) * diffused);
        }
        self.lines[at & line_mask] = s;
        self.at = at.wrapping_add(1);
        let [tone_a, tone_b] = &mut self.tone;
        let a = tone_a.iter_mut().fold(a, |v, f| f.process(v));
        let b = tone_b.iter_mut().fold(b, |v, f| f.process(v));
        (early + self.mid * a + self.side * b, early + self.mid * a - self.side * b)
    }

    pub(super) fn process(&mut self, block: &mut Planar) {
        let channels = block.channels();
        if self.amount == 0.0 || self.lines.is_empty() || channels == 0 {
            return;
        }
        let pair = channels.min(2);
        for i in 0..block.frames() {
            let x = (0..pair).map(|c| finite(block.channel(c)[i])).sum::<f32>() / pair as f32;
            let (l, r) = self.tick(x);
            for (c, wet) in [l, r].into_iter().enumerate().take(pair) {
                let v = &mut block.channel_mut(c)[i];
                *v = self.direct * finite(*v) + wet;
            }
            for c in 2..channels {
                let v = &mut block.channel_mut(c)[i];
                *v = self.direct * finite(*v);
            }
        }
    }
}

#[cfg(test)]
#[path = "mastering_reverb_tests.rs"]
mod tests;
