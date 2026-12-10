use super::{Effect, Live, Planar};
use crate::{EffectSettings, db_to_gain};
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::f32::consts::{LN_2, TAU};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

pub const DEREVERB_AMOUNT: (f32, f32) = (0.0, 100.0);
pub const DEREVERB_GAIN_DB: (f32, f32) = (-24.0, 24.0);

const REFERENCE_RATE: usize = 48_000;
const REFERENCE_SIZE: usize = 2_048;
const MIN_SIZE: usize = 256;
const OVERLAP_GAIN: f32 = 1.5;
const POWER_NORM: f32 = 0.375;
const PREDICTION_MS: f32 = 50.0;
const BANDS: usize = 7;
const BAND_EDGES_HZ: [f32; BANDS + 1] = [50.0, 200.0, 400.0, 800.0, 1_600.0, 3_200.0, 6_400.0, 12_800.0];
const FIT: usize = 12;
const START_RT60: f32 = 0.6;
const RT60_RANGE: (f32, f32) = (0.1, 2.0);
const RT60_RATE: f32 = 0.1;
const START_LEVEL: f32 = 0.05;
const LEVEL_RANGE: (f32, f32) = (1e-4, 1.0);
const LEARN: f32 = 0.2;
const MAX_ERROR: f32 = 2.0;
const AUDIBLE: f32 = 1e-3;
const FIT_RANGE: f32 = 1e-5;
const PEAK_FALL_DB: f32 = 20.0;
const RISE_DB: f32 = 6.0;
const TREND: f32 = 0.5;
const DROP_DB: f32 = 3.0;
const TAIL_DB: (f32, f32) = (4.0, 8.0);
const FALL_DB: (f32, f32) = (1.0, 3.0);
const CLEAR_DB: (f32, f32) = (1.5, 5.0);
const BETA_SPEECH: f32 = 0.15;
const BETA_TAIL: f32 = 8.0;
const KAPPA: f32 = 2.0;
const DRY_FLOOR: f32 = 0.01;
const QUIET: f32 = 1e-12;
const TINY: f32 = 1e-20;
const MAX_DEPTH_DB: f32 = 30.0;
const DEPTH_CURVE: f32 = 0.5;
const FOCUS_MIN: f32 = 0.4;
const AUTO_SECONDS: f32 = 2.0;
const MAX_MAKEUP_DB: f32 = 12.0;
const SPAN: usize = 32;
const MIN_SPAN: usize = 4;
const SPAN_DB: f32 = 6.0;
const FALLING: (f32, f32) = (0.0, 0.25);
const BUDGET_DB: (f32, f32) = (3.0, 9.0);
const LEARN_BUDGET_DB: (f32, f32) = (12.0, 18.0);
const MAX_INPUT: f32 = 1e6;
const NOISE_SMOOTH_SECONDS: f32 = 0.07;
const NOISE_WINDOW_SECONDS: f32 = 5.0;
const NOISE_SECONDS: f32 = 0.2;
const SILENT_POWER: f32 = 1e-12;
const FADED: f32 = 0.01;
const FADED_HOPS: usize = 2;
const PRESENCE_SECONDS: f32 = 0.01;
const PRESENCE_RATIO: f32 = 5.0;
const ONSET_RATIO: f32 = 10.0;
const STILL_SECONDS: f32 = 0.05;
const SETTLED_RATIO: f32 = 20.0;
const ROOM_MARGIN: f32 = 4.0;
const GLIDE_SECONDS: f32 = 0.03;
const PREROLL_SECONDS: u64 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeReverbFocus {
    #[default]
    None,
    Low,
    Mid,
    InverseMid,
    High,
}

impl DeReverbFocus {
    pub const ALL: [DeReverbFocus; 5] =
        [DeReverbFocus::None, DeReverbFocus::Low, DeReverbFocus::Mid, DeReverbFocus::InverseMid, DeReverbFocus::High];

    pub fn name(self) -> &'static str {
        match self {
            DeReverbFocus::None => "None",
            DeReverbFocus::Low => "Low",
            DeReverbFocus::Mid => "Mid",
            DeReverbFocus::InverseMid => "Inverse Mid",
            DeReverbFocus::High => "High",
        }
    }

    fn weight(self, hz: f32) -> f32 {
        let octaves = (hz.max(20.0) / 1_000.0).log2();
        let bell = (-(octaves / 1.2).powi(2)).exp();
        let shaped = match self {
            DeReverbFocus::None => 1.0,
            DeReverbFocus::Low => 1.0 - smoothstep(octaves / 3.0),
            DeReverbFocus::High => smoothstep(1.0 + octaves / 3.0),
            DeReverbFocus::Mid => bell,
            DeReverbFocus::InverseMid => 1.0 - bell,
        };
        FOCUS_MIN + (1.0 - FOCUS_MIN) * shaped
    }
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-MAX_INPUT, MAX_INPUT) } else { 0.0 }
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn ramp(value: f32, (lo, hi): (f32, f32)) -> f32 {
    smoothstep((value - lo) / (hi - lo))
}

#[derive(Debug, Clone)]
pub struct DeReverb {
    pub amount: f32,
    pub focus: DeReverbFocus,
    pub gain_db: f32,
    pub auto_gain: bool,
    engine: Option<Engine>,
}

impl Default for DeReverb {
    fn default() -> DeReverb {
        DeReverb { amount: 40.0, focus: DeReverbFocus::None, gain_db: 0.0, auto_gain: true, engine: None }
    }
}

pub(crate) fn dereverb_latency(rate: u32) -> u64 {
    frame_size(rate) as u64
}

pub(crate) fn dereverb_preroll(rate: u32) -> u64 {
    PREROLL_SECONDS * u64::from(rate)
}

fn frame_size(rate: u32) -> usize {
    (rate as usize * REFERENCE_SIZE).div_ceil(REFERENCE_RATE).next_power_of_two().max(MIN_SIZE)
}

impl DeReverb {
    #[doc(hidden)]
    pub fn mask(&self) -> &[f32] {
        self.engine.as_ref().map_or(&[], |e| &e.mask)
    }

    fn depth_db(&self) -> f32 {
        MAX_DEPTH_DB * (self.amount.clamp(DEREVERB_AMOUNT.0, DEREVERB_AMOUNT.1) / 100.0).powf(DEPTH_CURVE)
    }

    fn output(&self) -> Output {
        let on = |yes: bool| if yes { 1.0 } else { 0.0 };
        Output { wet: on(self.amount > 0.0), gain: db_to_gain(self.gain_db), auto: on(self.auto_gain) }
    }
}

impl Effect for DeReverb {
    fn name(&self) -> &str {
        "DeReverb"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        let mut engine = Engine::new(rate, channels.max(1));
        engine.tune(self.depth_db(), self.focus);
        engine.aim(self.output());
        engine.settle();
        self.engine = Some(engine);
    }

    fn latency(&self) -> u64 {
        self.engine.as_ref().map_or(0, |e| e.size as u64)
    }

    fn preroll(&self, rate: u32) -> u64 {
        dereverb_preroll(rate)
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let out = self.output();
        if let Some(engine) = &mut self.engine {
            engine.aim(out);
            let channels = block.channels().min(engine.lanes.len());
            for i in 0..block.frames() {
                engine.tick(block, i, channels);
            }
        }
    }
}

impl Live for DeReverb {
    fn retune(&mut self, settings: &EffectSettings, _rate: u32) {
        let from = settings.dereverb();
        (self.amount, self.focus, self.gain_db, self.auto_gain) = (from.amount, from.focus, from.gain_db, from.auto_gain);
        let depth = self.depth_db();
        if let Some(engine) = &mut self.engine {
            engine.tune(depth, self.focus);
        }
    }

    fn clear(&mut self) {
        if let Some(engine) = &mut self.engine {
            engine.clear();
        }
    }
}

#[derive(Clone, Copy)]
struct Output {
    wet: f32,
    gain: f32,
    auto: f32,
}

#[derive(Clone, Copy)]
struct Glide {
    value: f32,
    target: f32,
    step: f32,
    left: usize,
}

impl Glide {
    fn at(value: f32) -> Glide {
        Glide { value, target: value, step: 0.0, left: 0 }
    }

    fn aim(&mut self, target: f32, frames: usize) {
        if target != self.target {
            *self = Glide { value: self.value, target, step: (target - self.value) / frames as f32, left: frames };
        }
    }

    fn next(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            self.value = if self.left == 0 { self.target } else { self.value + self.step };
        }
        self.value
    }
}

#[derive(Clone)]
struct Engine {
    size: usize,
    hop: usize,
    rate: f32,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    lanes: Vec<Lane>,
    time: Vec<f32>,
    scratch: Vec<Complex<f32>>,
    power: Vec<f32>,
    floor: Vec<f32>,
    mask: Vec<f32>,
    noise: Noise,
    late: Late,
    fill: usize,
    at: usize,
    makeup: Makeup,
    glide: usize,
    wet: Glide,
    gain: Glide,
    auto: Glide,
}

#[derive(Clone)]
struct Lane {
    input: Vec<f32>,
    output: Vec<f32>,
    delayed: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
}

#[derive(Clone)]
struct Makeup {
    keep: f32,
    heard: f32,
    made: f32,
    sum_heard: f32,
    sum_made: f32,
    gain: f32,
    step: f32,
}

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine").field("size", &self.size).field("lanes", &self.lanes.len()).finish_non_exhaustive()
    }
}

impl Engine {
    fn new(rate: u32, channels: usize) -> Engine {
        let size = frame_size(rate);
        let (hop, bins) = (size / 4, size / 2 + 1);
        let mut planner = RealFftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(size);
        let inverse = planner.plan_fft_inverse(size);
        let scratch = vec![Complex::default(); forward.get_scratch_len().max(inverse.get_scratch_len())];
        let lane =
            Lane { input: vec![0.0; size], output: vec![0.0; size], delayed: vec![0.0; size], spectrum: vec![Complex::default(); bins] };
        let mut engine = Engine {
            size,
            hop,
            rate: rate as f32,
            forward,
            inverse,
            window: (0..size).map(|i| 0.5 - 0.5 * (TAU * i as f32 / size as f32).cos()).collect(),
            lanes: vec![lane; channels],
            time: vec![0.0; size],
            scratch,
            power: vec![0.0; bins],
            floor: vec![1.0; bins],
            mask: vec![1.0; bins],
            noise: Noise::new(rate as f32, size),
            late: Late::new(rate as f32, size),
            fill: 0,
            at: 0,
            makeup: Makeup {
                keep: (-(hop as f32) / (AUTO_SECONDS * rate as f32)).exp(),
                heard: 0.0,
                made: 0.0,
                sum_heard: 0.0,
                sum_made: 0.0,
                gain: 1.0,
                step: 0.0,
            },
            glide: ((GLIDE_SECONDS * rate as f32).round() as usize).max(1),
            wet: Glide::at(1.0),
            gain: Glide::at(1.0),
            auto: Glide::at(0.0),
        };
        engine.clear();
        engine
    }

    fn clear(&mut self) {
        for lane in &mut self.lanes {
            lane.input.fill(0.0);
            lane.output.fill(0.0);
            lane.delayed.fill(0.0);
        }
        self.noise.clear();
        self.late.clear();
        self.mask.fill(1.0);
        (self.fill, self.at) = (self.size - self.hop, 0);
        let m = &mut self.makeup;
        (m.heard, m.made, m.sum_heard, m.sum_made, m.gain, m.step) = (0.0, 0.0, 0.0, 0.0, 1.0, 0.0);
        self.settle();
    }

    fn aim(&mut self, out: Output) {
        self.wet.aim(out.wet, self.glide);
        self.gain.aim(out.gain, self.glide);
        self.auto.aim(out.auto, self.glide);
    }

    fn settle(&mut self) {
        for glide in [&mut self.wet, &mut self.gain, &mut self.auto] {
            *glide = Glide::at(glide.target);
        }
    }

    fn tune(&mut self, depth_db: f32, focus: DeReverbFocus) {
        let hz_per_bin = self.rate / self.size as f32;
        for (k, floor) in self.floor.iter_mut().enumerate() {
            *floor = db_to_gain(-2.0 * depth_db * focus.weight(k as f32 * hz_per_bin));
        }
    }

    fn tick(&mut self, block: &mut Planar, i: usize, channels: usize) {
        let read = self.fill - (self.size - self.hop);
        let (share, gain, auto) = (self.wet.next(), self.gain.next(), self.auto.next());
        let makeup = self.makeup.gain * auto + (1.0 - auto);
        let gain = gain * (1.0 - auto) + auto;
        for (c, lane) in self.lanes.iter_mut().enumerate().take(channels) {
            let v = &mut block.channel_mut(c)[i];
            let delayed = lane.delayed[self.at];
            let wet = lane.output[read];
            lane.delayed[self.at] = *v;
            lane.input[self.fill] = finite(*v);
            self.makeup.heard += finite(delayed).powi(2);
            self.makeup.made += wet * wet;
            *v = if share <= 0.0 {
                delayed * gain
            } else if share >= 1.0 {
                wet * makeup * gain
            } else {
                (share * wet * makeup + (1.0 - share) * finite(delayed)) * gain
            };
        }
        self.makeup.gain += self.makeup.step;
        self.at = (self.at + 1) % self.size;
        self.fill += 1;
        if self.fill == self.size {
            self.frame();
            self.fill = self.size - self.hop;
        }
    }

    fn frame(&mut self) {
        if self.analyze().is_some() {
            self.noise.update(&self.power);
            self.late.update(&self.power, &self.noise.clean);
            self.shape();
            self.synthesize();
        }
        self.track();
    }

    fn analyze(&mut self) -> Option<()> {
        self.power.fill(0.0);
        for lane in &mut self.lanes {
            self.time.iter_mut().zip(lane.input.iter().zip(&self.window)).for_each(|(t, (x, w))| *t = x * w);
            lane.input.copy_within(self.hop.., 0);
            lane.output.copy_within(self.hop.., 0);
            lane.output[self.size - self.hop..].fill(0.0);
            self.forward.process_with_scratch(&mut self.time, &mut lane.spectrum, &mut self.scratch).ok()?;
            self.power.iter_mut().zip(&lane.spectrum).for_each(|(p, x)| *p += x.norm_sqr());
        }
        let norm = 1.0 / (POWER_NORM * self.size as f32 * self.lanes.len() as f32);
        self.power.iter_mut().for_each(|p| *p *= norm);
        Some(())
    }

    fn shape(&mut self) {
        let late = &self.late;
        for (k, mask) in self.mask.iter_mut().enumerate() {
            let p = self.power[k];
            let room = self.noise.level[k];
            let reverb = late.late[k].min(self.noise.clean[k]);
            let kept = room / (room + reverb / ROOM_MARGIN).max(QUIET);
            let tail = late.tail[k];
            let clear_db = -10.0 * (late.share[k] + TINY).log10();
            let tailness = tail.max(late.fallen * (1.0 - ramp(clear_db, CLEAR_DB)));
            let speech = if p > QUIET { BETA_SPEECH * late.late[k] / p } else { 1.0 };
            let removed = speech.max(BETA_TAIL * tailness * late.share[k]);
            *mask = (1.0 - removed).max(kept).max(self.floor[k]).sqrt();
        }
    }

    fn synthesize(&mut self) {
        let scale = 1.0 / (self.size as f32 * OVERLAP_GAIN);
        let last = self.mask.len() - 1;
        for lane in &mut self.lanes {
            lane.spectrum.iter_mut().zip(&self.mask).for_each(|(x, g)| *x *= g * scale);
            lane.spectrum[0].im = 0.0;
            lane.spectrum[last].im = 0.0;
            if self.inverse.process_with_scratch(&mut lane.spectrum, &mut self.time, &mut self.scratch).is_err() {
                return;
            }
            lane.output.iter_mut().zip(self.time.iter().zip(&self.window)).for_each(|(o, (y, w))| *o += y * w);
        }
    }

    fn track(&mut self) {
        let m = &mut self.makeup;
        m.sum_heard = m.sum_heard * m.keep + m.heard;
        m.sum_made = m.sum_made * m.keep + m.made;
        (m.heard, m.made) = (0.0, 0.0);
        let target = ((m.sum_heard + TINY) / (m.sum_made + TINY)).sqrt().clamp(1.0, db_to_gain(MAX_MAKEUP_DB));
        m.step = (target - m.gain) / self.hop as f32;
    }
}

#[derive(Clone)]
struct Late {
    late: Vec<f32>,
    fresh: Vec<Vec<f32>>,
    at: usize,
    level: Vec<f32>,
    tail: Vec<f32>,
    share: Vec<f32>,
    blend: Vec<(usize, f32)>,
    bands: [Band; BANDS],
    whole: Run,
    trend: Trend,
    fallen: f32,
    rt60: f32,
    decay: f32,
    span: usize,
    skip: usize,
    hop_seconds: f32,
}

#[derive(Clone, Default)]
struct Run {
    fall: usize,
    since: usize,
    top: f32,
    trend: f32,
}

#[derive(Clone)]
struct Trend {
    level: f32,
    history: [f32; SPAN],
    at: usize,
    held: usize,
}

#[derive(Clone)]
struct Band {
    bins: Range<usize>,
    level: f32,
    run: Run,
    start: f32,
    peak: f32,
    hold: f32,
    levels: [f32; FIT],
}

#[derive(Clone, Copy)]
struct Room {
    decay: f32,
    reach: f32,
    falling: f32,
    skip: usize,
    hop_seconds: f32,
}

struct Learned {
    factor: f32,
    tail: f32,
    slope: Option<f32>,
}

impl Late {
    fn new(rate: f32, size: usize) -> Late {
        let (hop, bins) = (size / 4, size / 2 + 1);
        let bin_of = |hz: f32| ((hz * size as f32 / rate).round() as usize).min(bins);
        let bands = std::array::from_fn(|b| Band {
            bins: bin_of(BAND_EDGES_HZ[b])..bin_of(BAND_EDGES_HZ[b + 1]),
            level: START_LEVEL,
            run: Run::default(),
            start: 0.0,
            peak: 0.0,
            hold: 0.0,
            levels: [0.0; FIT],
        });
        let centers: [f32; BANDS] = std::array::from_fn(|b| (BAND_EDGES_HZ[b] * BAND_EDGES_HZ[b + 1]).sqrt().log2());
        let blend = (0..bins)
            .map(|k| {
                let at = (k as f32 * rate / size as f32).max(1.0).log2();
                let j = centers.iter().rposition(|c| *c <= at).unwrap_or(0).min(BANDS - 2);
                (j, ((at - centers[j]) / (centers[j + 1] - centers[j])).clamp(0.0, 1.0))
            })
            .collect();
        let delay = (PREDICTION_MS * 0.001 * rate / hop as f32).round().max(1.0) as usize;
        Late {
            late: vec![0.0; bins],
            fresh: vec![vec![0.0; bins]; delay],
            at: 0,
            level: vec![0.0; bins],
            tail: vec![0.0; bins],
            share: vec![0.0; bins],
            blend,
            bands,
            whole: Run::default(),
            trend: Trend::new(),
            fallen: 0.0,
            rt60: START_RT60,
            decay: 0.0,
            span: MIN_SPAN,
            skip: size / hop + delay,
            hop_seconds: hop as f32 / rate,
        }
    }

    fn clear(&mut self) {
        self.late.fill(0.0);
        self.fresh.iter_mut().for_each(|f| f.fill(0.0));
        self.at = 0;
        for band in &mut self.bands {
            (band.level, band.run, band.start, band.peak, band.hold) = (START_LEVEL, Run::default(), 0.0, 0.0, 0.0);
            band.levels.fill(0.0);
        }
        (self.whole, self.trend, self.fallen) = (Run::default(), Trend::new(), 0.0);
        self.set_rt60(START_RT60);
        self.spread(&[1.0; BANDS], &[0.0; BANDS], &[0.0; BANDS]);
    }

    fn set_rt60(&mut self, rt60: f32) {
        self.rt60 = rt60;
        self.decay = 10f32.powf(-6.0 * self.hop_seconds / rt60);
        self.span = ((SPAN_DB * rt60 / (60.0 * self.hop_seconds)).round() as usize).clamp(MIN_SPAN, SPAN - 1);
    }

    fn update(&mut self, power: &[f32], clean: &[f32]) {
        let oldest = &self.fresh[self.at];
        for ((late, c), dry) in self.late.iter_mut().zip(&self.level).zip(oldest) {
            *late = self.decay * *late + c * dry;
            if *late < TINY {
                *late = 0.0;
            }
        }
        let span = self.bands[1].bins.start..self.bands[BANDS - 1].bins.start;
        let heard: f32 = power[span.clone()].iter().sum();
        let drop = self.whole.step(heard, heard > QUIET * span.len() as f32, false);
        let (falling, sustained) = self.trend.step(heard, self.span, self.rt60 / (60.0 * self.hop_seconds));
        let whole_tail = self.whole.ramped(drop, TAIL_DB) * sustained;
        self.fallen = self.whole.ramped(drop, FALL_DB) * sustained;
        let reach = 1.0 / ((1.0 - self.decay) * self.decay.powi(self.fresh.len() as i32));
        let room = Room { decay: self.decay, reach, falling, skip: self.skip, hop_seconds: self.hop_seconds };
        let (mut factors, mut tails, mut shares) = ([1.0; BANDS], [0.0; BANDS], [0.0; BANDS]);
        let (mut slopes, mut fitted) = ([0.0; BANDS], 0);
        for (b, band) in self.bands.iter_mut().enumerate() {
            let heard: f32 = clean[band.bins.clone()].iter().sum();
            let total: f32 = power[band.bins.clone()].iter().sum();
            let predicted: f32 = self.late[band.bins.clone()].iter().sum();
            let learned = band.learn(heard, predicted, self.whole.fall == 0, room);
            factors[b] = learned.factor;
            tails[b] = learned.tail.min(whole_tail);
            shares[b] = predicted * learned.factor / (total + TINY);
            if let Some(slope) = learned.slope {
                slopes[fitted] = slope;
                fitted += 1;
            }
        }
        if fitted > 0 {
            self.fit(&mut slopes[..fitted]);
        }
        self.spread(&factors, &tails, &shares);
        self.drive(clean);
    }

    fn fit(&mut self, slopes: &mut [f32]) {
        slopes.sort_unstable_by(f32::total_cmp);
        let rt60 = (60.0 * self.hop_seconds / -slopes[slopes.len() / 2]).clamp(RT60_RANGE.0, RT60_RANGE.1);
        self.set_rt60(self.rt60 + (rt60 - self.rt60) * RT60_RATE);
    }

    fn spread(&mut self, factors: &[f32; BANDS], tails: &[f32; BANDS], shares: &[f32; BANDS]) {
        let level: [f32; BANDS] = std::array::from_fn(|b| self.bands[b].level);
        for (k, &(j, w)) in self.blend.iter().enumerate() {
            let mix = |v: &[f32; BANDS]| v[j] + (v[j + 1] - v[j]) * w;
            self.level[k] = mix(&level);
            self.late[k] *= mix(factors);
            self.tail[k] = mix(tails);
            self.share[k] = mix(shares);
        }
    }

    fn drive(&mut self, power: &[f32]) {
        let fresh = &mut self.fresh[self.at];
        for (((dry, p), late), tail) in fresh.iter_mut().zip(power).zip(&self.late).zip(&self.tail) {
            let direct = (p - KAPPA * late).max(DRY_FLOOR * p);
            *dry = direct + (DRY_FLOOR * p - direct) * tail;
        }
        self.at = (self.at + 1) % self.fresh.len();
    }
}

impl Run {
    fn step(&mut self, heard: f32, alive: bool, onset: bool) -> f32 {
        let db = 10.0 * (heard + TINY).log10();
        if alive && !onset && db <= self.trend + RISE_DB {
            self.fall += 1;
            self.trend += (db - self.trend) * TREND;
            if db >= self.top {
                (self.top, self.since) = (db, 0);
            } else {
                self.since += 1;
            }
        } else {
            *self = Run { fall: 0, since: 0, top: db, trend: db };
        }
        self.top - db
    }

    fn ramped(&self, drop: f32, range: (f32, f32)) -> f32 {
        if self.fall > 0 { ramp(drop, range) } else { 0.0 }
    }
}

impl Trend {
    fn new() -> Trend {
        Trend { level: 0.0, history: [0.0; SPAN], at: 0, held: usize::MAX }
    }

    fn step(&mut self, heard: f32, span: usize, hops_per_db: f32) -> (f32, f32) {
        self.level += (10.0 * (heard + TINY).log10() - self.level) * TREND;
        self.at = (self.at + 1) % SPAN;
        self.history[self.at] = self.level;
        let falling = ramp(self.fall_per_hop(span) * hops_per_db, FALLING);
        self.held = if falling >= 0.5 { 0 } else { self.held.saturating_add(1) };
        (falling, if self.held <= span { 1.0 } else { falling })
    }

    fn fall_per_hop(&self, span: usize) -> f32 {
        let back = |i: usize| self.history[(self.at + SPAN - i) % SPAN];
        let mean = span as f32 / 2.0;
        let average = (0..=span).map(back).sum::<f32>() / (span + 1) as f32;
        let (mut num, mut den) = (0.0, 0.0);
        for i in 0..=span {
            num += (i as f32 - mean) * (back(i) - average);
            den += (i as f32 - mean).powi(2);
        }
        num / den
    }
}

impl Band {
    fn learn(&mut self, heard: f32, predicted: f32, onset: bool, room: Room) -> Learned {
        let n = self.bins.len() as f32;
        let slowest = 60.0 * room.hop_seconds / RT60_RANGE.1;
        self.peak = heard.max(self.peak * db_to_gain(-2.0 * PEAK_FALL_DB * room.hop_seconds));
        self.hold = heard.max(self.hold * room.decay);
        let drop = self.run.step(heard, heard > QUIET * n, onset);
        self.levels.copy_within(1.., 0);
        self.levels[FIT - 1] = self.run.top - drop;
        let since = self.run.since;
        let decaying = since >= room.skip && drop >= DROP_DB && drop >= since as f32 * slowest;
        self.start = if !decaying {
            0.0
        } else if self.start == 0.0 {
            heard
        } else {
            self.start
        };
        let fits = decaying && room.falling >= 0.5 && since >= room.skip + FIT && heard > self.peak * FIT_RANGE;
        let slope = fits.then(|| self.slope()).filter(|s| *s < -slowest);
        let over_db = 10.0 * ((heard + TINY) / (self.hold * self.level * room.reach + TINY)).log10();
        let tail = self.run.ramped(drop, TAIL_DB) * (1.0 - ramp(over_db, BUDGET_DB));
        if predicted <= QUIET * n {
            return Learned { factor: 1.0, tail, slope };
        }
        let error = ((heard + TINY) / predicted).ln().clamp(-MAX_ERROR, MAX_ERROR);
        let weight = if decaying {
            let budget = if error > 0.0 { 1.0 - ramp(over_db, LEARN_BUDGET_DB) } else { 1.0 };
            (heard / self.start).min(1.0) * budget
        } else if error < -LN_2 && predicted > self.peak * AUDIBLE {
            1.0
        } else {
            0.0
        };
        let level = (self.level * (LEARN * weight * error).exp()).clamp(LEVEL_RANGE.0, LEVEL_RANGE.1);
        let factor = level / self.level;
        self.level = level;
        Learned { factor, tail, slope }
    }

    fn slope(&self) -> f32 {
        let mean = (FIT - 1) as f32 / 2.0;
        let average = self.levels.iter().sum::<f32>() / FIT as f32;
        let (mut num, mut den) = (0.0, 0.0);
        for (i, db) in self.levels.iter().enumerate() {
            num += (i as f32 - mean) * (db - average);
            den += (i as f32 - mean).powi(2);
        }
        num / den
    }
}

#[derive(Clone)]
struct Noise {
    smooth: Vec<f32>,
    least: Vec<f32>,
    pending: Vec<f32>,
    presence: Vec<f32>,
    sum: Vec<f32>,
    weight: Vec<f32>,
    level: Vec<f32>,
    clean: Vec<f32>,
    still: Vec<usize>,
    frames: usize,
    faded: usize,
    warm: usize,
    trusted: bool,
    loudest: f32,
    still_hops: usize,
    window: usize,
    keep_smooth: f32,
    keep_presence: f32,
    keep_level: f32,
}

impl Noise {
    fn new(rate: f32, size: usize) -> Noise {
        let (hop, bins) = (size / 4, size / 2 + 1);
        let hop_seconds = hop as f32 / rate;
        let keep = |seconds: f32| (-hop_seconds / seconds).exp();
        Noise {
            smooth: vec![0.0; bins],
            least: vec![0.0; bins],
            pending: vec![0.0; bins],
            presence: vec![0.0; bins],
            sum: vec![0.0; bins],
            weight: vec![0.0; bins],
            level: vec![0.0; bins],
            clean: vec![0.0; bins],
            still: vec![0; bins],
            frames: 0,
            faded: 0,
            warm: size / hop - 1,
            trusted: false,
            loudest: 0.0,
            still_hops: ((STILL_SECONDS / hop_seconds).round() as usize).max(1),
            window: ((NOISE_WINDOW_SECONDS / hop_seconds).round() as usize).max(1),
            keep_smooth: keep(NOISE_SMOOTH_SECONDS),
            keep_presence: keep(PRESENCE_SECONDS),
            keep_level: keep(NOISE_SECONDS),
        }
    }

    fn clear(&mut self) {
        let all = [
            &mut self.smooth,
            &mut self.least,
            &mut self.pending,
            &mut self.presence,
            &mut self.sum,
            &mut self.weight,
            &mut self.level,
            &mut self.clean,
        ];
        for v in all {
            v.fill(0.0);
        }
        self.still.fill(0);
        (self.frames, self.faded, self.trusted, self.loudest) = (0, 0, false, 0.0);
    }

    fn update(&mut self, power: &[f32]) {
        let heard: f32 = power.iter().sum();
        if heard >= SILENT_POWER * power.len() as f32 {
            if self.frames <= self.warm {
                self.start(power);
            } else {
                let least: f32 = self.least.iter().sum();
                self.faded = if heard < FADED * least { self.faded + 1 } else { 0 };
                let loud = heard > ONSET_RATIO * least;
                self.trusted |= loud;
                self.loudest = self.loudest.max(heard);
                self.track(power, loud);
            }
            self.frames += 1;
        }
        for ((clean, p), n) in self.clean.iter_mut().zip(power).zip(&self.level) {
            *clean = (p - n).max(0.0);
        }
    }

    fn start(&mut self, power: &[f32]) {
        for v in [&mut self.smooth, &mut self.least, &mut self.pending] {
            v.copy_from_slice(power);
        }
    }

    fn track(&mut self, power: &[f32], loud: bool) {
        let restart = (self.frames - self.warm).is_multiple_of(self.window);
        let faded = self.faded >= FADED_HOPS;
        for (k, &p) in power.iter().enumerate() {
            if p >= SILENT_POWER {
                let least = self.follow_minimum(k, p, restart, faded);
                self.learn(k, p, least, loud);
            }
        }
    }

    fn learn(&mut self, k: usize, p: f32, least: f32, loud: bool) {
        let present = if self.smooth[k] > PRESENCE_RATIO * least { 1.0 } else { 0.0 };
        self.presence[k] = self.keep_presence * self.presence[k] + (1.0 - self.keep_presence) * present;
        let busy = loud || p > ONSET_RATIO * least;
        let keep = if busy { 1.0 } else { self.keep_level + (1.0 - self.keep_level) * self.presence[k] };
        self.sum[k] = keep * self.sum[k] + (1.0 - keep) * p;
        self.weight[k] = keep * self.weight[k] + (1.0 - keep);
        let mean = if self.weight[k] > 0.0 { self.sum[k] / self.weight[k] } else { 0.0 };
        if mean > PRESENCE_RATIO * least {
            (self.sum[k], self.weight[k]) = (0.0, 0.0);
        }
        let quiet = self.loudest > ONSET_RATIO * least * self.least.len() as f32;
        let sure = self.trusted || (quiet && self.still[k] >= self.still_hops);
        self.level[k] = if sure { mean.min(PRESENCE_RATIO * least) } else { 0.0 };
    }

    fn follow_minimum(&mut self, k: usize, p: f32, restart: bool, faded: bool) -> f32 {
        let s = self.keep_smooth * self.smooth[k] + (1.0 - self.keep_smooth) * p;
        self.smooth[k] = s;
        let low = if faded { s.min(p) } else { s };
        self.pending[k] = self.pending[k].min(low);
        let least = if restart { self.pending[k] } else { self.least[k].min(low) };
        let settled = self.still[k] >= self.still_hops;
        self.still[k] = if s > SETTLED_RATIO * least || (!settled && least < self.least[k]) { 0 } else { self.still[k].saturating_add(1) };
        self.least[k] = least;
        if restart {
            self.pending[k] = s;
        }
        self.least[k]
    }
}

#[cfg(test)]
#[path = "dereverb_tests.rs"]
mod tests;
