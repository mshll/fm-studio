use super::*;
use crate::effects::apply;
use crate::{AudioData, Peaks, render_all};
use std::f64::consts::TAU;
use std::sync::Arc;

const RATE: u32 = 48_000;

fn session(channels: Vec<Vec<f32>>) -> Session {
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, channels)))), "a")
}

fn rendered(session: &Session, channel: usize) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize * session.channels];
    render_all(session, 0, &mut out, session.channels);
    out.iter().skip(channel).step_by(session.channels).copied().collect()
}

fn sine(freq: f64, amp: f64, frames: usize) -> impl Iterator<Item = f64> {
    (0..frames).map(move |i| amp * (TAU * freq * i as f64 / f64::from(RATE)).sin())
}

fn level(samples: &[f32], freq: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (i, v) in samples.iter().enumerate() {
        let phase = TAU * freq * i as f64 / f64::from(RATE);
        re += f64::from(*v) * phase.cos();
        im += f64::from(*v) * phase.sin();
    }
    20.0 * (2.0 * (re * re + im * im).sqrt() / samples.len() as f64).log10()
}

fn mean(samples: &[f32]) -> f64 {
    samples.iter().map(|v| f64::from(*v)).sum::<f64>() / samples.len() as f64
}

fn hum(mains: Mains, signal: Vec<f32>) -> Vec<f32> {
    let (out, _) = apply(&session(vec![signal]), Span::at(0), &mut HumRemoval { mains, ..HumRemoval::default() }).unwrap();
    rendered(&out, 0)[RATE as usize * 2..].to_vec()
}

#[test]
fn dc_removal_centres_each_channel_on_zero() {
    let wave: Vec<f64> = sine(440.0, 0.3, 48_000).collect();
    let left = wave.iter().map(|v| (v + 0.1) as f32).collect();
    let right = wave.iter().map(|v| (v - 0.05) as f32).collect();
    let input = session(vec![left, right]);

    let mut dc = dc_offset(&input, Span::at(0));
    let (out, _) = apply(&input, Span::at(0), &mut dc).unwrap();

    assert!((f64::from(dc.offsets[0]) - 0.1).abs() < 1e-4 && (f64::from(dc.offsets[1]) + 0.05).abs() < 1e-4, "{:?}", dc.offsets);
    for c in 0..2 {
        let m = mean(&rendered(&out, c));
        assert!(m.abs() < 1e-6, "channel {c} mean {m}");
    }
}

#[test]
fn dc_offset_measures_and_removes_only_the_selection() {
    let signal: Vec<f32> = (0..20_000).map(|i| if i < 10_000 { 0.2 } else { -0.3 }).collect();
    let input = session(vec![signal]);
    let span = Span::between(12_000, 18_000);

    let mut dc = dc_offset(&input, span);
    let (out, _) = apply(&input, span, &mut dc).unwrap();

    let out = rendered(&out, 0);
    assert!((dc.offsets[0] + 0.3).abs() < 1e-6, "{:?}", dc.offsets);
    assert!(mean(&out[12_000..18_000]).abs() < 1e-6);
    assert_eq!((out[5_000], out[11_999], out[18_000]), (0.2, -0.3, -0.3));
}

#[test]
fn hum_removal_notches_the_mains_and_its_harmonics() {
    let signal: Vec<f32> =
        sine(50.0, 0.5, RATE as usize * 4).zip(sine(150.0, 0.5, RATE as usize * 4)).map(|(a, b)| (a + b) as f32).collect();
    let tail = &signal[RATE as usize * 2..];

    let out = hum(Mains::Hz50, signal.clone());

    for freq in [50.0, 150.0] {
        let drop = level(tail, freq) - level(&out, freq);
        assert!(drop >= 30.0, "{freq} Hz dropped {drop} dB");
    }
}

#[test]
fn hum_removal_passes_a_1_khz_tone() {
    let signal: Vec<f32> = sine(1_000.0, 0.5, RATE as usize * 4).map(|v| v as f32).collect();
    let tail = &signal[RATE as usize * 2..];

    let out = hum(Mains::Hz50, signal.clone());

    let change = level(&out, 1_000.0) - level(tail, 1_000.0);
    assert!(change.abs() < 0.5, "{change} dB");
}

#[test]
fn hum_removal_at_60_hz_notches_60_hz() {
    let signal: Vec<f32> = sine(60.0, 0.5, RATE as usize * 4).map(|v| v as f32).collect();
    let tail = &signal[RATE as usize * 2..];

    let out = hum(Mains::Hz60, signal.clone());

    let drop = level(tail, 60.0) - level(&out, 60.0);
    assert!(drop >= 30.0, "60 Hz dropped {drop} dB");
}

#[test]
fn hum_removal_skips_harmonics_at_or_above_nyquist() {
    let mut hum = HumRemoval { mains: Mains::Hz50, harmonics: 20, ..HumRemoval::default() };

    hum.prepare(1_000, 2, 0, 64);

    assert_eq!(hum.notches.iter().map(Vec::len).collect::<Vec<_>>(), vec![9, 9]);
}

#[test]
fn hum_removal_on_a_selection_settles_before_the_selection_starts() {
    let signal: Vec<f32> = sine(50.0, 0.5, RATE as usize * 4).map(|v| v as f32).collect();
    let selection = RATE as usize * 2..RATE as usize * 5 / 2;
    let span = Span::between(selection.start as u64, selection.end as u64);

    let (out, _) = apply(&session(vec![signal.clone()]), span, &mut HumRemoval { mains: Mains::Hz50, ..HumRemoval::default() }).unwrap();

    let drop = level(&signal[selection.clone()], 50.0) - level(&rendered(&out, 0)[selection], 50.0);
    println!("50 Hz hum on a 0.5 s selection dropped {drop:.1} dB");
    assert!(drop >= 30.0, "dropped {drop} dB");
}

const BLOCK: usize = 512;

fn run_live(effect: &mut impl Effect, input: &[f32]) -> Vec<f32> {
    let mut out = input.to_vec();
    let mut block = Planar::new(1, BLOCK);
    for piece in out.chunks_mut(BLOCK) {
        block.set_frames(piece.len());
        block.channel_mut(0).copy_from_slice(piece);
        effect.process(0, &mut block);
        piece.copy_from_slice(block.channel(0));
    }
    out
}

fn max_bend(v: &[f32], frames: std::ops::RangeInclusive<usize>) -> f32 {
    frames.map(|i| (v[i] - 2.0 * v[i - 1] + v[i - 2]).abs()).fold(0.0, f32::max)
}

fn hum_settings(mains: usize, harmonics: f32, q: f32) -> EffectSettings {
    let mut s = EffectSettings::of(crate::EffectKind::Hum);
    s.choice = mains;
    s.values = vec![harmonics, q];
    s
}

const CLICK_MARGIN_DB: f32 = 12.0;

fn step_through_a_live_change(from: &EffectSettings, to: &EffectSettings) -> (f32, f32) {
    let input: Vec<f32> = sine(75.0, 0.5, RATE as usize * 3 / 2).map(|v| v as f32).collect();
    let live = |s: &EffectSettings| {
        let mut hum = s.hum();
        hum.prepare_live(RATE, 1, BLOCK);
        hum
    };
    let (before, after) = (run_live(&mut live(from), &input), run_live(&mut live(to), &input));
    let at = BLOCK * 94;
    let mut hum = live(from);
    let mut got = run_live(&mut hum, &input[..at]);
    hum.retune(to, RATE);
    got.extend(run_live(&mut hum, &input[at..]));
    let window = at..=at + RATE as usize / 50;
    (max_bend(&got, window.clone()), max_bend(&before, window.clone()).max(max_bend(&after, window)))
}

#[test]
fn a_live_hum_setting_change_bends_within_12_db_of_either_setting_alone() {
    let mut worst = f32::MIN;
    for (name, from, to) in [
        ("harmonics 4 to 8", hum_settings(1, 4.0, 30.0), hum_settings(1, 8.0, 30.0)),
        ("harmonics 8 to 2", hum_settings(1, 8.0, 30.0), hum_settings(1, 2.0, 30.0)),
        ("mains 50 to 60 Hz", hum_settings(0, 8.0, 30.0), hum_settings(1, 8.0, 30.0)),
        ("Q 30 to 2", hum_settings(1, 8.0, 30.0), hum_settings(1, 8.0, 2.0)),
    ] {
        let (bend, bound) = step_through_a_live_change(&from, &to);
        let db = 20.0 * (bend / bound).log10();
        println!("hum {name}: max bend {bend:e}, steady {bound:e}, {db:+.1} dB");
        worst = worst.max(db);
    }
    assert!(worst <= CLICK_MARGIN_DB, "a live change bends {worst:+.1} dB more than either setting alone");
}
