use super::*;
use crate::{AudioData, Peaks};
use std::f64::consts::TAU;
use std::sync::Arc;

fn sine(rate: u32, seconds: f64, peak_db: f64, silence: f64) -> Session {
    let amp = 10f64.powf(peak_db / 20.0);
    let tone = (f64::from(rate) * seconds) as usize;
    let quiet = (f64::from(rate) * silence) as usize;
    let channel: Vec<f32> = (0..tone)
        .map(|i| (amp * (TAU * 1_000.0 * i as f64 / f64::from(rate)).sin()) as f32)
        .chain(std::iter::repeat_n(0.0, quiet))
        .collect();
    let data = AudioData::from_vecs(rate, vec![channel.clone(), channel]);
    Session::single(Arc::new(Peaks::build(Arc::new(data))), "a")
}

#[test]
fn k_weighting_matches_the_standard_at_48_khz() {
    let close = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-8);
    let s = shelf(48_000);
    let h = high_pass(48_000);

    assert!(close(&s.b, &[1.535_124_859_586_97, -2.691_696_189_406_38, 1.198_392_810_852_85]), "{s:?}");
    assert!(close(&s.a, &[-1.690_659_293_182_41, 0.732_480_774_215_85]), "{s:?}");
    assert!(close(&h.b, &[1.0, -2.0, 1.0]), "{h:?}");
    assert!(close(&h.a, &[-1.990_047_454_833_98, 0.990_072_250_366_21]), "{h:?}");
}

#[test]
fn ebu_case_one_reads_minus_23_lufs() {
    for rate in [48_000, 44_100] {
        let got = loudness(&sine(rate, 20.0, -23.0, 0.0), Span::at(0));

        println!("{rate} Hz, -23 dBFS sine: {got:.4} LUFS");
        assert!((got + 23.0).abs() < 0.1, "{rate}: {got}");
    }
}

#[test]
fn a_sine_ten_db_lower_reads_minus_33_lufs() {
    let got = loudness(&sine(48_000, 20.0, -33.0, 0.0), Span::at(0));

    println!("48000 Hz, -33 dBFS sine: {got:.4} LUFS");
    assert!((got + 33.0).abs() < 0.1, "{got}");
}

#[test]
fn silence_is_gated_out_of_the_measurement() {
    let plain = loudness(&sine(48_000, 10.0, -23.0, 0.0), Span::at(0));
    let half_silent = loudness(&sine(48_000, 10.0, -23.0, 10.0), Span::at(0));

    println!("plain {plain:.4} LUFS, with silent half {half_silent:.4} LUFS");
    assert!((plain - half_silent).abs() < 0.1, "{plain} vs {half_silent}");
}

#[test]
fn pure_silence_reads_minus_infinity() {
    let data = AudioData::from_vecs(48_000, vec![vec![0.0; 48_000]]);
    let s = Session::single(Arc::new(Peaks::build(Arc::new(data))), "a");

    assert_eq!(loudness(&s, Span::at(0)), f64::NEG_INFINITY);
}
