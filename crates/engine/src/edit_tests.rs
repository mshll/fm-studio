use super::*;
use crate::{AudioData, FadeShape, Peaks, Resampler, Track, render_all};
use std::sync::Arc;

fn source(values: impl Iterator<Item = f32>) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![values.collect()]))))
}

fn two_clips() -> Session {
    let mut track = Track::new("a");
    track.clips.push(Clip::whole(source((1..=10).map(|v| v as f32)), 0));
    track.clips.push(Clip::whole(source((101..=110).map(|v| v as f32)), 10));
    Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 1) }
}

fn timeline() -> Vec<f32> {
    (1..=10).chain(101..=110).map(|v| v as f32).collect()
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize];
    render_all(session, 0, &mut out, 1);
    out
}

fn rendered_clipboard(clipboard: &Clipboard) -> Vec<f32> {
    let tracks = clipboard.tracks.iter().map(|clips| Track { clips: clips.clone(), ..Track::new("c") }).collect();
    let mut out = rendered(&Session { tracks, master: 1.0, ..Session::empty(clipboard.rate, 1) });
    out.resize(clipboard.len as usize, 0.0);
    out
}

fn assert_invariant(session: &Session) {
    for track in &session.tracks {
        let mut end = 0;
        for clip in &track.clips {
            assert_eq!(clip.at, end, "clips must be sorted and gap-free");
            assert!(clip.len > 0, "zero-length clip kept");
            if let Some(source) = &clip.source {
                assert!(clip.offset + clip.len <= source.data().frames() as u64);
            }
            end = clip.end();
        }
    }
}

const SPANS: [(u64, u64); 6] = [(0, 3), (4, 7), (16, 20), (8, 13), (0, 20), (15, 100)];

fn clamped(a: u64, b: u64) -> std::ops::Range<usize> {
    a.min(20) as usize..b.min(20) as usize
}

#[test]
fn delete_removes_the_span_and_ripples_later_audio_left() {
    for (a, b) in SPANS {
        let mut session = two_clips();
        session.delete(Span::between(a, b));

        let mut expected = timeline();
        expected.drain(clamped(a, b));
        assert_eq!(rendered(&session), expected, "{a}..{b}");
        assert_invariant(&session);
    }
}

#[test]
fn silence_zeroes_the_span_without_moving_anything() {
    for (a, b) in SPANS {
        let mut session = two_clips();
        session.silence(Span::between(a, b));

        let mut expected = timeline();
        expected[clamped(a, b)].fill(0.0);
        assert_eq!(rendered(&session), expected, "{a}..{b}");
        assert_invariant(&session);
    }
}

#[test]
fn copy_takes_the_span_and_leaves_the_session_alone() {
    for (a, b) in SPANS {
        let session = two_clips();
        let clipboard = session.copy(Span::between(a, b));

        assert_eq!(rendered_clipboard(&clipboard), timeline()[clamped(a, b)].to_vec(), "{a}..{b}");
        assert_eq!(clipboard.len, clamped(a, b).len() as u64);
        assert!(clipboard.tracks[0].first().is_none_or(|c| c.at == 0));
        assert_eq!(rendered(&session), timeline());
    }
}

#[test]
fn cut_returns_the_span_and_deletes_it() {
    for (a, b) in SPANS {
        let mut session = two_clips();
        let clipboard = session.cut(Span::between(a, b));

        let mut expected = timeline();
        let taken: Vec<f32> = expected.drain(clamped(a, b)).collect();
        assert_eq!(rendered_clipboard(&clipboard), taken, "{a}..{b}");
        assert_eq!(rendered(&session), expected, "{a}..{b}");
        assert_invariant(&session);
    }
}

#[test]
fn paste_into_an_empty_target_inserts_at_the_cursor() {
    let clipboard = two_clips().copy(Span::between(7, 13));
    for at in [0, 5, 10, 20, 99] {
        let mut session = two_clips();
        let pasted = session.paste(Span::at(at), &clipboard).unwrap();

        let at = at.min(20);
        let mut expected = timeline();
        expected.splice(at as usize..at as usize, timeline()[7..13].iter().copied());
        assert_eq!(pasted, Span::between(at, at + 6));
        assert_eq!(rendered(&session), expected, "at {at}");
        assert_invariant(&session);
    }
}

#[test]
fn paste_over_a_selection_replaces_it() {
    let clipboard = two_clips().copy(Span::between(7, 13));
    for (a, b) in SPANS {
        let mut session = two_clips();
        let pasted = session.paste(Span::between(a, b), &clipboard).unwrap();

        let mut expected = timeline();
        let range = clamped(a, b);
        let start = range.start as u64;
        expected.splice(range, timeline()[7..13].iter().copied());
        assert_eq!(pasted, Span::between(start, start + 6));
        assert_eq!(rendered(&session), expected, "{a}..{b}");
        assert_invariant(&session);
    }
}

#[test]
fn paste_of_a_different_rate_leaves_the_session_unchanged() {
    let mut clipboard = two_clips().copy(Span::between(0, 5));
    clipboard.rate = 44_100;
    let mut session = two_clips();

    let err = session.paste(Span::between(2, 8), &clipboard).unwrap_err();

    assert_eq!(err, EditError::RateMismatch { clipboard: 44_100, session: 48_000 });
    assert_eq!(rendered(&session), timeline());
    assert_eq!(session.tracks[0].clips.len(), 2);
}

#[test]
fn empty_spans_and_empty_clipboards_change_nothing() {
    let mut session = two_clips();
    session.delete(Span::at(5));
    session.silence(Span::at(10));
    let empty = session.copy(Span::at(3));
    let pasted = session.paste(Span::at(4), &empty).unwrap();

    assert_eq!(pasted, Span::at(4));
    assert_eq!(empty.len, 0);
    assert_eq!(rendered(&session), timeline());
    assert_eq!(session.tracks[0].clips.len(), 2);
}

#[test]
fn paste_fills_tracks_the_clipboard_does_not_cover_with_silence() {
    let mut session = two_clips();
    let mut short = Track::new("b");
    short.clips.push(Clip::whole(source((1..=4).map(|v| -v as f32)), 0));
    session.tracks.push(short);
    let clipboard = two_clips().copy(Span::between(0, 3));

    let pasted = session.paste(Span::at(8), &clipboard).unwrap();

    assert_eq!(pasted, Span::between(8, 11));
    assert_invariant(&session);
    let second = &session.tracks[1].clips;
    assert_eq!(second.iter().map(|c| (c.at, c.len, c.source.is_some())).collect::<Vec<_>>(), vec![
        (0, 4, true),
        (4, 4, false),
        (8, 3, false)
    ]);
}

#[test]
fn reversed_spans_act_like_their_forward_twins() {
    let mut session = two_clips();
    let clipboard = session.copy(Span { start: 13, end: 8 });
    session.delete(Span { start: 13, end: 8 });
    session.silence(Span { start: 3, end: 1 });
    let pasted = session.paste(Span { start: 6, end: 4 }, &clipboard).unwrap();

    let mut expected = timeline();
    expected.drain(8..13);
    expected[1..3].fill(0.0);
    expected.splice(4..6, timeline()[8..13].iter().copied());
    assert_eq!(pasted, Span::between(4, 9));
    assert_eq!(rendered(&session), expected);
    assert_invariant(&session);
}

fn faded_clip() -> Session {
    let mut session = two_clips();
    let clip = &mut session.tracks[0].clips[0];
    clip.fade_in = Fade { len: 3, shape: FadeShape::Logarithmic, skip: 0 };
    clip.fade_out = Fade { len: 2, shape: FadeShape::SCurve, skip: 0 };
    session
}

#[test]
fn deleting_outside_the_fades_leaves_them_on_the_outer_pieces() {
    let mut session = faded_clip();
    session.delete(Span::between(4, 6));

    let clips = &session.tracks[0].clips;
    assert_eq!((clips[0].fade_in.len, clips[0].fade_out), (3, Fade::NONE));
    assert_eq!((clips[1].fade_in, clips[1].fade_out.len), (Fade::NONE, 2));
    assert_eq!((clips[2].fade_in, clips[2].fade_out), (Fade::NONE, Fade::NONE));
}

#[test]
fn copying_the_middle_of_a_faded_clip_keeps_the_part_of_each_fade_inside_it() {
    let session = faded_clip();
    let clipboard = session.copy(Span::between(2, 9));

    let first = &clipboard.tracks[0][0];
    assert_eq!(first.fade_in, Fade { len: 3, shape: FadeShape::Logarithmic, skip: 2 });
    assert_eq!(first.fade_out, Fade { len: 2, shape: FadeShape::SCurve, skip: 1 });
    assert_eq!(rendered_clipboard(&clipboard), rendered(&session)[2..9]);
}

#[test]
fn cutting_and_pasting_back_inside_fades_renders_the_same_samples() {
    let mut session = faded_clip();
    let clip = &mut session.tracks[0].clips[0];
    clip.fade_in.len = 7;
    clip.fade_out.len = 6;
    let before: Vec<u32> = rendered(&session).iter().map(|v| v.to_bits()).collect();

    let clipboard = session.cut(Span::between(3, 6));
    session.paste(Span::at(3), &clipboard).unwrap();

    let after: Vec<u32> = rendered(&session).iter().map(|v| v.to_bits()).collect();
    assert_eq!(session.tracks[0].clips.len(), 4);
    assert_eq!(after, before);
    assert_invariant(&session);
}

fn layout(session: &Session) -> Vec<(u64, u64, bool)> {
    session.tracks[0].clips.iter().map(|c| (c.at, c.len, c.source.is_some())).collect()
}

#[test]
fn overwrite_past_the_end_pads_the_gap_with_silence() {
    let mut session = two_clips();

    session.overwrite(0, Clip::whole(source([7.0; 4].into_iter()), 25));

    assert_eq!(layout(&session), vec![(0, 10, true), (10, 10, true), (20, 5, false), (25, 4, true)]);
    assert_invariant(&session);
}

#[test]
fn overwrite_inside_the_file_replaces_like_place() {
    let mut session = two_clips();

    session.overwrite(0, Clip::whole(source([7.0; 4].into_iter()), 8));

    assert_eq!(layout(&session), vec![(0, 8, true), (8, 4, true), (12, 8, true)]);
    assert_eq!(rendered(&session)[6..14], [7.0, 8.0, 7.0, 7.0, 7.0, 7.0, 103.0, 104.0]);
}

#[test]
fn overwrite_of_an_empty_clip_changes_nothing() {
    let mut session = two_clips();

    session.overwrite(0, Clip::silence(0, 40));

    assert_eq!(layout(&session), vec![(0, 10, true), (10, 10, true)]);
}

fn sine(rate: u32, frames: usize, hz: f32) -> Vec<f32> {
    (0..frames).map(|i| (i as f32 * hz * std::f32::consts::TAU / rate as f32).sin() * 0.5).collect()
}

#[test]
fn a_resampled_clipboard_renders_each_track_with_its_fades_at_the_new_rate() {
    let rate = 44_100;
    let mut clip = Clip::whole(source(sine(rate, 4_410, 441.0).into_iter()), 441);
    clip.fade_out = Fade { len: 2_205, shape: FadeShape::Linear, skip: 0 };
    let clipboard = Clipboard { rate, channels: 1, len: 6_000, tracks: vec![vec![clip], Vec::new()] };

    let resampled = clipboard.resample(48_000).unwrap();

    let len = Resampler::output_frames(44_100, 48_000, 6_000);
    assert_eq!((resampled.rate, resampled.channels, resampled.len), (48_000, 1, len));
    assert!(resampled.tracks[1].is_empty());
    let [whole] = &resampled.tracks[0][..] else { panic!("expected one clip") };
    assert_eq!((whole.at, whole.len, whole.offset), (0, len, 0));
    assert_eq!((whole.fade_in, whole.fade_out), (Fade::NONE, Fade::NONE));
    let got = rendered_clipboard(&resampled);
    let want: Vec<f32> = (0..len as usize)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            let local = t - 0.01;
            let fade = ((0.11 - t) / 0.05).clamp(0.0, 1.0);
            if (0.0..0.1).contains(&local) { (local * 441.0 * std::f32::consts::TAU).sin() * 0.5 * fade } else { 0.0 }
        })
        .collect();
    let worst = got[600..4_800].iter().zip(&want[600..4_800]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-2, "resampled clipboard differs by {worst}");
    assert!(got[5_400..].iter().all(|v| v.abs() < 1e-3));
}

#[test]
fn resampling_a_clipboard_to_its_own_rate_keeps_its_clips() {
    let clipboard = faded_clip().copy(Span::between(2, 15));

    let same = clipboard.resample(48_000).unwrap();

    assert_eq!(same.len, 13);
    assert_eq!(rendered_clipboard(&same), rendered_clipboard(&clipboard));
    assert!(Arc::ptr_eq(same.tracks[0][0].source.as_ref().unwrap(), clipboard.tracks[0][0].source.as_ref().unwrap()));
}

fn marked(markers: &[(u64, u64)]) -> Session {
    let mut session = two_clips();
    for &(at, len) in markers {
        session.add_marker(at, len);
    }
    session
}

fn spots(session: &Session) -> Vec<(u64, u64)> {
    session.markers.iter().map(|m| (m.at, m.len)).collect()
}

#[test]
fn delete_drops_point_markers_inside_and_ripples_later_ones() {
    let mut session = marked(&[(2, 0), (4, 0), (6, 0), (8, 0), (15, 0)]);

    session.delete(Span::between(4, 8));

    assert_eq!(spots(&session), [(2, 0), (4, 0), (4, 0), (11, 0)]);
    assert_eq!(session.markers.iter().map(|m| m.id).collect::<Vec<_>>(), [1, 2, 4, 5]);
}

#[test]
fn delete_trims_range_markers_and_drops_those_wholly_inside() {
    let mut session = marked(&[(0, 6), (5, 2), (6, 10), (2, 10), (4, 4)]);

    session.delete(Span::between(4, 8));

    assert_eq!(spots(&session), [(0, 4), (2, 6), (4, 8)]);
}

#[test]
fn delete_ripples_by_the_clamped_span() {
    let mut session = marked(&[(16, 0), (30, 0)]);

    session.delete(Span::between(15, 100));

    assert_eq!(spots(&session), [(25, 0)]);
}

#[test]
fn cut_moves_markers_like_delete() {
    let mut session = marked(&[(0, 0), (1, 0), (12, 3)]);

    session.cut(Span::between(0, 10));

    assert_eq!(spots(&session), [(0, 0), (2, 3)]);
}

#[test]
fn paste_pushes_markers_at_or_after_the_cursor_and_stretches_ranges_across_it() {
    let mut session = marked(&[(2, 0), (5, 0), (8, 0), (3, 4), (5, 2)]);
    let clipboard = session.copy(Span::between(0, 3));

    session.paste(Span::at(5), &clipboard).unwrap();

    assert_eq!(spots(&session), [(2, 0), (3, 7), (8, 0), (8, 2), (11, 0)]);
}

#[test]
fn pasted_audio_brings_no_markers() {
    let source = marked(&[(1, 0), (2, 3)]);
    let clipboard = source.copy(Span::between(0, 10));
    let mut session = two_clips();

    session.paste(Span::at(4), &clipboard).unwrap();

    assert!(session.markers.is_empty());
}

#[test]
fn paste_over_a_selection_removes_it_from_markers_then_inserts() {
    let mut session = marked(&[(5, 0), (12, 0)]);
    let clipboard = session.copy(Span::between(0, 2));

    session.paste(Span::between(4, 10), &clipboard).unwrap();

    assert_eq!(spots(&session), [(8, 0)]);
}

#[test]
fn silence_leaves_markers_alone() {
    let mut session = marked(&[(5, 0), (2, 10)]);

    session.silence(Span::between(4, 8));

    assert_eq!(spots(&session), [(2, 10), (5, 0)]);
}
