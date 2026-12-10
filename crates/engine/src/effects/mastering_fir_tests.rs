use super::*;
use std::f64::consts::FRAC_1_SQRT_2 as BUTTERWORTH;

#[test]
fn a_butterworth_q_gives_one_over_one_plus_the_fourth_power() {
    for f in [500.0, 2_000.0, 5_000.0, 12_000.0] {
        assert!((squared_high_pass(f, 5_000.0, BUTTERWORTH) - 1.0 / (1.0 + (5_000.0 / f).powi(4))).abs() < 1e-12);
    }
}

fn response(filter: &mut ZeroPhaseHighpass, rate: u32, freq: f64) -> (f64, f64) {
    filter.reset();
    let n = rate as usize;
    let (mut real, mut imag) = (0.0, 0.0);
    let (mut dry_real, mut dry_imag) = (0.0, 0.0);
    for i in 0..n {
        let x = (2.0 * PI * freq * i as f64 / f64::from(rate)).sin() as f32;
        let (delayed, high) = filter.push(0, x);
        filter.advance();
        if i >= n / 2 {
            let phase = 2.0 * PI * freq * i as f64 / f64::from(rate);
            real += f64::from(high) * phase.sin();
            imag += f64::from(high) * phase.cos();
            dry_real += f64::from(delayed) * phase.sin();
            dry_imag += f64::from(delayed) * phase.cos();
        }
    }
    let dry = dry_real.hypot(dry_imag);
    ((real * dry_real + imag * dry_imag) / (dry * dry), (imag * dry_real - real * dry_imag) / (dry * dry))
}

#[test]
fn the_high_pass_follows_the_squared_second_order_magnitude_with_zero_phase() {
    for (rate, cutoff, q, taps) in [
        (48_000, 2_099.5, 0.746, 511),
        (48_000, 5_000.0, BUTTERWORTH, 255),
        (44_100, 2_099.5, 0.746, 511),
        (96_000, 5_000.0, BUTTERWORTH, 255),
    ] {
        let mut filter = ZeroPhaseHighpass::new(rate, cutoff, q, taps, 1);
        for freq in [200.0, 500.0, 1_000.0, 2_000.0, 3_000.0, 5_000.0, 8_000.0, 15_000.0] {
            let want = squared_high_pass(freq, cutoff, q);
            let (inphase, quadrature) = response(&mut filter, rate, freq);
            assert!((inphase - want).abs() < 0.004, "{rate} Hz, {cutoff} Hz cutoff, {freq} Hz: {inphase} vs {want}");
            assert!(quadrature.abs() < 0.004, "{rate} Hz, {freq} Hz: quadrature {quadrature}");
        }
    }
}

#[test]
fn the_dry_output_is_the_input_delayed_by_the_latency() {
    let mut filter = ZeroPhaseHighpass::new(48_000, 5_000.0, BUTTERWORTH, 255, 2);
    let input: Vec<f32> = (0..600).map(|i| ((i * 7919) % 113) as f32 / 113.0 - 0.5).collect();
    let latency = filter.latency();
    for (i, &x) in input.iter().enumerate() {
        let (delayed, _) = filter.push(1, x);
        filter.advance();
        let want = if i >= latency { input[i - latency] } else { 0.0 };
        assert_eq!(delayed.to_bits(), want.to_bits());
    }
}
