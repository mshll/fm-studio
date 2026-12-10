use super::*;
use crate::effects::apply;
use crate::{AudioData, EffectKind, Peaks, Session, Span, gain_to_db, render_all};
use std::f64::consts::TAU;
use std::sync::Arc;

const RATE: u32 = 48_000;
const BLOCK: usize = 1_000;
const FLAT_TOLERANCE_DB: f64 = 0.01;
const XOVER_TOLERANCE_DB: f64 = 0.3;
const XOVER_300_HZ_TOLERANCE_DB: f64 = 0.35;
const PEAK_TOLERANCE_DB: f32 = 0.01;
const B1_TOLERANCE_DB: f64 = 0.4;
const DAD_TONE_TOLERANCES_DB: [f64; 4] = [0.3, 0.3, 0.3, 0.35];
const PINK_TOLERANCE_DB: f64 = 0.3;
const LIMITER_LOOKAHEAD_FRAMES: u64 = 194;
const STEP_LOW_DB: f32 = -40.5;
const STEP_HIGH_DB: f32 = -10.5;
const ATTACK_2_MS_TOLERANCE_DB: f32 = 4.0;
const ATTACK_10_MS_TOLERANCE_DB: f32 = 1.0;
const ATTACK_50_MS_TOLERANCE_DB: f32 = 2.0;
const ATTACK_500_MS_TOLERANCE_DB: f32 = 0.7;
const RELEASE_TOLERANCE_DB: f32 = 0.6;
const STATIC_TOLERANCE_DB: f32 = 0.2;
const LIMITER_RELEASE_TOLERANCE_DB: f32 = 0.2;
const LIMITER_SLOW_RELEASE_TOLERANCE_DB: f32 = 0.35;
const XOVER_HIGH_RMS_TOLERANCE_DB: f64 = 0.5;
const XOVER_HIGH_MAX_TOLERANCE_DB: f64 = 1.5;
const FHD_PREROLL: u64 = 106_146;
const TONES: [f32; 4] = [60.0, 600.0, 5_000.0, 15_000.0];

type Points = &'static [(f32, f32)];

fn inert() -> Multiband {
    let mut m = Multiband::default();
    m.bands.iter_mut().for_each(|b| b.ratio = 1.0);
    m
}

fn isolated(threshold_db: f32, ratio: f32, gain_db: f32) -> Multiband {
    let d = Multiband::default();
    let mut bands = d.bands;
    bands[1] = MultibandBand { threshold_db, ratio, attack_ms: 0.0, release_ms: 50_000.0, gain_db, ..bands[1] };
    Multiband::new([20.0, 20_000.0, 21_000.0], bands, d.output_db, d.limiter)
}

fn rendered(mut m: Multiband, rate: u32, input: [&[f32]; 2]) -> [Vec<f32>; 2] {
    let frames = input[0].len();
    m.prepare(rate, 2, frames as u64, BLOCK);
    let latency = m.latency() as usize;
    let mut out = [Vec::new(), Vec::new()];
    let mut block = Planar::new(2, BLOCK);
    let mut at = 0;
    while at < frames + latency {
        let n = (frames + latency - at).min(BLOCK);
        block.set_frames(n);
        for (c, samples) in input.iter().enumerate() {
            for (i, v) in block.channel_mut(c).iter_mut().enumerate() {
                *v = samples.get(at + i).copied().unwrap_or(0.0);
            }
        }
        m.process(0, &mut block);
        for (c, o) in out.iter_mut().enumerate() {
            o.extend_from_slice(block.channel(c));
        }
        at += n;
    }
    out.map(|o| o[latency..].to_vec())
}

fn mono(m: Multiband, rate: u32, input: &[f32]) -> Vec<f32> {
    let [left, _] = rendered(m, rate, [input, input]);
    left
}

fn impulse(amplitude: f32, frames: usize) -> Vec<f32> {
    let mut v = vec![0.0; frames];
    v[0] = amplitude;
    v
}

fn response_db(output: &[f32], amplitude: f32, rate: u32, hz: f64) -> f64 {
    let w = TAU * hz / f64::from(rate);
    let (re, im) = output.iter().enumerate().fold((0.0, 0.0), |(re, im), (n, v)| {
        let (s, c) = (w * n as f64).sin_cos();
        (re + f64::from(*v) * c, im - f64::from(*v) * s)
    });
    20.0 * (re.hypot(im) / f64::from(amplitude)).log10()
}

fn sine(hz: f32, levels_db: &[f32], frames_each: usize) -> Vec<f32> {
    (0..levels_db.len() * frames_each)
        .map(|i| db_to_gain(levels_db[i / frames_each]) * (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin())
        .collect()
}

fn peak_db(samples: &[f32]) -> f32 {
    gain_to_db(samples.iter().fold(0.0, |m, v| m.max(v.abs())))
}

fn settled_peaks_db(output: &[f32], steps: usize, frames_each: usize) -> Vec<f32> {
    (0..steps).map(|k| peak_db(&output[k * frames_each + frames_each / 2..(k + 1) * frames_each])).collect()
}

fn max_error(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

fn fhd() -> EffectSettings {
    let mut s = EffectSettings::of(EffectKind::Multiband);
    s.values = vec![
        0.0, 120.0, 2_000.0, 10_000.0, -22.0, 2.3, 2.0, 100.0, 0.0, -22.0, 2.6, 3.0, 100.0, 0.0, -22.0, 2.6, 2.5, 100.0, 0.0, -30.0, 3.0,
        3.0, 100.0, 0.0, -6.0, -1.0, 2.0, 500.0, 1.0,
    ];
    s
}

#[test]
fn the_default_settings_are_auditions_defaults_and_map_back_to_the_effect() {
    let s = EffectSettings::of(EffectKind::Multiband);
    let band = [0.0, 2.0, 10.0, 100.0, 0.0];
    let want = [&[0.0, 120.0, 2_000.0, 10_000.0][..], &band, &band, &band, &band, &[0.0, 0.0, 4.0, 500.0, 0.0]].concat();

    let m = s.multiband();

    assert_eq!(s.values, want);
    assert_eq!(s.bands_on, [true, true, true, true, false, false, false, false, true]);
    let d = Multiband::default();
    assert_eq!((m.crossovers_hz, m.bands, m.output_db, m.limiter), (d.crossovers_hz, d.bands, d.output_db, d.limiter));
}

#[test]
fn the_settings_layout_fills_every_band_and_the_limiter() {
    let mut s = fhd();
    s.values[0] = 4.5;
    s.bands_on[2] = false;
    s.bands_on[7] = true;
    s.bands_on[8] = false;

    let m = s.multiband();

    assert_eq!((m.output_db, m.crossovers_hz), (4.5, [120.0, 2_000.0, 10_000.0]));
    assert_eq!(
        m.bands[3],
        MultibandBand { on: true, solo: true, threshold_db: -30.0, ratio: 3.0, attack_ms: 3.0, release_ms: 100.0, gain_db: 0.0 }
    );
    assert!(!m.bands[2].on && !m.bands[2].solo);
    assert_eq!(
        m.limiter,
        MultibandLimiter { on: false, threshold_db: -6.0, margin_db: -1.0, attack_ms: 2.0, release_ms: 500.0, brickwall: true }
    );
}

#[test]
fn unity_bands_sum_to_a_flat_response_at_every_rate() {
    let mut off = Multiband::default();
    off.limiter.on = false;
    let mut worst: f64 = 0.0;
    for rate in [44_100, 48_000, 96_000] {
        for m in [Multiband::default(), off.clone()] {
            let output = mono(m, rate, &impulse(0.5, 1 << 15));
            for k in 0..=60 {
                let hz = 20.0 * 1_000f64.powf(f64::from(k) / 60.0);
                let db = response_db(&output, 0.5, rate, hz);
                worst = worst.max(db.abs());
                assert!(db.abs() <= FLAT_TOLERANCE_DB, "{rate} Hz, {hz:.0} Hz: {db:.4} dB, want 0 within {FLAT_TOLERANCE_DB} dB");
            }
        }
    }
    println!("max flat ripple {worst:e} dB");
}

#[test]
fn a_band_boost_follows_auditions_crossover_shape() {
    let mut m = Multiband::default();
    m.bands[1].gain_db = 12.0;
    let audition = [
        (60.0, 1.55, XOVER_TOLERANCE_DB),
        (90.0, 4.69, XOVER_TOLERANCE_DB),
        (120.0, 7.93, XOVER_TOLERANCE_DB),
        (160.0, 10.35, XOVER_TOLERANCE_DB),
        (300.0, 12.15, XOVER_300_HZ_TOLERANCE_DB),
        (600.0, 11.96, XOVER_TOLERANCE_DB),
        (1_000.0, 11.61, XOVER_TOLERANCE_DB),
        (1_500.0, 10.26, XOVER_TOLERANCE_DB),
        (2_000.0, 7.85, XOVER_TOLERANCE_DB),
        (2_700.0, 4.50, XOVER_TOLERANCE_DB),
    ];

    let output = mono(m, RATE, &impulse(0.05, 1 << 15));

    for (hz, want, tolerance) in audition {
        let got = response_db(&output, 0.05, RATE, hz);
        println!("{hz} Hz: got {got:.2} dB, Audition {want:.2} dB");
        assert!((got - want).abs() <= tolerance, "{hz} Hz: got {got:.2} dB, want {want:.2} dB within {tolerance} dB");
    }
}

#[test]
fn the_limiter_raises_by_margin_minus_threshold_and_holds_peaks_at_the_margin() {
    let mut m = inert();
    (m.limiter.threshold_db, m.limiter.margin_db) = (-6.0, -1.0);
    let levels = [-20.0, -14.0, -10.0, -8.0, -6.0, -5.0, -4.0, -2.0, 0.0];
    let step = RATE as usize / 2;

    let output = mono(m.clone(), RATE, &sine(100.0, &levels, step));
    let single = mono(m, RATE, &sine(100.0, &[-3.0], step));

    for (level, got) in levels.iter().zip(settled_peaks_db(&output, levels.len(), step)) {
        let want = (level + 5.0).min(-1.0);
        assert!(
            (got - want).abs() <= PEAK_TOLERANCE_DB,
            "{level} dBFS in: got {got:.3} dB, want {want:.2} dB within {PEAK_TOLERANCE_DB} dB"
        );
    }
    let got = settled_peaks_db(&single, 1, step)[0];
    assert!((got + 1.0).abs() <= PEAK_TOLERANCE_DB, "-3 dBFS in: got {got:.3} dB, want -1.00 dB within {PEAK_TOLERANCE_DB} dB");
}

#[test]
fn a_limiter_at_zero_threshold_and_margin_is_unity_below_full_scale() {
    let levels = [-30.0, -20.0, -10.0, -6.0, -3.0, -1.0, -0.5];
    let step = RATE as usize / 2;

    let output = mono(inert(), RATE, &sine(100.0, &levels, step));

    for (level, got) in levels.iter().zip(settled_peaks_db(&output, levels.len(), step)) {
        assert!((got - level).abs() <= PEAK_TOLERANCE_DB, "{level} dBFS in: got {got:.3} dB within {PEAK_TOLERANCE_DB} dB");
    }
}

#[test]
fn output_gain_comes_before_the_limiter() {
    let mut m = inert();
    m.output_db = 6.0;
    let levels = [-12.0, -3.0];
    let step = RATE as usize / 2;

    let output = mono(m, RATE, &sine(100.0, &levels, step));

    for (level, (got, want)) in levels.iter().zip(settled_peaks_db(&output, 2, step).into_iter().zip([-6.0, 0.0])) {
        assert!(
            (got - want).abs() <= PEAK_TOLERANCE_DB,
            "{level} dBFS in: got {got:.3} dB, want {want:.2} dB within {PEAK_TOLERANCE_DB} dB"
        );
    }
}

#[test]
fn a_bypassed_limiter_neither_raises_nor_limits() {
    let mut m = inert();
    m.limiter = MultibandLimiter { on: false, threshold_db: -6.0, margin_db: -1.0, ..m.limiter };
    let levels = [-12.0, -0.5];
    let step = RATE as usize / 2;

    let output = mono(m, RATE, &sine(100.0, &levels, step));

    for (level, got) in levels.iter().zip(settled_peaks_db(&output, 2, step)) {
        assert!((got - level).abs() <= PEAK_TOLERANCE_DB, "{level} dBFS in: got {got:.3} dB within {PEAK_TOLERANCE_DB} dB");
    }
}

#[test]
fn crossovers_are_sorted_and_clamped_to_the_audible_range() {
    let input: Vec<f32> = sine(90.0, &[-12.0], 4_800).iter().zip(sine(7_000.0, &[-12.0], 4_800)).map(|(a, b)| a + b).collect();
    let with = |crossovers_hz: [f32; 3], rate: u32| {
        let d = Multiband::default();
        let mut bands = d.bands;
        (bands[1].gain_db, bands[3].gain_db) = (9.0, -9.0);
        mono(Multiband::new(crossovers_hz, bands, d.output_db, d.limiter), rate, &input)
    };

    assert_eq!(with([10_000.0, 120.0, 2_000.0], RATE), with([120.0, 2_000.0, 10_000.0], RATE));
    assert_eq!(with([5.0, 2_000.0, 30_000.0], 44_100), with([20.0, 2_000.0, 19_845.0], 44_100));
}

fn tones(level_db: f32, frames: usize) -> Vec<f32> {
    let amplitude = db_to_gain(level_db);
    (0..frames).map(|i| TONES.iter().map(|hz| amplitude * (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin()).sum()).collect()
}

fn tone_db(samples: &[f32], hz: f32) -> f64 {
    let w = TAU * f64::from(hz) / f64::from(RATE);
    let (re, im) = samples.iter().enumerate().fold((0.0, 0.0), |(re, im), (n, v)| {
        let (s, c) = (w * n as f64).sin_cos();
        (re + f64::from(*v) * c, im - f64::from(*v) * s)
    });
    20.0 * (2.0 * re.hypot(im) / samples.len() as f64).log10()
}

fn tone_gains_db(m: &Multiband, level_db: f32) -> [f64; 4] {
    let (settle, frames) = (RATE as usize / 5, RATE as usize * 2 / 5);
    let input = tones(level_db, frames);
    let output = mono(m.clone(), RATE, &input);
    TONES.map(|hz| tone_db(&output[settle..], hz) - tone_db(&input[settle..], hz))
}

fn rms_db(samples: &[f32]) -> f64 {
    10.0 * (samples.iter().map(|v| f64::from(v * v)).sum::<f64>() / samples.len() as f64).log10()
}

fn pink(rms_db: f32, frames: usize) -> Vec<f32> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut b = [0.0f32; 3];
    let mut uniform = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    };
    let raw: Vec<f32> = (0..frames)
        .map(|_| {
            let white = (-2.0 * uniform().ln()).sqrt() * (std::f32::consts::TAU * uniform()).cos();
            b = [0.99765 * b[0] + white * 0.099_046, 0.963 * b[1] + white * 0.296_516_4, 0.57 * b[2] + white * 1.052_691_3];
            b.iter().sum::<f32>() + white * 0.1848
        })
        .collect();
    let scale = db_to_gain(rms_db) / 10f64.powf(self::rms_db(&raw) / 20.0) as f32;
    raw.iter().map(|v| v * scale).collect()
}

#[test]
fn a_low_band_at_minus_40_and_4_to_1_compresses_its_tone_like_audition() {
    let mut s = EffectSettings::of(EffectKind::Multiband);
    for (b, (threshold_db, ratio, attack_ms)) in
        [(-40.0, 4.0, 2.0), (0.0, 2.6, 3.0), (0.0, 2.6, 2.5), (0.0, 3.0, 3.0)].into_iter().enumerate()
    {
        s.values[4 + 5 * b..4 + 5 * b + 3].copy_from_slice(&[threshold_db, ratio, attack_ms]);
    }
    let m = s.multiband();
    let audition = [(-38.0, -0.85), (-34.0, -3.37), (-30.0, -5.84), (-26.0, -8.21), (-22.0, -10.48), (-18.0, -12.67), (-14.0, -14.59)];

    for (level, want) in audition {
        let got = tone_gains_db(&m, level)[0];
        println!("{level} dBFS @60: got {got:+.2} dB, Audition {want:+.2} dB");
        assert!(
            (got - want).abs() <= B1_TOLERANCE_DB,
            "{level} dBFS @60 Hz: got {got:+.2} dB, want {want:+.2} dB within {B1_TOLERANCE_DB} dB"
        );
    }
}

#[test]
fn dads_preset_compresses_four_tones_like_audition() {
    let m = fhd().multiband();
    let audition = [
        (-26.0, [5.00, 5.00, 4.92, 2.66]),
        (-22.0, [4.98, 4.73, 4.73, 0.20]),
        (-18.0, [3.24, 2.50, 2.33, -2.43]),
        (-14.0, [1.13, 0.14, -0.11, -5.06]),
    ];

    for (level, want) in audition {
        let got = tone_gains_db(&m, level);
        for ((hz, got), (want, tolerance)) in TONES.iter().zip(got).zip(want.into_iter().zip(DAD_TONE_TOLERANCES_DB)) {
            println!("{level} dBFS @{hz}: got {got:+.2} dB, Audition {want:+.2} dB");
            assert!((got - want).abs() <= tolerance, "{level} dBFS @{hz} Hz: got {got:+.2} dB, want {want:+.2} dB within {tolerance} dB");
        }
    }
}

#[test]
fn dads_preset_changes_pink_noise_loudness_like_audition() {
    let (settle, frames) = (RATE as usize, RATE as usize * 4);
    for (level, want) in [(-20.0, 2.93), (-10.0, -2.11)] {
        let input = pink(level, frames);

        let output = mono(fhd().multiband(), RATE, &input);

        let got = rms_db(&output[settle..]) - rms_db(&input[settle..]);
        println!("pink at {level} dBFS RMS: got {got:+.2} dB, Audition {want:+.2} dB");
        assert!(
            (got - want).abs() <= PINK_TOLERANCE_DB,
            "pink at {level} dBFS RMS: got {got:+.2} dB, want {want:+.2} dB within {PINK_TOLERANCE_DB} dB"
        );
    }
}

#[test]
fn a_bypassed_band_passes_at_unity_while_its_settings_would_compress() {
    let input = sine(600.0, &[-6.0], RATE as usize / 4);
    let mut heavy = Multiband::default();
    heavy.bands[1] = MultibandBand { threshold_db: -40.0, ratio: 10.0, gain_db: 6.0, ..heavy.bands[1] };
    let mut bypassed = heavy.clone();
    bypassed.bands[1].on = false;

    let unity = mono(Multiband::default(), RATE, &input);

    assert_eq!(mono(bypassed, RATE, &input), unity);
    assert!(max_error(&mono(heavy, RATE, &input), &unity) > 0.1);
}

#[test]
fn soloed_bands_alone_reach_the_output() {
    let (low, high) = (sine(80.0, &[-12.0], 9_600), sine(5_000.0, &[-12.0], 9_600));
    let input: Vec<f32> = low.iter().zip(&high).map(|(a, b)| a + b).collect();
    let solo = |bands: &[usize], input: &[f32]| {
        let mut m = Multiband::default();
        bands.iter().for_each(|&b| m.bands[b].solo = true);
        mono(m, RATE, input)
    };

    let all = solo(&[], &input);
    let parts: Vec<Vec<f32>> = (0..BANDS).map(|b| solo(&[b], &input)).collect();

    let sum: Vec<f32> = (0..input.len()).map(|i| parts.iter().map(|p| p[i]).sum()).collect();
    assert!(max_error(&sum, &all) <= 1e-6, "{}", max_error(&sum, &all));
    assert_eq!(solo(&[0, 1, 2, 3], &input), all);
    assert!(peak_db(&solo(&[0], &high)[4_800..]) < -80.0);
}

#[test]
fn a_loud_channel_sets_the_gain_of_a_quiet_one() {
    let s = sine(1_000.0, &[0.0], RATE as usize / 4);
    let (left, right): (Vec<f32>, Vec<f32>) = s.iter().map(|v| (0.5 * v, 0.01 * v)).unzip();
    let m = isolated(-20.0, 4.0, 0.0);

    let [l, r] = rendered(m.clone(), RATE, [&left, &right]);

    let scaled: Vec<f32> = l.iter().map(|v| v * 0.02).collect();
    assert!(max_error(&r, &scaled) <= 1e-7, "{}", max_error(&r, &scaled));
    let alone = mono(m, RATE, &right);
    assert!(peak_db(&r[RATE as usize / 8..]) < peak_db(&alone[RATE as usize / 8..]) - 9.0);
}

#[test]
fn the_latency_never_moves_when_bands_solos_or_the_limiter_toggle() {
    let mut live = fhd().multiband();
    live.prepare_live(RATE, 2, BLOCK);
    let want = multiband_latency(RATE);
    for mask in 0..1u32 << 9 {
        let mut s = fhd();
        s.bands_on = std::array::from_fn(|i| mask & (1 << i) != 0);
        let mut offline = s.multiband();
        offline.prepare(RATE, 2, 0, BLOCK);
        live.retune(&s, RATE);
        assert_eq!((offline.latency(), live.latency()), (want, want), "{:?}", s.bands_on);
    }
    assert_eq!(want, LIMITER_LOOKAHEAD_FRAMES);
}

#[test]
fn non_finite_input_is_heard_as_silence_and_the_state_recovers() {
    let mut input = sine(300.0, &[-3.0], RATE as usize / 4);
    let mut zeroed = input.clone();
    for (i, bad) in [(1_000, f32::NAN), (1_001, f32::INFINITY), (5_000, f32::NEG_INFINITY)] {
        input[i] = bad;
        zeroed[i] = 0.0;
    }

    let got = mono(fhd().multiband(), RATE, &input);

    assert!(got.iter().all(|v| v.is_finite()));
    assert_eq!(got, mono(fhd().multiband(), RATE, &zeroed));
}

#[test]
fn silence_after_a_signal_settles_to_exact_zero() {
    let mut input = sine(100.0, &[-6.0], RATE as usize / 4);
    input.resize(RATE as usize, 0.0);

    let got = mono(fhd().multiband(), RATE, &input);

    assert!(got[RATE as usize * 3 / 4..].iter().all(|v| *v == 0.0));
}

#[test]
fn retuning_to_the_same_settings_keeps_the_filter_and_gain_state() {
    let input = sine(150.0, &[-6.0], 4_800);
    let s = fhd();
    let run = |retune: bool| {
        let mut m = s.multiband();
        m.prepare_live(RATE, 2, BLOCK);
        let mut out = Vec::new();
        for (k, chunk) in input.chunks(480).enumerate() {
            if retune && k == 5 {
                m.retune(&s, RATE);
            }
            let mut block = Planar::new(2, chunk.len());
            block.channel_mut(0).copy_from_slice(chunk);
            m.process(0, &mut block);
            out.extend_from_slice(block.channel(0));
        }
        out
    };

    assert_eq!(run(true), run(false));
}

#[test]
fn retuning_processing_and_clearing_live_does_not_allocate() {
    let mut moved = fhd();
    moved.values[1] = 300.0;
    moved.values[26] = 12.0;
    moved.bands_on[1] = false;
    moved.bands_on[6] = true;
    moved.bands_on[8] = false;
    let (a, b) = (fhd(), moved);
    let mut m = a.multiband();
    m.prepare_live(RATE, 2, 512);
    let mut block = Planar::new(2, 512);
    block.channel_mut(0).copy_from_slice(&sine(200.0, &[-3.0], 512));

    let before = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);
    for i in 0..20 {
        m.retune(if i % 3 == 0 { &a } else { &b }, RATE);
        m.process(0, &mut block);
    }
    m.clear();
    let after = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);

    assert_eq!(after, before);
}

fn mid_file_errors(m: &Multiband, input: &[f32]) -> (f32, f32) {
    let session = Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, vec![input.to_vec()])))), "input");
    let (from, to) = (RATE as usize, RATE as usize * 3 / 2);
    let selected = |span: Span| {
        let (applied, _) = apply(&session, span, &mut m.clone()).expect("applies");
        let mut out = vec![0.0; to - from];
        render_all(&applied, from as u64, &mut out, 1);
        out
    };
    let head = (to - from) / 2;
    let whole = &selected(Span::between(0, input.len() as u64))[..head];
    let warm = &selected(Span::between(from as u64, to as u64))[..head];
    let cold = &mono(m.clone(), RATE, &input[from..to])[..head];
    (max_error(warm, whole), max_error(cold, whole))
}

#[test]
fn an_apply_on_a_mid_file_selection_starts_warm() {
    let m = fhd().multiband();

    let (warm, cold) = mid_file_errors(&m, &pink(-10.0, RATE as usize * 2));

    assert_eq!(m.preroll(RATE), FHD_PREROLL);
    assert!(warm <= 1e-6, "warm: {warm}");
    assert!(cold > 1e-2, "cold: {cold}");
}

#[test]
fn a_preroll_with_short_releases_still_covers_the_lowest_crossover_tail() {
    let d = Multiband::default();
    let mut bands = d.bands.map(|b| MultibandBand { release_ms: 10.0, ..b });
    bands[1].solo = true;
    let limiter = MultibandLimiter { release_ms: 10.0, ..d.limiter };
    let m = Multiband::new([20.0, 2_000.0, 10_000.0], bands, d.output_db, limiter);
    let input: Vec<f32> = (0..RATE as usize * 2)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            0.5 * (std::f32::consts::TAU * 25.0 * t).sin() + 0.4 * (std::f32::consts::TAU * 41.0 * t).sin()
        })
        .collect();

    let (warm, cold) = mid_file_errors(&m, &input);

    assert!(warm <= 1e-3, "warm: {warm} with a preroll of {} frames", m.preroll(RATE));
    assert!(cold > 1e-2, "cold: {cold}");
}

#[test]
fn band_gain_reduction_starts_at_the_step_with_no_look_ahead() {
    let step = RATE as usize / 4;
    let input: Vec<f32> = (0..step * 2)
        .map(|i| {
            let level = if i < step { -40.0 } else { -6.0 };
            db_to_gain(level) * (std::f32::consts::TAU * (i as f32 - step as f32 + 12.0) / 48.0).sin()
        })
        .collect();
    let compressing = |ratio| {
        let mut m = isolated(-30.0, ratio, 0.0);
        m.limiter.on = false;
        mono(m, RATE, &input)
    };

    let (got, unity) = (compressing(4.0), compressing(1.0));

    let first = got.iter().zip(&unity).position(|(a, b)| a != b).expect("the band compresses");
    assert_eq!(first, step, "gain reduction starts at frame {first}, the step is at {step}");
}

#[test]
fn no_output_sample_passes_the_limiter_margin_after_a_spike_or_a_burst() {
    let mut m = inert();
    m.limiter = MultibandLimiter { threshold_db: -30.0, margin_db: -1.0, release_ms: 0.0, ..m.limiter };
    let mut spike = vec![0.0; RATE as usize / 4];
    spike[4_000] = 0.9;
    let mut burst = vec![0.0; RATE as usize / 4];
    for (i, v) in burst[4_000..4_030].iter_mut().enumerate() {
        *v = if i % 3 == 0 { 0.8 } else { -0.6 };
    }

    for (name, input) in [("spike", spike), ("burst", burst)] {
        let got = peak_db(&mono(m.clone(), RATE, &input));

        assert!(got <= -1.0 + PEAK_TOLERANCE_DB, "{name}: peak {got:.4} dBFS, want at most -1.00 dBFS within {PEAK_TOLERANCE_DB} dB");
        assert!(got >= -1.0 - PEAK_TOLERANCE_DB, "{name}: peak {got:.4} dBFS never reached the margin");
    }
}

fn band_trace_db(attack_ms: f32, release_ms: f32, after_rise_ms: &[f32], after_fall_ms: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let (rise, fall, end) = (RATE as usize / 2, RATE as usize * 2, RATE as usize * 9 / 2);
    let band = MultibandBand { on: true, solo: false, threshold_db: -30.0, ratio: 10.0, attack_ms, release_ms, gain_db: 0.0 };
    let mut compressor = BandCompressor::default();
    compressor.tune(&band, RATE);
    compressor.clear();
    let gains: Vec<f32> = (0..end)
        .map(|i| {
            let level = db_to_gain(if (rise..fall).contains(&i) { STEP_HIGH_DB } else { STEP_LOW_DB });
            gain_to_db(compressor.gain(level * (std::f32::consts::TAU * i as f32 / 48.0).sin().abs()))
        })
        .collect();
    let at = |from: usize, ms: &f32| gains[from + (ms * RATE as f32 / 1_000.0).round() as usize];
    (after_rise_ms.iter().map(|ms| at(rise, ms)).collect(), after_fall_ms.iter().map(|ms| at(fall, ms)).collect())
}

#[test]
fn band_attack_follows_auditions_attack_traces() {
    let audition: [(f32, Points, f32); 4] = [
        (2.0, &[(1.0, -9.10), (2.0, -13.65), (3.0, -16.40)], ATTACK_2_MS_TOLERANCE_DB),
        (10.0, &[(2.0, -1.69), (5.0, -4.82), (10.0, -10.04), (15.0, -13.89), (20.0, -15.96)], ATTACK_10_MS_TOLERANCE_DB),
        (50.0, &[(10.0, -1.01), (20.0, -2.85), (30.0, -4.99), (50.0, -9.24), (75.0, -13.33), (100.0, -15.66)], ATTACK_50_MS_TOLERANCE_DB),
        (
            500.0,
            &[(50.0, -0.85), (100.0, -2.21), (200.0, -4.96), (300.0, -7.47), (500.0, -11.55), (700.0, -14.28), (1_000.0, -16.33)],
            ATTACK_500_MS_TOLERANCE_DB,
        ),
    ];

    for (attack_ms, points, tolerance) in audition {
        let times: Vec<f32> = points.iter().map(|p| p.0).collect();
        let (got, _) = band_trace_db(attack_ms, 100.0, &times, &[]);
        for ((ms, want), got) in points.iter().zip(got) {
            println!("attack {attack_ms} ms, {ms} ms after the rise: got {got:.2} dB, Audition {want:.2} dB");
            assert!(
                (got - want).abs() <= tolerance,
                "attack {attack_ms} ms, {ms} ms after the rise: got {got:.2} dB, want {want:.2} dB within {tolerance} dB"
            );
        }
    }
}

#[test]
fn band_release_follows_auditions_linear_gain_recovery() {
    let audition: [(f32, f32, Points); 5] = [
        (0.0, 10.0, &[(30.0, -1.04), (50.0, -0.02)]),
        (0.0, 100.0, &[(30.0, -5.53), (50.0, -3.37), (100.0, -1.11), (200.0, -0.14)]),
        (0.0, 500.0, &[(50.0, -10.19), (100.0, -7.39), (200.0, -4.25), (500.0, -1.08), (1_000.0, -0.14)]),
        (0.0, 2_000.0, &[(100.0, -13.05), (200.0, -10.69), (500.0, -6.49), (1_000.0, -3.34), (2_000.0, -1.08)]),
        (500.0, 100.0, &[(50.0, -6.37), (100.0, -2.19), (200.0, -0.28)]),
    ];

    for (attack_ms, release_ms, points) in audition {
        let times: Vec<f32> = points.iter().map(|p| p.0).collect();
        let (_, got) = band_trace_db(attack_ms, release_ms, &[], &times);
        for ((ms, want), got) in points.iter().zip(got) {
            println!("attack {attack_ms} release {release_ms} ms, {ms} ms after the fall: got {got:.2} dB, Audition {want:.2} dB");
            assert!(
                (got - want).abs() <= RELEASE_TOLERANCE_DB,
                "attack {attack_ms} release {release_ms} ms, {ms} ms after the fall: got {got:.2} dB, want {want:.2} dB within {RELEASE_TOLERANCE_DB} dB"
            );
        }
    }
}

#[test]
fn a_band_at_minus_40_and_4_to_1_reduces_its_own_peak_like_audition() {
    let mut m = isolated(-40.0, 4.0, 0.0);
    m.bands[1].release_ms = 100.0;
    m.limiter.on = false;
    let audition = [(-38.52, -1.10), (-30.52, -7.05), (-20.52, -14.49), (-10.52, -21.97), (-0.52, -29.36)];
    let step = RATE as usize / 2;
    let levels: Vec<f32> = audition.iter().map(|a| a.0).collect();

    let output = mono(m, RATE, &sine(1_000.0, &levels, step));

    for ((level, want), got) in audition.iter().zip(settled_peaks_db(&output, levels.len(), step)) {
        let got = got - level;
        println!("{level} dBFS band peak: got {got:.2} dB, Audition {want:.2} dB");
        assert!(
            (got - want).abs() <= STATIC_TOLERANCE_DB,
            "{level} dBFS band peak: got {got:.2} dB, want {want:.2} dB within {STATIC_TOLERANCE_DB} dB"
        );
    }
}

fn burst(frames_each: usize) -> Vec<f32> {
    sine(1_000.0, &[-20.0, 0.0, -20.0, -20.0], frames_each)
}

#[test]
fn the_limiter_looks_ahead_194_frames_whatever_its_attack() {
    let step = RATE as usize / 2;
    for attack_ms in [0.5, 2.0, 10.0] {
        let mut m = inert();
        m.limiter = MultibandLimiter { threshold_db: -6.0, margin_db: -1.0, attack_ms, ..m.limiter };
        let mut unlimited = m.clone();
        (unlimited.limiter.threshold_db, unlimited.limiter.margin_db) = (20.0, 25.0);

        let (got, reference) = (mono(m, RATE, &burst(step)), mono(unlimited, RATE, &burst(step)));

        let over = reference.iter().position(|v| v.abs() > db_to_gain(-1.0)).expect("the burst passes the margin");
        let first = got.iter().zip(&reference).position(|(a, b)| a != b).expect("the limiter reduces");
        assert_eq!(
            (over - first) as u64,
            LIMITER_LOOKAHEAD_FRAMES,
            "attack {attack_ms} ms: reduction starts {} frames before the first peak over the margin",
            over - first
        );
    }
}

#[test]
fn the_limiter_releases_like_audition() {
    let step = RATE as usize;
    let audition: [(f32, Points, f32); 3] = [
        (50.0, &[(10.0, -3.49), (20.0, -2.18), (50.0, -0.60), (100.0, -0.08)], LIMITER_RELEASE_TOLERANCE_DB),
        (
            500.0,
            &[(10.0, -5.66), (20.0, -5.35), (50.0, -4.55), (100.0, -3.53), (200.0, -2.20), (500.0, -0.61), (1_000.0, -0.08)],
            LIMITER_RELEASE_TOLERANCE_DB,
        ),
        (
            2_000.0,
            &[(20.0, -5.83), (50.0, -5.59), (100.0, -5.21), (200.0, -4.56), (500.0, -3.13), (1_000.0, -1.76)],
            LIMITER_SLOW_RELEASE_TOLERANCE_DB,
        ),
    ];

    for (release_ms, points, tolerance) in audition {
        let mut m = inert();
        m.limiter = MultibandLimiter { threshold_db: -6.0, margin_db: -1.0, attack_ms: 2.0, release_ms, brickwall: true, ..m.limiter };

        let output = mono(m, RATE, &burst(step));

        for (ms, want) in points {
            let centre = 2 * step + (ms * RATE as f32 / 1_000.0).round() as usize;
            let got = peak_db(&output[centre - 24..centre + 24]) + 15.0;
            println!("release {release_ms} ms, {ms} ms after the burst: got {got:.2} dB, Audition {want:.2} dB");
            assert!(
                (got - want).abs() <= tolerance,
                "release {release_ms} ms, {ms} ms after the burst: got {got:.2} dB, want {want:.2} dB within {tolerance} dB"
            );
        }
    }
}

#[test]
fn a_loud_channel_sets_the_limiter_gain_of_a_quiet_one() {
    let loud = sine(1_000.0, &[0.0], RATE as usize * 3);
    let quiet: Vec<f32> = loud.iter().map(|v| 0.1 * v).collect();
    let mut m = inert();
    (m.limiter.threshold_db, m.limiter.margin_db) = (-6.0, -1.0);

    let [l, r] = rendered(m, RATE, [&loud, &quiet]);

    let scaled: Vec<f32> = l.iter().map(|v| v * 0.1).collect();
    assert!(max_error(&r, &scaled) <= 1e-7, "{}", max_error(&r, &scaled));
    let got = peak_db(&l[RATE as usize * 2..]);
    assert!((got + 1.0).abs() <= PEAK_TOLERANCE_DB, "loud channel: got {got:.3} dBFS, want -1.00 dBFS within {PEAK_TOLERANCE_DB} dB");
}

#[test]
fn the_high_crossover_follows_auditions_band_3_and_4_shapes() {
    let hz = [5_000.0, 7_000.0, 9_000.0, 10_000.0, 11_000.0, 13_000.0, 15_000.0];
    let audition: [(usize, f32, f32, [f64; 7]); 8] = [
        (3, 12.0, 10_000.0, [0.93, 3.66, 7.43, 8.92, 10.01, 11.22, 11.71]),
        (2, 12.0, 10_000.0, [11.82, 10.98, 9.06, 7.64, 6.01, 2.96, 1.16]),
        (3, -12.0, 10_000.0, [-0.25, -1.02, -2.93, -4.37, -6.00, -9.04, -10.84]),
        (2, -12.0, 10_000.0, [-11.29, -8.38, -4.56, -3.08, -2.00, -0.78, -0.29]),
        (3, 12.0, 15_000.0, [0.07, 0.40, 1.83, 3.20, 4.92, 8.58, 11.31]),
        (2, 12.0, 15_000.0, [12.05, 11.93, 11.72, 11.52, 11.18, 9.73, 6.40]),
        (3, 12.0, 5_000.0, [8.05, 10.88, 11.83, 12.01, 12.07, 12.05, 12.01]),
        (2, 12.0, 5_000.0, [7.97, 3.58, 0.75, 0.04, -0.26, -0.20, -0.03]),
    ];
    let mut errors = Vec::new();

    for (band, gain_db, high_hz, want) in audition {
        let d = Multiband::default();
        let mut bands = d.bands;
        bands[band].gain_db = gain_db;
        let limiter = MultibandLimiter { on: false, ..d.limiter };
        let output = mono(Multiband::new([120.0, 2_000.0, high_hz], bands, 0.0, limiter), RATE, &impulse(0.25, 1 << 15));
        for (f, want) in hz.iter().zip(want) {
            let got = response_db(&output, 0.25, RATE, *f);
            println!("band {} {gain_db:+} dB, high {high_hz} Hz, at {f} Hz: got {got:.2} dB, Audition {want:.2} dB", band + 1);
            errors.push(got - want);
        }
    }

    let rms = (errors.iter().map(|e| e * e).sum::<f64>() / errors.len() as f64).sqrt();
    let max = errors.iter().fold(0.0, |m: f64, e| m.max(e.abs()));
    println!("high crossover: rms error {rms:.3} dB, max error {max:.3} dB");
    assert!(rms <= XOVER_HIGH_RMS_TOLERANCE_DB, "rms error {rms:.3} dB, want at most {XOVER_HIGH_RMS_TOLERANCE_DB} dB");
    assert!(max <= XOVER_HIGH_MAX_TOLERANCE_DB, "max error {max:.3} dB, want at most {XOVER_HIGH_MAX_TOLERANCE_DB} dB");
}

#[test]
fn without_brickwall_the_limiter_ramps_in_over_its_look_ahead() {
    let step = RATE as usize;
    let limited = |brickwall| {
        let mut m = inert();
        m.limiter = MultibandLimiter { threshold_db: -6.0, margin_db: -1.0, release_ms: 500.0, brickwall, ..m.limiter };
        mono(m, RATE, &burst(step))
    };
    let mut unlimited = inert();
    (unlimited.limiter.threshold_db, unlimited.limiter.margin_db) = (20.0, 25.0);
    let reference = mono(unlimited, RATE, &burst(step));
    let reduction = |out: &[f32], at: usize| peak_db(&out[at - 24..at + 24]) - peak_db(&reference[at - 24..at + 24]);

    let (ramp, wall) = (limited(false), limited(true));

    let over = reference.iter().position(|v| v.abs() > db_to_gain(-1.0)).expect("the burst passes the margin");
    let first = ramp.iter().zip(&reference).position(|(a, b)| (a - b).abs() > 1e-6).expect("the limiter reduces");
    let half = over - LIMITER_LOOKAHEAD_FRAMES as usize / 2;
    let (ramp_half, wall_half) = (reduction(&ramp, half), reduction(&wall, half));
    let peak = peak_db(&ramp[step..2 * step]);
    let release: Vec<String> = [2.0, 10.0, 20.0, 50.0, 100.0, 500.0, 1_000.0]
        .iter()
        .map(|ms| {
            let at = 2 * step + (ms * RATE as f32 / 1_000.0).round() as usize;
            format!("{ms} ms {:.2} (brickwall {:.2})", reduction(&ramp, at), reduction(&wall, at))
        })
        .collect();
    println!(
        "ramp starts {} frames before the first peak over the margin; halfway in {ramp_half:.2} dB (brickwall {wall_half:.2}); \
         burst peak {peak:.2} dBFS; after the burst: {}",
        over - first,
        release.join(", ")
    );
    assert!((150..=LIMITER_LOOKAHEAD_FRAMES as usize).contains(&(over - first)), "{}", over - first);
    assert!(ramp_half > wall_half + 1.0, "halfway into the look-ahead: ramp {ramp_half:.2} dB, brickwall {wall_half:.2} dB");
    assert!(peak <= -1.0 + 0.05, "{peak}");
}

#[test]
fn unticking_brickwall_live_keeps_the_output_under_the_margin() {
    let mut s = EffectSettings::of(EffectKind::Multiband);
    for b in 0..4 {
        s.values[5 + 5 * b] = 1.0;
    }
    s.values[24..29].copy_from_slice(&[-13.0, -1.0, 0.0, 0.0, 1.0]);
    let mut live = s.multiband();
    live.prepare_live(RATE, 2, BLOCK);
    let tone = sine(1_000.0, &[0.0], RATE as usize / 2);
    let mut block = Planar::new(2, BLOCK);
    let mut peak = 0.0f32;
    for (k, chunk) in tone.chunks(BLOCK).enumerate() {
        if k * BLOCK == tone.len() / 2 / BLOCK * BLOCK {
            s.values[28] = 0.0;
            live.retune(&s, RATE);
        }
        block.set_frames(chunk.len());
        for c in 0..2 {
            block.channel_mut(c).copy_from_slice(chunk);
        }
        live.process(0, &mut block);
        if k * BLOCK >= tone.len() / 4 {
            peak = block.channel(0).iter().chain(block.channel(1)).fold(peak, |m, v| m.max(v.abs()));
        }
    }

    assert!(gain_to_db(peak) <= -1.0 + 0.05, "{:.2} dBFS", gain_to_db(peak));
}
