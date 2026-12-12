use super::*;
use crate::session::fade_gain;
use crate::{AudioData, FadeShape, Peaks, Session, fade_in_gain, fade_out_gain, render_all};
use std::sync::Arc;

fn steady(value: f32, frames: usize) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![value; frames]]))))
}

fn layered(clips: &[(f32, u64, u64)]) -> Session {
    let mut s = Session::empty(48_000, 1);
    let t = s.add_track("t");
    for &(value, at, len) in clips {
        s.add_clip(t, Clip::whole(steady(value, len as usize), at));
    }
    s
}

fn rendered(s: &Session, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; frames];
    render_all(s, 0, &mut out, 1);
    out
}

fn assert_near(got: &[f32], want: &[f32]) {
    assert_eq!(got.len(), want.len());
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() <= 1e-6, "frame {i}: got {g}, want {w}");
    }
}

#[test]
fn a_partial_overlap_crossfades_the_earlier_clip_out_and_the_later_in() {
    let s = layered(&[(1.0, 0, 10), (2.0, 6, 10)]);

    assert_eq!(s.tracks[0].crossfades(), [Crossfade { out: 0, into: 1, span: Span { start: 6, end: 10 } }]);
    let mut want = vec![1.0; 6];
    want.extend((0..4).map(|k| fade_out_gain(FadeShape::Linear, k, 4) + 2.0 * fade_in_gain(FadeShape::Linear, k, 4)));
    want.extend([2.0; 6]);
    assert_near(&rendered(&s, 16), &want);
}

#[test]
fn the_crossfade_follows_the_overlap_and_goes_when_the_clips_part() {
    let mut s = layered(&[(1.0, 0, 10), (2.0, 6, 10)]);

    s.trim_clip(0, 0, Edge::End, 8);
    assert_eq!(s.tracks[0].crossfades()[0].span, Span { start: 6, end: 8 });
    assert_eq!(s.tracks[0].fades(1).map(|f| f.0.len), Some(2));

    s.move_clip(0, 1, 0, 8, true);
    assert_eq!(s.tracks[0].crossfades(), []);
    assert_eq!(rendered(&s, 18), [vec![1.0; 8], vec![2.0; 10]].concat());
}

#[test]
fn an_own_fade_under_a_crossfade_returns_when_the_clips_part() {
    let mut s = layered(&[(1.0, 0, 10), (2.0, 6, 10)]);
    s.tracks[0].clips[1].fade_in = Fade { len: 8, shape: FadeShape::SCurve, skip: 0 };

    assert_eq!(s.tracks[0].fades(1), Some((Fade { len: 4, shape: FadeShape::SCurve, skip: 0 }, Fade::NONE)));
    s.move_clip(0, 1, 0, 20, true);
    assert_eq!(s.tracks[0].fades(1), Some((Fade { len: 8, shape: FadeShape::SCurve, skip: 0 }, Fade::NONE)));
}

#[test]
fn a_clip_inside_another_is_heard_alone_when_in_front_and_silent_behind() {
    let mut s = layered(&[(1.0, 0, 10), (5.0, 3, 3)]);
    assert_eq!(s.tracks[0].crossfades(), []);
    assert_eq!(rendered(&s, 10), [1.0, 1.0, 1.0, 5.0, 5.0, 5.0, 1.0, 1.0, 1.0, 1.0]);

    s.restack(0, 1, false);
    assert_eq!(rendered(&s, 10), [1.0; 10]);
}

#[test]
fn without_a_crossfade_the_front_clip_covers_the_overlap_and_the_front_clip_decides() {
    let mut s = layered(&[(1.0, 0, 10), (2.0, 6, 10)]);
    s.tracks[0].clips[1].crossfade = false;
    assert_eq!(rendered(&s, 16), [vec![1.0; 6], vec![2.0; 10]].concat());

    s.tracks[0].clips[0].crossfade = false;
    s.restack(0, 0, true);
    assert_eq!(rendered(&s, 16), [vec![1.0; 10], vec![2.0; 6]].concat());

    s.tracks[0].clips[0].crossfade = true;
    assert_eq!(s.tracks[0].crossfades().len(), 1);
}

#[test]
fn clips_that_share_a_start_or_an_end_never_crossfade() {
    let start = layered(&[(1.0, 0, 10), (2.0, 0, 6)]);
    let end = layered(&[(1.0, 0, 10), (2.0, 4, 6)]);

    assert_eq!((start.tracks[0].crossfades(), end.tracks[0].crossfades()), (vec![], vec![]));
    assert_eq!(rendered(&start, 10), [vec![2.0; 6], vec![1.0; 4]].concat());
    assert_eq!(rendered(&end, 10), [vec![1.0; 4], vec![2.0; 6]].concat());
}

#[test]
fn with_three_clips_over_one_frame_only_the_front_two_are_heard() {
    let s = layered(&[(1.0, 0, 10), (2.0, 5, 10), (4.0, 8, 12)]);

    assert_eq!(s.tracks[0].crossfades(), [Crossfade { out: 1, into: 2, span: Span { start: 8, end: 15 } }]);
    let out = rendered(&s, 20);
    assert_eq!(&out[..8], [1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0]);
    let fade = |k| 2.0 * fade_out_gain(FadeShape::Linear, k, 7) + 4.0 * fade_in_gain(FadeShape::Linear, k, 7);
    assert_near(&out[8..15], &(0..7).map(fade).collect::<Vec<_>>());
    assert_eq!(&out[15..], [4.0; 5]);
}

#[test]
fn a_clip_can_crossfade_at_both_ends() {
    let s = layered(&[(1.0, 0, 6), (1.0, 4, 6), (1.0, 7, 6)]);

    assert_eq!(s.tracks[0].crossfades().len(), 2);
    assert_eq!(s.tracks[0].fades(1).map(|(a, b)| (a.len, b.len)), Some((2, 3)));
}

fn lcg(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    *seed >> 33
}

fn shuffled(seed: u64) -> Session {
    let mut seed = seed;
    let mut s = Session::empty(48_000, 1);
    let t = s.add_track("t");
    let shapes = [FadeShape::Linear, FadeShape::Logarithmic, FadeShape::SCurve];
    for _ in 0..14 {
        let len = 20 + lcg(&mut seed) % 400;
        let values: Vec<f32> = (0..len + 50).map(|_| (lcg(&mut seed) % 2_000) as f32 / 1_000.0 - 1.0).collect();
        let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![values]))));
        let mut clip = Clip::whole(source, lcg(&mut seed) % 1_500);
        clip.offset = lcg(&mut seed) % 50;
        clip.len = len;
        clip.gain = 0.5 + (lcg(&mut seed) % 100) as f32 / 100.0;
        clip.crossfade = !lcg(&mut seed).is_multiple_of(4);
        clip.fade_in = Fade { len: lcg(&mut seed) % 60, shape: shapes[(lcg(&mut seed) % 3) as usize], skip: 0 };
        clip.fade_out = Fade { len: lcg(&mut seed) % 60, shape: shapes[(lcg(&mut seed) % 3) as usize], skip: 0 };
        s.add_clip(t, clip);
        if lcg(&mut seed).is_multiple_of(3) {
            let clip = (lcg(&mut seed) as usize) % s.tracks[t].clips.len();
            s.restack(t, clip, lcg(&mut seed).is_multiple_of(2));
        }
    }
    s
}

fn brute(s: &Session, frames: u64) -> Vec<f32> {
    let track = &s.tracks[0];
    let clips = &track.clips;
    (0..frames)
        .map(|t| {
            let mut covering: Vec<usize> = (0..clips.len()).filter(|&i| clips[i].at <= t && t < clips[i].end()).collect();
            covering.sort_by_key(|&i| std::cmp::Reverse((clips[i].z, i)));
            let mut heard = covering.iter().copied().take(1).collect::<Vec<_>>();
            if let [top, below, ..] = covering[..]
                && (track.partner(top, Edge::Start) == Some(below) || track.partner(top, Edge::End) == Some(below))
            {
                heard.push(below);
            }
            heard.into_iter().fold(0.0, |sum, i| {
                let c = &clips[i];
                let (fade_in, fade_out) = track.fades(i).unwrap();
                let source = c.source.as_ref().unwrap();
                let sample = source.data().channels[0][(c.offset + t - c.at) as usize];
                sum + sample * (fade_gain(fade_in, fade_out, c.len, t - c.at) * c.gain) * 1.0
            })
        })
        .collect()
}

#[test]
fn rendering_layered_clips_matches_a_per_frame_reference_in_any_block_size() {
    for seed in [3, 17, 99, 2_024] {
        let s = shuffled(seed);
        let frames = s.frames() + 10;
        let want: Vec<u32> = brute(&s, frames).iter().map(|v| v.to_bits()).collect();
        for block in [1, 7, 64, 256, 513, frames as usize] {
            let mut out = vec![0.0; frames as usize];
            for (k, chunk) in out.chunks_mut(block).enumerate() {
                render_all(&s, (k * block) as u64, chunk, 1);
            }
            assert_eq!(out.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), want, "seed {seed}, block {block}");
        }
    }
}
