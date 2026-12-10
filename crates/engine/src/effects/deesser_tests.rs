use super::*;
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use std::f64::consts::TAU;

const RATE: u32 = 48_000;
const ROW_SECONDS: f32 = 0.6;
const STEP_SECONDS: f32 = 0.4;
const STAIRS_DB: std::ops::RangeInclusive<i32> = -25..=0;
const WINDOW_SECONDS: f32 = 0.1;
const LEVELS: [f32; 10] = [-50.0, -38.0, -30.0, -26.0, -22.0, -18.0, -14.0, -10.0, -6.0, -2.0];
const DAD_THRESHOLD_DB: f32 = -26.288;
const DAD_CENTER_HZ: f32 = 6828.4;
const DAD_BANDWIDTH_HZ: f32 = 6744.42;
const PINK_RMS_DB: f32 = -20.0;
const PINK_SECONDS: f32 = 6.0;
const PINK_FFT: usize = 4096;
const PINK_TOLERANCE_DB: f32 = 0.3;

fn deesser(mode: DeEssMode, threshold_db: f32, center_hz: f32, bandwidth_hz: f32) -> DeEsser {
    DeEsser { threshold_db, center_hz, bandwidth_hz, mode, ..DeEsser::default() }
}

fn dad(mode: DeEssMode) -> DeEsser {
    deesser(mode, DAD_THRESHOLD_DB, DAD_CENTER_HZ, DAD_BANDWIDTH_HZ)
}

fn tone(rate: u32, freq: f64, level_db: f32, frames: usize) -> Vec<f32> {
    let gain = f64::from(db_to_gain(level_db));
    (0..frames).map(|i| (gain * (TAU * freq * i as f64 / f64::from(rate)).sin()) as f32).collect()
}

fn mixed(parts: &[Vec<f32>]) -> Vec<f32> {
    (0..parts[0].len()).map(|i| parts.iter().map(|p| p[i]).sum()).collect()
}

fn sib(rate: u32, level_db: f32) -> Vec<f32> {
    let frames = (ROW_SECONDS * rate as f32) as usize;
    mixed(&[tone(rate, 1_000.0, -20.0, frames), tone(rate, 7_000.0, level_db, frames)])
}

fn step_frames(rate: u32) -> usize {
    (STEP_SECONDS * rate as f32) as usize
}

fn sib_stairs(rate: u32) -> Vec<f32> {
    let step = step_frames(rate);
    let frames = step * STAIRS_DB.count();
    let unit = tone(rate, 7_000.0, 0.0, frames);
    let stairs = (0..frames).map(|i| unit[i] * db_to_gain(2.0 * (*STAIRS_DB.start() + (i / step) as i32) as f32)).collect();
    mixed(&[tone(rate, 1_000.0, -20.0, frames), stairs])
}

fn run(mut effect: DeEsser, rate: u32, channels: &[Vec<f32>]) -> Vec<Vec<f32>> {
    let frames = channels[0].len();
    effect.prepare(rate, channels.len(), frames as u64, frames);
    let mut block = Planar::new(channels.len(), frames);
    for (c, wave) in channels.iter().enumerate() {
        block.channel_mut(c).copy_from_slice(wave);
    }
    effect.process(0, &mut block);
    (0..channels.len()).map(|c| block.channel(c).to_vec()).collect()
}

fn processed(effect: DeEsser, rate: u32, wave: &[f32]) -> Vec<f32> {
    run(effect, rate, &[wave.to_vec()]).remove(0)
}

fn gain_db_over(rate: u32, input: &[f32], output: &[f32], frames: std::ops::Range<usize>, freq: f64) -> f32 {
    let project = |wave: &[f32]| {
        frames
            .clone()
            .fold(Complex::new(0.0, 0.0), |sum, i| sum + Complex::from_polar(f64::from(wave[i]), -TAU * freq * i as f64 / f64::from(rate)))
    };
    gain_to_db((project(output).norm() / project(input).norm()) as f32)
}

fn gain_db_at(rate: u32, input: &[f32], output: &[f32], freq: f64) -> f32 {
    gain_db_over(rate, input, output, input.len() - (WINDOW_SECONDS * rate as f32) as usize..input.len(), freq)
}

fn sib_gains(effect: &DeEsser, rate: u32) -> Vec<(f32, f32)> {
    let input = sib_stairs(rate);
    let output = processed(effect.clone(), rate, &input);
    let step = step_frames(rate);
    LEVELS
        .into_iter()
        .map(|level| {
            let at = (level as i32 / 2 - *STAIRS_DB.start()) as usize * step;
            let half = at + step / 2..at + step;
            (gain_db_over(rate, &input, &output, half.clone(), 7_000.0), gain_db_over(rate, &input, &output, half, 1_000.0))
        })
        .collect()
}

fn assert_column(effect: &DeEsser, want: [(f32, f32); 10], tolerance: (f32, f32), what: &str) {
    assert_column_at(RATE, effect, want, tolerance, what);
}

fn assert_column_at(rate: u32, effect: &DeEsser, want: [(f32, f32); 10], tolerance: (f32, f32), what: &str) {
    let mut misses = Vec::new();
    for ((level, (want_7k, want_1k)), (got_7k, got_1k)) in LEVELS.into_iter().zip(want).zip(sib_gains(effect, rate)) {
        println!("{what} at {rate} Hz, {level} dBFS: 7 kHz {got_7k:.2} (Audition {want_7k:.2}), 1 kHz {got_1k:.2} (Audition {want_1k:.2})");
        if (got_7k - want_7k).abs() > tolerance.0 || (got_1k - want_1k).abs() > tolerance.1 {
            misses.push(level);
        }
    }
    assert!(misses.is_empty(), "{what} misses Audition at {misses:?} dBFS");
}

#[test]
fn broadband_lowers_the_whole_signal_by_eight_to_one_above_the_threshold() {
    let want = [
        (0.0, 0.0),
        (0.0, 0.0),
        (0.0, 0.0),
        (-0.34, -0.34),
        (-3.78, -3.78),
        (-7.27, -7.27),
        (-10.77, -10.77),
        (-14.27, -14.26),
        (-17.76, -17.76),
        (-21.25, -21.25),
    ];
    assert_column(&dad(DeEssMode::Broadband), want, (0.15, 0.15), "broadband");
}

const DAD_MULTIBAND: [(f32, f32); 10] = [
    (0.27, 0.01),
    (0.27, 0.01),
    (0.27, 0.01),
    (-0.07, 0.01),
    (-3.44, -0.01),
    (-6.80, -0.03),
    (-10.05, -0.04),
    (-13.07, -0.04),
    (-15.69, -0.05),
    (-17.75, -0.05),
];

#[test]
fn multiband_lowers_only_the_band_as_audition_renders_dads_settings() {
    assert_column(&dad(DeEssMode::Multiband), DAD_MULTIBAND, (0.3, 0.1), "dad multiband");
}

#[test]
fn dads_settings_render_audition_s_column_at_44_1_khz() {
    let want = [
        (0.39, 0.01),
        (0.39, 0.01),
        (0.39, 0.01),
        (0.02, 0.01),
        (-3.33, -0.01),
        (-6.68, -0.03),
        (-9.94, -0.04),
        (-13.00, -0.04),
        (-15.71, -0.05),
        (-17.92, -0.05),
    ];
    assert_column_at(44_100, &dad(DeEssMode::Multiband), want, (0.4, 0.1), "dad multiband");
}

#[test]
fn dads_settings_render_audition_s_column_at_96_khz() {
    let want = [
        (-0.28, 0.01),
        (-0.28, 0.01),
        (-0.28, 0.01),
        (-0.33, 0.01),
        (-3.66, -0.01),
        (-7.00, -0.03),
        (-10.18, -0.04),
        (-13.01, -0.04),
        (-15.25, -0.05),
        (-16.74, -0.05),
    ];
    assert_column_at(96_000, &dad(DeEssMode::Multiband), want, (0.4, 0.1), "dad multiband");
}

#[test]
fn the_default_band_levels_seven_khz_off_near_minus_4_5_db_as_audition_renders() {
    let columns: [(u32, f32, [f32; 10], [f32; 10]); 3] = [
        (
            44_100,
            0.2,
            [0.07, 0.07, 0.07, -0.72, -2.29, -3.29, -3.87, -4.19, -4.35, -4.44],
            [0.04, 0.04, 0.04, 0.03, 0.0, -0.01, -0.03, -0.03, -0.04, -0.04],
        ),
        (
            48_000,
            0.2,
            [0.0, 0.0, 0.0, -0.71, -2.35, -3.37, -3.94, -4.24, -4.40, -4.48],
            [0.05, 0.05, 0.05, 0.03, 0.01, -0.01, -0.03, -0.03, -0.04, -0.04],
        ),
        (
            96_000,
            0.4,
            [-0.31, -0.31, -0.31, -1.22, -2.78, -3.72, -4.22, -4.45, -4.56, -4.61],
            [0.05, 0.05, 0.05, 0.03, 0.0, -0.01, -0.03, -0.04, -0.04, -0.04],
        ),
    ];
    for (rate, tolerance, band, rest) in columns {
        let want = std::array::from_fn(|k| (band[k], rest[k]));
        assert_column_at(rate, &DeEsser::default(), want, (tolerance, 0.1), "default multiband");
    }
}

const IDLE_SETTINGS: [(f32, f32); 8] = [
    (DAD_CENTER_HZ, DAD_BANDWIDTH_HZ),
    (5_000.0, 3_000.0),
    (3_000.0, 1_000.0),
    (6_000.0, 500.0),
    (1_000.0, 100.0),
    (500.0, 100.0),
    (12_000.0, 7_500.0),
    (500.0, 7_500.0),
];

fn third_octaves() -> impl Iterator<Item = f64> {
    (0..=23).map(|k| 100.0 * 2f64.powf(f64::from(k) / 3.0))
}

#[test]
fn below_the_threshold_multiband_stays_flat_and_broadband_is_untouched() {
    let frames = (0.2 * RATE as f32) as usize;
    for (center, bandwidth) in IDLE_SETTINGS {
        let mut worst = (0.0f32, 0.0);
        for freq in third_octaves() {
            let input = tone(RATE, freq, -60.0, frames);
            let got = gain_db_at(RATE, &input, &processed(deesser(DeEssMode::Multiband, -30.0, center, bandwidth), RATE, &input), freq);
            if got.abs() > worst.0.abs() {
                worst = (got, freq);
            }
            assert_eq!(processed(deesser(DeEssMode::Broadband, -30.0, center, bandwidth), RATE, &input), input);
        }
        println!("{center}/{bandwidth}: worst idle {:+.3} dB at {:.0} Hz", worst.0, worst.1);
        assert!(worst.0.abs() <= 0.5, "{center}/{bandwidth}: {:+.2} dB at {:.0} Hz", worst.0, worst.1);
    }
}

#[test]
fn a_low_threshold_levels_the_band_off_near_minus_21_db() {
    let want = [
        (0.27, 0.01),
        (-1.82, 0.0),
        (-8.29, -0.03),
        (-11.39, -0.04),
        (-14.25, -0.05),
        (-16.65, -0.05),
        (-18.44, -0.05),
        (-19.60, -0.05),
        (-20.27, -0.05),
        (-20.63, -0.06),
    ];
    let effect = deesser(DeEssMode::Multiband, -40.0, DAD_CENTER_HZ, DAD_BANDWIDTH_HZ);
    assert_column(&effect, want, (0.5, 0.1), "threshold -40");
}

#[test]
fn a_high_threshold_starts_reducing_only_above_it() {
    let mut want = [(0.27, 0.01); 10];
    want[7..].copy_from_slice(&[(0.20, 0.01), (-3.18, -0.01), (-6.56, -0.03)]);
    let effect = deesser(DeEssMode::Multiband, -10.0, DAD_CENTER_HZ, DAD_BANDWIDTH_HZ);
    assert_column(&effect, want, (0.3, 0.1), "threshold -10");
}

#[test]
fn a_narrow_band_below_seven_khz_leaves_both_tones_near_unity() {
    let mut above_idle = [(0.0, 0.0); 10];
    above_idle[7..].copy_from_slice(&[(-0.02, 0.0), (-0.26, -0.14), (-0.43, -0.24)]);
    let effect = deesser(DeEssMode::Multiband, DAD_THRESHOLD_DB, 3_000.0, 1_000.0);
    assert_column(&effect, above_idle, (0.2, 0.2), "center 3000 bandwidth 1000, re Audition's idle +0.46 / +0.30 dB");
}

#[test]
fn sibilance_only_outputs_the_band_without_reduction_in_either_mode() {
    let mut only = dad(DeEssMode::Multiband);
    only.sibilance_only = true;
    for (level, (got_7k, got_1k)) in LEVELS.into_iter().zip(sib_gains(&only, RATE)) {
        println!("sibilance only at {level} dBFS: 7 kHz {got_7k:.2} (Audition 0.18), 1 kHz {got_1k:.2} (Audition -41.87)");
        assert!((got_7k - 0.18).abs() <= 0.3, "7 kHz at {level} dBFS: {got_7k:.2} dB");
        assert!((got_1k + 41.87).abs() <= 3.0, "1 kHz at {level} dBFS: {got_1k:.2} dB");
    }
    let input = sib(RATE, -2.0);
    let mut broadband = only.clone();
    broadband.mode = DeEssMode::Broadband;
    assert_eq!(processed(only, RATE, &input), processed(broadband, RATE, &input));
}

fn pink(rate: u32) -> Vec<f32> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut uniform = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let frames = (PINK_SECONDS * rate as f32) as usize;
    let mut white: Vec<f64> = (0..frames).map(|_| (-2.0 * uniform().ln()).sqrt() * (TAU * uniform()).cos()).collect();
    let mut planner = RealFftPlanner::<f64>::new();
    let mut spectrum = planner.plan_fft_forward(frames).make_output_vec();
    planner.plan_fft_forward(frames).process(&mut white, &mut spectrum).expect("fft");
    spectrum[0] = Complex::new(0.0, 0.0);
    for (k, bin) in spectrum.iter_mut().enumerate().skip(1) {
        *bin /= (k as f64 * f64::from(rate) / frames as f64).sqrt();
    }
    let mut wave = vec![0.0; frames];
    planner.plan_fft_inverse(frames).process(&mut spectrum, &mut wave).expect("inverse fft");
    let rms = (wave.iter().map(|v| v * v).sum::<f64>() / frames as f64).sqrt();
    let scale = f64::from(db_to_gain(PINK_RMS_DB)) / rms;
    wave.into_iter().map(|v| (v * scale) as f32).collect()
}

fn settled(wave: &[f32]) -> &[f32] {
    &wave[wave.len() / 4..]
}

fn rms_db(wave: &[f32]) -> f32 {
    let power = wave.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / wave.len() as f64;
    (10.0 * power.log10()) as f32
}

fn transfer_db(rate: u32, input: &[f32], output: &[f32], freqs: &[f64]) -> Vec<f32> {
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(PINK_FFT);
    let window: Vec<f64> = (0..PINK_FFT).map(|i| 0.5 - 0.5 * (TAU * i as f64 / PINK_FFT as f64).cos()).collect();
    let bins = PINK_FFT / 2 + 1;
    let (mut cross, mut power) = (vec![Complex::new(0.0, 0.0); bins], vec![0.0; bins]);
    let spectrum = |frame: &[f32]| {
        let mut buffer: Vec<f64> = frame.iter().zip(&window).map(|(v, w)| f64::from(*v) * w).collect();
        let mut out = fft.make_output_vec();
        fft.process(&mut buffer, &mut out).expect("fft");
        out
    };
    for at in (0..=input.len() - PINK_FFT).step_by(PINK_FFT / 2) {
        let (x, y) = (spectrum(&input[at..at + PINK_FFT]), spectrum(&output[at..at + PINK_FFT]));
        for k in 0..bins {
            cross[k] += y[k] * x[k].conj();
            power[k] += x[k].norm_sqr();
        }
    }
    freqs
        .iter()
        .map(|f| {
            let at = f * PINK_FFT as f64 / f64::from(rate);
            let (k, frac) = (at.floor() as usize, at.fract());
            let gain = |k: usize| cross[k].norm() / power[k];
            gain_to_db((gain(k) * (1.0 - frac) + gain(k + 1) * frac) as f32)
        })
        .collect()
}

#[test]
fn pink_noise_is_lowered_as_audition_measured_in_broadband() {
    let input = pink(RATE);
    let output = processed(dad(DeEssMode::Broadband), RATE, &input);
    let got = rms_db(settled(&output)) - rms_db(settled(&input));
    println!("broadband pink: {got:.2} dB (Audition -2.42)");
    assert!((got + 2.42).abs() <= PINK_TOLERANCE_DB, "broadband pink {got:.2} dB, want -2.42");
}

#[test]
fn pink_noise_is_shaped_as_audition_measured_in_multiband() {
    let freqs = [1_000.0, 2_000.0, 3_000.0, 3_500.0, 4_000.0, 5_000.0, 6_000.0, 7_000.0, 8_000.0, 10_000.0, 12_000.0, 15_000.0];
    let want = [-0.01, -0.13, -0.78, -1.24, -1.65, -2.10, -2.18, -2.15, -1.97, -1.30, -0.55, -0.09];
    let input = pink(RATE);
    let output = processed(dad(DeEssMode::Multiband), RATE, &input);
    let got = transfer_db(RATE, settled(&input), settled(&output), &freqs);
    for ((freq, got), want) in freqs.iter().zip(got).zip(want) {
        println!("multiband pink at {freq} Hz: {got:.2} dB (Audition {want:.2})");
        assert!((got - want).abs() <= PINK_TOLERANCE_DB, "multiband pink at {freq} Hz: {got:.2} dB, want {want:.2}");
    }
}

fn band_and_rest_gains_db(effect: DeEsser, rate: u32, inside: f64, outside: f64) -> (f32, f32) {
    let frames = (ROW_SECONDS * rate as f32) as usize;
    let input = mixed(&[tone(rate, inside, -2.0, frames), tone(rate, outside, -30.0, frames)]);
    let output = processed(effect, rate, &input);
    assert!(output.iter().all(|v| v.is_finite()));
    (gain_db_at(rate, &input, &output, inside), gain_db_at(rate, &input, &output, outside))
}

#[test]
fn a_narrow_band_reads_a_tone_at_its_center_at_the_tone_level() {
    for (center, bandwidth) in [(500.0, 100.0), (5_000.0, 100.0), (6_000.0, 500.0), (10_000.0, 100.0)] {
        let input = tone(RATE, f64::from(center), -10.0, (ROW_SECONDS * RATE as f32) as usize);
        let output = processed(deesser(DeEssMode::Broadband, -40.0, center, bandwidth), RATE, &input);
        let got = gain_db_at(RATE, &input, &output, f64::from(center));
        assert!((got + 26.25).abs() <= 0.3, "{center} Hz, {bandwidth} Hz wide: {got:.2} dB");
    }
}

fn rise_and_fall(rate: u32) -> Vec<(f32, f32)> {
    let level_at = |i: usize| if (rate as usize..2 * rate as usize).contains(&i) { -10.0 } else { -50.0 };
    let unit = tone(rate, 7_000.0, 0.0, 4 * rate as usize);
    let input: Vec<f32> = unit.iter().enumerate().map(|(i, v)| v * db_to_gain(level_at(i))).collect();
    let output = processed(DeEsser { mode: DeEssMode::Broadband, ..DeEsser::default() }, rate, &input);
    (0..input.len()).filter(|&i| unit[i].abs() >= 0.8).map(|i| (i as f32 / rate as f32, output[i] / input[i])).collect()
}

fn gain_near(trace: &[(f32, f32)], seconds: f32) -> f32 {
    trace.iter().min_by(|a, b| (a.0 - seconds).abs().total_cmp(&(b.0 - seconds).abs())).map_or(f32::NAN, |p| p.1)
}

fn e_fold_ms(trace: &[(f32, f32)], from: f32, settled: f32) -> f32 {
    let gap = |g: f32| (g - settled).abs();
    let start = gap(gain_near(trace, from));
    trace.iter().find(|p| p.0 >= from && gap(p.1) <= start / std::f32::consts::E).map_or(f32::NAN, |p| 1000.0 * (p.0 - from))
}

#[test]
fn the_detector_rises_and_falls_as_audition_s_default_attack_and_release() {
    let rise = [(10.0, -1.98), (20.0, -3.32), (50.0, -6.91), (100.0, -11.27)];
    let fall = [(50.0, -2.96), (100.0, -0.97), (200.0, -0.13), (300.0, -0.02)];
    for rate in [44_100, 48_000, 96_000] {
        let trace = rise_and_fall(rate);
        for (start, points, tolerance) in [(1.0, &rise[..], 0.7), (2.0, &fall[..], 0.5)] {
            for &(ms, want) in points {
                let got = gain_to_db(gain_near(&trace, start + ms / 1000.0));
                println!("{rate} Hz, {ms} ms after the step at {start} s: {got:.2} dB (Audition {want:.2})");
                assert!(
                    (got - want).abs() <= tolerance,
                    "{rate} Hz, {ms} ms after {start} s: {got:.2} dB, Audition {want:.2} (it acts 2 to 5 ms early)"
                );
            }
        }
        let (attack, release) = (e_fold_ms(&trace, 1.02, gain_near(&trace, 1.95)), e_fold_ms(&trace, 2.02, 1.0));
        println!("{rate} Hz: attack e-fold {attack:.1} ms (Audition 49.6), release e-fold {release:.1} ms (Audition 50.0)");
        assert!((attack - 49.6).abs() <= 3.0, "{rate} Hz: attack e-fold {attack:.1} ms");
        assert!((release - 50.0).abs() <= 3.0, "{rate} Hz: release e-fold {release:.1} ms");
    }
}

#[test]
fn a_band_whose_lower_edge_falls_below_zero_becomes_a_low_pass() {
    for rate in [44_100, 48_000, 96_000] {
        let effect = deesser(DeEssMode::Multiband, -30.0, 500.0, 7_500.0);
        let (band, rest) = band_and_rest_gains_db(effect, rate, 300.0, 12_000.0);
        assert!(band < -15.0, "{rate} Hz: 300 Hz {band:.2} dB");
        assert!(rest.abs() < 1.0, "{rate} Hz: 12 kHz {rest:.2} dB");
    }
}

#[test]
fn a_band_whose_upper_edge_reaches_nyquist_becomes_a_high_pass() {
    let effect = deesser(DeEssMode::Multiband, -30.0, 9_000.0, 7_000.0);
    let (band, rest) = band_and_rest_gains_db(effect, 22_050, 10_000.0, 1_000.0);
    assert!(band < -15.0, "10 kHz {band:.2} dB");
    assert!(rest.abs() < 0.2, "1 kHz {rest:.2} dB");
}

#[test]
fn stereo_channels_share_the_gain_of_the_louder_band_as_audition_measured() {
    let frames = (ROW_SECONDS * RATE as f32) as usize;
    let (left, right) = (tone(RATE, 7_000.0, -10.0, frames), tone(RATE, 7_000.0, -40.0, frames));
    let effect = DeEsser { mode: DeEssMode::Broadband, ..DeEsser::default() };
    let out = run(effect, RATE, &[left.clone(), right.clone()]);
    let (left_db, right_db) = (gain_db_at(RATE, &left, &out[0], 7_000.0), gain_db_at(RATE, &right, &out[1], 7_000.0));
    assert!((left_db + 15.31).abs() <= 0.3, "left {left_db:.2} dB, Audition -15.31");
    assert!((right_db - left_db).abs() <= 0.01, "right {right_db:.2} dB, left {left_db:.2} dB");
}

#[test]
fn multiband_leaves_a_channel_without_band_content_untouched() {
    let frames = (ROW_SECONDS * RATE as f32) as usize;
    let (left, right) = (tone(RATE, 7_000.0, -10.0, frames), tone(RATE, 1_000.0, -20.0, frames));
    let out = run(DeEsser::default(), RATE, &[left.clone(), right.clone()]);
    let (left_db, right_db) = (gain_db_at(RATE, &left, &out[0], 7_000.0), gain_db_at(RATE, &right, &out[1], 1_000.0));
    assert!((left_db + 4.25).abs() <= 0.3, "left 7 kHz {left_db:.2} dB, Audition -4.25");
    assert!((right_db + 0.03).abs() <= 0.1, "right 1 kHz {right_db:.2} dB, Audition -0.03");
}

#[test]
fn stereo_channels_share_one_gain_from_the_louder_band() {
    let frames = (ROW_SECONDS * RATE as f32) as usize;
    let (left, right) = (tone(RATE, 7_000.0, -2.0, frames), tone(RATE, 1_000.0, -20.0, frames));
    let out = run(dad(DeEssMode::Broadband), RATE, &[left.clone(), right.clone()]);
    let (left_db, right_db) = (gain_db_at(RATE, &left, &out[0], 7_000.0), gain_db_at(RATE, &right, &out[1], 1_000.0));
    assert!((left_db + 21.25).abs() <= 0.15, "left {left_db:.2} dB");
    assert!((right_db - left_db).abs() <= 0.01, "right {right_db:.2} dB, left {left_db:.2} dB");
}

#[test]
fn a_non_finite_or_huge_sample_leaves_the_output_finite_and_the_gain_unlatched() {
    for bad in [f32::INFINITY, f32::NAN, f32::MAX] {
        let clean = sib(RATE, -2.0);
        let mut input = clean.clone();
        input[clean.len() / 2] = bad;
        let output = processed(dad(DeEssMode::Multiband), RATE, &input);
        assert!(output.iter().all(|v| v.is_finite()), "{bad}");
        let (band, rest) = (gain_db_at(RATE, &clean, &output, 7_000.0), gain_db_at(RATE, &clean, &output, 1_000.0));
        assert!((band + 17.75).abs() <= 0.3, "{bad}: 7 kHz {band:.2} dB");
        assert!((rest + 0.05).abs() <= 0.1, "{bad}: 1 kHz {rest:.2} dB");
    }
}

#[test]
fn a_band_above_nyquist_passes_the_audio_through() {
    for (rate, center, bandwidth) in [
        (8_000, 5_000.0, 100.0),
        (22_050, 11_500.0, 500.0),
        (22_050, 12_000.0, 100.0),
        (22_050, 12_000.0, 3_000.0),
        (22_050, 11_000.0, 1_000.0),
        (8_000, 5_000.0, 2_000.0),
        (8_000, 4_000.0, 500.0),
    ] {
        let input = tone(rate, 440.0, -20.0, (ROW_SECONDS * rate as f32) as usize);
        for mode in [DeEssMode::Broadband, DeEssMode::Multiband] {
            let output = processed(deesser(mode, -30.0, center, bandwidth), rate, &input);
            let worst = input.iter().zip(&output).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
            assert!(worst <= 1e-6, "{rate} Hz, {center} / {bandwidth}, {mode:?}: off by {worst}");
        }
    }
}

#[test]
fn moving_the_low_edge_below_twenty_hz_live_keeps_the_high_skirt_state() {
    let input = tone(RATE, 600.0, -6.0, RATE as usize);
    let (switch, block) = (RATE as usize / 2, 480);
    let mut effect = deesser(DeEssMode::Multiband, -30.0, 500.0, 1_000.0);
    effect.sibilance_only = true;
    effect.prepare(RATE, 1, 0, block);
    let mut settings = EffectSettings::of(crate::EffectKind::DeEsser);
    settings.values = vec![-30.0, 500.0, 1_100.0, 1.0];
    let mut output = Vec::with_capacity(input.len());
    for (k, chunk) in input.chunks(block).enumerate() {
        if k * block == switch {
            effect.retune(&settings, RATE);
        }
        let mut planar = Planar::new(1, chunk.len());
        planar.channel_mut(0).copy_from_slice(chunk);
        effect.process(0, &mut planar);
        output.extend_from_slice(planar.channel(0));
    }
    let step = |range: std::ops::Range<usize>| output[range].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
    let (steady, at_switch) = (step(switch - 2_000..switch - 1), step(switch - 1..switch + 2_000));
    assert!(at_switch <= 2.0 * steady, "step {at_switch:.3} at the switch, {steady:.3} before");
}

#[test]
fn silence_stays_silent_and_leaves_no_subnormal_level() {
    let mut effect = dad(DeEssMode::Multiband);
    effect.prepare(RATE, 2, 0, 512);
    let loud = tone(RATE, 7_000.0, -2.0, 512);
    let mut block = Planar::new(2, 512);
    for k in 0..2_000 {
        for c in 0..2 {
            block.channel_mut(c).copy_from_slice(if k == 0 { &loud } else { &[0.0; 512] });
        }
        effect.process(0, &mut block);
    }
    assert!(!effect.level.is_subnormal(), "level parked at {:e}", effect.level);
    assert!((0..2).all(|c| block.channel(c).iter().all(|v| v.abs() < 1e-20)));
}
