use super::*;

const RATE: u32 = 48_000;

fn gain_db(mut filter: Biquad, freq: f32) -> f64 {
    let sine = |i: usize| (std::f64::consts::TAU * f64::from(freq) * i as f64 / f64::from(RATE)).sin() as f32;
    let settle = RATE as usize;
    let (mut input, mut output) = (0.0f64, 0.0f64);
    for i in 0..settle * 2 {
        let x = sine(i);
        let y = filter.process(x);
        if i >= settle {
            input += f64::from(x).powi(2);
            output += f64::from(y).powi(2);
        }
    }
    10.0 * (output / input).log10()
}

#[test]
fn a_peaking_filter_reaches_its_gain_at_the_centre_frequency() {
    let measured = gain_db(Biquad::peaking(RATE, 1_000.0, 1.0, 6.0), 1_000.0);
    assert!((measured - 6.0).abs() < 0.05, "{measured} dB");
}

#[test]
fn a_peaking_filter_leaves_far_frequencies_alone() {
    let measured = gain_db(Biquad::peaking(RATE, 1_000.0, 4.0, 12.0), 12_000.0);
    assert!(measured.abs() < 0.1, "{measured} dB");
}

#[test]
fn a_notch_removes_its_frequency() {
    let measured = gain_db(Biquad::notch(RATE, 50.0, 30.0), 50.0);
    assert!(measured < -40.0, "{measured} dB");
}

#[test]
fn shelves_reach_their_gain_far_into_the_shelf() {
    let low = gain_db(Biquad::low_shelf(RATE, 1_000.0, 0.707, -9.0), 30.0);
    let high = gain_db(Biquad::high_shelf(RATE, 1_000.0, 0.707, 9.0), 20_000.0);
    assert!((low + 9.0).abs() < 0.1, "{low} dB");
    assert!((high - 9.0).abs() < 0.1, "{high} dB");
}

#[test]
fn pass_filters_cut_the_far_side_of_their_corner() {
    let low = gain_db(Biquad::low_pass(RATE, 1_000.0, 0.707), 10_000.0);
    let high = gain_db(Biquad::high_pass(RATE, 1_000.0, 0.707), 100.0);
    assert!(low < -35.0, "{low} dB");
    assert!(high < -35.0, "{high} dB");
}
