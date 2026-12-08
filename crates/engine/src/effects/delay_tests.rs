use super::*;
use crate::effects::apply;
use crate::{AudioData, EffectKind, Peaks, Session, Span, render_all};
use std::sync::Arc;

const RATE: u32 = 48_000;
const FRAMES: usize = 72_000;
const AT: usize = 30_000;
const GAIN_TOLERANCE: f32 = 5e-4;
const FRAME_TOLERANCE: usize = 1;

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
fn latency_stays_at_the_full_negative_range_whatever_the_times() {
    let mut d = delay(tap(400.0, 0.5), tap(400.0, 0.5));
    d.prepare(RATE, 2, 0, 512);
    let before = d.latency();

    d.retune(&EffectSettings { values: vec![-400.0, 0.0, 50.0, -10.0, 1.0, 20.0], ..EffectSettings::of(EffectKind::Delay) }, RATE);

    assert_eq!((before, d.latency()), (24_000, 24_000));
    assert_eq!((d.left.time_ms, d.right.invert, d.right.mix), (-400.0, true, 0.2));
}

#[test]
fn clear_forgets_what_the_line_held() {
    let mut d = delay(tap(10.0, 1.0), tap(10.0, 1.0));
    d.prepare(RATE, 1, 0, 512);
    let mut block = Planar::new(1, 512);
    block.channel_mut(0)[0] = 1.0;
    d.process(0, &mut block);

    d.clear();
    let mut later = Planar::new(1, 24_000 + ms(10.0) + 1);
    d.process(0, &mut later);

    assert!(later.channel(0).iter().all(|v| *v == 0.0));
}
