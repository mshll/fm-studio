use super::*;
use crate::{AudioData, FadeShape, Span};

fn stereo(frames: usize) -> Arc<Peaks> {
    let left: Vec<f32> = (0..frames).map(|i| ((i * 7919) % 1999) as f32 / 4000.0 - 0.25).collect();
    let right: Vec<f32> = left.iter().map(|v| -v * 0.5).collect();
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![left, right]))))
}

fn block(fpp: f64) -> u64 {
    if fpp < 64.0 { 1 } else { 64 << (fpp / 64.0).log2().floor() as u32 }
}

fn brute(session: &Session, channel: usize, start: f64, fpp: f64, n: usize) -> Vec<Peak> {
    let frames = session.frames();
    let block = block(fpp);
    (0..n)
        .map(|i| {
            let a = start + i as f64 * fpp;
            let b = a + fpp;
            if b <= 0.0 || a >= frames as f64 {
                return Peak { min: 0.0, max: 0.0 };
            }
            let a = a.max(0.0) as u64;
            let b = (b.ceil() as u64).min(frames).max(a + 1);
            let mut values = Vec::new();
            for clip in session.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.at < b && c.end() > a) {
                let Some(source) = &clip.source else {
                    values.push(0.0);
                    continue;
                };
                let from = (clip.offset + clip.at.max(a) - clip.at) / block * block;
                let to = (clip.offset + clip.end().min(b) - clip.at).div_ceil(block) * block;
                let samples = &source.data().channels[channel % source.data().channels.len()];
                values.extend(&samples[from.max(clip.offset) as usize..to.min(clip.offset + clip.len) as usize]);
            }
            Peak {
                min: values.iter().copied().fold(f32::INFINITY, f32::min),
                max: values.iter().copied().fold(f32::NEG_INFINITY, f32::max),
            }
        })
        .collect()
}

fn assert_matches_brute(session: &Session) {
    let frames = session.frames() as f64;
    for (start, fpp) in [(-3.5, 1.0), (10.0, 7.3), (0.0, 64.0), (-100.0, 100.0), (33.0, 1000.0), (0.0, frames / 3.0)] {
        let n = (frames / fpp).ceil() as usize + 2;
        for channel in 0..session.channels {
            assert_eq!(session.columns(channel, start, fpp, n), brute(session, channel, start, fpp, n), "{start} {fpp}");
        }
    }
}

#[test]
fn columns_of_an_unedited_session_match_brute_force() {
    assert_matches_brute(&Session::single(stereo(10_000), "a"));
}

#[test]
fn columns_after_edits_match_brute_force() {
    let mut session = Session::single(stereo(10_000), "a");
    let clipboard = session.cut(Span::between(1_001, 2_503));
    session.paste(Span::at(7_777), &clipboard).unwrap();
    session.silence(Span::between(300, 365));
    session.delete(Span::between(5_005, 5_131));

    assert_matches_brute(&session);
}

#[test]
fn a_column_straddling_a_cut_never_shows_deleted_samples() {
    let mut left = vec![0.1; 10_000];
    left[3_010] = 0.99;
    left[4_990] = -0.99;
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![left]))));
    let mut session = Session::single(source, "a");
    session.delete(Span::between(3_001, 5_003));

    for fpp in [1.0, 7.0, 256.0, 1024.0] {
        let cols = session.columns(0, 0.0, fpp, (session.frames() as f64 / fpp) as usize);
        assert!(cols.iter().all(|c| *c == Peak { min: 0.1, max: 0.1 }), "{fpp}");
    }
    assert_matches_brute(&session);
}

#[test]
fn zoomed_out_columns_read_whole_blocks_so_a_steady_tone_has_no_notches() {
    let tone: Vec<f32> = (0..48_000).map(|i| (i as f32 * std::f32::consts::TAU * 220.0 / 48_000.0).sin()).collect();
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![tone]))));
    let session = Session::single(source, "a");

    let cols = session.columns(0, 0.0, 187.0, 250);

    assert!(cols.iter().all(|c| c.max > 0.99 && c.min < -0.99));
}

#[test]
fn a_mono_source_feeds_every_channel_and_muted_tracks_are_hidden() {
    let mono = |v: f32| Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![v; 100]]))));
    let mut session = Session::single(mono(0.5), "a");
    session.channels = 2;
    let mut muted = Track::new("b");
    muted.clips.push(Clip::whole(mono(-0.9), 0));
    muted.mute = true;
    session.tracks.push(muted);

    assert_eq!(session.columns(1, 0.0, 10.0, 1), vec![Peak { min: 0.5, max: 0.5 }]);
}

fn mono(values: Vec<f32>) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![values]))))
}

fn layout(track: &Track) -> Vec<(u64, u64, u64, bool)> {
    track.clips.iter().map(|c| (c.at, c.len, c.offset, c.source.is_some())).collect()
}

#[test]
fn place_cuts_away_what_the_new_clip_covers() {
    let mut session = Session::empty(48_000, 1);
    session.tracks = vec![Track::new("a"), Track::new("b")];
    session.place(0, Clip::whole(mono(vec![1.0; 10]), 0));
    let mut old = session.tracks[0].clips[0].clone();
    old.fade_in = Fade { len: 2, shape: FadeShape::SCurve };
    old.fade_out = Fade { len: 3, shape: FadeShape::Linear };
    session.tracks[0].clips[0] = old;

    session.place(0, Clip::whole(mono(vec![2.0; 4]), 3));

    assert_eq!(layout(&session.tracks[0]), vec![(0, 3, 0, true), (3, 4, 0, true), (7, 3, 7, true)]);
    let clips = &session.tracks[0].clips;
    assert_eq!((clips[0].fade_in.len, clips[0].fade_out), (2, Fade::NONE));
    assert_eq!((clips[2].fade_in, clips[2].fade_out.len), (Fade::NONE, 3));
    assert!(session.tracks[1].clips.is_empty());
}

#[test]
fn place_leaves_gaps_on_a_multitrack_session() {
    let mut session = Session::empty(48_000, 1);
    session.tracks = vec![Track::new("a"), Track::new("b")];
    session.place(1, Clip::whole(mono(vec![1.0; 4]), 0));

    session.place(1, Clip::whole(mono(vec![2.0; 4]), 10));
    session.place(1, Clip::whole(mono(vec![3.0; 2]), 6));

    assert_eq!(layout(&session.tracks[1]), vec![(0, 4, 0, true), (6, 2, 0, true), (10, 4, 0, true)]);
}

#[test]
fn place_past_the_end_of_a_single_track_pads_with_silence() {
    let mut session = Session::single(mono(vec![1.0; 4]), "a");

    session.place(0, Clip::whole(mono(vec![2.0; 4]), 10));

    assert_eq!(layout(&session.tracks[0]), vec![(0, 4, 0, true), (4, 6, 0, false), (10, 4, 0, true)]);
    assert_eq!(session.frames(), 14);
}

#[test]
fn audible_follows_mute_and_solo() {
    let mut session = Session::empty(48_000, 2);
    session.tracks = vec![Track::new("a"), Track::new("b"), Track::new("c")];
    assert!((0..3).all(|t| session.audible(t)));

    session.tracks[1].solo = true;
    session.tracks[2].mute = true;

    assert_eq!((0..3).map(|t| session.audible(t)).collect::<Vec<_>>(), vec![false, true, false]);
    assert!(!session.audible(3));
}
