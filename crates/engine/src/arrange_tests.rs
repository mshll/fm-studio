use super::*;
use crate::{AudioData, FadeShape, Peaks, render_all};
use std::sync::Arc;

fn source(values: impl Iterator<Item = f32>) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![values.collect()]))))
}

fn ramp(from: u32, n: u32) -> Arc<Peaks> {
    source((from..from + n).map(|v| v as f32))
}

fn clip(source: &Arc<Peaks>, offset: u64, len: u64, at: u64) -> Clip {
    Clip { source: Some(source.clone()), offset, len, at, fade_in: Fade::NONE, fade_out: Fade::NONE, gain: 1.0, ..Clip::silence(0, 0) }
}

fn session(tracks: Vec<Vec<Clip>>) -> Session {
    let mut s = Session::empty(48_000, 1);
    for clips in tracks {
        let t = s.add_track("t");
        s.tracks[t].clips = clips;
    }
    s
}

fn layer(session: &Session, track: usize, frames: usize) -> Vec<f32> {
    let solo = Session { tracks: vec![session.tracks[track].clone()], ..session.clone() };
    let mut out = vec![0.0; frames];
    render_all(&solo, 0, &mut out, 1);
    out
}

fn bounds(session: &Session, track: usize) -> Vec<(u64, u64)> {
    session.tracks[track].clips.iter().map(|c| (c.at, c.end())).collect()
}

fn assert_invariant(session: &Session) {
    for track in &session.tracks {
        let mut at = 0;
        for c in &track.clips {
            assert!(c.at >= at, "clips must be sorted by start");
            assert!(c.len > 0, "zero-length clip kept");
            for fade in [c.fade_in, c.fade_out] {
                assert!(fade.len == 0 || fade.skip < fade.len, "fade skips its whole curve");
            }
            if let Some(source) = &c.source {
                assert!(c.offset + c.len <= source.data().frames() as u64, "clip reads past its source");
            }
            at = c.at;
        }
    }
}

#[test]
fn add_track_appends_a_neutral_track() {
    let mut s = Session::empty(48_000, 2);
    assert_eq!(s.add_track("a"), 0);
    assert_eq!(s.add_track("b"), 1);
    let t = &s.tracks[1];
    assert_eq!(t.name, "b");
    assert_eq!((t.gain, t.pan, t.mute, t.solo, t.armed), (1.0, 0.0, false, false, false));
    assert!(t.clips.is_empty());
}

#[test]
fn remove_track_drops_only_that_track() {
    let mut s = session(vec![vec![], vec![clip(&ramp(0, 4), 0, 4, 0)], vec![]]);
    s.tracks[2].name = "last".into();
    s.remove_track(1);
    s.remove_track(9);
    assert_eq!(s.tracks.len(), 2);
    assert_eq!(s.tracks[1].name, "last");
}

#[test]
fn move_across_tracks_covers_another_clip_without_cutting_it() {
    let a = ramp(1, 10);
    let b = ramp(101, 20);
    let mut s = session(vec![vec![clip(&a, 0, 10, 0)], vec![clip(&b, 0, 20, 0)]]);

    let index = s.move_clip(0, 0, 1, 5, false);

    assert_invariant(&s);
    assert_eq!(index, 1);
    assert!(s.tracks[0].clips.is_empty());
    assert_eq!(bounds(&s, 1), [(0, 20), (5, 15)]);
    let want: Vec<f32> = (101..106).chain(1..11).chain(116..121).map(|v| v as f32).collect();
    assert_eq!(layer(&s, 1, 20), want);
}

#[test]
fn moving_a_clip_away_again_restores_the_clip_under_it() {
    let a = ramp(1, 10);
    let b = ramp(101, 20);
    let mut s = session(vec![vec![clip(&b, 0, 20, 0)]]);
    s.add_clip(0, clip(&a, 0, 10, 5));

    s.move_clip(0, 1, 0, 30, true);

    assert_eq!(bounds(&s, 0), [(0, 20), (30, 40)]);
    let want: Vec<f32> = (101..121).map(|v| v as f32).collect();
    assert_eq!(layer(&s, 0, 20), want);
}

#[test]
fn a_moved_or_added_clip_goes_in_front_and_takes_the_crossfade_choice() {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![], vec![]]);
    s.add_clip(0, clip(&a, 0, 10, 0));
    s.add_clip(0, clip(&a, 0, 4, 3));
    s.add_clip(0, clip(&a, 0, 2, 3));
    assert_eq!(s.tracks[0].clips.iter().map(|c| (c.at, c.len, c.z)).collect::<Vec<_>>(), [(0, 10, 0), (3, 4, 1), (3, 2, 2)]);

    let index = s.move_clip(0, 0, 1, 7, false);
    s.add_clip(1, clip(&a, 0, 3, 0));

    assert_eq!(index, 0);
    let moved = &s.tracks[1].clips[1];
    assert_eq!((moved.at, moved.z, moved.head.crossfade, moved.tail.crossfade), (7, 0, false, false));
    assert_eq!(s.tracks[1].clips[0].z, 1);
    assert_eq!(s.add_clip(0, Clip::silence(0, 0)), None);
    assert_eq!(s.add_clip(9, clip(&a, 0, 1, 0)), None);
}

#[test]
fn restack_brings_a_clip_to_the_front_or_sends_it_to_the_back() {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![]]);
    for at in [0, 2, 4] {
        s.add_clip(0, clip(&a, 0, 6, at));
    }
    let z = |s: &Session| s.tracks[0].clips.iter().map(|c| c.z).collect::<Vec<_>>();

    assert!(s.restack(0, 0, true));
    assert_eq!(z(&s), [3, 1, 2]);
    assert!(!s.restack(0, 0, true));
    assert!(s.restack(0, 0, false));
    assert_eq!(z(&s), [0, 1, 2]);
    assert!(!s.restack(0, 3, true));
    assert!(!s.restack(2, 0, true));
}

#[test]
fn move_within_a_track_lifts_the_clip_before_placing_it() {
    let a = ramp(1, 4);
    let b = ramp(11, 4);
    let mut s = session(vec![vec![clip(&a, 0, 4, 0), clip(&b, 0, 4, 4)], vec![]]);

    let index = s.move_clip(0, 0, 0, 2, false);

    assert_invariant(&s);
    assert_eq!(index, 0);
    assert_eq!(bounds(&s, 0), [(2, 6), (4, 8)]);
    assert_eq!(layer(&s, 0, 8), [0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 13.0, 14.0]);
}

#[test]
fn move_with_a_bad_index_changes_nothing() {
    let a = ramp(1, 4);
    let mut s = session(vec![vec![clip(&a, 0, 4, 0)], vec![]]);
    assert_eq!(s.move_clip(0, 3, 1, 0, true), 3);
    assert_eq!(s.move_clip(0, 0, 7, 0, true), 0);
    assert_eq!(s.move_clip(4, 0, 1, 0, true), 0);
    assert_eq!(bounds(&s, 0), [(0, 4)]);
    assert_invariant(&s);
}

#[test]
fn trim_start_moves_at_and_offset_together() {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![clip(&a, 2, 6, 10)]]);

    s.trim_clip(0, 0, Edge::Start, 13);

    assert_invariant(&s);
    let c = &s.tracks[0].clips[0];
    assert_eq!((c.at, c.offset, c.len), (13, 5, 3));
    assert_eq!(&layer(&s, 0, 16)[13..], [6.0, 7.0, 8.0]);
}

#[test]
fn trim_start_stops_at_the_source_start() {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![clip(&a, 2, 6, 10)]]);
    s.trim_clip(0, 0, Edge::Start, 0);
    assert_invariant(&s);
    let c = &s.tracks[0].clips[0];
    assert_eq!((c.at, c.offset, c.len), (8, 0, 8));
}

#[test]
fn trim_start_runs_under_the_previous_clip_and_keeps_the_order_sorted() {
    let a = ramp(1, 20);
    let mut s = session(vec![vec![clip(&a, 0, 3, 2), clip(&a, 10, 4, 6)]]);

    assert_eq!(s.trim_clip(0, 1, Edge::Start, 1), 0);

    assert_invariant(&s);
    let c = &s.tracks[0].clips[0];
    assert_eq!((c.at, c.offset, c.len), (1, 5, 9));
}

#[test]
fn trim_start_keeps_at_least_one_frame() {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![clip(&a, 0, 5, 0)]]);
    s.trim_clip(0, 0, Edge::Start, 50);
    assert_invariant(&s);
    let c = &s.tracks[0].clips[0];
    assert_eq!((c.at, c.offset, c.len), (4, 4, 1));
}

#[test]
fn trim_end_stops_at_the_source_end() {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![clip(&a, 3, 2, 20)]]);
    s.trim_clip(0, 0, Edge::End, 100);
    assert_invariant(&s);
    let c = &s.tracks[0].clips[0];
    assert_eq!((c.at, c.offset, c.len), (20, 3, 7));
}

#[test]
fn trim_end_runs_over_the_next_clip_and_keeps_one_frame() {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![clip(&a, 0, 2, 0), clip(&a, 0, 2, 5)]]);
    s.trim_clip(0, 0, Edge::End, 9);
    assert_eq!(bounds(&s, 0), [(0, 9), (5, 7)]);
    s.trim_clip(0, 0, Edge::End, 0);
    assert_eq!(bounds(&s, 0), [(0, 1), (5, 7)]);
    assert_invariant(&s);
}

#[test]
fn trim_silence_has_no_source_bounds() {
    let a = ramp(1, 4);
    let mut s = session(vec![vec![Clip::silence(2, 3), clip(&a, 0, 4, 40)]]);
    s.trim_clip(0, 0, Edge::Start, 0);
    s.trim_clip(0, 0, Edge::End, 1_000);
    assert_eq!(bounds(&s, 0), [(0, 1_000), (40, 44)]);
    assert_invariant(&s);
}

#[test]
fn trim_drops_the_moved_edge_fade_but_keeps_its_shape_and_the_other_fade() {
    let a = ramp(1, 20);
    let mut c = clip(&a, 0, 10, 0);
    c.fade_in = Fade { len: 6, shape: FadeShape::SCurve, skip: 0 };
    c.fade_out = Fade { len: 8, shape: FadeShape::Logarithmic, skip: 0 };
    let mut s = session(vec![vec![c]]);

    s.trim_clip(0, 0, Edge::End, 4);

    let c = &s.tracks[0].clips[0];
    assert_eq!(c.fade_out, Fade { len: 0, shape: FadeShape::Logarithmic, skip: 0 });
    assert_eq!(c.fade_in, Fade { len: 6, shape: FadeShape::SCurve, skip: 0 });
    assert_invariant(&s);
}

#[test]
fn trim_that_cannot_move_keeps_both_fades() {
    let a = ramp(1, 10);
    let mut c = clip(&a, 0, 10, 0);
    c.fade_in = Fade { len: 3, shape: FadeShape::Linear, skip: 0 };
    c.fade_out = Fade { len: 3, shape: FadeShape::Linear, skip: 0 };
    let mut s = session(vec![vec![c]]);
    s.trim_clip(0, 0, Edge::Start, 0);
    s.trim_clip(0, 0, Edge::End, 50);
    let c = &s.tracks[0].clips[0];
    assert_eq!((c.fade_in.len, c.fade_out.len), (3, 3));
    assert_invariant(&s);
}

#[test]
fn split_inside_a_fade_in_carries_the_rest_of_the_curve_to_the_right_piece() {
    let a = source(std::iter::repeat_n(1.0, 10));
    let mut c = clip(&a, 0, 10, 0);
    c.fade_in = Fade { len: 4, shape: FadeShape::Linear, skip: 0 };
    c.fade_out = Fade { len: 2, shape: FadeShape::Linear, skip: 0 };
    let mut s = session(vec![vec![c]]);

    s.split_at(2, Some((0, 0)));

    assert_invariant(&s);
    assert_eq!(bounds(&s, 0), [(0, 2), (2, 10)]);
    let [left, right] = &s.tracks[0].clips[..] else { panic!("expected two pieces") };
    assert_eq!((left.fade_in, left.fade_out), (Fade { len: 4, shape: FadeShape::Linear, skip: 0 }, Fade::NONE));
    assert_eq!(right.fade_in, Fade { len: 4, shape: FadeShape::Linear, skip: 2 });
    assert_eq!(right.fade_out, Fade { len: 2, shape: FadeShape::Linear, skip: 0 });
    assert_eq!((right.offset, right.len), (2, 8));
}

fn faded(fade_in: u64, fade_out: u64) -> Session {
    let a = source((0..20).map(|v| 1.0 + (v as f32 * 0.37).sin()));
    let mut c = clip(&a, 2, 16, 3);
    c.fade_in = Fade { len: fade_in, shape: FadeShape::SCurve, skip: 0 };
    c.fade_out = Fade { len: fade_out, shape: FadeShape::Logarithmic, skip: 0 };
    session(vec![vec![c]])
}

fn bits(session: &Session) -> Vec<u32> {
    layer(session, 0, 22).iter().map(|v| v.to_bits()).collect()
}

#[test]
fn splitting_never_changes_the_rendered_audio() {
    let cases: [(u64, u64, &[u64]); 5] = [(8, 0, &[5]), (0, 9, &[15]), (0, 9, &[17]), (12, 12, &[11]), (12, 12, &[6, 9, 14, 16])];
    for (fade_in, fade_out, frames) in cases {
        let mut s = faded(fade_in, fade_out);
        let before = bits(&s);
        for &frame in frames {
            s.split_at(frame, None);
        }
        assert_eq!(s.tracks[0].clips.len(), frames.len() + 1);
        assert_invariant(&s);
        assert_eq!(bits(&s), before, "fades {fade_in}/{fade_out} split at {frames:?}");
    }
}

#[test]
fn split_without_a_target_splits_every_track_under_the_frame() {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![clip(&a, 0, 10, 0)], vec![clip(&a, 0, 4, 6)], vec![clip(&a, 0, 3, 0)]]);
    let before: Vec<Vec<f32>> = (0..3).map(|t| layer(&s, t, 10)).collect();

    s.split_at(7, None);

    assert_invariant(&s);
    assert_eq!(bounds(&s, 0), [(0, 7), (7, 10)]);
    assert_eq!(bounds(&s, 1), [(6, 7), (7, 10)]);
    assert_eq!(bounds(&s, 2), [(0, 3)]);
    let after: Vec<Vec<f32>> = (0..3).map(|t| layer(&s, t, 10)).collect();
    assert_eq!(after, before);
}

#[test]
fn split_without_a_target_also_splits_a_clip_behind_another() {
    let a = ramp(1, 10);
    let b = ramp(101, 10);
    let mut s = session(vec![vec![]]);
    s.add_clip(0, clip(&a, 0, 10, 0));
    s.add_clip(0, clip(&b, 0, 4, 3));
    let before = layer(&s, 0, 10);

    s.split_at(5, None);

    assert_invariant(&s);
    assert_eq!(bounds(&s, 0), [(0, 5), (3, 5), (5, 7), (5, 10)]);
    assert_eq!(s.tracks[0].clips.iter().map(|c| c.z).collect::<Vec<_>>(), [0, 1, 1, 0]);
    assert_eq!(layer(&s, 0, 10), before);
}

#[test]
fn split_on_a_clip_edge_does_nothing() {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![clip(&a, 0, 4, 0), clip(&a, 4, 4, 4)]]);
    s.split_at(4, None);
    s.split_at(0, Some((0, 0)));
    s.split_at(8, Some((0, 1)));
    s.split_at(2, Some((0, 1)));
    assert_eq!(bounds(&s, 0), [(0, 4), (4, 8)]);
    assert_invariant(&s);
}

#[test]
fn set_fade_sets_each_edge_and_clamps_to_the_clip() {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![clip(&a, 0, 6, 0)]]);
    s.set_fade(0, 0, Edge::Start, Fade { len: 4, shape: FadeShape::SCurve, skip: 0 });
    s.set_fade(0, 0, Edge::End, Fade { len: 50, shape: FadeShape::Logarithmic, skip: 0 });
    s.set_fade(0, 5, Edge::End, Fade { len: 1, shape: FadeShape::Linear, skip: 0 });
    let c = &s.tracks[0].clips[0];
    assert_eq!(c.fade_in, Fade { len: 4, shape: FadeShape::SCurve, skip: 0 });
    assert_eq!(c.fade_out, Fade { len: 6, shape: FadeShape::Logarithmic, skip: 0 });
    assert_invariant(&s);
}

fn crossfaded() -> Session {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![]]);
    s.add_clip(0, clip(&a, 0, 10, 0));
    s.add_clip(0, clip(&a, 0, 10, 6));
    s
}

fn shapes(s: &Session) -> (FadeShape, FadeShape) {
    (s.tracks[0].clips[0].fade_out.shape, s.tracks[0].clips[1].fade_in.shape)
}

#[test]
fn a_symmetric_crossfade_shapes_both_curves_from_either_side() {
    let mut s = crossfaded();
    s.set_asymmetric(0, 1, Edge::Start, false);

    s.set_fade_shape(0, 0, Edge::End, FadeShape::SCurve);
    assert_eq!(shapes(&s), (FadeShape::SCurve, FadeShape::SCurve));
    s.set_fade_shape(0, 1, Edge::Start, FadeShape::Logarithmic);
    assert_eq!(shapes(&s), (FadeShape::Logarithmic, FadeShape::Logarithmic));
    s.set_fade_shape(0, 1, Edge::End, FadeShape::SCurve);
    assert_eq!((shapes(&s), s.tracks[0].clips[1].fade_out.shape), ((FadeShape::Logarithmic, FadeShape::Logarithmic), FadeShape::SCurve));
}

#[test]
fn a_crossfade_starts_asymmetric_and_its_symmetry_lives_on_the_front_clips_facing_edge() {
    let mut s = crossfaded();
    assert!(s.tracks[0].crossfades()[0].asymmetric);

    s.set_fade_shape(0, 0, Edge::End, FadeShape::SCurve);
    assert_eq!(shapes(&s), (FadeShape::SCurve, FadeShape::Linear));
    s.set_asymmetric(0, 0, Edge::End, false);
    assert!(!s.tracks[0].clips[1].head.asymmetric);
    assert_eq!(shapes(&s), (FadeShape::Linear, FadeShape::Linear));
    s.set_fade_shape(0, 1, Edge::Start, FadeShape::Logarithmic);
    assert_eq!(shapes(&s), (FadeShape::Logarithmic, FadeShape::Logarithmic));
}

#[test]
fn shaping_an_edge_without_a_crossfade_changes_only_that_edge() {
    let a = ramp(1, 10);
    let mut s = session(vec![vec![clip(&a, 0, 4, 0), clip(&a, 0, 4, 4)]]);

    s.set_fade_shape(0, 0, Edge::End, FadeShape::SCurve);
    s.set_asymmetric(0, 0, Edge::End, false);

    assert_eq!(shapes(&s), (FadeShape::SCurve, FadeShape::Linear));
    assert!(s.tracks[0].clips[1].head.asymmetric);
}

#[test]
fn nudging_a_clip_keeps_its_stacking_and_crossfades_and_nudging_back_restores_the_render() {
    let mut s = Session::empty(48_000, 1);
    let t = s.add_track("t");
    s.add_clip(t, Clip::whole(ramp(1, 100), 0));
    s.add_clip(t, Clip::whole(ramp(200, 100), 80));
    s.add_clip(t, Clip::whole(ramp(400, 100), 150));
    s.tracks[t].clips[2].tail.asymmetric = false;
    s.split_at(120, Some((t, 1)));
    s.restack(t, 0, true);
    let before = s.tracks[t].clone();
    let render = |s: &Session| {
        let mut out = vec![0.0; 260];
        render_all(s, 0, &mut out, 1);
        out.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    };
    let want = render(&s);

    for piece in 0..before.clips.len() {
        let mut nudged = s.clone();
        let c = nudged.tracks[t].clips[piece].clone();
        let right = nudged.nudge_clip(t, piece, c.at + 40);
        assert_eq!(
            (nudged.tracks[t].clips[right].z, nudged.tracks[t].clips[right].head, nudged.tracks[t].clips[right].tail),
            (c.z, c.head, c.tail)
        );
        let back = nudged.nudge_clip(t, right, c.at);
        assert_eq!(back, piece);
        assert_eq!(render(&nudged), want, "piece {piece}");
    }
}
