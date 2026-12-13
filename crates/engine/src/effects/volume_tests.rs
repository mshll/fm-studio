use super::*;
use crate::render_all;
use crate::{AudioData, Document, Peaks, apply, loudness};
use std::f64::consts::TAU;
use std::sync::Arc;

fn session(rate: u32, channels: Vec<Vec<f32>>) -> Session {
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(rate, channels)))), "a")
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize * session.channels];
    render_all(session, 0, &mut out, session.channels);
    out
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

fn music(rate: u32, seconds: f64) -> Session {
    let frames = (f64::from(rate) * seconds) as usize;
    let channel = |detune: f64| -> Vec<f32> {
        (0..frames)
            .map(|i| {
                let t = i as f64 / f64::from(rate);
                let envelope = 0.15 + 0.85 * (TAU * 0.37 * t).sin().abs();
                let tones =
                    0.5 * (TAU * 220.0 * detune * t).sin() + 0.3 * (TAU * 1_370.0 * t).sin() + 0.15 * (TAU * 5_100.0 * t + 0.4).sin();
                let noise = ((i * 7919 + 13) % 2003) as f64 / 2003.0 - 0.5;
                (0.3 * envelope * tones + 0.02 * noise) as f32
            })
            .collect()
    };
    session(rate, vec![channel(1.0), channel(1.003)])
}

#[test]
fn amplify_by_six_db_doubles_every_sample() {
    let s = music(48_000, 1.0);

    let (louder, _) = apply(&s, Span::at(0), &mut Amplify::by(6.0206)).unwrap();

    for (a, b) in rendered(&louder).iter().zip(rendered(&s)) {
        assert!((a - 2.0 * b).abs() < 1e-5 * b.abs().max(1e-3), "{a} vs {b}");
    }
}

#[test]
fn undo_after_amplify_restores_the_samples_bit_for_bit() {
    let mut doc = Document::new(music(48_000, 1.0));
    let before = rendered(doc.session());
    let (next, span) = apply(doc.session(), Span::between(100, 40_000), &mut Amplify::by(-4.5)).unwrap();

    doc.commit(span, next);
    assert_ne!(bits(&rendered(doc.session())), bits(&before));
    doc.undo(Span::at(0));

    assert_eq!(bits(&rendered(doc.session())), bits(&before));
}

#[test]
fn peak_db_reads_the_largest_sample_on_any_channel() {
    let s = session(48_000, vec![vec![0.1, -0.25, 0.2], vec![0.0, 0.3, -0.5]]);

    assert!((peak_db(&s, Span::at(0)) - gain_to_db(0.5)).abs() < 1e-6);
    assert!((peak_db(&s, Span::between(0, 2)) - gain_to_db(0.3)).abs() < 1e-6);
}

#[test]
fn peak_db_of_silence_is_minus_infinity() {
    let s = session(48_000, vec![vec![0.0; 100]]);

    assert_eq!(peak_db(&s, Span::at(0)), f32::NEG_INFINITY);
}

#[test]
fn normalize_to_peak_hits_the_target() {
    let s = music(48_000, 5.0);

    let mut amp = normalize(&s, Span::at(0), NormalizeTarget::Peak(-1.0)).unwrap();
    let (out, _) = apply(&s, Span::at(0), &mut amp).unwrap();

    let got = peak_db(&out, Span::at(0));
    println!("normalize peak -1.0: read {got:.4} dBFS");
    assert!((got + 1.0).abs() < 0.1, "{got}");
}

#[test]
fn normalize_to_loudness_hits_the_target() {
    let s = music(48_000, 12.0);

    for want in [-16.0, -23.0] {
        let mut amp = normalize(&s, Span::at(0), NormalizeTarget::Loudness(want)).unwrap();
        let (out, _) = apply(&s, Span::at(0), &mut amp).unwrap();

        let got = loudness(&out, Span::at(0));
        println!("normalize loudness {want}: read {got:.4} LUFS (gain {:.3} dB)", amp.gains_db[0]);
        assert!((got - f64::from(want)).abs() < 0.5, "{got}");
    }
}

#[test]
fn normalize_cannot_measure_silence_to_a_peak() {
    let s = session(48_000, vec![vec![0.0; 48_000]]);

    assert!(normalize(&s, Span::at(0), NormalizeTarget::Peak(-1.0)).is_none());
}

#[test]
fn normalize_cannot_measure_loudness_on_a_selection_under_400_ms() {
    let s = music(48_000, 5.0);

    assert!(normalize(&s, Span::between(48_000, 48_000 + 19_000), NormalizeTarget::Loudness(-16.0)).is_none());
}

#[test]
fn normalize_cannot_measure_gated_out_loudness() {
    let s = session(48_000, vec![vec![1e-5; 48_000]]);

    assert!(normalize(&s, Span::at(0), NormalizeTarget::Loudness(-16.0)).is_none());
}

#[test]
fn amplify_gives_each_channel_its_own_gain_and_a_mono_file_the_left_one() {
    let mut amp = Amplify { gains_db: [6.0206, -6.0206] };
    let stereo = music(48_000, 1.0);
    let (out, _) = apply(&stereo, Span::at(0), &mut amp).unwrap();
    for (got, was) in rendered(&out).chunks(2).zip(rendered(&stereo).chunks(2)) {
        assert!((got[0] - 2.0 * was[0]).abs() < 1e-5 && (got[1] - 0.5 * was[1]).abs() < 1e-5, "{got:?} from {was:?}");
    }
    let mono = session(48_000, vec![rendered(&stereo).into_iter().step_by(2).collect()]);
    let (out, _) = apply(&mono, Span::at(0), &mut amp).unwrap();
    for (got, was) in rendered(&out).iter().zip(rendered(&mono)) {
        assert!((got - 2.0 * was).abs() < 1e-5, "{got} from {was}");
    }
}
