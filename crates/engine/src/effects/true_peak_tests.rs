use super::*;
use crate::{AudioData, Peaks, apply, peak_db, render_all};
use std::f64::consts::TAU;
use std::sync::Arc;

const RATE: u32 = 48_000;

fn session(channels: Vec<Vec<f32>>) -> Session {
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, channels)))), "a")
}

fn sine(frequency: f64, amplitude: f64, phase: f64, frames: usize) -> Vec<f32> {
    let ramp = 2_000.0;
    (0..frames)
        .map(|i| {
            let edge = (i.min(frames - 1 - i) as f64 / ramp).min(1.0);
            let fade = 0.5 - 0.5 * (std::f64::consts::PI * edge).cos();
            (fade * amplitude * (TAU * frequency * i as f64 / f64::from(RATE) + phase).sin()) as f32
        })
        .collect()
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize * session.channels];
    render_all(session, 0, &mut out, session.channels);
    out
}

#[test]
fn a_quarter_rate_sine_between_samples_reads_its_true_peak() {
    let s = session(vec![sine(12_000.0, 0.5, TAU / 8.0, RATE as usize)]);

    let sample = peak_db(&s, Span::at(0));
    let truth = true_peak_db(&s, Span::at(0));

    println!("sample peak {sample:.3} dBFS, true peak {truth:.3} dBTP");
    assert!((sample + 9.03).abs() < 0.01, "{sample}");
    assert!((truth + 6.02).abs() < 0.02, "{truth}");
}

#[test]
fn a_low_sine_reads_its_sample_peak() {
    let s = session(vec![sine(997.0, 0.5, 0.3, RATE as usize), sine(440.0, 0.25, 0.0, RATE as usize)]);

    let truth = true_peak_db(&s, Span::at(0));

    assert!((truth + 6.02).abs() < 0.02, "{truth}");
}

#[test]
fn silence_reads_minus_infinity() {
    assert_eq!(true_peak_db(&session(vec![vec![0.0; 4_800]]), Span::at(0)), f32::NEG_INFINITY);
}

fn hot(frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let burst = if (i / 4_800) % 3 == 0 { 1.4 } else { 0.3 };
            let t = i as f64 / f64::from(RATE);
            let tone = (TAU * 12_000.0 * t + TAU / 8.0).sin() * 0.6 + (TAU * 180.0 * t).sin() * 0.4;
            (burst * tone) as f32
        })
        .collect()
}

#[test]
fn the_limiter_holds_the_true_peak_under_its_ceiling() {
    let s = session(vec![hot(96_000), hot(96_000).into_iter().map(|v| -v * 0.8).collect()]);
    let mut limiter = TruePeakLimiter { ceiling_dbtp: -1.0, ..TruePeakLimiter::default() };

    let (out, _) = apply(&s, Span::at(0), &mut limiter).unwrap();

    let before = true_peak_db(&s, Span::at(0));
    let after = true_peak_db(&out, Span::at(0));
    println!("true peak {before:.3} dBTP -> {after:.5} dBTP");
    assert!(before > 2.0, "{before}");
    assert!(after <= -1.0 + 0.01, "{after}");
}

#[test]
fn the_limiter_passes_a_quiet_signal_unchanged_and_time_aligned() {
    let s = session(vec![sine(1_000.0, 0.3, 0.0, 20_000), sine(3_000.0, 0.2, 1.0, 20_000)]);

    let (out, _) = apply(&s, Span::at(0), &mut TruePeakLimiter::default()).unwrap();

    assert_eq!(rendered(&out), rendered(&s));
}

#[test]
fn the_limiter_reports_detection_delay_plus_lookahead_as_latency() {
    let mut limiter = TruePeakLimiter::default();

    limiter.prepare(RATE, 2, 0, 4_096);

    assert_eq!(limiter.latency(), (HALF + 240) as u64);
}

fn hard_limiter(true_peak: bool) -> super::super::dynamics::Limiter {
    let mut settings = crate::EffectSettings::of(crate::EffectKind::Limiter);
    settings.values[0] = -1.0;
    settings.choice = usize::from(true_peak);
    settings.limiter()
}

#[test]
fn the_hard_limiter_holds_inter_sample_peaks_under_its_ceiling_only_in_true_peak_mode() {
    let s = session(vec![hot(96_000), hot(96_000).into_iter().map(|v| -v * 0.8).collect()]);

    let (peak, _) = apply(&s, Span::at(0), &mut hard_limiter(false)).unwrap();
    let (truth, _) = apply(&s, Span::at(0), &mut hard_limiter(true)).unwrap();

    let (peak, truth) = (true_peak_db(&peak, Span::at(0)), true_peak_db(&truth, Span::at(0)));
    println!("Peak mode {peak:.3} dBTP, True Peak mode {truth:.5} dBTP");
    assert!(peak > 0.0, "{peak}");
    assert!(truth <= -1.0 + 0.01, "{truth}");
}

#[test]
fn the_hard_limiter_in_true_peak_mode_passes_a_quiet_signal_time_aligned() {
    let quiet = sine(997.0, 0.25, 0.3, 48_000);
    let s = session(vec![quiet.clone(), quiet]);

    let (out, _) = apply(&s, Span::at(0), &mut hard_limiter(true)).unwrap();

    let (a, b) = (rendered(&s), rendered(&out));
    assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6));
}

#[test]
fn a_live_input_boost_rise_in_true_peak_mode_never_passes_the_ceiling() {
    use super::super::Live;
    let tone = sine(997.0, 0.5, 0.3, 9_600);
    let mut worst = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for offset in 0..(2 * HALF) {
        let mut settings = crate::EffectSettings::of(crate::EffectKind::Limiter);
        settings.values[0] = -1.0;
        settings.choice = 1;
        let mut limiter = settings.limiter();
        limiter.prepare_live(RATE, 2, 512);
        let split = 4_800 + offset;
        let mut out = Vec::new();
        for (from, to) in [(0, split), (split, tone.len())] {
            if from == split {
                settings.values[1] = 12.0;
                limiter.retune(&settings, RATE);
            }
            for start in (from..to).step_by(512) {
                let end = (start + 512).min(to);
                let mut block = Planar::new(2, end - start);
                block.set_frames(end - start);
                for c in 0..2 {
                    block.channel_mut(c).copy_from_slice(&tone[start..end]);
                }
                limiter.process(0, &mut block);
                out.extend((0..end - start).flat_map(|i| [block.channel(0)[i], block.channel(1)[i]]));
            }
        }
        let mut meter = TruePeakMeter::new(2);
        meter.push(&out);
        let sample = gain_to_db(out.iter().fold(0.0, |m: f32, v| m.max(v.abs())));
        worst = (worst.0.max(sample), worst.1.max(meter.db()));
    }
    println!("worst over the boost offsets: sample peak {:.4} dBFS, true peak {:.4} dBTP", worst.0, worst.1);
    assert!(worst.0 <= -1.0 + 1e-4, "{}", worst.0);
    assert!(worst.1 <= -1.0 + 0.01, "{}", worst.1);
}
