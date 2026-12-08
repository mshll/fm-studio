use super::*;
use crate::effects::Biquad;
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use std::f64::consts::TAU;

const RATE: u32 = 48_000;
const BLOCK: usize = 1_024;
const PINK_SECONDS: f32 = 8.0;
const SEGMENT: usize = 8_192;
const PINK_TOP_HZ: f32 = 17_000.0;
const LIFT_HZ: [f32; 21] = [
    200.0, 300.0, 500.0, 700.0, 1_000.0, 1_200.0, 1_500.0, 1_800.0, 2_000.0, 2_500.0, 3_000.0, 3_500.0, 4_000.0, 5_000.0, 6_000.0,
    7_000.0, 8_000.0, 10_000.0, 12_000.0, 16_000.0, 20_000.0,
];
const LIFTS: [(ExciterMode, f32, f32, [f32; 21]); 4] = [
    (
        ExciterMode::Tape,
        100.0,
        -43.0,
        [
            -0.02, -0.04, -0.10, -0.16, -0.16, -0.08, 0.15, 0.46, 0.71, 1.50, 2.62, 4.06, 5.66, 8.44, 10.21, 11.25, 11.89, 12.43, 12.49,
            12.42, 12.42,
        ],
    ),
    (
        ExciterMode::Tape,
        25.0,
        -23.0,
        [
            -0.00, -0.01, -0.02, -0.04, -0.04, -0.02, 0.03, 0.09, 0.13, 0.30, 0.61, 1.09, 1.69, 2.87, 3.72, 4.27, 4.61, 4.92, 4.95, 4.91,
            4.91,
        ],
    ),
    (
        ExciterMode::Retro,
        50.0,
        -23.0,
        [
            -0.02, -0.01, -0.05, -0.06, -0.05, -0.01, 0.07, 0.14, 0.24, 0.51, 0.97, 1.66, 2.50, 4.14, 5.24, 5.93, 6.41, 6.75, 6.80, 6.71,
            6.70,
        ],
    ),
    (
        ExciterMode::Tube,
        50.0,
        -23.0,
        [
            0.00, -0.02, -0.03, -0.08, -0.09, -0.06, 0.05, 0.19, 0.29, 0.63, 1.30, 2.19, 3.26, 5.18, 6.54, 7.34, 7.81, 8.27, 8.33, 8.31,
            8.30,
        ],
    ),
];
const RMS_RISES: [(ExciterMode, f32, f32); 7] = [
    (ExciterMode::Tape, 10.0, 0.62),
    (ExciterMode::Tape, 25.0, 1.03),
    (ExciterMode::Tape, 75.0, 3.19),
    (ExciterMode::Retro, 25.0, 0.58),
    (ExciterMode::Retro, 50.0, 1.67),
    (ExciterMode::Tube, 25.0, 1.08),
    (ExciterMode::Tube, 50.0, 2.34),
];
const HARMONICS: [(ExciterMode, f32, f32, [Option<f32>; 7]); 9] = [
    (ExciterMode::Retro, -20.0, 3.45, [None, Some(-41.7), None, Some(-57.1), None, Some(-64.1), None]),
    (ExciterMode::Retro, -10.0, 2.91, [None, Some(-33.3), None, Some(-47.0), None, Some(-53.8), None]),
    (ExciterMode::Retro, -3.0, 2.20, [None, Some(-28.9), None, Some(-40.6), None, Some(-46.7), None]),
    (ExciterMode::Tape, -20.0, 2.62, [None, Some(-81.6), None, None, None, None, None]),
    (ExciterMode::Tape, -10.0, 2.60, [None, Some(-61.6), None, None, None, None, None]),
    (ExciterMode::Tube, -40.0, 2.59, [Some(-46.8), Some(-45.1), Some(-81.0), Some(-73.0), None, None, None]),
    (ExciterMode::Tube, -20.0, 2.59, [Some(-46.8), Some(-45.1), Some(-81.0), Some(-73.0), None, None, None]),
    (ExciterMode::Tube, -10.0, 2.59, [Some(-46.8), Some(-45.1), Some(-81.0), Some(-73.0), None, None, None]),
    (ExciterMode::Tube, -3.0, 2.59, [Some(-46.8), Some(-45.1), Some(-81.0), Some(-73.0), None, None, None]),
];

fn exciter(mode: ExciterMode, amount: f32, rate: u32, channels: usize) -> Exciter {
    let mut e = Exciter::new();
    e.prepare(rate, channels);
    e.set(mode, amount);
    e
}

fn run(e: &mut Exciter, input: &[Vec<f32>]) -> Vec<Vec<f32>> {
    let frames = input[0].len();
    let mut out = input.to_vec();
    let mut planar = Planar::new(input.len(), BLOCK);
    for at in (0..frames).step_by(BLOCK) {
        let n = (frames - at).min(BLOCK);
        planar.set_frames(n);
        for (c, wave) in input.iter().enumerate() {
            planar.channel_mut(c).copy_from_slice(&wave[at..at + n]);
        }
        e.process(&mut planar);
        for (c, wave) in out.iter_mut().enumerate() {
            wave[at..at + n].copy_from_slice(planar.channel(c));
        }
    }
    out
}

fn aligned(mode: ExciterMode, amount: f32, input: &[f32]) -> Vec<f32> {
    let mut e = exciter(mode, amount, RATE, 1);
    let latency = e.latency();
    let mut padded = input.to_vec();
    padded.resize(input.len() + latency, 0.0);
    run(&mut e, &[padded]).remove(0).split_off(latency)
}

fn pink(rms_db: f32) -> Vec<f32> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut uniform = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let mut b = [0.0f64; 7];
    let wave: Vec<f64> = (0..(PINK_SECONDS * RATE as f32) as usize)
        .map(|_| {
            let white = (-2.0 * uniform().ln()).sqrt() * (TAU * uniform()).cos();
            b[0] = 0.99886 * b[0] + white * 0.0555179;
            b[1] = 0.99332 * b[1] + white * 0.0750759;
            b[2] = 0.96900 * b[2] + white * 0.1538520;
            b[3] = 0.86650 * b[3] + white * 0.3104856;
            b[4] = 0.55000 * b[4] + white * 0.5329522;
            b[5] = -0.7616 * b[5] - white * 0.0168980;
            let pink = b[..6].iter().sum::<f64>() + b[6] + white * 0.5362;
            b[6] = white * 0.115926;
            pink
        })
        .collect();
    let mut top = Biquad::low_pass(RATE, PINK_TOP_HZ, std::f32::consts::FRAC_1_SQRT_2);
    let wave: Vec<f32> = wave.iter().map(|&v| top.process(v as f32)).collect();
    let scale = 10f32.powf((rms_db - self::rms_db(&wave)) / 20.0);
    wave.iter().map(|v| v * scale).collect()
}

fn rms_db(wave: &[f32]) -> f32 {
    (10.0 * (wave.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / wave.len() as f64).log10()) as f32
}

fn cross_gains_db(input: &[f32], output: &[f32]) -> Vec<f32> {
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(SEGMENT);
    let window: Vec<f64> = (0..SEGMENT).map(|i| 0.5 - 0.5 * (TAU * i as f64 / SEGMENT as f64).cos()).collect();
    let spectrum = |wave: &[f32]| {
        let mut buffer: Vec<f64> = wave.iter().zip(&window).map(|(&v, w)| f64::from(v) * w).collect();
        let mut out = fft.make_output_vec();
        fft.process(&mut buffer, &mut out).expect("fft");
        out
    };
    let bins = SEGMENT / 2 + 1;
    let (mut cross, mut power) = (vec![Complex::new(0.0, 0.0); bins], vec![0.0; bins]);
    for at in (0..input.len() - SEGMENT).step_by(SEGMENT / 2) {
        let (x, y) = (spectrum(&input[at..at + SEGMENT]), spectrum(&output[at..at + SEGMENT]));
        for k in 0..bins {
            cross[k] += y[k] * x[k].conj();
            power[k] += x[k].norm_sqr();
        }
    }
    LIFT_HZ
        .iter()
        .map(|&hz| {
            let bin = |f: f32| (f64::from(f) * SEGMENT as f64 / f64::from(RATE)).round() as usize;
            let range = bin(hz * 0.97)..=bin(hz * 1.03).min(bins - 1);
            let c: Complex<f64> = cross[range.clone()].iter().sum();
            let p: f64 = power[range].iter().sum();
            (20.0 * (c.norm() / p).log10()) as f32
        })
        .collect()
}

fn sine(hz: f64, level_db: f32, frames: usize) -> Vec<f32> {
    let gain = 10f64.powf(f64::from(level_db) / 20.0);
    (0..frames).map(|i| (gain * (TAU * hz * i as f64 / f64::from(RATE)).sin()) as f32).collect()
}

fn harmonics(wave: &[f32], hz: f64, count: usize) -> (f64, Vec<f64>) {
    let end = wave.len() - RATE as usize / 20;
    let tail = &wave[end - RATE as usize / 10..end];
    let amplitude = |k: f64| {
        let sum = tail.iter().enumerate().fold(Complex::new(0.0, 0.0), |s, (i, &v)| {
            s + Complex::from_polar(f64::from(v), -TAU * k * hz * i as f64 / f64::from(RATE))
        });
        2.0 * sum.norm() / tail.len() as f64
    };
    let dc = tail.iter().map(|&v| f64::from(v)).sum::<f64>() / tail.len() as f64;
    (dc, (1..=count).map(|k| amplitude(k as f64)).collect())
}

fn db(v: f64) -> f32 {
    (20.0 * v.log10()) as f32
}

#[test]
fn the_lift_follows_auditions_pink_noise_response() {
    let mut worst = 0.0f32;
    for (mode, amount, level, want) in LIFTS {
        let input = pink(level);
        let got = cross_gains_db(&input, &aligned(mode, amount, &input));
        for ((hz, got), want) in LIFT_HZ.iter().zip(&got).zip(want) {
            println!("{mode:?} {amount} at {level} dBFS, {hz} Hz: {got:.2} (Audition {want:.2})");
            worst = worst.max((got - want).abs());
        }
    }
    println!("largest lift error {worst:.2} dB");
    assert!(worst <= 0.3, "largest lift error {worst:.2} dB");
}

#[test]
fn pink_noise_rises_in_rms_as_audition_measured() {
    let input = pink(-23.0);
    let mut worst = 0.0f32;
    for (mode, amount, want) in RMS_RISES {
        let got = rms_db(&aligned(mode, amount, &input)) - rms_db(&input);
        println!("{mode:?} {amount}: RMS {got:+.2} dB (Audition {want:+.2})");
        worst = worst.max((got - want).abs());
    }
    println!("largest RMS error {worst:.2} dB");
    assert!(worst <= 0.2, "largest RMS error {worst:.2} dB");
}

#[test]
fn a_3k_sine_gets_auditions_fundamental_and_harmonics() {
    let (mut fund_worst, mut harmonic_worst) = (0.0f32, 0.0f32);
    for (mode, level, fund, want) in HARMONICS {
        let input = sine(3_000.0, level, RATE as usize / 2);
        let (dc, got) = harmonics(&aligned(mode, 100.0, &input), 3_000.0, 8);
        let fund_db = db(got[0]) - level;
        println!("{mode:?} at {level} dBFS: fundamental {fund_db:+.2} (Audition {fund:+.2})");
        fund_worst = fund_worst.max((fund_db - fund).abs());
        for (n, want) in want.iter().enumerate().filter_map(|(n, w)| w.map(|w| (n + 2, w))) {
            let dbc = db(got[n - 1] / got[0]);
            println!("  H{n} {dbc:.1} dBc (Audition {want:.1})");
            harmonic_worst = harmonic_worst.max((dbc - want).abs());
        }
        let others = [2, 4, 6, 8].map(|n| db(got[n - 1] / got[0]));
        match mode {
            ExciterMode::Tube => assert!((db(dc.abs()) - db(got[1])).abs() < 0.5, "{level} dBFS: DC {dc} vs H2 {}", got[1]),
            _ => assert!(others.iter().all(|&v| v < -100.0), "{mode:?} at {level} dBFS: even harmonics {others:?}"),
        }
        if mode == ExciterMode::Tape {
            assert!(db(got[4] / got[0]) < -110.0, "Tape at {level} dBFS: H5 {}", db(got[4] / got[0]));
        }
    }
    println!("largest fundamental error {fund_worst:.2} dB, harmonic error {harmonic_worst:.1} dB");
    assert!(fund_worst <= 0.3, "fundamental off by {fund_worst:.2} dB");
    assert!(harmonic_worst <= 3.0, "harmonic off by {harmonic_worst:.1} dB");
}

#[test]
fn a_1k_sine_stays_nearly_clean_in_every_mode() {
    for mode in ExciterMode::ALL {
        for level in [0.0, -3.0, -10.0] {
            let (_, got) = harmonics(&aligned(mode, 100.0, &sine(1_000.0, level, RATE as usize / 2)), 1_000.0, 7);
            let loudest = got[1..].iter().map(|h| db(h / got[0])).fold(f32::MIN, f32::max);
            println!("{mode:?} 1 kHz at {level} dBFS: loudest harmonic {loudest:.1} dBc (Audition at most -78.8)");
            assert!(loudest < -75.0, "{mode:?} at {level} dBFS: {loudest:.1} dBc");
        }
    }
}

#[test]
fn amount_zero_delays_every_channel_bit_exactly() {
    let input: Vec<Vec<f32>> = (0..3).map(|c| sine(440.0 * (c + 1) as f64, -6.0, 3_000)).collect();
    for mode in ExciterMode::ALL {
        let mut e = exciter(mode, 0.0, RATE, 3);
        let latency = e.latency();
        let out = run(&mut e, &input);
        for (wave, got) in input.iter().zip(&out) {
            for (i, v) in got.iter().enumerate() {
                let want = if i >= latency { wave[i - latency] } else { 0.0 };
                assert_eq!(v.to_bits(), want.to_bits(), "{mode:?} frame {i}");
            }
        }
    }
}

#[test]
fn latency_is_fixed_by_the_rate_alone() {
    for rate in [44_100, 48_000, 96_000] {
        let mut e = exciter(ExciterMode::Tube, 0.0, rate, 2);
        let latency = e.latency();
        assert_eq!(latency, ZeroPhaseHighpass::new(rate, CUTOFF_HZ, std::f64::consts::FRAC_1_SQRT_2, TAPS, 1).latency());
        for mode in ExciterMode::ALL {
            for amount in [0.0, 10.0, 55.0, 100.0] {
                e.set(mode, amount);
                assert_eq!(e.latency(), latency);
            }
        }
        e.reset();
        assert_eq!(e.latency(), latency);
    }
}

#[test]
fn non_finite_input_leaves_the_state_finite() {
    for mode in ExciterMode::ALL {
        let mut e = exciter(mode, 100.0, RATE, 2);
        let mut wild = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30, f32::MIN_POSITIVE / 4.0];
        wild.resize(2_000, 0.0);
        run(&mut e, &[wild.clone(), wild]);
        let out = run(&mut e, &[sine(3_000.0, -20.0, 2_000), sine(3_000.0, -20.0, 2_000)]);
        assert!(out.iter().flatten().all(|v| v.is_finite()), "{mode:?}");
    }
}

