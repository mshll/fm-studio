use super::*;
use crate::effects::apply;
use crate::effects::{Biquad, Live, Planar};
use crate::{AudioData, EffectSettings, Peaks, Session, Span, render_all};
use std::sync::Arc;

const RATE: u32 = 48_000;

fn sine(freq: f32) -> Session {
    let wave: Vec<f32> = (0..RATE as usize * 2).map(|i| 0.5 * (std::f32::consts::TAU * freq * i as f32 / RATE as f32).sin()).collect();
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
            assert!((measured - f64::from(gain)).abs() < 0.2, "band {band} {gain} dB: {measured} dB");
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
            assert!((measured - f64::from(gain) / 2.0).abs() < 0.2, "band {band} {gain} dB: {measured} dB");
        }
    }
}

#[test]
fn a_shelf_band_reaches_its_full_gain_inside_the_shelf() {
    for (band, corner, freq) in [(1, 100.0, 25.0), (7, 8_000.0, 20_000.0)] {
        for gain in [6.0, -9.0] {
            let mut eq = with_band(band, gain);
            eq.bands[band].freq = corner;
            eq.bands[band].q = std::f32::consts::FRAC_1_SQRT_2;
            let measured = change_db(&mut eq, freq);
            assert!((measured - f64::from(gain)).abs() < 0.2, "band {band} {gain} dB at {freq} Hz: {measured} dB");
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
                assert!(measured.abs() < 1.0, "band {band} {gain} dB at {away} Hz: {measured} dB");
            }
        }
    }
}

#[test]
fn flat_bands_leave_the_signal_unchanged() {
    let session = sine(1_000.0);

    let (out, _) = apply(&session, Span::at(0), &mut Eq::default()).unwrap();

    let error = rendered(&out).iter().zip(rendered(&session)).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(error < 1e-5, "{error}");
}

#[test]
fn a_band_at_or_above_nyquist_stays_stable() {
    let mut eq = with_band(7, 6.0);
    eq.bands[7].freq = 30_000.0;

    let measured = change_db(&mut eq, 1_000.0);

    assert!(measured.is_finite() && measured.abs() < 0.2, "{measured} dB");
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

const BLOCK: usize = 512;

fn noise(seed: u64, frames: usize) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            0.4 * (i as f32 * 0.031).sin() + 0.1 * ((state >> 40) as f32 / (1u64 << 24) as f32 - 0.5)
        })
        .collect()
}

fn run(eq: &mut Eq, input: &[Vec<f32>]) -> Vec<Vec<f32>> {
    let mut out: Vec<Vec<f32>> = input.to_vec();
    let mut block = Planar::new(out.len(), BLOCK);
    let frames = out[0].len();
    for at in (0..frames).step_by(BLOCK) {
        let n = (frames - at).min(BLOCK);
        block.set_frames(n);
        for (c, ch) in out.iter().enumerate() {
            block.channel_mut(c).copy_from_slice(&ch[at..at + n]);
        }
        eq.process(0, &mut block);
        for (c, ch) in out.iter_mut().enumerate() {
            ch[at..at + n].copy_from_slice(block.channel(c));
        }
    }
    out
}

fn cascade(mut filters: Vec<Biquad>, input: &[Vec<f32>]) -> Vec<Vec<f32>> {
    input
        .iter()
        .map(|ch| {
            filters.iter_mut().for_each(Biquad::reset);
            ch.iter().map(|x| filters.iter_mut().fold(*x, |v, f| f.process(v))).collect()
        })
        .collect()
}

fn bits(v: &[Vec<f32>]) -> Vec<Vec<u32>> {
    v.iter().map(|ch| ch.iter().map(|x| x.to_bits()).collect()).collect()
}

fn only(band: usize) -> Eq {
    let mut eq = Eq::default();
    for (b, x) in eq.bands.iter_mut().enumerate() {
        x.enabled = b == band;
    }
    eq
}

fn stereo(frames: usize) -> Vec<Vec<f32>> {
    vec![noise(0x2545_f491_4f6c_dd1d, frames), noise(0x9e37_79b9_7f4a_7c15, frames)]
}

#[test]
fn switched_off_sections_leave_the_output_bit_identical_to_a_cascade_without_them() {
    let input = stereo(RATE as usize / 4);
    let mut peak = only(4);
    peak.bands[4].gain_db = 6.0;
    let mut high_pass = only(0);
    high_pass.bands[0].freq = 120.0;
    let butterworth = |k: f32| 1.0 / (2.0 * (std::f32::consts::PI * k / 8.0).cos());

    for (mut eq, filters) in [
        (peak, vec![Biquad::peaking(RATE, 800.0, 2.0, 6.0)]),
        (high_pass, vec![Biquad::high_pass(RATE, 120.0, butterworth(1.0)), Biquad::high_pass(RATE, 120.0, butterworth(3.0))]),
    ] {
        eq.prepare(RATE, 2, 0, BLOCK);
        assert_eq!(bits(&run(&mut eq, &input)), bits(&cascade(filters, &input)));
    }
}

fn settings_with(on: bool) -> EffectSettings {
    let mut s = EffectSettings::of(crate::EffectKind::Eq);
    s.bands_on[0] = on;
    s.values[0] = 1_000.0;
    s
}

fn max_step(v: &[Vec<f32>], frames: std::ops::RangeInclusive<usize>) -> f32 {
    v.iter().flat_map(|ch| frames.clone().map(|i| (ch[i] - ch[i - 1]).abs())).fold(0.0, f32::max)
}

fn part(v: &[Vec<f32>], from: usize, to: usize) -> Vec<Vec<u32>> {
    bits(&v.iter().map(|ch| ch[from..to].to_vec()).collect::<Vec<_>>())
}

#[test]
fn switching_a_band_live_fades_over_10_ms_with_no_step_above_the_larger_of_the_on_and_off_steps() {
    let fade = RATE as usize / 100;
    let input = stereo(RATE as usize / 2);
    let live = |on: bool| {
        let mut eq = settings_with(on).eq();
        eq.prepare_live(RATE, 2, BLOCK);
        eq
    };
    let off = run(&mut live(false), &input);
    let on = run(&mut live(true), &input);
    let (switch_off, switch_on) = (BLOCK * 10, BLOCK * 30);
    let mut eq = live(true);

    let mut got: Vec<Vec<f32>> = vec![Vec::new(); 2];
    for (from, to, next) in [(0, switch_off, false), (switch_off, switch_on, true), (switch_on, input[0].len(), true)] {
        let piece: Vec<Vec<f32>> = input.iter().map(|ch| ch[from..to].to_vec()).collect();
        got.iter_mut().zip(run(&mut eq, &piece)).for_each(|(g, o)| g.extend(o));
        eq.retune(&settings_with(next), RATE);
    }

    for (at, before, after) in [(switch_off, &on, &off), (switch_on, &off, &on)] {
        let window = at..=at + fade;
        let bound = max_step(before, window.clone()).max(max_step(after, window.clone()));
        let step = max_step(&got, window);
        let instant = (0..2).map(|c| (after[c][at] - before[c][at - 1]).abs()).fold(0.0, f32::max);
        println!("switch at {at}: max step {step:e}, bound {bound:e}, an instant switch {instant:e}");
        assert!(step <= bound, "switch at {at}: max step {step} exceeds {bound}");
        assert!(instant > bound, "switch at {at}: the signal does not tell a fade from a switch");
    }
    assert_eq!(part(&got, 0, switch_off), part(&on, 0, switch_off));
    assert_eq!(part(&got, switch_off + fade, switch_on), part(&off, switch_off + fade, switch_on));
}

#[test]
fn switching_bands_and_processing_live_does_not_allocate() {
    let (off, on) = (settings_with(false), settings_with(true));
    let mut eq = on.eq();
    eq.prepare_live(RATE, 2, BLOCK);
    let mut block = Planar::new(2, BLOCK);

    let before = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);
    for i in 0..40 {
        eq.retune(if i % 3 == 0 { &off } else { &on }, RATE);
        eq.process(0, &mut block);
    }
    eq.clear();
    let after = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);

    assert_eq!(after, before);
}

#[test]
fn a_clear_jumps_a_band_switch_to_its_end() {
    let input = stereo(RATE as usize / 8);
    let mut want = settings_with(false).eq();
    want.prepare_live(RATE, 2, BLOCK);
    let mut eq = settings_with(true).eq();
    eq.prepare_live(RATE, 2, BLOCK);
    run(&mut eq, &input);
    eq.retune(&settings_with(false), RATE);

    eq.clear();

    assert_eq!(bits(&run(&mut eq, &input)), bits(&run(&mut want, &input)));
}

#[test]
fn the_drawn_response_matches_the_measured_change() {
    let mut voice = Eq::default();
    voice.bands[0] = EqBand { freq: 90.0, slope: 18.0, enabled: true, ..voice.bands[0] };
    voice.bands[1].gain_db = 4.0;
    voice.bands[4].gain_db = -6.0;
    voice.bands[7].gain_db = 3.0;
    voice.bands[8] = EqBand { freq: 12_000.0, slope: 12.0, enabled: true, ..voice.bands[8] };
    voice.gain_db = -1.5;

    for freq in [60.0, 90.0, 250.0, 800.0, 3_000.0, 12_000.0] {
        let drawn = f64::from(voice.response_db(RATE, &[freq])[0]);
        let measured = change_db(&mut voice.clone(), freq);
        assert!((drawn - measured).abs() < 0.1, "{freq} Hz: drawn {drawn} dB, measured {measured} dB");
    }
}

#[test]
fn switched_off_bands_leave_the_drawn_response_flat() {
    let mut eq = only(99);
    eq.bands[4].gain_db = 9.0;

    assert!(eq.response_db(RATE, &[20.0, 800.0, 20_000.0]).iter().all(|db| *db == 0.0));
}

#[test]
fn default_settings_build_the_default_eq_with_first_order_shelves() {
    let settings = EffectSettings::of(crate::EffectKind::Eq);

    assert_eq!(settings.eq().bands, Eq::default().bands);
    assert_eq!([settings.values[5], settings.values[23], settings.values[8]], [crate::FIRST_ORDER, crate::FIRST_ORDER, 2.0]);
}

fn max_bend(v: &[Vec<f32>], frames: std::ops::RangeInclusive<usize>) -> f32 {
    v.iter().flat_map(|ch| frames.clone().map(|i| (ch[i] - 2.0 * ch[i - 1] + ch[i - 2]).abs())).fold(0.0, f32::max)
}

fn tone(frames: usize) -> Vec<Vec<f32>> {
    let wave: Vec<f32> = (0..frames).map(|i| 0.5 * (std::f32::consts::TAU * 75.0 * i as f32 / RATE as f32).sin()).collect();
    vec![wave.clone(), wave]
}

fn eq_settings(changes: &[(usize, f32)]) -> EffectSettings {
    let mut s = EffectSettings::of(crate::EffectKind::Eq);
    for &(i, v) in changes {
        s.values[i] = v;
    }
    s
}

const CLICK_MARGIN_DB: f32 = 12.0;

fn high_pass(slope: f32) -> EffectSettings {
    let mut s = eq_settings(&[(0, 60.0), (1, slope)]);
    s.bands_on[0] = true;
    s
}

fn step_through_a_live_change(from: &EffectSettings, to: &EffectSettings) -> (f32, f32) {
    let input = tone(RATE as usize);
    let live = |s: &EffectSettings| {
        let mut eq = s.eq();
        eq.prepare_live(RATE, 2, BLOCK);
        eq
    };
    let (before, after) = (run(&mut live(from), &input), run(&mut live(to), &input));
    let at = BLOCK * 47;
    let mut eq = live(from);
    let head: Vec<Vec<f32>> = input.iter().map(|ch| ch[..at].to_vec()).collect();
    let rest: Vec<Vec<f32>> = input.iter().map(|ch| ch[at..].to_vec()).collect();
    let mut got = run(&mut eq, &head);
    eq.retune(to, RATE);
    got.iter_mut().zip(run(&mut eq, &rest)).for_each(|(g, o)| g.extend(o));
    let window = at..=at + RATE as usize / 50;
    (max_bend(&got, window.clone()), max_bend(&before, window.clone()).max(max_bend(&after, window)))
}

#[test]
fn a_live_eq_setting_change_bends_within_12_db_of_either_setting_alone() {
    let peak = 3 * 3;
    let mut worst = f32::MIN;
    for (name, from, to) in [
        ("peak gain 0 to +12 dB", eq_settings(&[(peak, 75.0)]), eq_settings(&[(peak, 75.0), (peak + 1, 12.0)])),
        ("peak frequency 60 to 120 Hz", eq_settings(&[(peak, 60.0), (peak + 1, 12.0)]), eq_settings(&[(peak, 120.0), (peak + 1, 12.0)])),
        ("peak frequency 300 to 600 Hz", eq_settings(&[(peak, 300.0), (peak + 1, 12.0)]), eq_settings(&[(peak, 600.0), (peak + 1, 12.0)])),
        ("master gain 0 to -12 dB", eq_settings(&[]), eq_settings(&[(27, -12.0)])),
        ("high-pass slope 24 to 12 dB/oct", high_pass(24.0), high_pass(12.0)),
        ("high-pass slope 12 to 36 dB/oct", high_pass(12.0), high_pass(36.0)),
    ] {
        let (bend, bound) = step_through_a_live_change(&from, &to);
        let db = 20.0 * (bend / bound).log10();
        println!("eq {name}: max bend {bend:e}, steady {bound:e}, {db:+.1} dB");
        worst = worst.max(db);
    }
    assert!(worst <= CLICK_MARGIN_DB, "a live change bends {worst:+.1} dB more than either setting alone");
}
