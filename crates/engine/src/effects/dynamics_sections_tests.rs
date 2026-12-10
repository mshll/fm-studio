use super::*;
use crate::effects::{Compressor, apply};
use crate::{AudioData, Peaks, Session, Span, render_all};
use std::f32::consts::TAU;
use std::sync::Arc;

const RATE: u32 = 48_000;
const MS: usize = RATE as usize / 1_000;
const CYCLE: usize = MS;
const STEP: usize = RATE as usize / 2;
const STATIC_TOLERANCE_DB: f32 = 0.1;
const ATTACK_TOLERANCE_DB: f32 = 0.4;
const RELEASE_TOLERANCE_DB: f32 = 0.15;
const IMPULSE_TOLERANCE_DB: f32 = 0.3;
const GATE_TOLERANCE_DB: f32 = 0.2;
const LIMITER_TOLERANCE_DB: f32 = 0.1;
const FULL_SCALE_TOLERANCE_DB: f32 = 0.2;

fn off() -> Dynamics {
    let mut d = Dynamics::default();
    (d.gate.on, d.compressor.on, d.expander.on, d.limiter.on) = (false, false, false, false);
    d
}

fn compressor(threshold_db: f32, ratio: f32, attack_ms: f32, release_ms: f32, makeup_db: f32) -> Dynamics {
    let mut d = off();
    d.compressor = CompressorSection { on: true, threshold_db, ratio, attack_ms, release_ms, makeup_db };
    d
}

fn sine(levels_db: &[(f32, usize)]) -> Vec<f32> {
    let mut wave = Vec::new();
    for &(db, frames) in levels_db {
        let gain = if db.is_finite() { db_to_gain(db) } else { 0.0 };
        wave.extend((wave.len()..wave.len() + frames).map(|i| gain * (TAU * i as f32 / CYCLE as f32).sin()));
    }
    wave
}

fn rendered(mut effect: impl Effect, rate: u32, left: &[f32], right: &[f32]) -> [Vec<f32>; 2] {
    let data = AudioData::from_vecs(rate, vec![left.to_vec(), right.to_vec()]);
    let input = Session::single(Arc::new(Peaks::build(Arc::new(data))), "test");
    let output = apply(&input, Span::at(0), &mut effect).unwrap().0;
    let mut out = vec![0.0; output.frames() as usize * 2];
    render_all(&output, 0, &mut out, 2);
    [0, 1].map(|c| out.iter().skip(c).step_by(2).copied().collect())
}

fn processed(effect: impl Effect, wave: &[f32]) -> Vec<f32> {
    let [left, _] = rendered(effect, RATE, wave, wave);
    left
}

fn peak_db(samples: &[f32]) -> f32 {
    gain_to_db(samples.iter().fold(0.0, |m, v| m.max(v.abs())))
}

fn gain_db_at(input: &[f32], output: &[f32], frame: usize) -> f32 {
    gain_to_db(output[frame].abs() / input[frame].abs())
}

fn assert_near(got: f32, want: f32, tolerance: f32, what: &str) {
    assert!((got - want).abs() <= tolerance, "{what}: got {got:.2} dB, want {want:.2} dB within {tolerance} dB");
}

fn staircase() -> Vec<f32> {
    sine(&(0..20).map(|k| (-40.0 + 2.0 * k as f32, STEP)).collect::<Vec<_>>())
}

fn stair_peak_db(output: &[f32], level_db: f32) -> f32 {
    let k = ((level_db + 40.0) / 2.0) as usize;
    peak_db(&output[k * STEP + STEP / 4..k * STEP + STEP * 3 / 4])
}

#[test]
fn the_compressor_section_follows_the_static_curve_audition_renders() {
    let cases: [(Dynamics, &[(f32, f32)]); 4] = [
        (compressor(-20.0, 4.0, 1.0, 50.0, 0.0), &[(-22.0, -22.00), (-18.0, -19.41), (-10.0, -17.33), (-2.0, -15.31)]),
        (compressor(-20.0, 2.0, 1.0, 50.0, 0.0), &[(-18.0, -18.94), (-10.0, -14.88), (-2.0, -10.88)]),
        (compressor(-30.0, 4.0, 1.0, 50.0, 0.0), &[(-28.0, -29.41), (-20.0, -27.33), (-2.0, -22.79)]),
        (compressor(-20.0, 4.0, 1.0, 50.0, 6.0), &[(-40.0, -34.00), (-18.0, -13.41), (-2.0, -9.31)]),
    ];
    for (effect, points) in cases {
        let out = processed(effect.clone(), &staircase());
        for &(input, want) in points {
            assert_near(stair_peak_db(&out, input), want, STATIC_TOLERANCE_DB, &format!("{:?} at {input} dBFS", effect.compressor));
        }
    }
}

#[test]
fn dads_voice_over_compressor_matches_audition_on_the_staircase() {
    let out = processed(compressor(-14.097_683, 5.0, 1.0, 49.686_39, 3.019_813_3), &staircase());
    for (input, want) in [(-40.0, -36.98), (-16.0, -12.98), (-14.0, -11.04), (-10.0, -10.13), (-6.0, -9.28), (-2.0, -8.47)] {
        assert_near(stair_peak_db(&out, input), want, STATIC_TOLERANCE_DB, &format!("{input} dBFS"));
    }
}

fn burst_probe() -> Vec<f32> {
    let second = RATE as usize;
    let mut wave = sine(&[(-20.0, 2 * second), (0.0, second), (-20.0, 3 * second), (f32::NEG_INFINITY, 4 * second)]);
    wave[8 * second] = 0.9;
    wave
}

#[test]
fn a_lone_impulse_is_caught_as_audition_catches_it() {
    let probe = burst_probe();
    let impulse = 8 * RATE as usize;
    for (attack_ms, want) in [(1.0, -11.08), (10.0, -1.19)] {
        let out = processed(compressor(-30.0, 4.0, attack_ms, 50.0, 0.0), &probe);
        assert_near(gain_to_db(out[impulse].abs()), want, IMPULSE_TOLERANCE_DB, &format!("attack {attack_ms} ms"));
    }
}

fn single_band(attack_ms: f32) -> Compressor {
    let mut effect = Compressor::default();
    (effect.threshold_db, effect.ratio, effect.attack_ms, effect.release_ms, effect.makeup_db) = (-30.0, 4.0, attack_ms, 50.0, 0.0);
    effect
}

#[test]
fn the_compressor_effect_renders_exactly_as_the_compressor_section() {
    let probe = burst_probe();
    let impulse = 8 * RATE as usize;
    for attack_ms in [1.0, 10.0] {
        let alone = processed(single_band(attack_ms), &probe);
        let section = processed(compressor(-30.0, 4.0, attack_ms, 50.0, 0.0), &probe);
        let worst = alone.iter().zip(&section).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        let (alone_db, section_db) = (gain_to_db(alone[impulse].abs()), gain_to_db(section[impulse].abs()));
        println!("attack {attack_ms} ms: impulse Compressor {alone_db:.2} dBFS, section {section_db:.2} dBFS, max diff {worst:e}");
        assert_eq!(alone.len(), section.len());
        assert!(worst <= 1e-6, "attack {attack_ms} ms: max diff {worst}");
    }
    assert_near(gain_to_db(processed(single_band(1.0), &probe)[impulse].abs()), -11.08, 0.5, "Compressor impulse at attack 1 ms");
}

fn step_probe(loud_db: f32) -> Vec<f32> {
    let second = RATE as usize;
    sine(&[(-40.0, 2 * second), (loud_db, 2 * second), (-40.0, 2 * second)])
}

fn gains_db(probe: &[f32], out: &[f32], at: usize, offsets_ms: &[f32]) -> Vec<f32> {
    offsets_ms.iter().map(|ms| gain_db_at(probe, out, (at as isize + (ms * MS as f32) as isize) as usize)).collect()
}

fn assert_trace(got: &[f32], want: &[f32], tolerance: f32, what: &str) {
    let worst = got.iter().zip(want).map(|(g, w)| (g - w).abs()).fold(0.0, f32::max);
    assert!(worst <= tolerance, "{what}: got {got:.2?}, want {want:.2?}, worst {worst:.2} dB over {tolerance} dB");
}

const RISE_MS: [f32; 8] = [-0.75, -0.25, 0.25, 1.25, 2.25, 5.25, 10.25, 20.25];
const FALL_MS: [f32; 8] = [0.25, 5.25, 10.25, 20.25, 30.25, 60.25, 100.25, 200.25];

#[test]
fn the_compressor_attack_follows_audition_after_a_step_up() {
    let probe = step_probe(-10.0);
    let rows: [(f32, [f32; 8]); 3] = [
        (1.0, [-0.92, -5.99, -11.14, -16.55, -17.67, -17.77, -17.77, -17.77]),
        (5.0, [-0.05, -0.47, -1.19, -3.10, -5.28, -11.46, -16.64, -17.74]),
        (10.0, [-0.01, -0.13, -0.36, -1.02, -1.89, -5.05, -10.36, -16.33]),
    ];
    for (attack_ms, want) in rows {
        let out = processed(compressor(-30.0, 10.0, attack_ms, 50.0, 0.0), &probe);
        let got = gains_db(&probe, &out, 2 * RATE as usize, &RISE_MS);
        assert_trace(&got, &want, ATTACK_TOLERANCE_DB, &format!("attack {attack_ms} ms"));
    }
}

#[test]
fn the_compressor_release_follows_audition_after_a_step_down() {
    let probe = step_probe(-10.0);
    let rows: [(f32, f32, [f32; 8]); 6] = [
        (1.0, 50.0, [-17.30, -14.56, -11.83, -6.63, -3.85, -0.99, -0.19, 0.00]),
        (10.0, 50.0, [-17.63, -15.61, -12.95, -7.61, -4.35, -1.10, -0.21, 0.00]),
        (1.0, 10.0, [-17.21, -14.51, -11.78, -6.34, -1.29, 0.00, 0.00, 0.00]),
        (1.0, 100.0, [-17.31, -14.57, -11.85, -8.17, -6.00, -2.78, -1.14, -0.15]),
        (1.0, 250.0, [-17.39, -15.45, -13.92, -11.60, -9.91, -6.66, -4.27, -1.67]),
        (1.0, 500.0, [-17.63, -16.56, -15.63, -14.06, -12.78, -9.99, -7.58, -4.30]),
    ];
    for (attack_ms, release_ms, want) in rows {
        let out = processed(compressor(-30.0, 10.0, attack_ms, release_ms, 0.0), &probe);
        let got = gains_db(&probe, &out, 4 * RATE as usize, &FALL_MS);
        assert_trace(&got, &want, RELEASE_TOLERANCE_DB, &format!("attack {attack_ms} ms, release {release_ms} ms"));
    }
}

fn gate(threshold_db: f32) -> Dynamics {
    let mut d = off();
    d.gate = GateSection { on: true, threshold_db, attack_ms: 1.0, release_ms: 100.0, hold_ms: 1.0 };
    d
}

#[test]
fn a_closed_gate_is_silent_and_an_open_one_is_unity() {
    let out = processed(gate(-30.0), &staircase());
    for input in [-40.0, -34.0, -32.0] {
        assert!(stair_peak_db(&out, input) < -150.0, "{input} dBFS: {}", stair_peak_db(&out, input));
    }
    for input in [-28.0, -20.0, -4.0] {
        assert_near(stair_peak_db(&out, input), input, 0.01, &format!("{input} dBFS"));
    }
}

#[test]
fn the_gate_opens_ahead_of_a_rise_and_closes_after_hold_and_release() {
    let probe = step_probe(-10.0);
    let out = processed(gate(-30.0), &probe);
    let rise = 2 * RATE as usize;
    let fall = 4 * RATE as usize;

    assert_eq!(peak_db(&out[rise - 20 * MS..rise - 11 * MS]), f32::NEG_INFINITY);
    assert_trace(&gains_db(&probe, &out, rise, &[-6.75, -4.75, 0.25]), &[0.0, 0.0, 0.0], 0.05, "open");
    let after = [-4.75, 0.25, 10.25, 50.25, 100.25, 200.25, 500.25];
    let want = [-0.6, -1.6, -3.3, -10.3, -18.9, -36.3, -88.4];
    assert_trace(&gains_db(&probe, &out, fall, &after), &want, GATE_TOLERANCE_DB, "closing");
}

#[derive(Debug, Clone, Copy)]
enum Probe {
    Sine(f64),
    Square(f64),
    Pulses,
}

impl Probe {
    fn sample(self, n: usize, rate: u32) -> f32 {
        let wave = |f: f64, at: f64| (std::f64::consts::TAU * f * at / f64::from(rate)).sin();
        match self {
            Probe::Sine(f) => wave(f, n as f64) as f32,
            Probe::Square(f) => {
                if wave(f, n as f64 + 0.5) >= 0.0 {
                    1.0
                } else {
                    -1.0
                }
            }
            Probe::Pulses => f32::from(u8::from(n.is_multiple_of((0.005 * f64::from(rate)) as usize))),
        }
    }
}

const EDGE_DB: [f32; 9] = [6.0, 0.5, 0.25, 0.0, -0.25, -0.5, -0.75, -1.0, -2.0];
const FLOOR: f32 = f32::NEG_INFINITY;
const FLOOR_DB: f64 = -280.0;
const EDGE_TOLERANCE_DB: f64 = 0.3;
const EDGES: [(u32, f32, Probe, [f32; 9]); 9] = [
    (48_000, -30.0, Probe::Sine(50.0), [-0.08, -0.80, -1.15, -22.12, -46.87, -71.62, -96.37, -121.12, -220.12]),
    (48_000, -30.0, Probe::Sine(100.0), [-0.05, -0.52, -0.83, -22.67, -47.42, -72.17, -96.92, -121.67, -220.67]),
    (48_000, -30.0, Probe::Sine(1_000.0), [-0.00, -0.08, -44.75, -69.50, -94.25, -119.00, -143.75, -168.51, -267.51]),
    (48_000, -30.0, Probe::Sine(5_000.0), [-0.07, -165.57, -190.32, -215.07, -239.82, -264.57, -289.32, FLOOR, FLOOR]),
    (48_000, -30.0, Probe::Square(1_000.0), [-0.00, -0.00, -0.00, -0.07, -24.84, -49.59, -74.34, -99.09, -198.09]),
    (48_000, -30.0, Probe::Pulses, [-14.45, -253.66, FLOOR, FLOOR, FLOOR, FLOOR, FLOOR, FLOOR, FLOOR]),
    (48_000, -50.0, Probe::Sine(1_000.0), [-0.00, -0.08, -44.75, -69.50, -94.25, -119.00, -143.75, -168.51, -267.50]),
    (44_100, -30.0, Probe::Sine(1_000.0), [-0.00, -0.26, -44.65, -69.40, -94.15, -118.90, -143.65, -168.40, -267.40]),
    (44_100, -30.0, Probe::Square(1_000.0), [-0.00, -0.00, -0.00, -0.07, -24.84, -49.59, -74.34, -99.09, -198.09]),
];

fn seconds(s: f64, rate: u32) -> usize {
    (s * f64::from(rate)) as usize
}

fn edge_probe(probe: Probe, rate: u32, threshold_db: f32) -> Vec<f32> {
    let mut wave = Vec::new();
    for d in EDGE_DB {
        let raw: Vec<f32> = (0..seconds(0.8, rate)).map(|n| probe.sample(n, rate)).collect();
        let scale = db_to_gain(threshold_db + d) / raw.iter().fold(0.0, |m: f32, v| m.max(v.abs()));
        wave.extend(raw.iter().map(|v| v * scale));
    }
    wave.resize(wave.len() + seconds(0.3, rate), 0.0);
    wave
}

fn energy(samples: &[f32]) -> f64 {
    samples.iter().map(|&v| f64::from(v).powi(2)).sum()
}

fn gain_db_over(input: &[f32], output: &[f32], span: std::ops::Range<usize>) -> f64 {
    10.0 * (energy(&output[span.clone()]) / energy(&input[span])).log10()
}

fn edge_gains_db(probe: Probe, rate: u32, threshold_db: f32) -> Vec<f64> {
    let wave = edge_probe(probe, rate, threshold_db);
    let mut effect = gate(threshold_db);
    effect.gate.release_ms = 50.0;
    let [out, _] = rendered(effect, rate, &wave, &wave);
    let (step, tail) = (seconds(0.8, rate), seconds(0.15, rate));
    (1..=EDGE_DB.len()).map(|k| gain_db_over(&wave, &out, k * step - tail..k * step)).collect()
}

#[test]
fn the_gate_reads_each_signal_at_its_threshold_edge_as_audition_does() {
    let mut misses = Vec::new();
    for (rate, threshold_db, probe, want) in EDGES {
        let got = edge_gains_db(probe, rate, threshold_db);
        println!("{rate} Hz, threshold {threshold_db} dB, {probe:?}: {got:.2?}");
        for ((&g, &w), d) in got.iter().zip(&want).zip(EDGE_DB) {
            let hit = if w == FLOOR { g <= FLOOR_DB } else { (g - f64::from(w)).abs() <= EDGE_TOLERANCE_DB };
            if !hit {
                misses.push(format!("{rate} Hz, threshold {threshold_db} dB, {probe:?}, {d:+} dB: got {g:.2}, want {w:.2}"));
            }
        }
    }
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}

const CLOSED_DB: f64 = -140.0;
const LINKS: [(Probe, f32, f32, [f32; 2]); 9] = [
    (Probe::Sine(1_000.0), 3.0, 0.0, [-70.44, FLOOR]),
    (Probe::Square(1_000.0), 3.0, 0.0, [-1.02, FLOOR]),
    (Probe::Sine(1_000.0), 2.0, 0.5, [-73.50, -73.50]),
    (Probe::Sine(1_000.0), -0.3, 1.0, [-99.11, -99.05]),
    (Probe::Sine(1_000.0), -0.3, -1.0, [-99.11, -99.05]),
    (Probe::Sine(1_000.0), 2.0, 0.0, [FLOOR, FLOOR]),
    (Probe::Square(1_000.0), 0.2, 0.0, [FLOOR, FLOOR]),
    (Probe::Sine(1_000.0), 4.0, 0.0, [0.0, FLOOR]),
    (Probe::Square(1_000.0), 5.8, 0.0, [0.0, FLOOR]),
];

#[test]
fn the_gate_reads_the_power_mean_of_both_channels_as_audition_does() {
    let mut effect = gate(-30.0);
    effect.gate.release_ms = 50.0;
    let mut misses = Vec::new();
    for (probe, left_db, ratio, want) in LINKS {
        let left: Vec<f32> = (0..RATE as usize).map(|n| db_to_gain(-30.0 + left_db) * probe.sample(n, RATE)).collect();
        let right: Vec<f32> = left.iter().map(|v| v * ratio).collect();
        let out = rendered(effect.clone(), RATE, &left, &right);
        let span = RATE as usize / 2..RATE as usize * 19 / 20;
        let got: Vec<f64> = [&left, &right].iter().zip(&out).map(|(x, y)| gain_db_over(x, y, span.clone())).collect();
        println!("{probe:?} L at T{left_db:+}, R x{ratio}: {got:.2?} (Audition {want:?})");
        for (channel, (&g, &w)) in got.iter().zip(&want).enumerate() {
            let silent = ratio == 0.0 && channel == 1;
            let hit = silent || if w == FLOOR { g <= CLOSED_DB } else { (g - f64::from(w)).abs() <= EDGE_TOLERANCE_DB };
            if !hit {
                misses.push(format!("{probe:?} L at T{left_db:+}, R x{ratio}, channel {channel}: got {g:.2}, want {w:.2}"));
            }
        }
    }
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}

#[test]
fn the_gate_reads_identical_channels_bit_for_bit_as_one() {
    let mut wave = edge_probe(Probe::Sine(1_000.0), RATE, -30.0);
    for (k, v) in wave.iter_mut().take(RATE as usize).enumerate() {
        let level = if k < 2_000 { 2e19 } else { 0.001 };
        *v = level * (std::f32::consts::TAU * 1_000.0 * k as f32 / RATE as f32).sin();
    }
    let mut alone = gate(-30.0);
    alone.prepare(RATE, 1, 0, 512);
    let mut mono = Planar::new(1, 512);
    let mut single = Vec::new();
    for chunk in wave.chunks(512) {
        mono.set_frames(chunk.len());
        mono.channel_mut(0).copy_from_slice(chunk);
        alone.process(0, &mut mono);
        single.extend_from_slice(mono.channel(0));
    }
    let [left, right] = rendered(gate(-30.0), RATE, &wave, &wave);
    let latency = alone.latency() as usize;
    assert!(left == right && left[..wave.len() - latency] == single[latency..], "identical channels differ from one channel");
}

const SPEECH: [(f32, f32); 13] = [
    (1.0, -55.0),
    (0.30, -20.0),
    (0.10, -55.0),
    (0.15, -20.0),
    (0.25, -55.0),
    (0.60, -20.0),
    (0.50, -55.0),
    (0.05, -20.0),
    (1.0, -55.0),
    (0.30, -26.0),
    (0.08, -55.0),
    (0.30, -40.0),
    (0.6, -55.0),
];
const SPEECH_FLOOR_DB: f32 = -55.0;

fn pink(frames: usize) -> Vec<f32> {
    let mut b = [0.0f32; 3];
    noise(frames, 1.0)
        .into_iter()
        .map(|white| {
            b[0] = 0.997_65 * b[0] + white * 0.099_046;
            b[1] = 0.963 * b[1] + white * 0.296_516_4;
            b[2] = 0.57 * b[2] + white * 1.052_691_3;
            b[0] + b[1] + b[2] + white * 0.1848
        })
        .collect()
}

#[test]
fn dads_gate_passes_speech_bursts_and_dips_the_floor_as_audition_does() {
    let mut at = 0;
    let spans: Vec<std::ops::Range<usize>> = SPEECH
        .iter()
        .map(|&(seconds, _)| {
            at += (seconds * RATE as f32).round() as usize;
            at - (seconds * RATE as f32).round() as usize..at
        })
        .collect();
    let mut wave = pink(spans.last().map_or(0, |s| s.end));
    for (&(_, rms_db), span) in SPEECH.iter().zip(&spans) {
        let segment = &mut wave[span.clone()];
        let scale = db_to_gain(rms_db) / (energy(segment) / span.len() as f64).sqrt() as f32;
        segment.iter_mut().for_each(|v| *v *= scale);
    }
    let out = processed(gate(-50.0), &wave);
    let gains: Vec<f64> = spans.iter().map(|span| gain_db_over(&wave, &out, span.clone())).collect();
    for (&(seconds, rms_db), got) in SPEECH.iter().zip(&gains) {
        println!("{seconds} s at {rms_db} dBFS RMS: {got:.2} dB");
    }
    for (&(seconds, rms_db), &got) in SPEECH.iter().zip(&gains) {
        if rms_db > SPEECH_FLOOR_DB {
            assert!(got.abs() <= 0.25, "burst of {seconds} s at {rms_db} dBFS: {got:.2} dB");
        } else if seconds >= 0.25 {
            assert!((-4.0..=-0.5).contains(&got), "floor of {seconds} s: {got:.2} dB");
        }
    }
}

#[test]
fn the_defaults_are_auditions_with_every_section_off() {
    let d = Dynamics::default();
    assert_eq!(d.gate, GateSection { on: false, threshold_db: -20.0, attack_ms: 1.0, release_ms: 100.0, hold_ms: 1.0 });
    assert_eq!(
        d.compressor,
        CompressorSection { on: false, threshold_db: -20.0, ratio: 1.0, attack_ms: 1.0, release_ms: 50.0, makeup_db: 0.0 }
    );
    assert_eq!(d.expander, ExpanderSection { on: false, threshold_db: -20.0, ratio: 1.0 });
    assert_eq!(d.limiter, LimiterSection { on: false, threshold_db: -1.0, release_ms: 50.0 });
}

fn expander(threshold_db: f32, ratio: f32) -> Dynamics {
    let mut d = off();
    d.expander = ExpanderSection { on: true, threshold_db, ratio };
    d
}

#[test]
fn the_expander_section_pushes_levels_below_threshold_down_by_the_ratio() {
    let stairs = staircase();
    let out = processed(expander(-30.0, 4.0), &stairs);
    for (input, want) in [(-38.0, -62.0), (-36.0, -54.0), (-34.0, -46.0), (-28.0, -28.0), (-10.0, -10.0)] {
        let k = ((input + 40.0) / 2.0) as usize;
        let middle = k * STEP + STEP / 4 + 12;
        assert_near(gain_db_at(&stairs, &out, middle) + input, want, STATIC_TOLERANCE_DB, &format!("{input} dBFS"));
    }
}

fn limiter(threshold_db: f32) -> Dynamics {
    let mut d = off();
    d.limiter = LimiterSection { on: true, threshold_db, release_ms: 50.0 };
    d
}

#[test]
fn the_limiter_section_holds_its_threshold_without_overshoot() {
    let stairs = staircase();
    let out = processed(limiter(-10.0), &stairs);
    for (input, want) in [(-12.0, -12.0), (-8.0, -10.0), (-2.0, -10.0)] {
        assert_near(stair_peak_db(&out, input), want, STATIC_TOLERANCE_DB, &format!("{input} dBFS"));
    }
    assert!(peak_db(&out) <= -10.0 + 1e-3, "{} dBFS", peak_db(&out));
}

fn noise(frames: usize, amplitude: f32) -> Vec<f32> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    (0..frames)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            amplitude * ((state >> 40) as f32 / (1u64 << 23) as f32 - 1.0)
        })
        .collect()
}

#[test]
fn the_limiter_section_output_never_passes_its_threshold() {
    let wave: Vec<f32> = noise(RATE as usize, 4.0).iter().zip(staircase()).map(|(n, s)| n * s.abs()).collect();
    let ceiling = db_to_gain(-6.0);
    let out = processed(limiter(-6.0), &wave);
    let worst = out.iter().fold(0.0, |m: f32, v| m.max(v.abs()));
    assert!(worst <= ceiling, "{worst} over {ceiling}");
}

fn ramp_by_scan(overs: &[f32], len: usize) -> f32 {
    overs.iter().rev().take(len + 1).enumerate().fold(0.0, |most, (age, over)| most.max(over * age as f32 / len as f32))
}

#[test]
fn the_limiter_ramp_matches_a_full_scan_of_the_look_ahead() {
    let wave = noise(20_000, 1.0);
    let overs: Vec<f32> = wave
        .iter()
        .enumerate()
        .map(|(i, v)| match (i / 1_500) % 4 {
            0 => 0.0,
            1 => (v.abs() * 3.0 - 1.0).max(0.0),
            2 => (i % 1_500) as f32 / 300.0 * (1.0 + 0.1 * v),
            _ => (1_500 - i % 1_500) as f32 / 400.0,
        })
        .collect();
    for len in [1, 5, lookahead_frames(LIMITER_LOOKAHEAD_MS, 44_100), lookahead_frames(LIMITER_LOOKAHEAD_MS, 96_000)] {
        let mut ramp = Ramp::new(len);
        for (i, &over) in overs.iter().enumerate() {
            let want = ramp_by_scan(&overs[..=i], len);
            let got = ramp.push(over);
            assert!((got - want).abs() <= 1e-6 * want.max(1.0), "look-ahead {len}, frame {i}: got {got}, want {want}");
        }
    }
}

#[test]
fn a_non_finite_sample_does_not_latch_any_section() {
    let second = RATE as usize;
    for bad in [f32::INFINITY, f32::NAN] {
        let mut wave = sine(&[(-20.0, second)]);
        wave[second / 2] = bad;
        let out = processed(limiter(-30.0), &wave);
        let after = second * 3 / 4..second * 19 / 20;
        assert_near(peak_db(&out[after.clone()]), -30.0, 0.01, &format!("limiter after {bad}"));

        let mut all = compressor(-30.0, 4.0, 1.0, 50.0, 0.0);
        (all.gate.on, all.expander.on) = (true, true);
        let out = processed(all, &wave);
        let before = peak_db(&out[second / 4..second / 2 - MS]);
        assert_near(peak_db(&out[after]), before, 0.01, &format!("compressor after {bad}"));
    }
}

#[test]
fn a_huge_finite_sample_does_not_latch_the_gate() {
    let second = RATE as usize;
    let after = second * 3 / 2..second * 19 / 10;
    for (threshold_db, level_db) in [(-30.0, -20.0), (-10.0, -20.0)] {
        let mut wave = sine(&[(level_db, 2 * second)]);
        let before = peak_db(&processed(gate(threshold_db), &wave)[after.clone()]);
        wave[second / 2] = 1e30;
        let got = peak_db(&processed(gate(threshold_db), &wave)[after.clone()]);
        println!("gate {threshold_db} dB on {level_db} dBFS: {before:.2} dBFS without the spike, {got:.2} dBFS after it");
        assert_near(got.max(-150.0), before.max(-150.0), 0.01, &format!("gate {threshold_db} dB after a huge sample"));
    }
}

#[test]
fn silence_leaves_no_subnormal_state() {
    let mut effect = Dynamics::default();
    (effect.gate.on, effect.compressor.on, effect.expander.on, effect.limiter.on) = (true, true, true, true);
    effect.prepare(RATE, 2, 0, 512);
    let loud = sine(&[(-6.0, 512)]);
    let mut block = Planar::new(2, 512);
    for k in 0..2_000 {
        for c in 0..2 {
            block.channel_mut(c).copy_from_slice(if k == 0 { &loud } else { &[0.0; 512] });
        }
        effect.process(0, &mut block);
    }
    let s = &effect.stages;
    let parked = [("gate", s.gate.gain), ("gate detector", s.gate.power), ("peak", s.compression.peak)];
    for (what, v) in parked.into_iter().chain([("expander", s.expansion.gain), ("limiter", s.ceiling.over)]) {
        assert!(!v.is_subnormal(), "{what} parked at {v:e}");
    }
}

fn stereo_gains_db(effect: Dynamics) -> [f32; 2] {
    let second = RATE as usize;
    let (left, right) = (sine(&[(0.0, second)]), sine(&[(-20.0, second)]));
    let out = rendered(effect, RATE, &left, &right);
    let window = second / 2..second * 19 / 20;
    [peak_db(&out[0][window.clone()]), peak_db(&out[1][window]) + 20.0]
}

#[test]
fn every_section_links_the_channels_as_audition_does() {
    let [left, right] = stereo_gains_db(compressor(-30.0, 4.0, 1.0, 50.0, 0.0));
    assert_near(left, -22.30, FULL_SCALE_TOLERANCE_DB, "compressor left");
    assert_near(right, left, 0.01, "compressor right");
    let [left, right] = stereo_gains_db(limiter(-10.0));
    assert_near(left, -10.0, 0.01, "limiter left");
    assert_near(right, -10.0, 0.01, "limiter right");
    for (what, effect) in [("gate", gate(-10.0)), ("expander", expander(-10.0, 4.0))] {
        assert_near(stereo_gains_db(effect)[1], 0.0, 0.01, what);
    }
}

#[test]
fn sections_run_in_series_as_audition_measured() {
    let mut squeeze = compressor(-30.0, 4.0, 1.0, 50.0, 20.0);
    squeeze.limiter = LimiterSection { on: true, threshold_db: -10.0, release_ms: 50.0 };
    let out = processed(squeeze, &staircase());
    for (input, want) in [(-40.0, -20.0), (-34.0, -14.0), (-24.0, -10.0), (-2.0, -10.0)] {
        assert_near(stair_peak_db(&out, input), want, STATIC_TOLERANCE_DB, &format!("compressor then limiter at {input} dBFS"));
    }
    let mut floor = expander(-30.0, 4.0);
    floor.limiter = LimiterSection { on: true, threshold_db: -40.0, release_ms: 50.0 };
    let out = processed(floor, &staircase());
    assert_near(stair_peak_db(&out, -10.0), -40.0, STATIC_TOLERANCE_DB, "limiter after the expander");
}

#[test]
fn the_sections_hold_their_curves_at_44_1_and_96_khz() {
    for rate in [44_100, 96_000] {
        let second = rate as usize;
        let wave: Vec<f32> = (0..second).map(|i| db_to_gain(-2.0) * (TAU * i as f32 * 1_000.0 / rate as f32).sin()).collect();
        let middle = second / 2..second * 19 / 20;
        let [out, _] = rendered(compressor(-20.0, 4.0, 1.0, 50.0, 0.0), rate, &wave, &wave);
        assert_near(peak_db(&out[middle.clone()]), -15.31, STATIC_TOLERANCE_DB, &format!("compressor at {rate} Hz"));
        let [out, _] = rendered(limiter(-10.0), rate, &wave, &wave);
        assert_near(peak_db(&out[middle]), -10.0, 0.01, &format!("limiter at {rate} Hz"));
        assert!(unchanged(&wave, &rendered(off(), rate, &wave, &wave)[0]), "off at {rate} Hz");
        let mut effect = off();
        effect.prepare(rate, 2, 0, 512);
        assert_eq!(effect.latency(), dynamics_latency(rate));
    }
}

fn unchanged(input: &[f32], output: &[f32]) -> bool {
    input.iter().zip(output).all(|(a, b)| (a - b).abs() < 1e-6)
}

#[test]
fn the_limiter_section_ramps_ahead_of_a_burst_and_releases_as_audition_does() {
    let probe = burst_probe();
    let out = processed(limiter(-10.0), &probe);
    let onset = 2 * RATE as usize;
    let end = 3 * RATE as usize;

    let before: Vec<f32> = (0..14).map(|k| -6.75 + 0.5 * k as f32).collect();
    let want = [-0.31, -1.50, -2.54, -3.48, -4.32, -5.08, -5.79, -6.44, -7.05, -7.62, -8.15, -8.65, -9.12, -9.57];
    assert_trace(&gains_db(&probe, &out, onset, &before), &want, LIMITER_TOLERANCE_DB, "ramp");
    assert_trace(&gains_db(&probe, &out, onset, &[-9.75, 0.25, 500.25]), &[0.0, -10.0, -10.0], LIMITER_TOLERANCE_DB, "burst");
    let after = [0.25, 4.25, 20.25, 44.25, 76.25, 137.25];
    let want = [-9.91, -9.04, -6.01, -2.93, -0.98, -0.10];
    assert_trace(&gains_db(&probe, &out, end, &after), &want, LIMITER_TOLERANCE_DB, "release");
}

#[test]
fn sections_that_are_off_pass_the_signal_unchanged_after_the_latency() {
    let stairs = staircase();
    let out = processed(off(), &stairs);
    assert!(unchanged(&stairs, &out));
}

#[test]
fn the_latency_holds_whichever_sections_are_on() {
    let mut a = off();
    let mut b = Dynamics::default();
    (b.gate.on, b.expander.on, b.limiter.on) = (true, true, true);
    a.prepare(RATE, 2, 0, 512);
    b.prepare(RATE, 2, 0, 512);
    assert_eq!((a.latency(), b.latency()), (dynamics_latency(RATE), dynamics_latency(RATE)));
}

#[test]
fn live_retuning_toggles_a_section_without_changing_the_latency() {
    let mut effect = off();
    effect.prepare_live(RATE, 2, 512);
    let latency = effect.latency();
    let mut settings = EffectSettings::of(crate::EffectKind::Dynamics);
    settings.bands_on[0] = true;
    effect.retune(&settings, RATE);

    assert!(effect.gate.on);
    assert_eq!(effect.latency(), latency);
}
