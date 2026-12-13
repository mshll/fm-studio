use super::{Effect, Live, Planar};
use crate::mix::Mixdown;
use crate::{EffectSettings, Session, Span, db_to_gain};
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::f32::consts::TAU;
use std::fmt;
use std::sync::Arc;

const SIZE: usize = 2048;
pub(crate) const NOISE_LATENCY: u64 = SIZE as u64;
const HOP: usize = SIZE / 4;
const BINS: usize = SIZE / 2 + 1;
const OVERLAP_GAIN: f32 = 1.5;
const SENSITIVITY_DB: f32 = 12.0;
const SMOOTH_BINS: usize = 2;
const ATTACK_MS: f32 = 5.0;
const RELEASE_MS: f32 = 40.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NoisePrint {
    rate: u32,
    power: Vec<Vec<f32>>,
}

impl NoisePrint {
    pub fn capture(session: &Session, span: Span) -> Option<NoisePrint> {
        let end = span.end.min(session.frames());
        if end < span.start + SIZE as u64 {
            return None;
        }
        let channels = session.channels.max(1);
        let mix = Mixdown::new(session);
        let forward = RealFftPlanner::<f32>::new().plan_fft_forward(SIZE);
        let window = hann();
        let mut scratch = forward.make_scratch_vec();
        let mut spectrum = forward.make_output_vec();
        let mut time = vec![0.0; SIZE];
        let mut frames = vec![vec![0.0; SIZE]; channels];
        let mut interleaved = vec![0.0; SIZE * channels];
        let mut sums = vec![vec![0.0f64; BINS]; channels];
        mix.render_all(span.start, &mut interleaved, channels);
        for (c, frame) in frames.iter_mut().enumerate() {
            frame.iter_mut().enumerate().for_each(|(i, v)| *v = interleaved[i * channels + c]);
        }
        let mut pos = span.start + SIZE as u64;
        let mut count = 0u32;
        loop {
            for (frame, sum) in frames.iter().zip(&mut sums) {
                time.iter_mut().zip(frame.iter().zip(&window)).for_each(|(t, (x, w))| *t = x * w);
                forward.process_with_scratch(&mut time, &mut spectrum, &mut scratch).ok()?;
                sum.iter_mut().zip(&spectrum).for_each(|(s, x)| *s += f64::from(x.norm_sqr()));
            }
            count += 1;
            if pos + HOP as u64 > end {
                break;
            }
            mix.render_all(pos, &mut interleaved[..HOP * channels], channels);
            for (c, frame) in frames.iter_mut().enumerate() {
                frame.copy_within(HOP.., 0);
                frame[SIZE - HOP..].iter_mut().enumerate().for_each(|(i, v)| *v = interleaved[i * channels + c]);
            }
            pos += HOP as u64;
        }
        let power = sums.iter().map(|sum| sum.iter().map(|s| (s / f64::from(count)) as f32).collect()).collect();
        Some(NoisePrint { rate: session.rate, power })
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn from_parts(rate: u32, power: Vec<Vec<f32>>) -> Option<NoisePrint> {
        let valid = rate > 0 && !power.is_empty() && power.iter().all(|p| p.len() == BINS && p.iter().all(|v| v.is_finite() && *v >= 0.0));
        valid.then_some(NoisePrint { rate, power })
    }

    pub fn power(&self) -> &[Vec<f32>] {
        &self.power
    }
}

#[derive(Debug, Clone)]
pub struct NoiseReduction {
    pub print: Arc<NoisePrint>,
    pub reduction_db: f32,
    pub sensitivity: f32,
    gate: Option<Gate>,
}

impl Default for NoiseReduction {
    fn default() -> NoiseReduction {
        NoiseReduction { print: Arc::new(NoisePrint::default()), reduction_db: 12.0, sensitivity: 0.5, gate: None }
    }
}

impl Effect for NoiseReduction {
    fn name(&self) -> &str {
        "Noise Reduction"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.gate = self.live(rate).then(|| self.gate(rate, channels));
    }

    fn latency(&self) -> u64 {
        if self.gate.is_some() { NOISE_LATENCY } else { 0 }
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        if let Some(gate) = &mut self.gate {
            for c in 0..block.channels().min(gate.lanes.len()) {
                gate.run(c, block.channel_mut(c));
            }
        }
    }
}

impl Live for NoiseReduction {
    fn retune(&mut self, settings: &EffectSettings, _rate: u32) {
        let from = settings.noise(self.print.clone());
        (self.reduction_db, self.sensitivity) = (from.reduction_db, from.sensitivity);
        let (factor, floor) = (self.factor(), self.floor());
        if let Some(gate) = &mut self.gate {
            gate.floor = floor;
            for (c, lane) in gate.lanes.iter_mut().enumerate() {
                let power = &self.print.power[c % self.print.power.len()];
                lane.threshold.iter_mut().zip(power).for_each(|(t, p)| *t = p * factor);
            }
        }
    }

    fn clear(&mut self) {
        if let Some(gate) = &mut self.gate {
            for lane in &mut gate.lanes {
                lane.input.fill(0.0);
                lane.output.fill(0.0);
                lane.gains.fill(gate.floor);
                lane.fill = SIZE - HOP;
            }
        }
    }
}

impl NoiseReduction {
    pub(crate) fn new(print: Arc<NoisePrint>, reduction_db: f32, sensitivity: f32) -> NoiseReduction {
        NoiseReduction { print, reduction_db, sensitivity, gate: None }
    }

    pub(crate) fn live(&self, rate: u32) -> bool {
        self.print.rate == rate && !self.print.power.is_empty()
    }

    fn factor(&self) -> f32 {
        db_to_gain(2.0 * SENSITIVITY_DB * self.sensitivity.clamp(0.0, 1.0))
    }

    fn floor(&self) -> f32 {
        -self.reduction_db.max(0.0)
    }

    fn gate(&self, rate: u32, channels: usize) -> Gate {
        let mut planner = RealFftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(SIZE);
        let inverse = planner.plan_fft_inverse(SIZE);
        let scratch = vec![Complex::default(); forward.get_scratch_len().max(inverse.get_scratch_len())];
        let (factor, floor) = (self.factor(), self.floor());
        let lanes = (0..channels)
            .map(|c| Lane {
                threshold: self.print.power[c % self.print.power.len()].iter().map(|p| p * factor).collect(),
                input: vec![0.0; SIZE],
                output: vec![0.0; SIZE],
                gains: vec![floor; BINS],
                fill: SIZE - HOP,
            })
            .collect();
        let coef = |ms: f32| 1.0 - (-(HOP as f32) / (ms * 0.001 * rate as f32)).exp();
        Gate {
            forward,
            inverse,
            window: hann(),
            floor,
            attack: coef(ATTACK_MS),
            release: coef(RELEASE_MS),
            lanes,
            time: vec![0.0; SIZE],
            spectrum: vec![Complex::default(); BINS],
            scratch,
            smooth: vec![0.0; BINS],
        }
    }
}

#[derive(Clone)]
struct Gate {
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    floor: f32,
    attack: f32,
    release: f32,
    lanes: Vec<Lane>,
    time: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    smooth: Vec<f32>,
}

#[derive(Clone)]
struct Lane {
    threshold: Vec<f32>,
    input: Vec<f32>,
    output: Vec<f32>,
    gains: Vec<f32>,
    fill: usize,
}

impl fmt::Debug for Gate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gate").field("floor", &self.floor).field("lanes", &self.lanes.len()).finish_non_exhaustive()
    }
}

impl Gate {
    fn run(&mut self, c: usize, samples: &mut [f32]) {
        for v in samples {
            let lane = &mut self.lanes[c];
            let x = *v;
            *v = lane.output[lane.fill - (SIZE - HOP)];
            lane.input[lane.fill] = x;
            lane.fill += 1;
            if lane.fill == SIZE {
                self.frame(c);
                self.lanes[c].fill = SIZE - HOP;
            }
        }
    }

    fn frame(&mut self, c: usize) {
        let lane = &mut self.lanes[c];
        self.time.iter_mut().zip(lane.input.iter().zip(&self.window)).for_each(|(t, (x, w))| *t = x * w);
        lane.input.copy_within(HOP.., 0);
        lane.output.copy_within(HOP.., 0);
        lane.output[SIZE - HOP..].fill(0.0);
        if self.forward.process_with_scratch(&mut self.time, &mut self.spectrum, &mut self.scratch).is_err() {
            return;
        }
        for ((gain, x), threshold) in lane.gains.iter_mut().zip(&self.spectrum).zip(&lane.threshold) {
            let target = if x.norm_sqr() >= *threshold { 0.0 } else { self.floor };
            let coef = if target > *gain { self.attack } else { self.release };
            *gain += (target - *gain) * coef;
        }
        for (k, s) in self.smooth.iter_mut().enumerate() {
            let band = &lane.gains[k.saturating_sub(SMOOTH_BINS)..(k + SMOOTH_BINS + 1).min(BINS)];
            *s = band.iter().sum::<f32>() / band.len() as f32;
        }
        let scale = 1.0 / (SIZE as f32 * OVERLAP_GAIN);
        self.spectrum.iter_mut().zip(&self.smooth).for_each(|(x, db)| *x *= db_to_gain(*db) * scale);
        self.spectrum[0].im = 0.0;
        self.spectrum[BINS - 1].im = 0.0;
        if self.inverse.process_with_scratch(&mut self.spectrum, &mut self.time, &mut self.scratch).is_err() {
            return;
        }
        lane.output.iter_mut().zip(self.time.iter().zip(&self.window)).for_each(|(o, (y, w))| *o += y * w);
    }
}

fn hann() -> Vec<f32> {
    (0..SIZE).map(|i| 0.5 - 0.5 * (TAU * i as f32 / SIZE as f32).cos()).collect()
}

#[cfg(test)]
#[path = "noise_tests.rs"]
mod tests;
