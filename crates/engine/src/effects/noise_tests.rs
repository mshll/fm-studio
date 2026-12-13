use super::*;
use crate::effects::apply;
use crate::render_all;
use crate::{AudioData, Peaks};
use std::f64::consts::TAU as TAU64;

const RATE: u32 = 48_000;
const SECOND: usize = RATE as usize;

fn session(rate: u32, samples: Vec<f32>) -> Session {
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(rate, vec![samples])))), "a")
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize];
    render_all(session, 0, &mut out, 1);
    out
}

fn noise(frames: usize) -> Vec<f32> {
    let amp = 0.01 * 3f32.sqrt();
    let mut state = 0x2545_f491_4f6c_dd1du64;
    (0..frames)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0) * amp
        })
        .collect()
}

fn noisy_tone() -> Vec<f32> {
    let amp = 10f64.powf(-12.0 / 20.0);
    noise(6 * SECOND)
        .iter()
        .enumerate()
        .map(|(i, n)| if i < 3 * SECOND { *n } else { n + (amp * (TAU64 * 1_000.0 * i as f64 / f64::from(RATE)).sin()) as f32 })
        .collect()
}

fn rms_db(samples: &[f32]) -> f64 {
    10.0 * (samples.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / samples.len() as f64).log10()
}

fn tone_db(samples: &[f32], start: usize) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (i, v) in samples.iter().enumerate() {
        let phase = TAU64 * 1_000.0 * (start + i) as f64 / f64::from(RATE);
        re += f64::from(*v) * phase.cos();
        im += f64::from(*v) * phase.sin();
    }
    20.0 * (2.0 * (re * re + im * im).sqrt() / samples.len() as f64).log10()
}

fn reduce(input: &Session, print: NoisePrint, reduction_db: f32) -> Vec<f32> {
    let mut effect = NoiseReduction { print: Arc::new(print), reduction_db, ..NoiseReduction::default() };
    let (out, span) = apply(input, Span::at(0), &mut effect).unwrap();
    assert_eq!(span, Span::between(0, input.frames()));
    rendered(&out)
}

#[test]
fn noise_reduction_lowers_the_noise_floor_and_keeps_the_tone() {
    let input = session(RATE, noisy_tone());
    let print = NoisePrint::capture(&input, Span::between(0, SECOND as u64)).unwrap();

    let out = reduce(&input, print, 12.0);

    let before = rendered(&input);
    let quiet = 3 * SECOND / 2..11 * SECOND / 4;
    let drop = rms_db(&before[quiet.clone()]) - rms_db(&out[quiet]);
    let tone = 7 * SECOND / 2..11 * SECOND / 2;
    let change = tone_db(&out[tone.clone()], tone.start) - tone_db(&before[tone.clone()], tone.start);
    assert!(drop >= 9.0, "noise dropped {drop} dB");
    assert!(change.abs() <= 1.0, "tone changed {change} dB");
}

#[test]
fn zero_reduction_reconstructs_the_input_in_time() {
    let input = session(RATE, noisy_tone());
    let print = NoisePrint::capture(&input, Span::between(0, SECOND as u64)).unwrap();

    let out = reduce(&input, print, 0.0);

    let before = rendered(&input);
    let worst = before.iter().zip(&out).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert_eq!(out.len(), before.len());
    assert!(worst <= 1e-4, "worst error {worst}");
}

#[test]
fn noise_reduction_reports_its_window_as_latency() {
    let input = session(RATE, noise(SECOND));
    let mut effect = NoiseReduction {
        print: Arc::new(NoisePrint::capture(&input, Span::between(0, SECOND as u64)).unwrap()),
        ..NoiseReduction::default()
    };

    effect.prepare(RATE, 1, SECOND as u64, 4096);

    assert_eq!(effect.latency(), SIZE as u64);
}

#[test]
fn a_print_needs_at_least_one_window() {
    let input = session(RATE, noise(SECOND));

    assert!(NoisePrint::capture(&input, Span::between(0, SIZE as u64 - 1)).is_none());
    assert!(NoisePrint::capture(&input, Span::between(100, 100 + SIZE as u64)).is_some());
}

#[test]
fn a_print_keeps_its_sample_rate() {
    let input = session(44_100, noise(SECOND));

    let print = NoisePrint::capture(&input, Span::between(0, 10_000)).unwrap();

    assert_eq!(print.rate(), 44_100);
}

#[test]
fn a_print_from_another_rate_passes_audio_through() {
    let print = NoisePrint::capture(&session(44_100, noise(SECOND)), Span::between(0, 10_000)).unwrap();
    let input = session(RATE, noisy_tone());

    let out = reduce(&input, print, 12.0);

    assert_eq!(out, rendered(&input));
}
