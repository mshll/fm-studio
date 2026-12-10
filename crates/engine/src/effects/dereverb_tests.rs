use super::*;
use crate::{AudioData, EffectKind, Peaks, Session, Span, apply, render_all};
use std::f64::consts::{PI, TAU as TAU64};

const RATE: u32 = 48_000;
const SECONDS: f64 = 10.0;
const END_SILENCE: f64 = 1.5;
const RAMP_SECONDS: f64 = 0.01;
const TAIL_GUARD: f64 = 0.05;
const BLOCK: usize = 512;
const SHADOW: f32 = 1.0 / 64.0;
const RT60S: [f32; 3] = [0.3, 0.6, 1.0];
const ANALYSIS: usize = 2_048;
const ANALYSIS_HOP: usize = 512;
const BAND_HZ: (f32, f32) = (100.0, 8_000.0);
const DAD: f32 = 15.41;
const STEP_DB: f64 = 10.0;
const MAX_QUIET_LOSS_DB: f64 = 1.5;
const ROOM_DBFS: [f64; 3] = [-60.0, -50.0, -40.0];
const MAX_ROOM_CHANGE_DB: f64 = 1.0;
const MASKED_ROOM: (f32, f64) = (1.0, -60.0);
const MAX_MASKED_ROOM_CHANGE_DB: f64 = 1.5;
const MAX_SEEK_ROOM_CHANGE_DB: f64 = 0.5;
const MAX_SEEK_ROOM_LOSS_DB: f64 = 1.5;
const MAX_SEEK_CUT_LOSS_DB: f64 = 0.75;
const MAX_COLD_SEEK_ROOM_LOSS_DB: f64 = 2.0;
const MAX_COLD_SEEK_CUT_LOSS_DB: f64 = 1.0;
const SEEK_FEED: usize = 3 * RATE as usize;
const SILENT_GAP: usize = RATE as usize;
const SETTLE: usize = 2 * RATE as usize;
const LIVE_BLOCK: usize = 480;
const CHANGE_WINDOW: usize = 2_400;
const CLICK_MARGIN: f32 = 1.1;
const CLICK_TOLERANCE: f32 = 2e-3;

struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    fn gauss(&mut self) -> f64 {
        let (u, v) = (1.0 - self.unit(), self.unit());
        (-2.0 * u.ln()).sqrt() * (TAU64 * v).cos()
    }
}

struct Resonator {
    a: f64,
    b: f64,
    c: f64,
    y1: f64,
    y2: f64,
}

impl Resonator {
    fn new(hz: f64, bandwidth: f64) -> Resonator {
        let t = 1.0 / f64::from(RATE);
        let c = -(-TAU64 * bandwidth * t).exp();
        let b = 2.0 * (-PI * bandwidth * t).exp() * (TAU64 * hz * t).cos();
        Resonator { a: 1.0 - b - c, b, c, y1: 0.0, y2: 0.0 }
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.a * x + self.b * self.y1 + self.c * self.y2;
        (self.y2, self.y1) = (self.y1, y);
        y
    }
}

#[derive(Clone, Copy)]
struct Syllable {
    start: usize,
    end: usize,
    voiced: bool,
}

fn vowel(rng: &mut Rng, len: usize) -> Vec<f64> {
    let (from, to) = (rng.range(100.0, 160.0), rng.range(100.0, 160.0));
    let harmonics = (4_000.0 / from.max(to)).floor();
    let mut formants = [
        Resonator::new(rng.range(300.0, 800.0), 80.0),
        Resonator::new(rng.range(900.0, 2_300.0), 100.0),
        Resonator::new(rng.range(2_400.0, 3_200.0), 150.0),
    ];
    let tilt = 1.0 - (-TAU64 * 300.0 / f64::from(RATE)).exp();
    let (mut phase, mut tilted) = (0.0f64, 0.0);
    (0..len)
        .map(|i| {
            phase = (phase + TAU64 * (from + (to - from) * i as f64 / len as f64) / f64::from(RATE)) % TAU64;
            let den = (phase / 2.0).sin();
            let source = if den.abs() < 1e-9 { harmonics } else { (((harmonics + 0.5) * phase).sin() / den - 1.0) / 2.0 };
            tilted += (source - tilted) * tilt;
            formants.iter_mut().fold(tilted, |x, f| f.run(x))
        })
        .collect()
}

fn fricative(rng: &mut Rng, len: usize) -> Vec<f64> {
    let mut hiss = Resonator::new(rng.range(3_500.0, 5_500.0), 2_000.0);
    (0..len).map(|_| hiss.run(rng.gauss())).collect()
}

fn speech() -> (Vec<f32>, Vec<Syllable>) {
    let rate = f64::from(RATE);
    let mut rng = Rng(0x005e_ed0f_d1c7_10a5);
    let mut out = vec![0.0f32; (SECONDS * rate) as usize];
    let last = out.len() - (END_SILENCE * rate) as usize;
    let ramp = (RAMP_SECONDS * rate) as usize;
    let mut syllables = Vec::new();
    let mut at = (0.25 * rate) as usize;
    for i in 0.. {
        let hissed = i % 5 == 3;
        let seconds = match (hissed, i % 3 == 1) {
            (true, _) => rng.range(0.12, 0.25),
            (false, true) => rng.range(0.3, 0.6),
            (false, false) => rng.range(0.12, 0.3),
        };
        let len = (seconds * rate) as usize;
        if at + len > last {
            break;
        }
        let sound = if hissed { fricative(&mut rng, len) } else { vowel(&mut rng, len) };
        let target = if hissed { 0.03 } else { 0.1 * 10f64.powf(rng.range(-3.0, 3.0) / 20.0) };
        let rms = (sound.iter().map(|v| v * v).sum::<f64>() / len as f64).sqrt();
        for (i, v) in sound.iter().enumerate() {
            let edge = i.min(len - 1 - i);
            let fade = if edge < ramp { 0.5 - 0.5 * (PI * edge as f64 / ramp as f64).cos() } else { 1.0 };
            out[at + i] = (v / rms * target * fade) as f32;
        }
        syllables.push(Syllable { start: at, end: at + len, voiced: !hissed });
        at += len + (rng.range(0.25, 0.6) * rate) as usize;
    }
    (out, syllables)
}

fn pink(len: usize, dbfs: f64) -> Vec<f32> {
    let mut rng = Rng(0x0000_9e37_79b9_7f4a);
    let (mut b0, mut b1, mut b2) = (0.0f64, 0.0f64, 0.0f64);
    let raw: Vec<f64> = (0..len)
        .map(|_| {
            let w = rng.gauss();
            b0 = 0.99765 * b0 + w * 0.099_046_0;
            b1 = 0.963 * b1 + w * 0.296_516_4;
            b2 = 0.57 * b2 + w * 1.052_691_3;
            b0 + b1 + b2 + w * 0.1848
        })
        .collect();
    let rms = (raw.iter().map(|v| v * v).sum::<f64>() / len as f64).sqrt();
    let target = 10f64.powf(dbfs / 20.0);
    raw.iter().map(|v| (v / rms * target) as f32).collect()
}

fn stepped(dry: &[f32], syllables: &[Syllable]) -> Vec<f32> {
    let ramp = (RAMP_SECONDS * f64::from(RATE)) as usize;
    let depth = 1.0 - 10f64.powf(-STEP_DB / 20.0);
    let mut out = dry.to_vec();
    for s in syllables.iter().filter(|s| s.voiced) {
        let mid = (s.start + s.end) / 2;
        for (i, v) in out[mid..s.end].iter_mut().enumerate() {
            let t = (i as f64 / ramp as f64).min(1.0);
            *v *= (1.0 - depth * (0.5 - 0.5 * (PI * t).cos())) as f32;
        }
    }
    out
}

fn rir(rt60: f32, seed: u64) -> Vec<f32> {
    let rate = f64::from(RATE);
    let rt60 = f64::from(rt60);
    let first = (0.0025 * rate).round() as usize;
    let len = (4.0 / 3.0 * rt60 * rate).ceil() as usize;
    let mut rng = Rng(seed);
    let mut h: Vec<f64> =
        (0..len).map(|n| if n < first { 0.0 } else { rng.gauss() * (-6.9078 * n as f64 / (rt60 * rate)).exp() }).collect();
    let energy: f64 = h.iter().map(|v| v * v).sum();
    let scale = (rt60 / 0.6 / energy).sqrt();
    h.iter_mut().for_each(|v| *v *= scale);
    h[0] = 1.0;
    h.iter().map(|v| *v as f32).collect()
}

fn convolve(x: &[f32], h: &[f32]) -> Vec<f32> {
    let n = (x.len() + h.len()).next_power_of_two();
    let mut planner = RealFftPlanner::<f64>::new();
    let (forward, inverse) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
    let spectrum = |v: &[f32]| {
        let mut time: Vec<f64> = v.iter().map(|s| f64::from(*s)).chain(std::iter::repeat(0.0)).take(n).collect();
        let mut out = forward.make_output_vec();
        forward.process(&mut time, &mut out).expect("forward");
        out
    };
    let mut product: Vec<Complex<f64>> = spectrum(x).iter().zip(&spectrum(h)).map(|(a, b)| a * b).collect();
    let mut time = inverse.make_output_vec();
    inverse.process(&mut product, &mut time).expect("inverse");
    time.iter().take(x.len()).map(|v| (v / n as f64) as f32).collect()
}

fn reverberant(rt60: f32) -> Vec<f32> {
    reverberant_from(rt60, 0)
}

fn reverberant_from(rt60: f32, from: usize) -> Vec<f32> {
    let r = RT60S.iter().position(|r| *r == rt60).unwrap_or(0);
    let mut dry = speech().0;
    dry[..from].fill(0.0);
    convolve(&dry, &rir(rt60, 0x0dd_ba11 + r as u64))
}

fn tails(syllables: &[Syllable], len: usize) -> Vec<(usize, usize)> {
    let guard = (TAIL_GUARD * f64::from(RATE)) as usize;
    syllables.iter().enumerate().map(|(i, s)| (s.end + guard, syllables.get(i + 1).map_or(len, |n| n.start))).collect()
}

fn decayed(syllables: &[Syllable], len: usize, rt60: f32) -> Vec<(usize, usize)> {
    let decay = (f64::from(rt60) * f64::from(RATE)).round() as usize;
    syllables
        .iter()
        .enumerate()
        .map(|(i, s)| (s.end + decay, syllables.get(i + 1).map_or(len, |n| n.start)))
        .filter(|(a, b)| a < b)
        .collect()
}

fn energy(v: &[f32], windows: &[(usize, usize)]) -> f64 {
    windows.iter().flat_map(|&(a, b)| &v[a..b]).map(|s| f64::from(*s).powi(2)).sum()
}

fn kurtosis(v: &[f32], windows: &[(usize, usize)]) -> f64 {
    let forward = RealFftPlanner::<f32>::new().plan_fft_forward(ANALYSIS);
    let window: Vec<f32> = (0..ANALYSIS).map(|i| 0.5 - 0.5 * (TAU * i as f32 / ANALYSIS as f32).cos()).collect();
    let bin = |hz: f32| (hz * ANALYSIS as f32 / RATE as f32).round() as usize;
    let mut spectrum = forward.make_output_vec();
    let (mut sum, mut squares, mut count) = (0.0f64, 0.0f64, 0.0f64);
    for &(a, b) in windows {
        let mut at = a;
        while at + ANALYSIS <= b {
            let mut time: Vec<f32> = v[at..at + ANALYSIS].iter().zip(&window).map(|(s, w)| s * w).collect();
            forward.process(&mut time, &mut spectrum).expect("forward");
            for x in &spectrum[bin(BAND_HZ.0)..bin(BAND_HZ.1)] {
                let p = f64::from(x.norm_sqr());
                (sum, squares, count) = (sum + p, squares + p * p, count + 1.0);
            }
            at += ANALYSIS_HOP;
        }
    }
    squares * count / (sum * sum)
}

fn processed(mut effect: DeReverb, inputs: &[Vec<f32>], block: usize) -> (Vec<Vec<f32>>, Vec<Vec<f32>>) {
    let len = inputs[0].len();
    effect.prepare(RATE, inputs.len(), len as u64, block);
    let latency = effect.latency() as usize;
    let total = len + latency;
    let mut out = vec![vec![0.0; total]; inputs.len()];
    let mut planar = Planar::new(inputs.len(), block);
    let mut masks = Vec::new();
    let mut at = 0;
    while at < total {
        let n = (total - at).min(block);
        planar.set_frames(n);
        for (c, input) in inputs.iter().enumerate() {
            planar.channel_mut(c).iter_mut().enumerate().for_each(|(i, v)| *v = input.get(at + i).copied().unwrap_or(0.0));
        }
        effect.process(at as u64, &mut planar);
        for (c, o) in out.iter_mut().enumerate() {
            o[at..at + n].copy_from_slice(planar.channel(c));
        }
        masks.push(effect.mask().to_vec());
        at += n;
    }
    (out.into_iter().map(|o| o[latency..].to_vec()).collect(), masks)
}

fn flux(masks: &[Vec<f32>], from: usize) -> f64 {
    let bin = |hz: f32| (hz * (masks[0].len() - 1) as f32 * 2.0 / RATE as f32).round() as usize;
    let (lo, hi) = (bin(BAND_HZ.0), bin(BAND_HZ.1));
    let (mut sum, mut count) = (0.0f64, 0.0f64);
    for pair in masks[(from / BLOCK).max(1) - 1..].windows(2) {
        for (before, after) in pair[0][lo..hi].iter().zip(&pair[1][lo..hi]) {
            sum += f64::from((20.0 * (after / before).log10()).abs());
            count += 1.0;
        }
    }
    sum / count
}

struct Measured {
    tail_db: f64,
    direct_db: f64,
    kurtosis: f64,
    flux_db: f64,
}

fn measure(effect: DeReverb, rt60: f32) -> Measured {
    let (dry, syllables) = speech();
    let wet = reverberant(rt60);
    let plus = wet.iter().zip(&dry).map(|(x, d)| x + SHADOW * d).collect();
    let minus = wet.iter().zip(&dry).map(|(x, d)| x - SHADOW * d).collect();
    let (out, masks) = processed(effect, &[plus, minus], BLOCK);
    let output: Vec<f32> = out[0].iter().zip(&out[1]).map(|(a, b)| (a + b) / 2.0).collect();
    let shadow: Vec<f32> = out[0].iter().zip(&out[1]).map(|(a, b)| (a - b) / (2.0 * SHADOW)).collect();
    let tail = tails(&syllables, wet.len());
    let direct: Vec<(usize, usize)> = syllables.iter().map(|s| (s.start, s.end)).collect();
    Measured {
        tail_db: 10.0 * (energy(&wet, &tail) / energy(&output, &tail)).log10(),
        direct_db: 10.0 * (energy(&shadow, &direct) / energy(&dry, &direct)).log10(),
        kurtosis: (kurtosis(&output, &tail) / kurtosis(&wet, &tail)).ln(),
        flux_db: flux(&masks, syllables[0].start),
    }
}

fn dereverb(amount: f32, focus: DeReverbFocus) -> DeReverb {
    DeReverb { amount, focus, auto_gain: false, ..DeReverb::default() }
}

fn check(amount: f32, focus: DeReverbFocus, tail_db: f64) {
    for rt60 in RT60S {
        let m = measure(dereverb(amount, focus), rt60);
        println!(
            "RT60 {rt60} s, Amount {amount}, {}: tail {:.2} dB, direct {:.2} dB, ln K {:.3}, flux {:.3} dB",
            focus.name(),
            m.tail_db,
            m.direct_db,
            m.kurtosis,
            m.flux_db
        );
        assert!(m.tail_db >= tail_db, "RT60 {rt60} s: the late tail dropped {} dB", m.tail_db);
        assert!(m.direct_db.abs() < 1.5, "RT60 {rt60} s: the direct sound changed {} dB", m.direct_db);
        assert!(m.kurtosis < MAX_LOG_KURTOSIS, "RT60 {rt60} s: log kurtosis ratio {}", m.kurtosis);
        assert!(m.flux_db < MAX_FLUX_DB, "RT60 {rt60} s: mask flux {} dB", m.flux_db);
    }
}

const MAX_LOG_KURTOSIS: f64 = 0.5;
const MAX_FLUX_DB: f64 = 1.5;

#[test]
fn dads_settings_cut_the_late_tail_by_6_db_and_keep_the_direct_sound() {
    check(DAD, DeReverbFocus::Low, 6.0);
}

#[test]
fn full_amount_cuts_the_late_tail_by_12_db_with_low_focus() {
    check(100.0, DeReverbFocus::Low, 12.0);
}

#[test]
fn full_amount_cuts_the_late_tail_by_12_db_with_no_focus() {
    check(100.0, DeReverbFocus::None, 12.0);
}

#[test]
fn dry_speech_passes_at_dads_settings_within_1_db() {
    let (dry, _) = speech();
    let (out, _) = processed(dereverb(DAD, DeReverbFocus::Low), std::slice::from_ref(&dry), BLOCK);

    let change = 10.0 * (energy(&out[0], &[(0, dry.len())]) / energy(&dry, &[(0, dry.len())])).log10();

    assert!(change.abs() < 1.0, "the dry speech changed {change} dB");
}

#[test]
fn every_dry_syllable_passes_within_1_5_db_vowel_or_fricative() {
    let (dry, syllables) = speech();
    for (amount, focus) in [(DAD, DeReverbFocus::Low), (100.0, DeReverbFocus::None)] {
        let (out, _) = processed(dereverb(amount, focus), std::slice::from_ref(&dry), BLOCK);
        for s in &syllables {
            let window = [(s.start, s.end)];

            let change = 10.0 * (energy(&out[0], &window) / energy(&dry, &window)).log10();

            assert!(change.abs() < 1.5, "Amount {amount}, {focus:?}, syllable at {} (voiced {}): {change} dB", s.start, s.voiced);
        }
    }
}

#[test]
fn a_non_finite_or_huge_sample_does_not_spoil_what_follows() {
    let (_, syllables) = speech();
    let wet = reverberant(1.0);
    let clean = processed(dereverb(100.0, DeReverbFocus::None), std::slice::from_ref(&wet), BLOCK).0.remove(0);
    let after = syllables[3].start;
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30] {
        let mut input = wet.clone();
        input[syllables[1].start] = bad;
        let mut effect = dereverb(100.0, DeReverbFocus::None);
        effect.auto_gain = true;

        let out = processed(effect, std::slice::from_ref(&input), BLOCK).0.remove(0);

        assert!(out[after..].iter().all(|v| v.is_finite()), "{bad}: the output stayed non-finite");
        let tail = tails(&syllables[3..], out.len());
        let (got, want) = (energy(&out, &tail), energy(&clean, &tail));
        assert!(got > 0.0 && (bad.is_finite() || got < want * 4.0), "{bad}: tail energy {got} against {want} without the bad sample");
    }
}

#[test]
fn a_held_10_db_drop_in_dry_vowels_keeps_the_quiet_halves_within_1_5_db() {
    let (dry, syllables) = speech();
    let input = stepped(&dry, &syllables);
    let quiet: Vec<(usize, usize)> = syllables.iter().filter(|s| s.voiced).map(|s| ((s.start + s.end) / 2, s.end)).collect();
    for (amount, focus) in [(DAD, DeReverbFocus::Low), (100.0, DeReverbFocus::Low), (100.0, DeReverbFocus::None)] {
        let (out, _) = processed(dereverb(amount, focus), std::slice::from_ref(&input), BLOCK);

        let loss = 10.0 * (energy(&out[0], &quiet) / energy(&input, &quiet)).log10();

        assert!(loss.abs() < MAX_QUIET_LOSS_DB, "Amount {amount}, {focus:?}: the quiet halves changed {loss} dB");
    }
}

#[test]
fn zero_amount_outputs_the_input_delayed_by_the_latency_bit_for_bit() {
    let wet = reverberant(0.6);
    for auto_gain in [false, true] {
        let effect = DeReverb { amount: 0.0, auto_gain, focus: DeReverbFocus::Low, ..DeReverb::default() };

        let (out, _) = processed(effect, std::slice::from_ref(&wet), 480);

        assert!(out[0].iter().zip(&wet).all(|(y, x)| y.to_bits() == x.to_bits()), "auto gain {auto_gain}");
    }
}

#[test]
fn gain_scales_the_output_and_zero_db_is_exact() {
    let wet = reverberant(0.6);
    let effect = DeReverb { amount: 0.0, gain_db: 6.0, auto_gain: false, ..DeReverb::default() };

    let (out, _) = processed(effect, std::slice::from_ref(&wet), BLOCK);

    let scale = db_to_gain(6.0);
    assert!(out[0].iter().zip(&wet).all(|(y, x)| *y == x * scale));
}

#[test]
fn auto_gain_replaces_the_manual_gain_as_auditions_dimmed_gain_field_shows() {
    let wet = reverberant(0.6);
    let run = |gain_db| {
        processed(DeReverb { amount: 60.0, gain_db, auto_gain: true, ..DeReverb::default() }, std::slice::from_ref(&wet), BLOCK).0
    };

    assert!(run(6.0)[0].iter().zip(&run(0.0)[0]).all(|(a, b)| a.to_bits() == b.to_bits()));
}

#[test]
fn the_reported_latency_is_the_frame_size_at_every_rate_and_ignores_settings() {
    for rate in [22_050, 44_100, 48_000, 96_000] {
        for amount in [0.0, DAD, 100.0] {
            let mut effect = dereverb(amount, DeReverbFocus::High);
            effect.prepare(rate, 2, 0, BLOCK);
            assert_eq!(effect.latency(), dereverb_latency(rate), "{rate} Hz");
        }
    }
    assert_eq!(dereverb_latency(48_000), 2_048);
    assert_eq!(dereverb_latency(44_100), 2_048);
    assert_eq!(dereverb_latency(96_000), 4_096);
}

#[test]
fn the_output_does_not_depend_on_the_block_size() {
    let wet = reverberant(0.6);
    let input = [wet.clone(), wet.iter().map(|v| v * 0.5).collect()];
    let (want, _) = processed(dereverb(DAD, DeReverbFocus::Low), &input, 512);

    for block in [64, 480, 1_000] {
        let (got, _) = processed(dereverb(DAD, DeReverbFocus::Low), &input, block);
        assert_eq!(got, want, "{block}-frame blocks");
    }
}

#[test]
fn both_channels_share_one_mask() {
    let wet = reverberant(0.6);
    let (out, _) = processed(dereverb(100.0, DeReverbFocus::None), &[wet.clone(), wet.iter().map(|v| -v).collect()], BLOCK);

    assert!(out[0].iter().zip(&out[1]).all(|(a, b)| *a == -*b));
}

#[test]
fn clear_returns_to_the_state_after_prepare() {
    let wet = reverberant(1.0);
    let mut effect = dereverb(DAD, DeReverbFocus::Low);
    effect.prepare(RATE, 1, 0, BLOCK);
    let mut block = Planar::new(1, BLOCK);
    let mut run = |effect: &mut DeReverb| {
        let mut out = Vec::new();
        for chunk in wet.chunks(BLOCK) {
            block.set_frames(chunk.len());
            block.channel_mut(0).copy_from_slice(chunk);
            effect.process(0, &mut block);
            out.extend_from_slice(block.channel(0));
        }
        out
    };

    let first = run(&mut effect);
    effect.clear();
    let second = run(&mut effect);

    assert_eq!(first, second);
}

#[test]
fn auto_gain_makes_up_most_of_the_removed_level() {
    let wet = reverberant(1.0);
    let level = |auto_gain| {
        let (out, _) = processed(DeReverb { amount: 100.0, auto_gain, ..DeReverb::default() }, std::slice::from_ref(&wet), BLOCK);
        10.0 * (energy(&out[0], &[(0, wet.len())]) / energy(&wet, &[(0, wet.len())])).log10()
    };

    let (plain, made_up) = (level(false), level(true));

    assert!(plain < -1.0 && made_up.abs() < plain.abs() / 2.0, "auto gain moved the level from {plain} dB to {made_up} dB");
}

#[test]
fn auto_gain_ramps_over_a_hop_and_stops_at_12_db() {
    let mut effect = DeReverb { amount: 100.0, auto_gain: true, ..DeReverb::default() };
    effect.prepare(RATE, 1, 0, BLOCK);
    let engine = effect.engine.as_mut().expect("prepared");
    engine.makeup.heard = 1.0;

    engine.track();
    let halfway = engine.makeup.gain + engine.makeup.step * (engine.hop / 2) as f32;
    let reached = engine.makeup.gain + engine.makeup.step * engine.hop as f32;

    let ceiling = db_to_gain(MAX_MAKEUP_DB);
    assert!((halfway - (1.0 + ceiling) / 2.0).abs() < 1e-3, "halfway {halfway}");
    assert!((reached - ceiling).abs() < 1e-3, "reached {reached}");
}

#[test]
fn focus_weights_shape_the_depth_across_frequency() {
    let at = |focus: DeReverbFocus, hz: f32| focus.weight(hz);

    assert!([100.0, 1_000.0, 8_000.0].iter().all(|hz| at(DeReverbFocus::None, *hz) == 1.0));
    assert_eq!(at(DeReverbFocus::Low, 300.0), 1.0);
    assert!(at(DeReverbFocus::Low, 8_000.0) < at(DeReverbFocus::Low, 2_000.0));
    assert_eq!(at(DeReverbFocus::High, 3_000.0), 1.0);
    assert!(at(DeReverbFocus::High, 125.0) < at(DeReverbFocus::High, 500.0));
    assert!(at(DeReverbFocus::Mid, 1_000.0) > at(DeReverbFocus::Mid, 150.0).max(at(DeReverbFocus::Mid, 6_000.0)));
    assert!(at(DeReverbFocus::InverseMid, 1_000.0) < at(DeReverbFocus::InverseMid, 150.0).min(at(DeReverbFocus::InverseMid, 6_000.0)));
}

#[test]
fn processing_retuning_and_clearing_do_not_allocate() {
    let mut on = EffectSettings::of(EffectKind::DeReverb);
    on.values = vec![DAD, 3.0, 1.0];
    on.choice = 1;
    let mut off = on.clone();
    off.values[0] = 0.0;
    off.choice = 4;
    let mut effect = on.dereverb();
    effect.prepare_live(RATE, 2, BLOCK);
    let mut block = Planar::new(2, BLOCK);
    block.channel_mut(0).iter_mut().enumerate().for_each(|(i, v)| *v = (i as f32 * 0.05).sin());

    let before = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);
    for i in 0..40 {
        effect.retune(if i % 3 == 0 { &off } else { &on }, RATE);
        effect.process(0, &mut block);
    }
    effect.clear();
    let after = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);

    assert_eq!(after, before);
}

struct Room {
    tail_db: f64,
    late_db: f64,
    cut_db: f64,
}

fn room(effect: DeReverb, rt60: f32, dbfs: f64) -> Room {
    room_after_silence(effect, rt60, dbfs, None)
}

fn spliced(before: &[f32], after: &[f32], at: usize) -> Vec<f32> {
    before[..at].iter().copied().chain(std::iter::repeat_n(0.0, SILENT_GAP)).chain(after[at..].iter().copied()).collect()
}

fn room_after_silence(effect: DeReverb, rt60: f32, dbfs: f64, gap: Option<usize>) -> Room {
    let (_, mut syllables) = speech();
    let mut wet = reverberant(rt60);
    let mut noise = pink(wet.len(), dbfs);
    let mut from = 0;
    if let Some(at) = gap {
        (wet, noise, from) = (spliced(&wet, &reverberant_from(rt60, at), at), spliced(&noise, &noise, at), SETTLE);
        syllables.iter_mut().filter(|s| s.start >= at).for_each(|s| (s.start, s.end) = (s.start + SILENT_GAP, s.end + SILENT_GAP));
    }
    let noisy: Vec<f32> = wet.iter().zip(&noise).map(|(x, n)| x + n).collect();
    let inputs: Vec<Vec<f32>> = [&noise, &wet]
        .into_iter()
        .flat_map(|part| [SHADOW, -SHADOW].map(|e| noisy.iter().zip(part).map(|(x, d)| x + e * d).collect()))
        .collect();
    let (out, _) = processed(effect, &inputs, BLOCK);
    let shadow = |pair: &[Vec<f32>]| -> Vec<f32> { pair[0].iter().zip(&pair[1]).map(|(a, b)| (a - b) / (2.0 * SHADOW)).collect() };
    let (noise_out, wet_out) = (shadow(&out[..2]), shadow(&out[2..]));
    let change =
        |after: &[f32], before: &[f32], windows: &[(usize, usize)]| 10.0 * (energy(after, windows) / energy(before, windows)).log10();
    let settled = |windows: Vec<(usize, usize)>| -> Vec<(usize, usize)> { windows.into_iter().filter(|(a, _)| *a >= from).collect() };
    let (tail, late) = (settled(tails(&syllables, wet.len())), settled(decayed(&syllables, wet.len(), rt60)));
    Room { tail_db: change(&noise_out, &noise, &tail), late_db: change(&noise_out, &noise, &late), cut_db: -change(&wet_out, &wet, &tail) }
}

#[test]
fn steady_room_tone_passes_within_1_db_while_the_reverb_over_it_drops_6_db() {
    for rt60 in RT60S {
        for dbfs in ROOM_DBFS {
            let m = room(dereverb(DAD, DeReverbFocus::Low), rt60, dbfs);
            println!(
                "RT60 {rt60} s, room tone {dbfs} dBFS: tail {:.2} dB, decayed {:.2} dB, reverb cut {:.2} dB",
                m.tail_db, m.late_db, m.cut_db
            );

            assert!(m.cut_db >= 6.0, "RT60 {rt60} s, {dbfs} dBFS: the reverb dropped {} dB", m.cut_db);
            assert!(m.late_db.abs() < MAX_ROOM_CHANGE_DB, "RT60 {rt60} s, {dbfs} dBFS: the decayed gaps changed {} dB", m.late_db);
            let most = if (rt60, dbfs) == MASKED_ROOM { MAX_MASKED_ROOM_CHANGE_DB } else { MAX_ROOM_CHANGE_DB };
            if dbfs < -45.0 {
                assert!(m.tail_db.abs() < most, "RT60 {rt60} s, {dbfs} dBFS: the room tone changed {} dB", m.tail_db);
            }
        }
    }
}

#[test]
fn room_tone_after_digital_silence_is_protected_again_within_2_s() {
    let (_, syllables) = speech();
    for (place, at) in [("at the start", 0), ("mid-file", syllables[5].start)] {
        for rt60 in [0.6, 1.0] {
            let m = room_after_silence(dereverb(DAD, DeReverbFocus::Low), rt60, -50.0, Some(at));
            println!(
                "silence {place}, RT60 {rt60} s: tail {:.2} dB, decayed {:.2} dB, reverb cut {:.2} dB",
                m.tail_db, m.late_db, m.cut_db
            );

            assert!(m.tail_db.abs() < MAX_ROOM_CHANGE_DB, "silence {place}, RT60 {rt60} s: the room tone changed {} dB", m.tail_db);
            assert!(m.late_db.abs() < MAX_ROOM_CHANGE_DB, "silence {place}, RT60 {rt60} s: the decayed gaps changed {} dB", m.late_db);
        }
    }
}

struct Seek {
    tone_db: f64,
    cut_db: f64,
}

fn seek_points(syllables: &[Syllable], from: usize, rt60: f32) -> Vec<usize> {
    let tail = (0.1 * f64::from(rt60) * f64::from(RATE)) as usize;
    syllables
        .windows(2)
        .filter(|pair| pair[0].start > from)
        .flat_map(|pair| {
            let (s, next) = (pair[0], pair[1]);
            let gap = (next.start - s.end > RATE as usize / 5).then_some(next.start - RATE as usize / 10);
            [Some((s.start + s.end) / 2), Some(s.end + tail), gap].into_iter().flatten()
        })
        .collect()
}

fn seeks<R: FnMut(Range<usize>) -> Vec<Vec<f32>>>(rt60: f32, dbfs: f64, runner: impl FnOnce(Vec<Vec<f32>>) -> R) -> Vec<(Seek, Seek)> {
    let (_, once) = speech();
    let first = reverberant(rt60);
    let len = first.len();
    let wet: Vec<f32> = first.iter().chain(&first).copied().collect();
    let later = once.iter().map(|s| Syllable { start: s.start + len, end: s.end + len, ..*s });
    let syllables: Vec<Syllable> = once.iter().copied().chain(later).collect();
    let noise = pink(wet.len(), dbfs);
    let noisy: Vec<f32> = wet.iter().zip(&noise).map(|(x, n)| x + n).collect();
    let inputs: Vec<Vec<f32>> = [&noise, &wet]
        .into_iter()
        .flat_map(|part| [SHADOW, -SHADOW].map(|e| noisy.iter().zip(part).map(|(x, d)| x + e * d).collect()))
        .collect();
    let shadow = |pair: &[Vec<f32>]| -> Vec<f32> { pair[0].iter().zip(&pair[1]).map(|(a, b)| (a - b) / (2.0 * SHADOW)).collect() };
    let change =
        |after: &[f32], before: &[f32], window: (usize, usize)| 10.0 * (energy(after, &[window]) / energy(before, &[window])).log10();
    let measured = |out: &[Vec<f32>], from: usize, at: usize, window: (usize, usize)| {
        let (noise_out, wet_out) = (shadow(&out[..2]), shadow(&out[2..]));
        Seek { tone_db: change(&noise_out[from..], &noise[at..], window), cut_db: -change(&wet_out[from..], &wet[at..], window) }
    };
    let mut run = runner(inputs);
    let whole = run(0..wet.len());
    seek_points(&syllables, len + RATE as usize, rt60)
        .into_iter()
        .map(|at| {
            let (a, b) =
                tails(&syllables, wet.len()).into_iter().find(|(a, b)| *b > (*a).max(at) + ANALYSIS).expect("a gap after the seek");
            let window = (a.max(at) - at, b - at);
            let out = run(at..(at + SEEK_FEED).min(wet.len()));
            (measured(&whole, at, at, window), measured(&out, 0, at, window))
        })
        .collect()
}

fn seek_mismatches<R: FnMut(Range<usize>) -> Vec<Vec<f32>>>(runner: impl Fn(Vec<Vec<f32>>) -> R) -> Vec<String> {
    let mut mismatches = Vec::new();
    for rt60 in [0.6, 1.0] {
        for dbfs in ROOM_DBFS {
            let seeks = seeks(rt60, dbfs, &runner);
            let count = seeks.len() as f64;
            let tone: Vec<f64> = seeks.iter().map(|(whole, seeked)| seeked.tone_db - whole.tone_db).collect();
            let deficit: Vec<f64> = seeks.iter().map(|(whole, seeked)| (whole.cut_db - seeked.cut_db).max(0.0)).collect();
            let mean_tone = tone.iter().map(|d| d.abs()).sum::<f64>() / count;
            let worst_loss = tone.iter().map(|d| -d).fold(f64::MIN, f64::max);
            let mean_deficit = deficit.iter().sum::<f64>() / count;
            let worst_deficit = deficit.iter().copied().fold(0.0, f64::max);
            println!(
                "RT60 {rt60} s, room tone {dbfs} dBFS, {count} seeks: room tone mean |change| {mean_tone:.2} dB, worst loss {worst_loss:.2} dB; reverb cut mean deficit {mean_deficit:.2} dB, worst {worst_deficit:.2} dB"
            );

            if mean_tone >= MAX_SEEK_ROOM_CHANGE_DB {
                mismatches.push(format!("RT60 {rt60} s, {dbfs} dBFS: the room tone changed {mean_tone} dB on average"));
            }
            if worst_loss >= MAX_SEEK_ROOM_LOSS_DB {
                mismatches.push(format!("RT60 {rt60} s, {dbfs} dBFS: the room tone lost {worst_loss} dB"));
            }
            if mean_deficit >= MAX_SEEK_CUT_LOSS_DB {
                mismatches.push(format!("RT60 {rt60} s, {dbfs} dBFS: the reverb cut fell {mean_deficit} dB short on average"));
            }
        }
    }
    mismatches
}

#[test]
fn room_tone_and_reverb_cut_after_a_seek_with_its_pre_roll_match_unseeked_playback_in_the_first_gap() {
    let mismatches = seek_mismatches(|inputs| {
        move |range| {
            let from = range.start.saturating_sub(dereverb_preroll(RATE) as usize);
            let fed: Vec<Vec<f32>> = inputs.iter().map(|v| v[from..range.end].to_vec()).collect();
            let (out, _) = processed(dereverb(DAD, DeReverbFocus::Low), &fed, BLOCK);
            out.into_iter().map(|o| o[range.start - from..].to_vec()).collect()
        }
    });

    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

fn session_of(channels: Vec<Vec<f32>>) -> Session {
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, channels)))), "a")
}

fn applied(session: &Session, range: Range<usize>) -> Vec<Vec<f32>> {
    let span = Span::between(range.start as u64, range.end as u64);
    let (out, _) = apply(session, span, &mut dereverb(DAD, DeReverbFocus::Low)).expect("the apply");
    let channels = out.channels;
    let mut interleaved = vec![0.0; range.len() * channels];
    render_all(&out, span.start, &mut interleaved, channels);
    (0..channels).map(|c| interleaved.iter().skip(c).step_by(channels).copied().collect()).collect()
}

#[test]
fn room_tone_and_reverb_cut_in_a_selection_applied_with_its_pre_roll_match_the_whole_file_in_the_first_gap() {
    let mismatches = seek_mismatches(|inputs| {
        let session = session_of(inputs);
        move |range| applied(&session, range)
    });

    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_selection_up_to_3_s_into_the_file_pre_rolls_from_the_start_and_matches_the_whole_file_bit_for_bit() {
    let mut wet = reverberant(0.6);
    wet.truncate(4 * RATE as usize);
    let session = session_of(vec![wet]);
    let len = session.frames() as usize;
    let whole = applied(&session, 0..len).remove(0);
    for start in [RATE as usize / 2, 5 * RATE as usize / 2, dereverb_preroll(RATE) as usize] {
        let part = applied(&session, start..len).remove(0);

        assert!(part.iter().zip(&whole[start..]).all(|(a, b)| a.to_bits() == b.to_bits()), "selection from {start}");
    }
}

struct Gaps {
    tone_db: Vec<f64>,
    cut_db: Vec<f64>,
}

struct Seeked {
    place: &'static str,
    continuous: Gaps,
    seeked: Gaps,
    whole_first_gap: bool,
}

fn room_after_cold_seeks(rt60: f32, dbfs: f64) -> Vec<Seeked> {
    let (_, syllables) = speech();
    let wet = reverberant(rt60);
    let noise = pink(wet.len(), dbfs);
    let noisy: Vec<f32> = wet.iter().zip(&noise).map(|(x, n)| x + n).collect();
    let inputs: Vec<Vec<f32>> = [&noise, &wet]
        .into_iter()
        .flat_map(|part| [SHADOW, -SHADOW].map(|e| noisy.iter().zip(part).map(|(x, d)| x + e * d).collect()))
        .collect();
    let shadow = |pair: &[Vec<f32>]| -> Vec<f32> { pair[0].iter().zip(&pair[1]).map(|(a, b)| (a - b) / (2.0 * SHADOW)).collect() };
    let change =
        |after: &[f32], before: &[f32], window: (usize, usize)| 10.0 * (energy(after, &[window]) / energy(before, &[window])).log10();
    let (whole, _) = processed(dereverb(DAD, DeReverbFocus::Low), &inputs, BLOCK);
    cold_seek_points(rt60)
        .into_iter()
        .map(|(place, at)| {
            let after: Vec<(usize, usize)> =
                tails(&syllables, wet.len()).into_iter().filter(|(a, b)| *b > (*a).max(at) + ANALYSIS).collect();
            let gaps: Vec<(usize, usize)> = after.iter().map(|&(a, b)| (a.max(at) - at, b - at)).collect();
            let measured = |out: &[Vec<f32>], from: usize| {
                let (noise_out, wet_out) = (shadow(&out[..2]), shadow(&out[2..]));
                Gaps {
                    tone_db: gaps.iter().map(|&w| change(&noise_out[from..], &noise[at..], w)).collect(),
                    cut_db: gaps.iter().map(|&w| -change(&wet_out[from..], &wet[at..], w)).collect(),
                }
            };
            let late: Vec<Vec<f32>> = inputs.iter().map(|v| v[at..].to_vec()).collect();
            let (out, _) = processed(dereverb(DAD, DeReverbFocus::Low), &late, BLOCK);
            Seeked { place, continuous: measured(&whole, at), seeked: measured(&out, 0), whole_first_gap: after[0].0 >= at }
        })
        .collect()
}

fn cold_seek_points(rt60: f32) -> [(&'static str, usize); 3] {
    let (_, syllables) = speech();
    let s = syllables.iter().skip(4).find(|s| s.voiced).expect("a voiced syllable");
    let next = syllables.iter().find(|n| n.start > s.end).expect("a next syllable");
    let tail = s.end + (0.1 * f64::from(rt60) * f64::from(RATE)) as usize;
    [("mid-vowel", (s.start + s.end) / 2), ("mid-tail", tail), ("in a gap", next.start - RATE as usize / 10)]
}

#[test]
fn room_tone_after_a_cold_start_mid_file_stays_within_2_db_of_unseeked_playback_from_the_first_gap() {
    let show = |v: &[f64]| v.iter().map(|d| format!("{d:.2}")).collect::<Vec<_>>().join(" ");
    let mut pumped = Vec::new();
    for rt60 in [0.6, 1.0] {
        for dbfs in ROOM_DBFS {
            for Seeked { place, continuous, seeked, whole_first_gap } in room_after_cold_seeks(rt60, dbfs) {
                println!(
                    "seek {place}, RT60 {rt60} s, {dbfs} dBFS: room tone {} dB (unseeked {} dB), reverb cut {} dB (unseeked {} dB)",
                    show(&seeked.tone_db),
                    show(&continuous.tone_db),
                    show(&seeked.cut_db),
                    show(&continuous.cut_db)
                );

                for n in 0..seeked.tone_db.len() {
                    let (tone, unseeked) = (seeked.tone_db[n], continuous.tone_db[n]);
                    if unseeked - tone >= MAX_COLD_SEEK_ROOM_LOSS_DB {
                        pumped.push(format!("seek {place}, RT60 {rt60} s, {dbfs} dBFS, gap {n}: the room tone changed {tone:.2} dB against {unseeked:.2} dB unseeked"));
                    }
                }
                let (cut, unseeked) = (seeked.cut_db[0], continuous.cut_db[0]);
                if whole_first_gap && unseeked - cut >= MAX_COLD_SEEK_CUT_LOSS_DB {
                    pumped.push(format!(
                        "seek {place}, RT60 {rt60} s, {dbfs} dBFS, gap 0: the reverb dropped {cut:.2} dB against {unseeked:.2} dB unseeked"
                    ));
                }
            }
        }
    }

    assert!(pumped.is_empty(), "{}", pumped.join("\n"));
}

fn live_settings(amount: f32, gain_db: f32, auto_gain: bool) -> EffectSettings {
    let mut s = EffectSettings::of(EffectKind::DeReverb);
    s.values = vec![amount, gain_db, if auto_gain { 1.0 } else { 0.0 }];
    s
}

struct Played {
    out: Vec<f32>,
    settled: bool,
}

fn played(input: &[f32], from: &EffectSettings, to: &EffectSettings, at: Option<usize>) -> Played {
    let mut effect = from.dereverb();
    effect.prepare_live(RATE, 1, LIVE_BLOCK);
    let latency = effect.latency() as usize;
    let mut block = Planar::new(1, LIVE_BLOCK);
    let (mut out, mut settled) = (Vec::new(), false);
    for (n, chunk) in input.chunks(LIVE_BLOCK).enumerate() {
        if Some(n * LIVE_BLOCK) == at {
            effect.retune(to, RATE);
        }
        block.set_frames(chunk.len());
        block.channel_mut(0).copy_from_slice(chunk);
        effect.process(0, &mut block);
        out.extend_from_slice(block.channel(0));
        if Some((n + 1) * LIVE_BLOCK) == at.map(|at| at + CHANGE_WINDOW) {
            let engine = effect.engine.as_ref().expect("prepared");
            settled = [engine.wet, engine.gain, engine.auto].iter().all(|g| g.left == 0 && g.value == g.target);
        }
    }
    Played { out: out.split_off(latency), settled }
}

fn largest_jump(v: &[f32]) -> f32 {
    v.windows(2).fold(0.0, |a, w| a.max((w[1] - w[0]).abs()))
}

fn largest_excess_jump(v: &[f32], still: [&[f32]; 2]) -> f32 {
    let jump = |v: &[f32], n: usize| (v[n] - v[n - 1]).abs();
    (1..v.len()).map(|n| jump(v, n) - CLICK_MARGIN * jump(still[0], n).max(jump(still[1], n))).fold(f32::MIN, f32::max)
}

fn loudest_boundary(input: &[f32], from: usize, to: usize) -> usize {
    let latency = dereverb_latency(RATE) as usize;
    ((from + latency).div_ceil(LIVE_BLOCK) * LIVE_BLOCK..to + latency)
        .step_by(LIVE_BLOCK)
        .max_by(|a, b| input[a - latency].abs().total_cmp(&input[b - latency].abs()))
        .expect("a block boundary")
}

#[test]
fn live_steps_in_amount_gain_and_auto_gain_ramp_without_a_click() {
    let (_, syllables) = speech();
    let wet = reverberant(0.6);
    let latency = dereverb_latency(RATE) as usize;
    let loud = syllables.iter().filter(|s| s.voiced).nth(4).expect("a voiced syllable");
    let in_vowel = loudest_boundary(&wet, loud.start + CHANGE_WINDOW, loud.end - CHANGE_WINDOW);
    let in_tail = loudest_boundary(&wet, loud.end + CHANGE_WINDOW / 2, loud.end + 3 * CHANGE_WINDOW);
    let steps = [
        ("Amount 100 to 0", live_settings(100.0, 0.0, false), live_settings(0.0, 0.0, false), in_tail),
        ("Amount 0 to 100", live_settings(0.0, 0.0, false), live_settings(100.0, 0.0, false), in_tail),
        ("Gain 0 to +12 dB", live_settings(100.0, 0.0, false), live_settings(100.0, 12.0, false), in_vowel),
        ("Auto Gain off to on", live_settings(100.0, 0.0, false), live_settings(100.0, 0.0, true), in_vowel),
    ];
    for (name, from, to, at) in steps {
        let window = at - latency - CHANGE_WINDOW..at - latency + CHANGE_WINDOW;
        let still = |s: &EffectSettings| played(&wet, s, s, None).out[window.clone()].to_vec();
        let (before, after) = (still(&from), still(&to));

        let run = played(&wet, &from, &to, Some(at));

        let changed = &run.out[window.clone()];
        let (jump, allowed) = (largest_jump(changed), CLICK_MARGIN * largest_jump(&before).max(largest_jump(&after)));
        let excess = largest_excess_jump(changed, [&before, &after]);
        assert!(jump <= allowed, "{name}: a {jump} jump against {allowed} allowed");
        assert!(excess <= CLICK_TOLERANCE, "{name}: a jump {excess} past what either steady setting makes at that sample");
        assert!(run.settled, "{name}: the ramp ran past 50 ms");
    }
}

#[test]
fn zero_amount_is_bit_exact_once_a_live_ramp_finishes() {
    let wet = reverberant(0.6);
    let latency = dereverb_latency(RATE) as usize;
    let at = 4 * RATE as usize / LIVE_BLOCK * LIVE_BLOCK;

    let run = played(&wet, &live_settings(100.0, 0.0, true), &live_settings(0.0, 0.0, true), Some(at));

    let after = at - latency + CHANGE_WINDOW;
    assert!(run.out[after..].iter().zip(&wet[after..]).all(|(y, x)| y.to_bits() == x.to_bits()));
}
