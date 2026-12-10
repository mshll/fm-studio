use super::*;
use crate::effects::{apply, compressor_latency};
use crate::{AudioData, Peaks, Session, Span, gain_to_db, render_all};
use std::sync::Arc;

const RATE: u32 = 48_000;
const FREQ: f32 = 1_000.0;

fn compressor() -> Compressor {
    Compressor { threshold_db: -20.0, ratio: 4.0, ..Compressor::default() }
}

fn limiter() -> Limiter {
    Limiter { ceiling_db: -1.0, lookahead_ms: 5.0, release_ms: 50.0, ..Limiter::default() }
}

fn session(wave: Vec<f32>) -> Session {
    let data = AudioData::from_vecs(RATE, vec![wave.clone(), wave]);
    Session::single(Arc::new(Peaks::build(Arc::new(data))), "test")
}

fn tone(frames: usize, peak_db: impl Fn(usize) -> f32) -> Session {
    session((0..frames).map(|i| db_to_gain(peak_db(i)) * (std::f32::consts::TAU * FREQ * i as f32 / RATE as f32).sin()).collect())
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize * session.channels];
    render_all(session, 0, &mut out, session.channels);
    out
}

fn peak_db(samples: &[f32]) -> f32 {
    gain_to_db(samples.iter().fold(0.0, |m, v| m.max(v.abs())))
}

fn frames(out: &[f32], from: usize, to: usize) -> &[f32] {
    &out[from * 2..to * 2]
}

fn processed(input: &Session, effect: &mut dyn Effect) -> Vec<f32> {
    rendered(&apply(input, Span::at(0), effect).unwrap().0)
}

fn settled_peak_db(effect: &mut dyn Effect, input_db: f32) -> f32 {
    let out = processed(&tone(RATE as usize * 2, |_| input_db), effect);
    peak_db(frames(&out, RATE as usize * 3 / 2, RATE as usize * 2))
}

#[test]
fn a_compressor_reduces_a_steady_tone_above_threshold_by_the_ratio() {
    let measured = settled_peak_db(&mut compressor(), -8.0);
    assert!((measured + 17.0).abs() < 0.5, "{measured} dBFS");
}

#[test]
fn a_compressor_passes_a_tone_below_threshold() {
    let measured = settled_peak_db(&mut compressor(), -26.0);
    assert!((measured + 26.0).abs() < 0.1, "{measured} dBFS");
}

#[test]
fn makeup_gain_raises_the_compressed_output() {
    let plain = settled_peak_db(&mut compressor(), -8.0);
    let boosted = settled_peak_db(&mut Compressor { makeup_db: 3.0, ..compressor() }, -8.0);
    assert!((boosted - plain - 3.0).abs() < 0.1, "{plain} -> {boosted} dBFS");
}

#[test]
fn a_compressor_attack_settles_within_five_time_constants() {
    let step = RATE as usize;
    let cycle = (RATE as f32 / FREQ) as usize;
    let attack = RATE as usize * 10 / 1_000;
    let out = processed(&tone(RATE as usize * 3, |i| if i < step { -40.0 } else { -8.0 }), &mut compressor());
    let gain_at = |from: usize| peak_db(frames(&out, from, from + cycle)) + 8.0;

    let settled = gain_at(RATE as usize * 3 - cycle);
    let early = gain_at(step);
    let later = gain_at(step + 5 * attack);

    assert!(early - settled > 1.0, "first cycle {early} dB, settled {settled} dB");
    assert!((later - settled).abs() < 1.0, "after 5 attack constants {later} dB, settled {settled} dB");
}

fn noise(frames: usize, peak_db: f32, seed: u32) -> Vec<f32> {
    let mut state = seed;
    let raw: Vec<f32> = (0..frames)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1u32 << 23) as f32 - 1.0
        })
        .collect();
    let peak = raw.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    raw.iter().map(|v| v / peak * db_to_gain(peak_db)).collect()
}

#[test]
fn a_limiter_keeps_every_sample_under_the_ceiling() {
    let left = noise(RATE as usize, -3.0, 1);
    let right = noise(RATE as usize, -3.0, 2);
    let data = AudioData::from_vecs(RATE, vec![left, right]);
    let input = Session::single(Arc::new(Peaks::build(Arc::new(data))), "noise");

    let out = processed(&input, &mut Limiter { input_gain_db: 12.0, ..limiter() });

    let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak <= db_to_gain(-1.0) * 1.0001, "{peak}");
}

#[test]
fn a_limiter_passes_a_signal_under_the_ceiling_time_aligned() {
    let input = session(noise(RATE as usize, -10.0, 3));

    let out = processed(&input, &mut limiter());

    let error = out.iter().zip(rendered(&input)).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(error < 1e-5, "{error}");
}

#[test]
fn a_limiter_reports_its_lookahead_as_latency() {
    let mut limiter = limiter();

    limiter.prepare(RATE, 2, 0, 4_096);

    assert_eq!(limiter.latency(), 240);
}

#[test]
fn a_compressor_reports_its_look_ahead_as_latency() {
    let mut compressor = compressor();

    compressor.prepare(RATE, 2, 0, 4_096);

    assert_eq!((compressor.latency(), compressor_latency(RATE)), (48, 48));
}

#[test]
fn the_lookahead_minimum_covers_a_long_rising_run() {
    let len = Lookahead::new(&limiter(), RATE, 1).len();
    let mut gate = Gate::new(len, len);
    let needs: Vec<f32> = (0..len * 3).map(|i| 0.1 + i as f32 * 1e-4).collect();

    for (n, &need) in needs.iter().enumerate() {
        let minimum = gate.minimum(need, len);
        gate.frame += 1;
        let want = needs[n.saturating_sub(len)..=n].iter().fold(1.0f32, |m, v| m.min(*v));
        assert_eq!(minimum, want, "frame {n}");
    }
}

#[test]
fn compressor_on_a_selection_matches_the_whole_file_result() {
    let input = tone(RATE as usize * 2, |_| -6.0);
    let (start, end) = (RATE as usize, RATE as usize + 4_800);

    let whole = processed(&input, &mut compressor());
    let part = rendered(&apply(&input, Span::between(start as u64, end as u64), &mut compressor()).unwrap().0);

    let diff = frames(&whole, start, end).iter().zip(frames(&part, start, end)).fold(0f32, |m, (a, b)| m.max((a - b).abs()));
    println!("compressor selection vs whole file: max diff {diff}");
    assert!(diff < 1e-3, "{diff}");
}

#[test]
fn an_unlinked_limiter_leaves_a_quiet_channel_untouched() {
    let wave = |db: f32| (0..RATE as usize).map(move |i| db_to_gain(db) * (std::f32::consts::TAU * FREQ * i as f32 / RATE as f32).sin());
    let data = AudioData::from_vecs(RATE, vec![wave(0.0).collect(), wave(-20.0).collect()]);
    let input = Session::single(Arc::new(Peaks::build(Arc::new(data))), "link");
    let settled = |link| {
        let out = processed(&input, &mut Limiter { ceiling_db: -10.0, link, ..limiter() });
        let tail = frames(&out, RATE as usize / 2, RATE as usize);
        [0, 1].map(|c| peak_db(&tail.iter().skip(c).step_by(2).copied().collect::<Vec<_>>()))
    };

    let ([linked_l, linked_r], [unlinked_l, unlinked_r]) = (settled(true), settled(false));

    assert!((linked_l + 10.0).abs() < 0.01 && (linked_r + 30.0).abs() < 0.01, "linked: {linked_l} / {linked_r}");
    assert!((unlinked_l + 10.0).abs() < 0.01 && (unlinked_r + 20.0).abs() < 0.01, "unlinked: {unlinked_l} / {unlinked_r}");
}
