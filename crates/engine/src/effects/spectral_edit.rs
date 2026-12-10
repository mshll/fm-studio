use super::{Sink, replace};
use crate::{Session, Span, render_all};
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::borrow::Cow;
use std::f32::consts::{PI, TAU};
use std::io;
use std::sync::Arc;

pub const MAX_HEAL_SECONDS: u64 = 30;

const WINDOW_SECONDS: f64 = 0.04;
const OVERLAP_GAIN: f32 = 1.5;
const TAPER_BINS: f64 = 2.0;
const REFS: usize = 4;
const CHUNK: u64 = 1 << 16;
const RESTRICT_RAMP_SECONDS: f64 = 0.002;
const HEAL_RAMP_SECONDS: f64 = 0.0005;
const FLOOR: f32 = 1e-12;
const MIN_LEVEL_MATCH: f32 = 0.25;
const MAX_LEVEL_MATCH: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    pub low_hz: f64,
    pub high_hz: f64,
}

impl Band {
    pub const FULL: Band = Band { low_hz: 0.0, high_hz: f64::INFINITY };

    fn is_full(self, rate: u32) -> bool {
        self.low_hz <= 0.0 && self.high_hz >= f64::from(rate) / 2.0
    }
}

pub fn spectral_delete(session: &Session, span: Span, band: Band) -> io::Result<(Session, Span)> {
    let span = clamp(session, span);
    let mut silent = session.clone();
    silent.silence(span);
    spectral_restrict(session, &silent, span, band)
}

pub fn spectral_extract(session: &Session, span: Span, band: Band) -> io::Result<Session> {
    let span = clamp(session, span);
    let mut silent = session.clone();
    silent.silence(Span::between(0, session.frames()));
    let mut inside = session.clone();
    inside.silence(Span::between(span.end, session.frames()));
    inside.silence(Span::between(0, span.start));
    spectral_restrict(&silent, &inside, span, band).map(|(extracted, _)| extracted)
}

pub fn band_only(session: &Session, span: Span, band: Band) -> io::Result<Cow<'_, Session>> {
    if band.is_full(session.rate) {
        return Ok(Cow::Borrowed(session));
    }
    spectral_extract(session, span, band).map(Cow::Owned)
}

pub fn spectral_restrict(base: &Session, edited: &Session, span: Span, band: Band) -> io::Result<(Session, Span)> {
    let span = clamp(base, span);
    if span.is_empty() {
        return Ok((base.clone(), span));
    }
    let channels = base.channels.max(1);
    let mut stft = Stft::new(base.rate);
    let pad = stft.n as u64;
    let mask = (!band.is_full(base.rate)).then(|| mask(band, base.rate, stft.n));
    let gate = Gate::new(base, span, ramp(base.rate, RESTRICT_RAMP_SECONDS, span.len() / 4));
    let mut sink = Sink::new(base.rate, channels)?;
    let mut a = span.start;
    while a < span.end {
        let b = (a + CHUNK).min(span.end);
        let from = a as i64 - pad as i64;
        let len = (b - a + 2 * pad) as usize;
        let x = read(base, from, len);
        let e = read(edited, from, len);
        let mut out = vec![0.0; (b - a) as usize * channels];
        for c in 0..channels {
            let diff: Vec<f32> = e[c].iter().zip(&x[c]).map(|(e, x)| e - x).collect();
            let change = match &mask {
                Some(mask) => stft.filter(&diff, mask),
                None => diff,
            };
            for (i, frame) in out.chunks_exact_mut(channels).enumerate() {
                let at = pad as usize + i;
                frame[c] = x[c][at] + gate.at(a - span.start + i as u64) * change[at];
            }
        }
        sink.write_interleaved(&out)?;
        a = b;
    }
    Ok((replace(base, span, sink.finish()?), span))
}

pub fn spectral_heal(session: &Session, span: Span, band: Band) -> io::Result<(Session, Span)> {
    let span = clamp(session, span);
    if span.is_empty() {
        return Ok((session.clone(), span));
    }
    if span.len() > MAX_HEAL_SECONDS * u64::from(session.rate) {
        return Err(io::Error::other(format!("Auto Heal works on up to {MAX_HEAL_SECONDS} seconds")));
    }
    let channels = session.channels.max(1);
    let mut stft = Stft::new(session.rate);
    let (n, hop) = (stft.n, stft.hop);
    let pad = 2 * n + REFS * hop;
    let from = span.start as i64 - pad as i64;
    let len = span.len() as usize + 2 * pad;
    let mask = if band.is_full(session.rate) { vec![1.0; n / 2 + 1] } else { mask(band, session.rate, n) };
    let full = band.is_full(session.rate);
    let gate = Gate::new(session, span, ramp(session.rate, HEAL_RAMP_SECONDS, span.len() / 8));
    let x = read(session, from, len);
    let (s, e) = (pad, pad + span.len() as usize);
    let inside = |m: usize| {
        let start = from + (m * hop) as i64;
        start >= 0 && start + n as i64 <= session.frames() as i64
    };
    let count = stft.count(len);
    let left_refs: Vec<usize> = (0..count).filter(|&m| m * hop + n <= s && inside(m)).rev().take(REFS).collect();
    let right_refs: Vec<usize> = (0..count).filter(|&m| m * hop >= e && inside(m)).take(REFS).collect();
    let touched: Vec<usize> = (0..count).filter(|&m| m * hop < e && m * hop + n > s).collect();
    let mut out = vec![0.0; span.len() as usize * channels];
    for c in 0..channels {
        let frames = stft.analyze(&x[c]);
        let left = Side::of(&frames, &left_refs, hop, n, true);
        let right = Side::of(&frames, &right_refs, hop, n, false);
        let (forward, backward) = match (&left, &right) {
            (Some(l), Some(r)) => (fill(&frames, &touched, l, Some(r), hop), fill(&frames, &touched, r, Some(l), hop)),
            (Some(only), None) | (None, Some(only)) => {
                let healed = fill(&frames, &touched, only, None, hop);
                (healed.clone(), healed)
            }
            (None, None) => {
                let mut silent = frames.clone();
                touched.iter().for_each(|&m| silent[m].fill(Complex::default()));
                (silent.clone(), silent)
            }
        };
        let ahead = stft.synthesize(&forward, &mask, len);
        let behind = stft.synthesize(&backward, &mask, len);
        let original = if full { x[c].clone() } else { stft.synthesize(&frames, &mask, len) };
        let healed = blend(&ahead[s..e], &behind[s..e]);
        let covered = |refs: &[usize]| &original[refs.iter().min().map_or(0, |m| m * hop)..refs.iter().max().map_or(0, |m| m * hop + n)];
        let around = [left.as_ref().map(|_| covered(&left_refs)), right.as_ref().map(|_| covered(&right_refs))];
        let level = matched(&healed, &around);
        for (i, frame) in out.chunks_exact_mut(channels).enumerate() {
            let at = s + i;
            frame[c] = x[c][at] + gate.at(i as u64) * (level * healed[i] - original[at]);
        }
    }
    let mut sink = Sink::new(session.rate, channels)?;
    sink.write_interleaved(&out)?;
    Ok((replace(session, span, sink.finish()?), span))
}

fn power(v: &[f32]) -> f32 {
    v.iter().map(|x| x * x).sum::<f32>() / v.len().max(1) as f32
}

fn blend(ahead: &[f32], behind: &[f32]) -> Vec<f32> {
    let dot: f32 = ahead.iter().zip(behind).map(|(a, b)| a * b).sum();
    let norms = (ahead.iter().map(|a| a * a).sum::<f32>() * behind.iter().map(|b| b * b).sum::<f32>()).sqrt();
    let rho = if norms > 0.0 { (dot / norms).clamp(0.0, 1.0) } else { 1.0 };
    let width = ahead.len() as f32;
    ahead
        .iter()
        .zip(behind)
        .enumerate()
        .map(|(i, (a, b))| {
            let beta = (i as f32 + 0.5) / width;
            let alpha = 1.0 - beta;
            let spread = (alpha * alpha + beta * beta + 2.0 * alpha * beta * rho).sqrt().max(FLOOR);
            (alpha * a + beta * b) / spread
        })
        .collect()
}

fn matched(healed: &[f32], around: &[Option<&[f32]>]) -> f32 {
    let known: Vec<f32> = around.iter().flatten().map(|v| power(v)).collect();
    let actual = power(healed);
    if known.is_empty() || actual <= 0.0 {
        return 1.0;
    }
    let target = known.iter().sum::<f32>() / known.len() as f32;
    (target / actual).sqrt().clamp(MIN_LEVEL_MATCH, MAX_LEVEL_MATCH)
}

fn clamp(session: &Session, span: Span) -> Span {
    let frames = session.frames();
    Span::between(span.start.min(frames), span.end.min(frames))
}

fn ramp(rate: u32, seconds: f64, cap: u64) -> u64 {
    ((f64::from(rate) * seconds).round() as u64).min(cap)
}

struct Gate {
    len: u64,
    ramp_in: u64,
    ramp_out: u64,
}

impl Gate {
    fn new(session: &Session, span: Span, ramp: u64) -> Gate {
        let ramp_in = if span.start == 0 { 0 } else { ramp };
        let ramp_out = if span.end >= session.frames() { 0 } else { ramp };
        Gate { len: span.len(), ramp_in, ramp_out }
    }

    fn at(&self, i: u64) -> f32 {
        let rise = edge(i, self.ramp_in);
        let fall = edge(self.len - 1 - i, self.ramp_out);
        rise.min(fall)
    }
}

fn edge(distance: u64, ramp: u64) -> f32 {
    if distance >= ramp {
        return 1.0;
    }
    let t = (distance as f32 + 0.5) / ramp as f32;
    0.5 - 0.5 * (PI * t).cos()
}

fn read(session: &Session, from: i64, len: usize) -> Vec<Vec<f32>> {
    let channels = session.channels.max(1);
    let skip = (from.min(0).unsigned_abs() as usize).min(len);
    let mut interleaved = vec![0.0; len * channels];
    render_all(session, from.max(0) as u64, &mut interleaved[skip * channels..], channels);
    (0..channels).map(|c| interleaved.iter().skip(c).step_by(channels).copied().collect()).collect()
}

fn mask(band: Band, rate: u32, n: usize) -> Vec<f32> {
    let bin_hz = f64::from(rate) / n as f64;
    let nyquist = f64::from(rate) / 2.0;
    let taper = TAPER_BINS * bin_hz;
    let (outer_low, inner_low, inner_high, outer_high) = if band.high_hz - band.low_hz >= 4.0 * taper {
        (band.low_hz, band.low_hz + taper, band.high_hz - taper, band.high_hz)
    } else {
        (band.low_hz - taper, band.low_hz, band.high_hz, band.high_hz + taper)
    };
    (0..=n / 2)
        .map(|k| {
            let hz = k as f64 * bin_hz;
            let rise = if band.low_hz <= 0.0 { 1.0 } else { (hz - outer_low) / (inner_low - outer_low) };
            let fall = if band.high_hz >= nyquist { 1.0 } else { (outer_high - hz) / (outer_high - inner_high) };
            let w = rise.min(fall).clamp(0.0, 1.0);
            (0.5 - 0.5 * (std::f64::consts::PI * w).cos()) as f32
        })
        .collect()
}

struct Side {
    level: Vec<f32>,
    phase: Vec<f32>,
    omega: Vec<f32>,
    frame: usize,
}

impl Side {
    fn of(frames: &[Vec<Complex<f32>>], refs: &[usize], hop: usize, n: usize, left: bool) -> Option<Side> {
        if refs.len() < 2 {
            return None;
        }
        let (edge, next) = (refs[0], refs[1]);
        let bins = frames[edge].len();
        let level = (0..bins).map(|k| (refs.iter().map(|&m| frames[m][k].norm_sqr()).sum::<f32>() / refs.len() as f32).sqrt()).collect();
        let phase: Vec<f32> = frames[edge].iter().map(|x| x.arg()).collect();
        let omega = (0..bins)
            .map(|k| {
                let expected = TAU * k as f32 / n as f32;
                let (earlier, later) = if left { (next, edge) } else { (edge, next) };
                let advance = frames[later][k].arg() - frames[earlier][k].arg() - expected * hop as f32;
                expected + wrap(advance) / hop as f32
            })
            .collect();
        Some(Side { level, phase, omega, frame: edge })
    }
}

fn wrap(phase: f32) -> f32 {
    phase - TAU * ((phase + PI) / TAU).floor()
}

fn fill(frames: &[Vec<Complex<f32>>], touched: &[usize], from: &Side, to: Option<&Side>, hop: usize) -> Vec<Vec<Complex<f32>>> {
    let mut out = frames.to_vec();
    let span = to.map_or(1.0, |to| (to.frame as f32 - from.frame as f32).abs().max(1.0));
    for &m in touched {
        let alpha = (m as f32 - from.frame as f32).abs() / span;
        let shift = (m as f32 - from.frame as f32) * hop as f32;
        for (k, x) in out[m].iter_mut().enumerate() {
            let near = (from.level[k] + FLOOR).ln();
            let far = to.map_or(near, |to| (to.level[k] + FLOOR).ln());
            let level = (near + (far - near) * alpha.min(1.0)).exp();
            *x = Complex::from_polar(level, from.phase[k] + from.omega[k] * shift);
        }
    }
    out
}

struct Stft {
    n: usize,
    hop: usize,
    window: Vec<f32>,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    time: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
}

impl Stft {
    fn new(rate: u32) -> Stft {
        let n = ((f64::from(rate) * WINDOW_SECONDS) as usize).next_power_of_two().max(64);
        let mut planner = RealFftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(n);
        let inverse = planner.plan_fft_inverse(n);
        Stft {
            n,
            hop: n / 4,
            window: (0..n).map(|i| 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos()).collect(),
            spectrum: forward.make_output_vec(),
            forward,
            inverse,
            time: vec![0.0; n],
        }
    }

    fn count(&self, len: usize) -> usize {
        if len < self.n { 0 } else { (len - self.n) / self.hop + 1 }
    }

    fn analyze(&mut self, x: &[f32]) -> Vec<Vec<Complex<f32>>> {
        (0..self.count(x.len()))
            .map(|m| {
                let start = m * self.hop;
                for ((t, v), w) in self.time.iter_mut().zip(&x[start..start + self.n]).zip(&self.window) {
                    *t = v * w;
                }
                if let Err(e) = self.forward.process(&mut self.time, &mut self.spectrum) {
                    log::error!("spectral edit fft: {e}");
                    self.spectrum.fill(Complex::default());
                }
                self.spectrum.clone()
            })
            .collect()
    }

    fn synthesize(&mut self, frames: &[Vec<Complex<f32>>], mask: &[f32], len: usize) -> Vec<f32> {
        let mut out = vec![0.0; len];
        let scale = 1.0 / (self.n as f32 * OVERLAP_GAIN);
        let last = self.spectrum.len() - 1;
        for (m, frame) in frames.iter().enumerate() {
            for ((s, x), g) in self.spectrum.iter_mut().zip(frame).zip(mask) {
                *s = x * *g;
            }
            self.spectrum[0].im = 0.0;
            self.spectrum[last].im = 0.0;
            if let Err(e) = self.inverse.process(&mut self.spectrum, &mut self.time) {
                log::error!("spectral edit inverse fft: {e}");
                continue;
            }
            let start = m * self.hop;
            for ((o, t), w) in out[start..start + self.n].iter_mut().zip(&self.time).zip(&self.window) {
                *o += t * w * scale;
            }
        }
        out
    }

    fn filter(&mut self, x: &[f32], mask: &[f32]) -> Vec<f32> {
        let frames = self.analyze(x);
        self.synthesize(&frames, mask, x.len())
    }
}

#[cfg(test)]
#[path = "spectral_edit_tests.rs"]
mod tests;
