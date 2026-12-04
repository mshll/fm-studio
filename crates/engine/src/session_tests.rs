use super::*;
use crate::{AudioData, Span, render_all};

fn stereo(frames: usize) -> Arc<Peaks> {
    let left: Vec<f32> = (0..frames).map(|i| ((i * 7919) % 1999) as f32 / 4000.0 - 0.25).collect();
    let right: Vec<f32> = left.iter().map(|v| -v * 0.5).collect();
    Arc::new(Peaks::build(Arc::new(AudioData { rate: 48_000, channels: vec![left, right] })))
}

fn brute(session: &Session, channel: usize, start: f64, fpp: f64, n: usize) -> Vec<Peak> {
    let frames = session.frames() as usize;
    let mut timeline = vec![0.0; frames * session.channels];
    render_all(session, 0, &mut timeline, session.channels);
    let samples: Vec<f32> = timeline.iter().skip(channel).step_by(session.channels).copied().collect();
    (0..n)
        .map(|i| {
            let a = start + i as f64 * fpp;
            let b = a + fpp;
            if b <= 0.0 || a >= frames as f64 {
                return Peak { min: 0.0, max: 0.0 };
            }
            let a = a.max(0.0) as usize;
            let b = (b.ceil() as usize).min(frames).max(a + 1);
            let s = &samples[a..b];
            Peak {
                min: s.iter().copied().fold(f32::INFINITY, f32::min),
                max: s.iter().copied().fold(f32::NEG_INFINITY, f32::max),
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
    left[4_000] = 0.99;
    left[4_500] = -0.99;
    let source = Arc::new(Peaks::build(Arc::new(AudioData { rate: 48_000, channels: vec![left] })));
    let mut session = Session::single(source, "a");
    session.delete(Span::between(3_001, 5_003));

    let cols = session.columns(0, 2_900.0, 256.0, 2);

    assert_eq!(cols[0], Peak { min: 0.1, max: 0.1 });
    assert_matches_brute(&session);
}

#[test]
fn a_mono_source_feeds_every_channel_and_muted_tracks_are_hidden() {
    let mono = |v: f32| Arc::new(Peaks::build(Arc::new(AudioData { rate: 48_000, channels: vec![vec![v; 100]] })));
    let mut session = Session::single(mono(0.5), "a");
    session.channels = 2;
    let mut muted = Track::new("b");
    muted.clips.push(Clip::whole(mono(-0.9), 0));
    muted.mute = true;
    session.tracks.push(muted);

    assert_eq!(session.columns(1, 0.0, 10.0, 1), vec![Peak { min: 0.5, max: 0.5 }]);
}
