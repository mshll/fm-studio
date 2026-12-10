use super::*;
use crate::{AudioData, EffectKind, Peaks, Session, Span, render_all};
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use std::f64::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const RATE: u32 = 48_000;
const IMPULSE: f32 = 0.05;
const FFT: usize = 16_384;
const FREQS: [f32; 14] =
    [30.0, 60.0, 100.0, 200.0, 400.0, 617.0, 1_000.0, 2_000.0, 4_000.0, 6_000.0, 8_747.0, 12_000.0, 16_000.0, 20_000.0];
const DENSE: [f32; 21] = [
    200.0, 300.0, 500.0, 700.0, 1_000.0, 1_200.0, 1_500.0, 1_800.0, 2_000.0, 2_500.0, 3_000.0, 3_500.0, 4_000.0, 5_000.0, 6_000.0, 7_000.0,
    8_000.0, 10_000.0, 12_000.0, 16_000.0, 20_000.0,
];
const PLATEAU_FROM: usize = 12;

enum Shelf {
    Low,
    High,
}

fn off() -> MasteringBand {
    MasteringBand { on: false, freq: 1_000.0, gain_db: 0.0, q: 1.0 }
}

fn band(freq: f32, gain_db: f32, q: f32) -> MasteringBand {
    MasteringBand { on: true, freq, gain_db, q }
}

fn bare() -> Mastering {
    Mastering { low_shelf: off(), peak: off(), high_shelf: off(), ..Mastering::default() }
}

fn dad() -> Mastering {
    Mastering {
        low_shelf: MasteringBand { on: false, freq: 30.0, gain_db: 0.0, q: 12.0 },
        peak: band(617.0, 2.8, 0.9),
        high_shelf: band(8_747.0, -1.1, 12.0),
        reverb: 25.0,
        exciter_mode: ExciterMode::Tape,
        exciter: 25.0,
        widener: 60.0,
        maximizer: 45.0,
        output_db: 0.0,
        ..Mastering::default()
    }
}

fn render(mut mastering: Mastering, channels: &[Vec<f32>]) -> Vec<Vec<f32>> {
    let frames = channels[0].len();
    mastering.prepare(RATE, channels.len(), frames as u64, frames);
    let latency = mastering.latency() as usize;
    let mut block = Planar::new(channels.len(), frames + latency);
    for (c, wave) in channels.iter().enumerate() {
        block.channel_mut(c)[..frames].copy_from_slice(wave);
    }
    mastering.process(0, &mut block);
    (0..channels.len()).map(|c| block.channel(c)[latency..].to_vec()).collect()
}

fn project(wave: &[f32], freq: f32) -> Complex<f64> {
    wave.iter().enumerate().fold(Complex::new(0.0, 0.0), |sum, (i, &v)| {
        sum + Complex::from_polar(f64::from(v), -TAU * f64::from(freq) * i as f64 / f64::from(RATE))
    })
}

fn response_db(mastering: Mastering, freqs: &[f32]) -> Vec<f32> {
    let mut impulse = vec![0.0; RATE as usize];
    impulse[0] = IMPULSE;
    let out = render(mastering, &[impulse]).remove(0);
    freqs.iter().map(|&f| gain_to_db((project(&out, f).norm() / f64::from(IMPULSE)) as f32)).collect()
}

fn eq(low_shelf: MasteringBand, peak: MasteringBand, high_shelf: MasteringBand) -> Mastering {
    Mastering { low_shelf, peak, high_shelf, ..bare() }
}

fn shelf(kind: &Shelf, freq: f32, gain_db: f32, q: f32) -> Mastering {
    match kind {
        Shelf::Low => eq(band(freq, gain_db, q), off(), off()),
        Shelf::High => eq(off(), off(), band(freq, gain_db, q)),
    }
}

fn max_shelf_error(rows: &[(Shelf, f32, f32, f32, &[f32])]) -> f32 {
    let mut worst = 0.0f32;
    for (kind, freq, gain_db, q, want) in rows {
        let got = response_db(shelf(kind, *freq, *gain_db, *q), &FREQS[..want.len()]);
        for ((f, got), want) in FREQS.iter().zip(got).zip(want.iter()) {
            assert!((got - want).abs() <= 0.3, "shelf {freq} Hz {gain_db} dB Q {q} at {f} Hz: {got:.3}, want {want:.2}");
            worst = worst.max((got - want).abs());
        }
    }
    worst
}

#[test]
fn shelves_match_audition_round_two_tables() {
    let worst = max_shelf_error(&[
        (Shelf::Low, 100.0, 12.0, 2.0, &[17.38, 13.96, 12.00, 9.22, 5.64, 3.49, 1.73, 0.51, 0.13, 0.05, 0.02, 0.01, 0.0]),
        (Shelf::Low, 1_000.0, 12.0, 2.0, &[23.81, 23.28, 22.27, 19.52, 15.88, 13.85, 12.00, 9.20, 5.52, 3.38, 1.79, 0.85, 0.30]),
        (Shelf::Low, 1_000.0, 12.0, 0.5, &[23.58, 22.56, 20.89, 17.50, 14.31, 13.00, 12.00, 10.42, 7.54, 5.29, 3.19, 1.67, 0.64]),
        (Shelf::High, 100.0, 12.0, 2.0, &[6.62, 10.04, 12.00, 14.78, 18.36, 20.51, 22.27, 23.49, 23.87, 23.95, 23.98, 23.99, 24.00, 24.00]),
        (Shelf::High, 1_000.0, 12.0, 2.0, &[0.19, 0.72, 1.73, 4.48, 8.12, 10.15, 12.00, 14.80, 18.48, 20.62, 22.21, 23.15, 23.70, 23.93]),
        (Shelf::High, 1_000.0, 12.0, 0.5, &[0.42, 1.44, 3.11, 6.50, 9.69, 11.00, 12.00, 13.58, 16.46, 18.71, 20.81, 22.33, 23.36, 23.85]),
        (Shelf::High, 5_000.0, 12.0, 2.0, &[0.01, 0.03, 0.08, 0.31, 1.13, 2.28, 4.31, 7.97, 11.13, 12.73, 14.54, 16.72, 19.62, 22.51]),
        (Shelf::Low, 1_000.0, 12.0, 12.0, &[24.00, 24.00, 23.99, 23.89, 22.54, 18.87, 12.00, 2.94, 0.24, 0.04, 0.01, 0.0, 0.0, 0.0]),
        (Shelf::Low, 1_000.0, 12.0, 0.2, &[23.48, 22.26, 20.39, 16.91, 13.95, 12.82, 12.00, 10.69, 8.09, 5.89, 3.69, 2.00, 0.79, 0.19]),
        (Shelf::Low, 5_000.0, 12.0, 2.0, &[23.99, 23.97, 23.92, 23.69, 22.87, 21.72, 19.69, 16.03, 12.87, 11.27, 9.46, 7.28, 4.38, 1.49]),
    ]);
    println!("round 2 shelves: max error {worst:.3} dB");
}

#[test]
fn shelves_match_audition_round_three_rows() {
    let worst = max_shelf_error(&[
        (Shelf::Low, 1_000.0, 3.0, 2.0, &[5.98, 5.93, 5.81, 5.35, 4.38, 3.69, 3.00, 1.98, 0.89, 0.45, 0.20, 0.09, 0.03, 0.01]),
        (Shelf::Low, 1_000.0, 3.0, 0.5, &[5.96, 5.84, 5.60, 4.86, 3.85, 3.38, 3.00, 2.41, 1.44, 0.83, 0.41, 0.19, 0.06, 0.01]),
        (
            Shelf::High,
            3_000.0,
            -6.0,
            8.0,
            &[-0.00, -0.00, -0.01, -0.03, -0.12, -0.30, -0.82, -3.25, -8.06, -10.22, -11.28, -11.71, -11.91, -11.98],
        ),
        (Shelf::Low, 200.0, 12.0, 6.0, &[22.85, 20.52, 17.46, 12.00, 6.55, 3.87, 1.87, 0.54, 0.14, 0.06, 0.02, 0.01, 0.00, 0.00]),
    ]);
    println!("round 3 shelves: max error {worst:.3} dB");
}

fn cookbook_peak_db(center: f32, q: f32, gain_db: f32, freq: f32) -> f32 {
    let a = 10f64.powf(f64::from(gain_db) / 40.0);
    let w0 = TAU * f64::from(center) / f64::from(RATE);
    let alpha = w0.sin() / (2.0 * f64::from(q));
    let w = TAU * f64::from(freq) / f64::from(RATE);
    let poly = |c: [f64; 3]| (Complex::new(c[0], 0.0) + Complex::from_polar(c[1], -w) + Complex::from_polar(c[2], -2.0 * w)).norm();
    let num = poly([1.0 + alpha * a, -2.0 * w0.cos(), 1.0 - alpha * a]);
    let den = poly([1.0 + alpha / a, -2.0 * w0.cos(), 1.0 - alpha / a]);
    (20.0 * (num / den).log10()) as f32
}

#[test]
fn the_peaking_band_matches_the_cookbook_peaking_filter() {
    let mut worst = 0.0f32;
    for (center, q) in [(1_000.0, 2.0), (1_000.0, 0.5), (5_000.0, 2.0)] {
        let got = response_db(eq(off(), band(center, 12.0, q), off()), &FREQS);
        for (&f, got) in FREQS.iter().zip(got) {
            let want = cookbook_peak_db(center, q, 12.0, f);
            assert!((got - want).abs() <= 0.05, "peak {center} Hz Q {q} at {f} Hz: {got:.3}, want {want:.3}");
            worst = worst.max((got - want).abs());
        }
    }
    println!("peaking: max error {worst:.4} dB");
}

#[test]
fn eq_gain_db_is_the_response_of_the_enabled_bands() {
    let mastering = eq(band(200.0, 3.0, 2.0), band(1_000.0, -4.0, 1.5), band(6_000.0, 2.0, 4.0));
    let got = response_db(mastering.clone(), &FREQS);
    for (&f, got) in FREQS.iter().zip(got) {
        let want = mastering.eq_gain_db(RATE, f);
        assert!((got - want).abs() <= 0.01, "{f} Hz: rendered {got:.4}, eq_gain_db {want:.4}");
    }
    let skipped = eq(MasteringBand { on: false, ..band(200.0, 6.0, 2.0) }, band(1_000.0, 0.0, 1.0), off());
    assert!(FREQS.iter().all(|&f| skipped.eq_gain_db(RATE, f) == 0.0));
}

fn gaussian(seed: u64, frames: usize, rms_db: f32) -> Vec<f32> {
    let mut state = seed;
    let mut uniform = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let scale = f64::from(db_to_gain(rms_db));
    (0..frames).map(|_| (scale * (-2.0 * uniform().ln()).sqrt() * (TAU * uniform()).cos()) as f32).collect()
}

fn pink(frames: usize, rms_db: f32) -> Vec<f32> {
    let mut b = [0.0f64; 7];
    let mut wave: Vec<f64> = gaussian(0x2545_f491_4f6c_dd1d, frames, 0.0)
        .into_iter()
        .map(|white| {
            let white = f64::from(white);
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
    let rms = (wave.iter().map(|v| v * v).sum::<f64>() / wave.len() as f64).sqrt();
    let scale = f64::from(db_to_gain(rms_db)) / rms;
    wave.iter_mut().for_each(|v| *v *= scale);
    wave.into_iter().map(|v| v as f32).collect()
}

fn spectral_pink(frames: usize, rms_db: f32) -> Vec<f32> {
    let white: Vec<f64> = gaussian(0x9e37_79b9_7f4a_7c15, frames, 0.0).into_iter().map(f64::from).collect();
    let mut planner = RealFftPlanner::<f64>::new();
    let mut time = white;
    let mut spectrum = planner.plan_fft_forward(frames).make_output_vec();
    planner.plan_fft_forward(frames).process(&mut time, &mut spectrum).expect("forward");
    spectrum[0] = Complex::new(0.0, 0.0);
    for (k, bin) in spectrum.iter_mut().enumerate().skip(1) {
        *bin /= (k as f64).sqrt();
    }
    planner.plan_fft_inverse(frames).process(&mut spectrum, &mut time).expect("inverse");
    let rms = (time.iter().map(|v| v * v).sum::<f64>() / frames as f64).sqrt();
    let scale = f64::from(db_to_gain(rms_db)) / rms;
    time.into_iter().map(|v| (v * scale) as f32).collect()
}

fn settled(wave: &[f32]) -> &[f32] {
    &wave[wave.len() / 4..]
}

fn rms_db(wave: &[f32]) -> f32 {
    let power = wave.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / wave.len() as f64;
    (10.0 * power.log10()) as f32
}

fn transfer_db(input: &[f32], output: &[f32], freqs: &[f32]) -> Vec<f32> {
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(FFT);
    let window: Vec<f64> = (0..FFT).map(|i| 0.5 - 0.5 * (TAU * i as f64 / FFT as f64).cos()).collect();
    let bins = FFT / 2 + 1;
    let (mut cross, mut power) = (vec![Complex::new(0.0, 0.0); bins], vec![0.0; bins]);
    let spectrum = |frame: &[f32]| {
        let mut buffer: Vec<f64> = frame.iter().zip(&window).map(|(v, w)| f64::from(*v) * w).collect();
        let mut out = fft.make_output_vec();
        fft.process(&mut buffer, &mut out).expect("fft");
        out
    };
    for at in (0..=input.len() - FFT).step_by(FFT / 2) {
        let (x, y) = (spectrum(&input[at..at + FFT]), spectrum(&output[at..at + FFT]));
        for k in 0..bins {
            cross[k] += y[k] * x[k].conj();
            power[k] += x[k].norm_sqr();
        }
    }
    freqs
        .iter()
        .map(|&f| {
            let at = f64::from(f) * FFT as f64 / f64::from(RATE);
            let (k, frac) = (at.floor() as usize, at.fract());
            let gain = |k: usize| cross[k].norm() / power[k];
            gain_to_db((gain(k) * (1.0 - frac) + gain(k + 1) * frac) as f32)
        })
        .collect()
}

fn mid_side(channels: &[Vec<f32>]) -> (Vec<f32>, Vec<f32>) {
    let (l, r) = (&channels[0], &channels[1]);
    (l.iter().zip(r).map(|(l, r)| (l + r) * 0.5).collect(), l.iter().zip(r).map(|(l, r)| (l - r) * 0.5).collect())
}

fn from_mid_side(mid: &[f32], side: &[f32]) -> Vec<Vec<f32>> {
    vec![mid.iter().zip(side).map(|(m, s)| m + s).collect(), mid.iter().zip(side).map(|(m, s)| m - s).collect()]
}

fn widened(width: f32) -> Mastering {
    Mastering { widener: width, ..bare() }
}

#[test]
fn the_widener_lifts_the_side_as_audition_measured_per_frequency() {
    let rows: [(f32, [f32; 21]); 4] = [
        (
            60.0,
            [0.00, 0.01, 0.04, 0.10, 0.31, 0.58, 1.16, 1.85, 2.27, 3.11, 3.61, 3.91, 4.07, 4.15, 4.10, 4.07, 4.08, 4.08, 4.08, 4.08, 4.08],
        ),
        (
            25.0,
            [0.00, 0.00, 0.01, 0.04, 0.13, 0.25, 0.50, 0.82, 1.02, 1.43, 1.69, 1.84, 1.93, 1.97, 1.95, 1.93, 1.93, 1.94, 1.94, 1.94, 1.94],
        ),
        (
            -25.0,
            [
                -0.00, -0.00, -0.01, -0.04, -0.13, -0.25, -0.53, -0.90, -1.16, -1.71, -2.09, -2.34, -2.48, -2.56, -2.52, -2.49, -2.49,
                -2.50, -2.50, -2.50, -2.50,
            ],
        ),
        (
            75.0,
            [0.01, 0.02, 0.05, 0.13, 0.39, 0.72, 1.43, 2.25, 2.76, 3.74, 4.32, 4.66, 4.85, 4.94, 4.88, 4.85, 4.85, 4.86, 4.86, 4.86, 4.86],
        ),
    ];
    let side = gaussian(7, 4 * RATE as usize, -20.0);
    let input = from_mid_side(&vec![0.0; side.len()], &side);
    let (mut dense, mut plateau) = (0.0f32, 0.0f32);
    for (width, want) in rows {
        let (_, got) = mid_side(&render(widened(width), &input));
        let got = transfer_db(&side, &got, &DENSE);
        for (i, (got, want)) in got.iter().zip(want).enumerate() {
            let error = (got - want).abs();
            println!("width {width} at {} Hz: {got:+.3} (Audition {want:+.2})", DENSE[i]);
            dense = dense.max(error);
            if i >= PLATEAU_FROM {
                plateau = plateau.max(error);
            }
        }
    }
    println!("widener: dense max error {dense:.3} dB, plateau max error {plateau:.3} dB");
    assert!(dense <= 0.25 && plateau <= 0.1, "dense max error {dense}, plateau max error {plateau}");
}

#[test]
fn the_widener_scales_broadband_side_noise_and_leaves_the_mid() {
    let frames = 4 * RATE as usize;
    let (mid, side) = (gaussian(11, frames, -20.0), gaussian(13, frames, -26.0206));
    let input = from_mid_side(&mid, &side);
    let mut worst = 0.0f32;
    for (width, want) in
        [(-100.0, -11.59), (-50.0, -5.08), (50.0, 3.30), (100.0, 5.71), (60.0, 3.84), (25.0, 1.80), (-25.0, -2.22), (75.0, 4.59)]
    {
        let (got_mid, got_side) = mid_side(&render(widened(width), &input));
        let got = rms_db(&got_side) - rms_db(&side);
        println!("widener {width}: side {got:+.2} dB (Audition {want:+.2})");
        worst = worst.max((got - want).abs());
        assert!((got - want).abs() <= 0.1, "width {width}: side {got:.2} dB, want {want:.2}");
        let mid_error = got_mid.iter().zip(&mid).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(mid_error <= 1e-6, "width {width}: mid moved by {mid_error}");
    }
    println!("widener broadband: max error {worst:.3} dB");
}

#[test]
fn the_widener_leaves_mono_untouched() {
    let wave = gaussian(17, RATE as usize, -20.0);
    let out = render(widened(100.0), std::slice::from_ref(&wave)).remove(0);
    assert!(out.iter().zip(&wave).all(|(a, b)| a.to_bits() == b.to_bits()));
}

fn sine(freq: f32, level_db: f32, frames: usize) -> Vec<f32> {
    let gain = f64::from(db_to_gain(level_db));
    (0..frames).map(|i| (gain * (TAU * f64::from(freq) * i as f64 / f64::from(RATE)).sin()) as f32).collect()
}

fn peak_db(wave: &[f32]) -> f32 {
    gain_to_db(wave.iter().fold(0.0, |p, v| p.max(v.abs())))
}

fn maximized(amount: f32) -> Mastering {
    Mastering { maximizer: amount, ..bare() }
}

#[test]
fn the_maximizer_adds_0_185_db_per_percent_and_holds_peaks_at_minus_0_015_db_per_percent() {
    let frames = RATE as usize / 2;
    let (quiet, loud) = (sine(1_000.0, -40.0, frames), sine(1_000.0, 0.0, frames));
    let (mut gain_error, mut peak_error) = (0.0f32, 0.0f32);
    for (amount, gain, ceiling) in [(25.0, 4.62, -0.38), (45.0, 8.32, -0.675), (50.0, 9.25, -0.75), (100.0, 18.50, -1.50)] {
        let got = rms_db(settled(&render(maximized(amount), std::slice::from_ref(&quiet))[0])) - rms_db(settled(&quiet));
        let out = render(maximized(amount), std::slice::from_ref(&loud)).remove(0);
        let (held, highest) = (peak_db(settled(&out)), out.iter().fold(0.0f32, |p, v| p.max(v.abs())));
        println!("maximizer {amount}: gain {got:+.3} dB (Audition {gain:+.2}), held peak {held:.3} dBFS (Audition {ceiling:.3})");
        assert!((got - gain).abs() <= 0.1, "maximizer {amount}: gain {got}");
        assert!((held - ceiling).abs() <= 0.1, "maximizer {amount}: held peak {held}");
        assert!(highest <= db_to_gain(-0.015 * amount), "maximizer {amount}: a sample at {highest} passes the ceiling");
        (gain_error, peak_error) = (gain_error.max((got - gain).abs()), peak_error.max((held - ceiling).abs()));
    }
    println!("maximizer: gain max error {gain_error:.3} dB, peak max error {peak_error:.3} dB");
}

#[test]
fn the_maximizer_links_the_channels() {
    let frames = RATE as usize / 2;
    let out = render(maximized(50.0), &[sine(1_000.0, 0.0, frames), sine(1_000.0, -20.0, frames)]);
    let (left, right) = (peak_db(settled(&out[0])), peak_db(settled(&out[1])));
    println!("linked: L {left:.3}, R {right:.3} dBFS (Audition -0.75, -20.75)");
    assert!((left + 0.75).abs() <= 0.1 && (right + 20.75).abs() <= 0.1, "L {left}, R {right}");
}

fn steps(first: f32, second: f32, split: usize, frames: usize) -> Vec<f32> {
    (0..frames).map(|i| if i < split { first } else { second }).collect()
}

#[test]
fn the_maximizer_reaches_its_gain_at_a_step_onset() {
    let split = RATE as usize / 10;
    let input = steps(0.01, 1.0, split, RATE as usize / 5);
    let mut mastering = maximized(50.0);
    mastering.prepare(RATE, 1, 0, 0);
    let look = mastering.stages.maximizer.latency();
    let out = render(maximized(50.0), &[input]).remove(0);
    let unity = 0.01 * db_to_gain(0.185 * 50.0);
    assert_eq!(out[split - look - 1], unity, "the gain moves more than the look-ahead before the step");
    assert!((gain_to_db(out[split]) + 0.75).abs() <= 0.01, "onset at {} dBFS", gain_to_db(out[split]));
}

fn residue_after(over: std::ops::Range<usize>, amount: f32, ms: &[f32]) -> (f32, Vec<f32>) {
    let mut input = sine(1_000.0, -20.0, RATE as usize);
    if over.len() == 1 {
        input[over.start] = 4.0;
    } else {
        input[over.clone()].iter_mut().for_each(|v| *v *= 20.0);
    }
    let out = render(maximized(amount), std::slice::from_ref(&input)).remove(0);
    let input_gain = db_to_gain(0.185 * amount);
    let reduction = |i: usize| -gain_to_db(out[i] / (input[i] * input_gain));
    let depth = over.clone().map(reduction).fold(0.0, f32::max);
    let peak_near = |at: usize| at - (at % 24) + 12;
    (depth, ms.iter().map(|q| reduction(peak_near(over.end + (q * RATE as f32 / 1_000.0) as usize)) / depth).collect())
}

#[test]
fn isolated_overs_leave_the_residue_audition_measured() {
    let ms = [2.0, 5.0, 10.0, 20.0, 50.0];
    let start = RATE as usize / 2;
    let rows: [(&str, std::ops::Range<usize>, [f32; 5]); 4] = [
        ("click", start..start + 1, [0.056, 0.068, 0.064, 0.047, 0.022]),
        ("1 ms burst", start..start + 48, [0.069, 0.076, 0.069, 0.049, 0.022]),
        ("5 ms burst", start..start + 240, [0.121, 0.112, 0.091, 0.059, 0.024]),
        ("20 ms burst", start..start + 960, [0.271, 0.223, 0.160, 0.087, 0.029]),
    ];
    let mut worst = 0.0f32;
    for (name, over, want) in rows {
        let (depth, got) = residue_after(over, 50.0, &ms);
        for ((q, got), want) in ms.iter().zip(&got).zip(want) {
            println!("{name} ({depth:.2} dB), {q} ms after: {got:.3} of the depth (Audition {want:.3})");
            assert!((got - want).abs() <= 0.045, "{name}, {q} ms: {got:.3}, want {want:.3}");
            worst = worst.max((got - want).abs());
        }
    }
    println!("residue: max error {worst:.3}");
}

#[test]
fn the_maximizer_releases_linearly_in_db_as_audition_measured() {
    let rows = [
        (2.0, 0.853),
        (3.0, 0.784),
        (5.0, 0.661),
        (7.0, 0.557),
        (10.0, 0.431),
        (15.0, 0.283),
        (20.0, 0.191),
        (30.0, 0.097),
        (40.0, 0.058),
        (50.0, 0.040),
        (70.0, 0.024),
        (100.0, 0.012),
        (150.0, 0.005),
        (200.0, 0.002),
    ];
    for (amount, quiet) in [(50.0, 0.01), (100.0, 0.001)] {
        let end = RATE as usize;
        let input = steps(1.0, quiet, end, 3 * RATE as usize / 2);
        let out = render(maximized(amount), std::slice::from_ref(&input)).remove(0);
        let input_gain = db_to_gain(0.185 * amount);
        let reduction = |i: usize| -gain_to_db(out[i] / (input[i] * input_gain));
        let start = reduction(end - 1);
        let mut worst = 0.0f32;
        for (ms, want) in rows {
            let got = reduction(end - 1 + (ms * RATE as f32 / 1_000.0).round() as usize) / start;
            assert!((got - want).abs() <= 0.05, "maximizer {amount}, {ms} ms: {got:.3}, want {want}");
            worst = worst.max((got - want).abs());
        }
        println!("release at {amount} ({start:.2} dB): max error {worst:.4}");
    }
}

#[test]
fn the_maximizer_limits_dense_pink_noise_as_audition_rendered() {
    for (amount, level, want) in [
        (45.0, -18.0, 7.98),
        (45.0, -13.0, 4.00),
        (45.0, -8.0, -0.59),
        (0.0, -8.0, -0.73),
        (0.0, -3.0, -5.26),
        (0.0, 0.0, -7.98),
        (100.0, -13.0, 3.88),
        (20.0, -13.0, 3.36),
    ] {
        let input = spectral_pink(6 * RATE as usize, level);
        let out = render(maximized(amount), &[input.clone(), input.clone()]).remove(0);
        let got = rms_db(settled(&out)) - rms_db(settled(&input));
        println!("maximizer {amount}% on pink {level} dBFS: {got:+.2} dB (Audition {want:+.2})");
        assert!((got - want).abs() <= 0.6, "{amount}% at {level} dBFS: {got:.2} dB, want {want:.2}");
    }
}

#[test]
fn a_hot_sine_with_everything_off_comes_out_at_0_dbfs_and_clean() {
    let out = render(bare(), &[sine(1_000.0, 6.0, RATE as usize / 2)]).remove(0);
    let tail = settled(&out);
    let h3 = gain_to_db((project(tail, 3_000.0).norm() / project(tail, 1_000.0).norm()) as f32);
    println!("+6 dBFS sine: peak {:.4} dBFS, H3 {h3:.1} dBc", peak_db(&out));
    assert!(peak_db(&out) <= 0.0 && peak_db(tail) > -0.01);
    assert!(h3 < -100.0, "H3 {h3} dBc");
}

fn program(frames: usize) -> Vec<Vec<f32>> {
    vec![gaussian(19, frames, -14.0).iter().map(|v| v.clamp(-0.95, 0.95)).collect(), sine(440.0, -3.0, frames)]
}

#[test]
fn everything_off_and_audition_defaults_are_the_input_delayed_bit_for_bit() {
    let input = program(RATE as usize);
    for mastering in [bare(), Mastering::default()] {
        let out = render(mastering, &input);
        for (got, want) in out.iter().zip(&input) {
            assert!(got.iter().zip(want).all(|(a, b)| a.to_bits() == b.to_bits()));
        }
    }
}

#[test]
fn default_settings_apply_to_a_file_bit_for_bit() {
    let input = program(RATE as usize);
    let session = Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, input)))), "a");
    let span = Span::between(0, session.frames());
    let settings = EffectSettings::of(EffectKind::Mastering);
    let (applied, _) = settings.apply(&session, span, None, &AtomicBool::new(false)).expect("apply");
    let (mut want, mut got) = (vec![0.0; RATE as usize * 2], vec![0.0; RATE as usize * 2]);
    render_all(&session, 0, &mut want, 2);
    render_all(&applied, 0, &mut got, 2);
    assert!(got.iter().zip(&want).all(|(a, b)| a.to_bits() == b.to_bits()));
}

#[test]
fn the_latency_is_the_same_for_every_setting_and_matches_mastering_latency() {
    for rate in [44_100, 48_000, 96_000] {
        for mut mastering in [bare(), dad(), Mastering { widener: -100.0, maximizer: 100.0, ..Mastering::default() }] {
            mastering.prepare(rate, 2, 0, 512);
            assert_eq!(mastering.latency(), mastering_latency(rate), "{rate} Hz");
        }
    }
}

#[test]
fn dads_preset_lifts_pink_noise_as_audition_rendered() {
    let want = [8.36, 6.82, 8.01, 8.48, 9.76, 10.66, 9.24, 8.91, 9.94, 10.80, 11.69, 11.10, 10.75, 10.71];
    let input = pink(8 * RATE as usize, -23.0);
    let out = render(dad(), &[input.clone(), input.clone()]).remove(0);
    let rms = rms_db(settled(&out)) - rms_db(settled(&input));
    println!("dad's preset, pink -23: RMS {rms:+.2} dB (Audition +8.96)");
    let got = transfer_db(settled(&input), settled(&out), &FREQS);
    let mut worst = 0.0f32;
    for ((f, got), want) in FREQS.iter().zip(&got).zip(want) {
        println!("  {f} Hz: {got:+.2} dB (Audition {want:+.2})");
        worst = worst.max((got - want).abs());
    }
    println!("dad's preset per frequency: max error {worst:.2} dB");
    assert!((rms - 8.96).abs() <= 0.5, "RMS {rms:.2} dB");
    for ((f, got), want) in FREQS.iter().zip(got).zip(want) {
        assert!((got - want).abs() <= 1.0, "{f} Hz: {got:.2} dB, want {want:.2}");
    }
}

#[test]
fn dads_preset_lifts_a_mid_side_probe_as_audition_rendered() {
    let frames = 8 * RATE as usize;
    let (mid, side) = (gaussian(23, frames, -26.0206), gaussian(29, frames, -32.0412));
    let (got_mid, got_side) = mid_side(&render(dad(), &from_mid_side(&mid, &side)));
    let m = rms_db(settled(&got_mid)) - rms_db(settled(&mid));
    let s = rms_db(settled(&got_side)) - rms_db(settled(&side));
    println!("dad's preset, M/S probe: M {m:+.2}, S {s:+.2} dB (Audition +10.74, +14.65)");
    assert!((m - 10.74).abs() <= 0.5 && (s - 14.65).abs() <= 0.5, "M {m:.2}, S {s:.2}");
}

#[test]
fn the_maximizer_envelope_settles_to_zero_after_an_over() {
    let frames = RATE as usize * 12;
    let mut mastering = maximized(45.0);
    mastering.prepare(RATE, 1, frames as u64, frames);
    let mut block = Planar::new(1, frames);
    block.channel_mut(0)[..RATE as usize / 10].iter_mut().for_each(|v| *v = 4.0);
    mastering.process(0, &mut block);
    let envelope = &mastering.stages.maximizer.envelope;
    assert_eq!((envelope.peak, envelope.hold, envelope.residue), (0.0, 0.0, 0.0), "subnormal tail after silence");
}
