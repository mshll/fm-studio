use super::*;
use crate::effects::apply;
use crate::{AudioData, Peaks, Session, Span, render_all};
use std::sync::Arc;

const RATE: u32 = 48_000;

fn sine(freq: f32) -> Session {
    let wave: Vec<f32> = (0..RATE as usize * 2)
        .map(|i| 0.5 * (std::f32::consts::TAU * freq * i as f32 / RATE as f32).sin())
        .collect();
    let data = AudioData::from_vecs(RATE, vec![wave.clone(), wave]);
    Session::single(Arc::new(Peaks::build(Arc::new(data))), "sine")
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize * session.channels];
    render_all(session, 0, &mut out, session.channels);
    out
}

fn tail_rms(session: &Session) -> f64 {
    let out = rendered(session);
    let tail = &out[out.len() / 2..];
    (tail.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / tail.len() as f64).sqrt()
}

fn change_db(eq: &mut Eq, freq: f32) -> f64 {
    let session = sine(freq);
    let (out, _) = apply(&session, Span::at(0), eq).unwrap();
    20.0 * (tail_rms(&out) / tail_rms(&session)).log10()
}

fn with_band(band: usize, gain_db: f32) -> Eq {
    let mut eq = Eq::default();
    eq.bands[band].gain_db = gain_db;
    eq
}

#[test]
fn a_peak_band_changes_its_own_frequency_by_its_gain() {
    for band in 2..=6 {
        for gain in [6.0, -9.0] {
            let mut eq = with_band(band, gain);
            let freq = eq.bands[band].freq;
            let measured = change_db(&mut eq, freq);
            assert!(
                (measured - f64::from(gain)).abs() < 0.2,
                "band {band} {gain} dB: {measured} dB"
            );
        }
    }
}

#[test]
fn a_shelf_band_reaches_half_its_gain_at_its_frequency() {
    for band in [1, 7] {
        for gain in [6.0, -9.0] {
            let mut eq = with_band(band, gain);
            let freq = eq.bands[band].freq;
            let measured = change_db(&mut eq, freq);
            assert!(
                (measured - f64::from(gain) / 2.0).abs() < 0.2,
                "band {band} {gain} dB: {measured} dB"
            );
        }
    }
}

#[test]
fn a_shelf_band_reaches_its_full_gain_inside_the_shelf() {
    for (band, corner, freq) in [(1, 100.0, 25.0), (7, 8_000.0, 20_000.0)] {
        for gain in [6.0, -9.0] {
            let mut eq = with_band(band, gain);
            eq.bands[band].freq = corner;
            let measured = change_db(&mut eq, freq);
            assert!(
                (measured - f64::from(gain)).abs() < 0.2,
                "band {band} {gain} dB at {freq} Hz: {measured} dB"
            );
        }
    }
}

#[test]
fn a_peak_band_barely_touches_two_octaves_away() {
    for band in 3..=5 {
        for gain in [6.0, -9.0] {
            let mut eq = with_band(band, gain);
            let freq = eq.bands[band].freq;
            for away in [freq / 4.0, freq * 4.0] {
                let measured = change_db(&mut eq, away);
                assert!(
                    measured.abs() < 1.0,
                    "band {band} {gain} dB at {away} Hz: {measured} dB"
                );
            }
        }
    }
}

#[test]
fn flat_bands_leave_the_signal_unchanged() {
    let session = sine(1_000.0);

    let (out, _) = apply(&session, Span::at(0), &mut Eq::default()).unwrap();

    let error = rendered(&out)
        .iter()
        .zip(rendered(&session))
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(error < 1e-5, "{error}");
}

#[test]
fn a_band_at_or_above_nyquist_stays_stable() {
    let mut eq = with_band(7, 6.0);
    eq.bands[7].freq = 30_000.0;

    let measured = change_db(&mut eq, 1_000.0);

    assert!(
        measured.is_finite() && measured.abs() < 0.2,
        "{measured} dB"
    );
}

#[test]
fn eq_on_a_short_selection_matches_the_whole_file_result() {
    let session = sine(60.0);
    let mut eq = Eq::default();
    eq.bands[3] = EqBand { kind: BandKind::Peak, freq: 60.0, gain_db: -12.0, q: 8.0, slope: 0.0, enabled: true };
    let (start, end) = (RATE as usize, RATE as usize * 6 / 5);

    let whole = rendered(&apply(&session, Span::at(0), &mut eq.clone()).unwrap().0);
    let part = rendered(&apply(&session, Span::between(start as u64, end as u64), &mut eq).unwrap().0);

    let rms = |v: &[f32]| (v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
    let diff = 20.0 * (rms(&part[start * 2..end * 2]) / rms(&whole[start * 2..end * 2])).log10();
    println!("selection vs whole file: {diff:.3} dB");
    assert!(diff.abs() < 0.2, "{diff} dB");
}

fn pass(band: usize, freq: f32, slope: f32) -> Eq {
    let mut eq = Eq::default();
    eq.bands[band].freq = freq;
    eq.bands[band].slope = slope;
    eq.bands[band].enabled = true;
    eq
}

#[test]
fn a_pass_filter_is_3_db_down_at_its_cutoff_for_every_order() {
    for (band, slope) in [0, 8].into_iter().flat_map(|b| (1..=10).map(move |n| (b, n as f32 * 6.0))) {
        let measured = change_db(&mut pass(band, 1_000.0, slope), 1_000.0);
        assert!((measured + 3.01).abs() < 0.2, "band {band} {slope} dB/oct: {measured} dB");
    }
}

#[test]
fn a_pass_filter_falls_by_its_slope_per_octave() {
    for (band, slope, away) in [(0, 24.0, 250.0), (0, 36.0, 250.0), (8, 24.0, 4_000.0), (8, 12.0, 4_000.0)] {
        let measured = change_db(&mut pass(band, 1_000.0, slope), away);
        let want = -2.0 * f64::from(slope);
        assert!((measured - want).abs() < 1.0, "band {band} {slope} dB/oct at {away} Hz: {measured} dB, want {want}");
    }
}

#[test]
fn a_disabled_pass_filter_leaves_the_signal_unchanged() {
    let mut eq = pass(0, 1_000.0, 24.0);
    eq.bands[0].enabled = false;

    assert!(change_db(&mut eq, 100.0).abs() < 0.01);
}

#[test]
fn master_gain_scales_the_whole_output() {
    let mut eq = Eq { gain_db: -6.0, ..Eq::default() };

    assert!((change_db(&mut eq, 1_000.0) + 6.0).abs() < 0.01);
}
