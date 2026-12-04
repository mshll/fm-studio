use super::*;
use crate::{AudioData, Clip, Peaks, Track};
use std::sync::Arc;

fn source(samples: Vec<f32>) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData { rate: 48_000, channels: vec![samples] })))
}

#[test]
fn a_mono_clip_plays_on_both_channels_at_its_position() {
    let mut track = Track::new("a");
    track.clips.push(Clip::whole(source(vec![1.0, 2.0, 3.0]), 2));
    let session = Session { rate: 48_000, tracks: vec![track] };
    let mut out = vec![9.0; 12];

    render(&session, 0, &mut out, 2);

    assert_eq!(out, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 0.0, 0.0]);
}

#[test]
fn tracks_sum_with_gain_and_mute_silences() {
    let mut a = Track::new("a");
    a.clips.push(Clip::whole(source(vec![1.0; 4]), 0));
    a.gain = 0.5;
    let mut b = Track::new("b");
    b.clips.push(Clip::whole(source(vec![0.25; 4]), 0));
    let mut c = Track::new("c");
    c.clips.push(Clip::whole(source(vec![7.0; 4]), 0));
    c.mute = true;
    let session = Session { rate: 48_000, tracks: vec![a, b, c] };
    let mut out = vec![0.0; 4];

    render(&session, 1, &mut out, 1);

    assert_eq!(out, vec![0.75, 0.75, 0.75, 0.0]);
}

#[test]
fn a_trimmed_clip_reads_from_its_offset() {
    let mut track = Track::new("a");
    track.clips.push(Clip { source: source(vec![1.0, 2.0, 3.0, 4.0, 5.0]), offset: 2, len: 2, at: 0 });
    let session = Session { rate: 48_000, tracks: vec![track] };
    let mut out = vec![0.0; 3];

    render(&session, 0, &mut out, 1);

    assert_eq!(out, vec![3.0, 4.0, 0.0]);
}
