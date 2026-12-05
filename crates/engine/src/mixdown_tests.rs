use crate::{
    AudioData, Clip, EffectKind, EffectSettings, Fade, FadeShape, Peaks, RackTarget, Session, Span, WavFormat, save_wav_span,
};
use std::path::PathBuf;
use std::sync::Arc;

fn mono(values: Vec<f32>) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![values]))))
}

fn base() -> Session {
    let mut s = Session::empty(48_000, 2);
    let a = s.add_track("A");
    s.tracks[a].clips = vec![Clip::whole(mono(vec![0.4; 8]), 0)];
    s.tracks[a].gain = 0.5;
    s.tracks[a].pan = -1.0;
    let b = s.add_track("B");
    s.tracks[b].clips = vec![Clip::whole(mono(vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8]), 2)];
    s.tracks[b].pan = 0.5;
    let c = s.add_track("C");
    s.tracks[c].clips = vec![Clip::whole(mono(vec![0.9; 10]), 0)];
    s.tracks[c].mute = true;
    s
}

fn soloed() -> Session {
    let mut s = base();
    let d = s.add_track("D");
    let mut clip = Clip::whole(mono(vec![0.8; 10]), 1);
    clip.fade_in = Fade { len: 4, shape: FadeShape::Linear, skip: 0 };
    clip.fade_out = Fade { len: 4, shape: FadeShape::SCurve, skip: 0 };
    s.tracks[d].clips = vec![clip];
    s.tracks[d].solo = true;
    s.tracks[2].solo = true;
    s.master = 0.5;
    s
}

fn mixdown(session: &Session, span: Span, name: &str) -> Vec<f32> {
    let path: PathBuf = std::env::temp_dir().join(format!("fm-studio-mixdown-{name}-{}.wav", std::process::id()));
    save_wav_span(session, span, WavFormat::Float32, &path).unwrap();
    let mut reader = hound::WavReader::open(&path).unwrap();
    let spec = reader.spec();
    let samples: Vec<f32> = reader.samples::<f32>().map(Result::unwrap).collect();
    drop(reader);
    std::fs::remove_file(&path).unwrap();
    assert_eq!((spec.channels, spec.sample_rate, spec.sample_format), (2, 48_000, hound::SampleFormat::Float));
    samples
}

fn assert_samples(got: &[f32], want: &[f32]) {
    assert_eq!(got.len(), want.len());
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() <= 1e-6, "sample {i} (frame {}, channel {}): got {g}, want {w}", i / 2, i % 2);
    }
}

const MIX: [[f32; 2]; 10] = [
    [0.2, 0.0],
    [0.2, 0.0],
    [0.25, 0.1],
    [0.3, 0.2],
    [0.35, 0.3],
    [0.4, 0.4],
    [0.45, 0.5],
    [0.5, 0.6],
    [0.35, 0.7],
    [0.4, 0.8],
];

const SOLO: [[f32; 2]; 11] = [
    [0.0, 0.0],
    [0.0, 0.0],
    [0.133_333_33, 0.133_333_33],
    [0.266_666_67, 0.266_666_67],
    [0.4, 0.4],
    [0.4, 0.4],
    [0.4, 0.4],
    [0.4, 0.4],
    [0.3, 0.3],
    [0.1, 0.1],
    [0.0, 0.0],
];

#[test]
fn whole_mixdown_applies_gain_pan_and_mute() {
    let s = base();
    assert_samples(&mixdown(&s, Span::between(0, s.frames()), "whole"), MIX.as_flattened());
}

#[test]
fn selection_mixdown_writes_only_the_span() {
    assert_samples(&mixdown(&base(), Span::between(3, 7), "span"), MIX[3..7].as_flattened());
}

#[test]
fn whole_mixdown_applies_solo_fades_and_master() {
    let s = soloed();
    assert_samples(&mixdown(&s, Span::between(0, s.frames()), "solo"), SOLO.as_flattened());
}

#[test]
fn selection_inside_a_fade_keeps_clip_relative_fade_positions() {
    assert_samples(&mixdown(&soloed(), Span::between(2, 9), "solo-span"), SOLO[2..9].as_flattened());
}

fn amplify(db: f32) -> EffectSettings {
    let mut s = EffectSettings::of(EffectKind::Amplify);
    s.values[0] = db;
    s
}

#[test]
fn mixdown_runs_track_and_master_racks() {
    let mut s = base();
    s.insert_slot(RackTarget::Track(1), 0, amplify(20.0 * 2f32.log10()), None).expect("slot");
    s.insert_slot(RackTarget::Master, 0, amplify(-20.0 * 2f32.log10()), None).expect("slot");
    let want: Vec<[f32; 2]> = MIX
        .iter()
        .enumerate()
        .map(|(i, [l, r])| [if i < 8 { l - 0.1 } else { *l }, *r])
        .collect();

    assert_samples(&mixdown(&s, Span::between(0, s.frames()), "racks"), want.as_flattened());
}

#[test]
fn mixdown_applies_a_clip_volume_envelope() {
    let mut s = base();
    s.tracks[0].clips[0].volume.insert(0, 0.0);
    s.tracks[0].clips[0].volume.insert(4, 1.0);
    let want: Vec<[f32; 2]> = MIX
        .iter()
        .enumerate()
        .map(|(i, [l, r])| [if i < 8 { l - 0.2 + 0.2 * (i.min(4) as f32 / 4.0) } else { *l }, *r])
        .collect();

    assert_samples(&mixdown(&s, Span::between(0, s.frames()), "envelope"), want.as_flattened());
}
