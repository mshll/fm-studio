use super::super::{Amplify, apply};
use super::*;
use crate::{AudioData, Document, Peaks, render_all};
use realfft::RealFftPlanner;
use std::f64::consts::TAU;
use std::sync::Arc;

const RATE: u32 = 48_000;

fn tone(hz: f64, amp: f32, frames: usize) -> Vec<f32> {
    (0..frames).map(|i| amp * (TAU * hz * i as f64 / f64::from(RATE)).sin() as f32).collect()
}

fn noise(amp: f32, frames: usize, seed: u32) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            amp * ((state >> 8) as f32 / (1u32 << 23) as f32 - 1.0)
        })
        .collect()
}

fn add(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x + y).collect()
}

fn session(channels: Vec<Vec<f32>>) -> Session {
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, channels)))), "a")
}

fn channel(session: &Session, c: usize) -> Vec<f32> {
    let channels = session.channels;
    let mut out = vec![0.0; session.frames() as usize * channels];
    render_all(session, 0, &mut out, channels);
    out.iter().skip(c).step_by(channels).copied().collect()
}

fn rms(v: &[f32]) -> f64 {
    (v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / v.len().max(1) as f64).sqrt()
}

fn db(ratio: f64) -> f64 {
    20.0 * ratio.max(1e-30).log10()
}

fn level_at(v: &[f32], hz: f64) -> f64 {
    let (re, im) = v.iter().enumerate().fold((0.0, 0.0), |(re, im), (i, x)| {
        let phase = TAU * hz * i as f64 / f64::from(RATE);
        (re + f64::from(*x) * phase.cos(), im + f64::from(*x) * phase.sin())
    });
    2.0 * (re * re + im * im).sqrt() / v.len() as f64
}

fn band_power(v: &[f32], low: f64, high: f64) -> (f64, f64) {
    let n = v.len();
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(n);
    let mut input: Vec<f64> = v.iter().enumerate().map(|(i, x)| f64::from(*x) * (0.5 - 0.5 * (TAU * i as f64 / n as f64).cos())).collect();
    let mut spectrum = fft.make_output_vec();
    fft.process(&mut input, &mut spectrum).unwrap();
    let bin_hz = f64::from(RATE) / n as f64;
    spectrum.iter().enumerate().fold((0.0, 0.0), |(inside, outside), (k, x)| {
        let hz = k as f64 * bin_hz;
        if (low..=high).contains(&hz) { (inside + x.norm_sqr(), outside) } else { (inside, outside + x.norm_sqr()) }
    })
}

fn tones() -> Vec<f32> {
    add(&tone(1_000.0, 0.25, 96_000), &tone(5_000.0, 0.25, 96_000))
}

#[test]
fn a_spectral_delete_leaves_every_sample_outside_the_box_time_bit_identical() {
    let input = session(vec![tones(), tones()]);
    let span = Span::between(24_000, 48_000);

    let (out, changed) = spectral_delete(&input, span, Band { low_hz: 4_000.0, high_hz: 6_000.0 }).unwrap();

    assert_eq!(changed, span);
    for c in 0..2 {
        let (x, y) = (channel(&input, c), channel(&out, c));
        assert_eq!(x[..24_000], y[..24_000]);
        assert_eq!(x[48_000..], y[48_000..]);
    }
}

#[test]
fn a_spectral_delete_removes_the_band_and_keeps_the_rest_of_the_box() {
    let input = session(vec![tones()]);
    let span = Span::between(24_000, 48_000);

    let (out, _) = spectral_delete(&input, span, Band { low_hz: 4_000.0, high_hz: 6_000.0 }).unwrap();

    let (x, y) = (channel(&input, 0), channel(&out, 0));
    let inner = 26_000..46_000;
    let removed = db(level_at(&y[inner.clone()], 5_000.0) / level_at(&x[inner.clone()], 5_000.0));
    let kept = db(level_at(&y[inner.clone()], 1_000.0) / level_at(&x[inner], 1_000.0));
    assert!(removed < -60.0, "5 kHz changed by {removed:.1} dB");
    assert!(kept.abs() < 0.01, "1 kHz changed by {kept:.3} dB");
}

#[test]
fn a_spectral_delete_leaks_little_outside_the_band() {
    let bed = add(&tones(), &noise(0.05, 96_000, 7));
    let input = session(vec![bed]);
    let span = Span::between(24_000, 48_000);
    let (low, high) = (4_000.0, 6_000.0);

    let (out, _) = spectral_delete(&input, span, Band { low_hz: low, high_hz: high }).unwrap();

    let (x, y) = (channel(&input, 0), channel(&out, 0));
    let change: Vec<f32> = y[24_000..48_000].iter().zip(&x[24_000..48_000]).map(|(a, b)| a - b).collect();
    let (inside, outside) = band_power(&change, low, high);
    let leakage = 10.0 * (outside / inside).log10();
    assert!(leakage < -30.0, "leakage {leakage:.1} dB");
}

#[test]
fn a_full_band_delete_silences_the_middle_of_the_box() {
    let input = session(vec![tones()]);
    let span = Span::between(24_000, 48_000);

    let (out, _) = spectral_delete(&input, span, Band::FULL).unwrap();

    let y = channel(&out, 0);
    assert!(y[25_000..47_000].iter().all(|v| *v == 0.0));
}

#[test]
fn an_effect_restricted_to_a_box_changes_only_the_band_inside_it() {
    let input = session(vec![tones()]);
    let span = Span::between(24_000, 48_000);
    let (quieter, _) = apply(&input, span, &mut Amplify::by(-12.0)).unwrap();

    let (out, changed) = spectral_restrict(&input, &quieter, span, Band { low_hz: 4_000.0, high_hz: 6_000.0 }).unwrap();

    let (x, y) = (channel(&input, 0), channel(&out, 0));
    let inner = 26_000..46_000;
    let high = db(level_at(&y[inner.clone()], 5_000.0) / level_at(&x[inner.clone()], 5_000.0));
    let low = db(level_at(&y[inner.clone()], 1_000.0) / level_at(&x[inner], 1_000.0));
    assert_eq!(changed, span);
    assert!((high + 12.0).abs() < 0.05, "5 kHz changed by {high:.2} dB");
    assert!(low.abs() < 0.01, "1 kHz changed by {low:.3} dB");
    assert_eq!(x[..24_000], y[..24_000]);
    assert_eq!(x[48_000..], y[48_000..]);
}

fn click(frames: usize, at: usize) -> Vec<f32> {
    let mut v = vec![0.0; frames];
    for (i, s) in v[at..at + 48].iter_mut().enumerate() {
        let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
        *s = sign * 0.8 * (1.0 - i as f32 / 48.0);
    }
    v
}

#[test]
fn heal_removes_a_click_from_a_tone() {
    let clean = add(&tone(440.0, 0.3, 96_000), &tone(2_500.0, 0.1, 96_000));
    let clicked = add(&clean, &click(96_000, 48_000));
    let input = session(vec![clicked.clone()]);
    let span = Span::between(47_760, 48_288);

    let (out, changed) = spectral_heal(&input, span, Band::FULL).unwrap();

    let y = channel(&out, 0);
    let boxed = 47_760..48_288;
    let residual: Vec<f32> = y[boxed.clone()].iter().zip(&clean[boxed.clone()]).map(|(a, b)| a - b).collect();
    let spike: Vec<f32> = clicked[boxed.clone()].iter().zip(&clean[boxed]).map(|(a, b)| a - b).collect();
    let residual_db = db(rms(&residual) / rms(&spike));
    assert_eq!(changed, span);
    assert!(residual_db < -30.0, "click residual {residual_db:.1} dB");
    assert_eq!(clicked[..47_760], y[..47_760]);
    assert_eq!(clicked[48_288..], y[48_288..]);
}

#[test]
fn heal_fills_a_click_in_noise_at_the_surrounding_level() {
    let clean = noise(0.1, 96_000, 3);
    let input = session(vec![add(&clean, &click(96_000, 48_000))]);
    let span = Span::between(47_760, 48_288);

    let (out, _) = spectral_heal(&input, span, Band::FULL).unwrap();

    let y = channel(&out, 0);
    let level = db(rms(&y[47_760..48_288]) / rms(&clean[47_760..48_288]));
    assert!(level.abs() < 3.0, "healed level {level:.1} dB re clean");
}

#[test]
fn heal_in_a_band_leaves_the_other_frequencies_alone() {
    let clean = tones();
    let chirp: Vec<f32> =
        tone(5_000.0, 0.5, 96_000).iter().enumerate().map(|(i, v)| if (48_000..48_480).contains(&i) { *v } else { 0.0 }).collect();
    let input = session(vec![add(&clean, &chirp)]);
    let span = Span::between(47_900, 48_580);

    let (out, _) = spectral_heal(&input, span, Band { low_hz: 4_000.0, high_hz: 6_000.0 }).unwrap();

    let y = channel(&out, 0);
    let low = db(level_at(&y[47_900..48_580], 1_000.0) / level_at(&clean[47_900..48_580], 1_000.0));
    let high = db(level_at(&y[47_900..48_580], 5_000.0) / level_at(&clean[47_900..48_580], 5_000.0));
    assert!(low.abs() < 0.5, "1 kHz changed by {low:.2} dB");
    assert!(high.abs() < 1.0, "5 kHz healed to {high:.2} dB re clean");
}

#[test]
fn heal_at_the_file_start_draws_from_the_right() {
    let clean = tone(440.0, 0.3, 48_000);
    let input = session(vec![add(&clean, &click(48_000, 0))]);

    let (out, _) = spectral_heal(&input, Span::between(0, 240), Band::FULL).unwrap();

    let y = channel(&out, 0);
    let level = db(rms(&y[0..240]) / rms(&clean[0..240]));
    assert!(level.abs() < 1.0, "healed level {level:.1} dB re clean");
}

#[test]
fn heal_at_the_file_end_draws_from_the_left() {
    let clean = tone(440.0, 0.3, 48_000);
    let input = session(vec![add(&clean, &click(48_000, 47_900))]);

    let (out, _) = spectral_heal(&input, Span::between(47_800, 48_000), Band::FULL).unwrap();

    let y = channel(&out, 0);
    let level = db(rms(&y[47_800..48_000]) / rms(&clean[47_800..48_000]));
    assert!(level.abs() < 1.0, "healed level {level:.1} dB re clean");
}

#[test]
fn heal_refuses_a_box_longer_than_the_limit() {
    let frames = (MAX_HEAL_SECONDS as usize + 1) * RATE as usize;
    let input = session(vec![vec![0.0; frames]]);

    assert!(spectral_heal(&input, Span::between(0, frames as u64), Band::FULL).is_err());
}

#[test]
fn an_empty_span_changes_nothing() {
    let input = session(vec![tones()]);

    let (out, span) = spectral_delete(&input, Span::at(100), Band::FULL).unwrap();

    assert!(span.is_empty());
    assert_eq!(channel(&input, 0), channel(&out, 0));
}

#[test]
fn undo_after_a_spectral_edit_restores_the_samples_bit_for_bit() {
    let mut doc = Document::new(session(vec![tones()]));
    let before = channel(doc.session(), 0);
    let (next, span) = spectral_heal(doc.session(), Span::between(30_000, 30_500), Band::FULL).unwrap();

    doc.commit(span, next);
    doc.undo(Span::at(0));

    assert_eq!(channel(doc.session(), 0), before);
}

#[test]
fn a_box_narrower_than_the_analysis_bins_still_removes_its_band() {
    let input = session(vec![add(&tone(55.0, 0.25, 96_000), &tone(1_000.0, 0.25, 96_000))]);

    let (out, _) = spectral_delete(&input, Span::between(24_000, 72_000), Band { low_hz: 50.0, high_hz: 60.0 }).unwrap();

    let (x, y) = (channel(&input, 0), channel(&out, 0));
    let inner = 30_000..66_000;
    let removed = db(level_at(&y[inner.clone()], 55.0) / level_at(&x[inner.clone()], 55.0));
    let kept = db(level_at(&y[inner.clone()], 1_000.0) / level_at(&x[inner], 1_000.0));
    assert!(removed < -20.0, "55 Hz changed by {removed:.1} dB");
    assert!(kept.abs() < 0.01, "1 kHz changed by {kept:.3} dB");
}

#[test]
fn heal_near_the_file_start_matches_the_level_around_it() {
    let clean = noise(0.1, 96_000, 11);
    let input = session(vec![add(&clean, &click(96_000, 2_700))]);
    let span = Span::between(2_600, 2_900);

    let (out, _) = spectral_heal(&input, span, Band::FULL).unwrap();

    let y = channel(&out, 0);
    let level = db(rms(&y[2_600..2_900]) / rms(&clean[..20_000]));
    assert!(level.abs() < 2.0, "healed level {level:.1} dB re the bed");
}

#[test]
fn a_delete_longer_than_one_chunk_is_seamless_across_the_chunk_edge() {
    let frames = 4 * RATE as usize;
    let input = session(vec![add(&tone(1_000.0, 0.25, frames), &tone(5_000.0, 0.25, frames))]);
    let span = Span::between(12_000, 12_000 + 3 * u64::from(RATE));

    let (out, _) = spectral_delete(&input, span, Band { low_hz: 4_000.0, high_hz: 6_000.0 }).unwrap();

    let (x, y) = (channel(&input, 0), channel(&out, 0));
    let edge = 12_000 + CHUNK as usize;
    let across = edge - 4_800..edge + 4_800;
    let removed = db(level_at(&y[across.clone()], 5_000.0) / level_at(&x[across.clone()], 5_000.0));
    let kept = db(level_at(&y[across.clone()], 1_000.0) / level_at(&x[across], 1_000.0));
    assert!(removed < -60.0, "5 kHz changed by {removed:.1} dB across the chunk edge");
    assert!(kept.abs() < 0.01, "1 kHz changed by {kept:.3} dB across the chunk edge");
}

#[test]
fn a_band_extract_plus_the_band_delete_rebuild_the_original() {
    let x = tones();
    let span = Span::between(24_000, 72_000);
    let band = Band { low_hz: 4_000.0, high_hz: 6_000.0 };
    let original = session(vec![x.clone()]);

    let extracted = channel(&spectral_extract(&original, span, band).unwrap(), 0);
    let deleted = channel(&spectral_delete(&original, span, band).unwrap().0, 0);

    let worst = (0..x.len()).map(|i| (extracted[i] + deleted[i] - x[i]).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-5, "{worst}");
    assert!(extracted[..24_000].iter().chain(&extracted[72_000..]).all(|v| *v == 0.0));
}

#[test]
fn a_band_extract_keeps_the_band_and_drops_the_rest() {
    let span = Span::between(24_000, 72_000);
    let band = Band { low_hz: 4_000.0, high_hz: 6_000.0 };

    let extracted = channel(&spectral_extract(&session(vec![tones()]), span, band).unwrap(), 0);

    let inner = &extracted[30_000..66_000];
    let (kept, dropped) = (db(level_at(inner, 5_000.0) / 0.25), db(level_at(inner, 1_000.0) / 0.25));
    println!("band extract: 5 kHz {kept:.2} dB, 1 kHz {dropped:.1} dB");
    assert!(kept.abs() < 0.1, "{kept}");
    assert!(dropped < -60.0, "{dropped}");
}

#[test]
fn band_only_over_the_full_band_is_the_session_itself() {
    let original = session(vec![tones()]);

    let view = band_only(&original, Span::between(0, 96_000), Band::FULL).unwrap();

    assert!(matches!(view, Cow::Borrowed(_)));
}
