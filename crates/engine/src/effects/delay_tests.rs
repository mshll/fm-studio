use super::*;
use crate::effects::apply;
use crate::{AudioData, EffectKind, Peaks, Session, Span, render_all};
use std::sync::Arc;

const RATE: u32 = 48_000;
const FRAMES: usize = 72_000;
const AT: usize = 30_000;
const GAIN_TOLERANCE: f32 = 5e-4;
const FRAME_TOLERANCE: usize = 1;
const GLIDE: usize = 480;

fn impulses(channels: usize) -> Session {
    let mut impulse = vec![0.0; FRAMES];
    impulse[AT] = 1.0;
    let data = AudioData::from_vecs(RATE, vec![impulse; channels]);
    Session::single(Arc::new(Peaks::build(Arc::new(data))), "impulse")
}

fn delay(left: Tap, right: Tap) -> Delay {
    let mut d = Delay::default();
    (d.left, d.right) = (left, right);
    d
}

fn tap(time_ms: f32, mix: f32) -> Tap {
    Tap { time_ms, invert: false, mix }
}

fn taps(input: &Session, effect: &mut Delay) -> Vec<Vec<(usize, f32)>> {
    let (out, _) = apply(input, Span::at(0), effect).expect("applied");
    let channels = input.channels;
    let mut samples = vec![0.0; FRAMES * channels];
    render_all(&out, 0, &mut samples, channels);
    (0..channels)
        .map(|c| (0..FRAMES).map(|i| (i, samples[i * channels + c])).filter(|(_, v)| v.abs() > 1e-6).collect())
        .collect()
}

fn assert_taps(got: &[(usize, f32)], want: &[(usize, f32)]) {
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (&(at, gain), &(want_at, want_gain)) in got.iter().zip(want) {
        assert!(at.abs_diff(want_at) <= FRAME_TOLERANCE, "tap at {at}, want {want_at}: {got:?}");
        assert!((gain - want_gain).abs() <= GAIN_TOLERANCE, "gain {gain}, want {want_gain}: {got:?}");
    }
}

fn ms(frames: f32) -> usize {
    (frames * RATE as f32 / 1000.0).round() as usize
}

#[test]
fn out_of_time_matches_audition_taps() {
    let mut out_of_time = delay(tap(500.0, 0.641), tap(205.08, 0.506));

    let got = taps(&impulses(2), &mut out_of_time);

    assert_taps(&got[0], &[(AT, 0.359), (AT + ms(500.0), 0.641)]);
    assert_taps(&got[1], &[(AT, 0.494), (AT + ms(205.08), 0.506)]);
}

#[test]
fn a_negative_time_puts_the_wet_tap_before_the_dry_one() {
    let mut early = delay(tap(-120.0, 0.25), tap(-500.0, 1.0));

    let got = taps(&impulses(2), &mut early);

    assert_taps(&got[0], &[(AT - ms(120.0), 0.25), (AT, 0.75)]);
    assert_taps(&got[1], &[(AT - ms(500.0), 1.0)]);
}

#[test]
fn invert_flips_only_the_wet_tap() {
    let mut inverted = delay(Tap { time_ms: 100.0, invert: true, mix: 0.3 }, Tap { time_ms: 0.0, invert: true, mix: 0.3 });

    let got = taps(&impulses(2), &mut inverted);

    assert_taps(&got[0], &[(AT, 0.7), (AT + ms(100.0), -0.3)]);
    assert_taps(&got[1], &[(AT, 0.4)]);
}

#[test]
fn mono_takes_the_left_settings() {
    let mut d = delay(tap(50.0, 0.5), tap(300.0, 1.0));

    let got = taps(&impulses(1), &mut d);

    assert_taps(&got[0], &[(AT, 0.5), (AT + ms(50.0), 0.5)]);
}

#[test]
fn channels_past_the_second_pass_dry() {
    let mut d = delay(tap(50.0, 0.5), tap(300.0, 1.0));

    let got = taps(&impulses(3), &mut d);

    assert_taps(&got[2], &[(AT, 1.0)]);
}

#[test]
fn latency_is_zero_for_positive_times_and_the_full_range_once_a_time_is_negative() {
    let mut out_of_time = delay(tap(500.0, 0.641), tap(205.08, 0.506));
    let mut early = delay(tap(500.0, 0.641), tap(-0.1, 0.506));

    out_of_time.prepare(RATE, 2, 0, 512);
    early.prepare(RATE, 2, 0, 512);

    assert_eq!((out_of_time.latency(), early.latency()), (0, 24_000));
}

#[test]
fn a_retune_keeps_the_built_latency_and_holds_a_negative_time_at_the_dry_tap() {
    let mut d = delay(tap(400.0, 1.0), tap(400.0, 1.0));
    d.prepare(RATE, 1, 0, 512);

    d.retune(&EffectSettings { values: vec![-400.0, 0.0, 100.0, -10.0, 1.0, 20.0], ..EffectSettings::of(EffectKind::Delay) }, RATE);
    let mut block = Planar::new(1, 2 * GLIDE);
    block.channel_mut(0)[GLIDE] = 1.0;
    d.process(0, &mut block);

    assert_eq!(d.latency(), 0);
    assert_eq!((d.left.time_ms, d.right.invert, d.right.mix), (-400.0, true, 0.2));
    assert_eq!(block.channel(0)[GLIDE], 1.0);
}

#[test]
fn clear_forgets_what_the_line_held() {
    let mut d = delay(tap(-500.0, 0.5), tap(500.0, 0.5));
    d.prepare(RATE, 1, 0, 512);
    let line = 2 * 24_000 + 1;
    let mut full = Planar::new(1, line + 512);
    full.channel_mut(0).fill(1.0);
    d.process(0, &mut full);

    d.clear();
    let mut later = Planar::new(1, line + 512);
    d.process(0, &mut later);

    assert!(later.channel(0).iter().all(|v| *v == 0.0));
}

fn max_step(v: &[f32]) -> f32 {
    v.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
}

#[test]
fn a_time_change_glides_to_the_new_tap_without_a_step() {
    let sine: Vec<f32> = (0..RATE as usize).map(|i| 0.5 * (std::f32::consts::TAU * 100.0 * i as f32 / RATE as f32).sin()).collect();
    let mut d = delay(tap(100.0, 1.0), tap(100.0, 1.0));
    d.prepare(RATE, 1, 0, 512);
    let mut out = Vec::new();
    for (k, chunk) in sine.chunks(512).enumerate() {
        if k == 40 {
            d.retune(&EffectSettings { values: vec![337.0, 0.0, 100.0, 337.0, 0.0, 100.0], ..EffectSettings::of(EffectKind::Delay) }, RATE);
        }
        let mut block = Planar::new(1, chunk.len());
        block.channel_mut(0).copy_from_slice(chunk);
        d.process(0, &mut block);
        out.extend_from_slice(block.channel(0));
    }

    let settled = ms(100.0) + 1;
    let (signal, got) = (max_step(&sine), max_step(&out[settled..]));
    assert!(got <= 1.5 * signal, "step {got}, signal steps up to {signal}");
}
