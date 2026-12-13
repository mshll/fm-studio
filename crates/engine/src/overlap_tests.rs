use super::*;
use crate::{AudioData, FadeShape, Join, Peaks, Session, render_all};
use std::f32::consts::FRAC_PI_2;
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

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

fn assert_near(got: &[f32], want: &[f32]) {
    assert_eq!(got.len(), want.len());
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() <= 1e-6, "frame {i}: got {g}, want {w}");
    }
}

fn shapes(s: &mut Session, shape: FadeShape, asymmetric: bool) {
    for c in &mut s.tracks[0].clips {
        c.fade_in.shape = shape;
        c.fade_out.shape = shape;
        c.head.asymmetric = asymmetric;
        c.tail.asymmetric = asymmetric;
    }
}

#[test]
fn a_partial_overlap_crossfades_the_earlier_clip_out_and_the_later_in() {
    let s = layered(&[(1.0, 0, 10), (2.0, 6, 10)]);

    let span = Span { start: 6, end: 10 };
    assert_eq!(s.tracks[0].crossfades(), [Crossfade { out: 0, into: 1, front: 1, span, asymmetric: true }]);
    let mut want = vec![1.0; 6];
    let side = |k, rising| crossfade_gain(FadeShape::SCurve, k, 4, rising) as f32;
    want.extend((0..4).map(|k| side(k, false) + 2.0 * side(k, true)));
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

    assert_eq!(s.tracks[0].fades(1), Some((Fade { len: 4, shape: FadeShape::SCurve, skip: 0 }, Fade::CLIP)));
    s.move_clip(0, 1, 0, 20, true);
    assert_eq!(s.tracks[0].fades(1), Some((Fade { len: 8, shape: FadeShape::SCurve, skip: 0 }, Fade::CLIP)));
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
fn without_a_crossfade_the_front_clip_covers_the_overlap_and_its_facing_edge_decides() {
    let mut s = layered(&[(1.0, 0, 10), (2.0, 6, 10)]);
    s.tracks[0].clips[1].head.crossfade = false;
    assert_eq!(rendered(&s, 16), [vec![1.0; 6], vec![2.0; 10]].concat());

    s.tracks[0].clips[0].tail.crossfade = false;
    s.restack(0, 0, true);
    assert_eq!(rendered(&s, 16), [vec![1.0; 10], vec![2.0; 6]].concat());

    s.tracks[0].clips[0].tail.crossfade = true;
    assert_eq!(s.tracks[0].crossfades().len(), 1);
}

#[test]
fn a_front_clip_can_crossfade_one_neighbour_and_cover_the_other() {
    let mut s = layered(&[(1.0, 0, 10), (1.0, 20, 10), (2.0, 6, 18)]);
    s.tracks[0].clips[1].tail.crossfade = false;

    assert_eq!(s.tracks[0].crossfades().iter().map(|x| (x.out, x.into)).collect::<Vec<_>>(), [(0, 1)]);
    let out = rendered(&s, 30);
    assert!(out[6] < 2.0 && out[6] > 1.0);
    assert_eq!(&out[10..24], [2.0; 14]);
    assert_eq!(&out[24..], [1.0; 6]);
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
fn a_third_clip_reaching_into_a_crossfade_keeps_every_stack_at_the_level_of_equal_clips() {
    for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        let spans = [(0, 100), (50, 150), (80, 180)];
        let mut s = Session::empty(48_000, 1);
        let t = s.add_track("t");
        for i in order {
            let (at, end) = spans[i];
            s.add_clip(t, Clip::whole(steady(1.0, end - at), at as u64));
        }
        for asymmetric in [false, true] {
            for shape in [FadeShape::Linear, FadeShape::SCurve] {
                shapes(&mut s, shape, asymmetric);
                assert_near(&rendered(&s, 180), &[1.0; 180]);
            }
        }
    }
}

#[test]
fn a_symmetric_crossfade_sums_to_one_whatever_its_shape() {
    for shape in [FadeShape::Linear, FadeShape::Logarithmic, FadeShape::SCurve] {
        let mut s = layered(&[(1.0, 0, 100), (1.0, 40, 100)]);
        shapes(&mut s, shape, false);
        assert_near(&rendered(&s, 140), &[1.0; 140]);
    }
}

#[test]
fn a_one_or_two_frame_crossfade_keeps_the_level() {
    for overlap in [1, 2] {
        for asymmetric in [false, true] {
            let mut s = layered(&[(1.0, 0, 10), (1.0, 10 - overlap, 10)]);
            shapes(&mut s, FadeShape::Linear, asymmetric);
            assert_eq!(s.tracks[0].crossfades()[0].span.len(), overlap);
            assert_near(&rendered(&s, (20 - overlap) as usize), &vec![1.0; (20 - overlap) as usize]);
        }
    }
}

#[test]
fn a_clip_can_crossfade_at_both_ends() {
    let s = layered(&[(1.0, 0, 6), (1.0, 4, 6), (1.0, 7, 6)]);

    assert_eq!(s.tracks[0].crossfades().len(), 2);
    assert_eq!(s.tracks[0].fades(1).map(|(a, b)| (a.len, b.len)), Some((2, 3)));
}

fn crossing() -> Session {
    let mut s = Session::empty(48_000, 1);
    let t = s.add_track("t");
    let ramp = |from: f32| {
        let values: Vec<f32> = (0..100).map(|i| from + i as f32 / 100.0).collect();
        Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![values]))))
    };
    s.add_clip(t, Clip::whole(ramp(1.0), 0));
    s.add_clip(t, Clip::whole(ramp(-2.0), 60));
    s.add_clip(t, Clip::whole(ramp(3.0), 300));
    s
}

#[test]
fn a_split_anywhere_in_a_crossfade_leaves_the_render_bit_identical() {
    let whole = bits(&rendered(&crossing(), 400));
    let cases: [(&str, Option<(usize, usize)>); 3] =
        [("split all", None), ("split the earlier clip", Some((0, 0))), ("split the later clip", Some((0, 1)))];
    for (name, only) in cases {
        for frame in [30, 60, 61, 80, 99, 100, 130] {
            let mut s = crossing();
            s.split_at(frame, only);
            assert_eq!(bits(&rendered(&s, 400)), whole, "{name} at {frame}");
        }
    }
}

#[test]
fn a_split_crossfade_stays_after_an_unrelated_edit() {
    let mut whole = crossing();
    whole.move_clip(0, 2, 0, 250, true);
    let mut split = crossing();
    split.split_at(80, None);
    let far = split.tracks[0].clips.iter().position(|c| c.at == 300).expect("far clip");
    split.move_clip(0, far, 0, 250, true);

    assert_eq!(bits(&rendered(&split, 400)), bits(&rendered(&whole, 400)));
}

fn lcg(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    *seed >> 33
}

fn chain(seed: u64, values: &dyn Fn(usize) -> f32) -> (Session, u64, u64) {
    let mut seed = seed;
    let n = 3 + (lcg(&mut seed) % 4) as usize;
    let grid = 64;
    let (mut starts, mut ends) = (vec![0u64], vec![grid * (2 + lcg(&mut seed) % 4)]);
    for i in 1..n {
        let start = starts[i - 1] + grid * (1 + lcg(&mut seed) % 3);
        let start = start.min(ends[i - 1] - grid);
        let end = (ends[i - 1] + grid * (1 + lcg(&mut seed) % 3)).max(start + 2 * grid);
        starts.push(start.max(starts[i - 1] + grid));
        ends.push(end);
    }
    let mut order: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        order.swap(i, (lcg(&mut seed) as usize) % (i + 1));
    }
    let shape = if lcg(&mut seed).is_multiple_of(2) { FadeShape::Linear } else { FadeShape::SCurve };
    let asymmetric = lcg(&mut seed).is_multiple_of(2);
    let mut s = Session::empty(48_000, 1);
    let t = s.add_track("t");
    for i in order {
        let mut clip = Clip::whole(steady(values(i), (ends[i] - starts[i]) as usize), starts[i]);
        clip.fade_in.shape = shape;
        clip.fade_out.shape = shape;
        clip.head = Join { crossfade: true, asymmetric };
        clip.tail = Join { crossfade: true, asymmetric };
        s.add_clip(t, clip);
    }
    (s, starts[0], ends[n - 1])
}

#[test]
fn crossfaded_stacks_change_each_clips_gain_no_faster_than_its_fades_and_keep_equal_clips_level() {
    for seed in 0..200 {
        let (level, from, to) = chain(seed, &|_| 0.5);
        let n = level.tracks[0].clips.len();
        assert_near(&rendered(&level, to as usize)[from as usize..], &vec![0.5; (to - from) as usize]);
        let slope = 2.0 * n as f32 * FRAC_PI_2 / 65.0;
        for k in 0..n {
            let (alone, ..) = chain(seed, &|i| if i == k { 1.0 } else { 0.0 });
            let gain = rendered(&alone, to as usize);
            for t in from as usize..to as usize - 1 {
                let step = (gain[t + 1] - gain[t]).abs();
                assert!(step <= slope, "seed {seed}, clip {k}, frame {t}: gain jumps {} -> {}", gain[t], gain[t + 1]);
            }
        }
    }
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
        for edge in Edge::BOTH {
            *clip.join_mut(edge) = Join { crossfade: !lcg(&mut seed).is_multiple_of(4), asymmetric: lcg(&mut seed).is_multiple_of(2) };
            *clip.fade_mut(edge) = Fade { len: lcg(&mut seed) % 60, shape: shapes[(lcg(&mut seed) % 3) as usize], skip: 0 };
        }
        s.add_clip(t, clip);
        if lcg(&mut seed).is_multiple_of(3) {
            let clip = (lcg(&mut seed) as usize) % s.tracks[t].clips.len();
            s.restack(t, clip, lcg(&mut seed).is_multiple_of(2));
        }
    }
    s
}

#[test]
fn layered_clips_render_bit_identically_in_any_block_size_and_after_any_split() {
    for seed in [3, 17, 99, 2_024, 77_777] {
        let s = shuffled(seed);
        let frames = s.frames() + 10;
        let want = bits(&rendered(&s, frames as usize));
        for block in [1, 7, 64, 256, 513] {
            let mut out = vec![0.0; frames as usize];
            for (k, chunk) in out.chunks_mut(block).enumerate() {
                render_all(&s, (k * block) as u64, chunk, 1);
            }
            assert_eq!(bits(&out), want, "seed {seed}, block {block}");
        }
        let mut cut = seed;
        let mut split = s.clone();
        for _ in 0..6 {
            let clips = split.tracks[0].clips.len();
            let only = (!lcg(&mut cut).is_multiple_of(3)).then(|| (0, (lcg(&mut cut) as usize) % clips));
            split.split_at(lcg(&mut cut) % frames, only);
        }
        assert!(split.tracks[0].clips.len() > s.tracks[0].clips.len());
        assert_eq!(bits(&rendered(&split, frames as usize)), want, "seed {seed} after splits");
    }
}
