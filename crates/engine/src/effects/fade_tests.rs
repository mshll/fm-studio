use super::*;
use crate::{AudioData, Peaks, Session, Span, apply, render_all};
use std::sync::Arc;

fn constant(frames: usize) -> Session {
    let data = AudioData::from_vecs(48_000, vec![vec![1.0; frames], vec![1.0; frames]]);
    Session::single(Arc::new(Peaks::build(Arc::new(data))), "a")
}

fn ramp(frames: usize) -> Session {
    let left: Vec<f32> = (0..frames).map(|i| ((i * 7919) % 2003) as f32 / 2003.0 - 0.5).collect();
    let right: Vec<f32> = (0..frames).map(|i| ((i * 104_729) % 997) as f32 / 997.0 - 0.5).collect();
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![left, right])))), "a")
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize * session.channels];
    render_all(session, 0, &mut out, session.channels);
    out
}

fn pinned(shape: FadeShape, x: f64) -> f64 {
    match shape {
        FadeShape::Linear => x,
        FadeShape::Logarithmic => (1.0 + 9.0 * x).log10(),
        FadeShape::SCurve => (1.0 - (std::f64::consts::PI * x).cos()) / 2.0,
    }
}

const SHAPES: [FadeShape; 3] = [FadeShape::Linear, FadeShape::Logarithmic, FadeShape::SCurve];

fn check(out: &[f32], start: usize, n: usize, gain: impl Fn(f64) -> f64) {
    for i in [0, n / 2, n - 1] {
        let x = i as f64 / (n - 1) as f64;
        for c in 0..2 {
            let got = f64::from(out[(start + i) * 2 + c]);
            assert!((got - gain(x)).abs() < 1e-6, "frame {i} channel {c}: {got} vs {}", gain(x));
        }
    }
}

#[test]
fn fade_in_follows_the_pinned_curve_over_the_range() {
    let session = constant(20_000);
    for shape in SHAPES {
        let (faded, _) = apply(&session, Span::between(5_000, 15_001), &mut FadeIn::new(shape)).unwrap();

        check(&rendered(&faded), 5_000, 10_001, |x| pinned(shape, x));
    }
}

#[test]
fn fade_out_follows_the_mirrored_curve_over_the_range() {
    let session = constant(20_000);
    for shape in SHAPES {
        let (faded, _) = apply(&session, Span::between(5_000, 15_001), &mut FadeOut::new(shape)).unwrap();

        check(&rendered(&faded), 5_000, 10_001, |x| pinned(shape, 1.0 - x));
    }
}

#[test]
fn fade_in_reaches_the_pinned_midpoints() {
    let session = constant(1_001);
    let want = [0.5, 0.740_363, 0.5];
    for (shape, mid) in SHAPES.into_iter().zip(want) {
        let (faded, _) = apply(&session, Span::at(0), &mut FadeIn::new(shape)).unwrap();

        assert!((rendered(&faded)[1_000] - mid).abs() < 1e-6, "{shape:?}");
    }
}

#[test]
fn a_fade_leaves_samples_outside_the_selection_untouched() {
    let session = ramp(10_000);
    let before = rendered(&session);

    for mut effect in [Box::new(FadeIn::new(FadeShape::SCurve)) as Box<dyn Effect>, Box::new(FadeOut::default())] {
        let (faded, _) = apply(&session, Span::between(3_000, 7_000), effect.as_mut()).unwrap();
        let after = rendered(&faded);

        assert_eq!(bits(&after[..6_000]), bits(&before[..6_000]));
        assert_eq!(bits(&after[14_000..]), bits(&before[14_000..]));
        assert_ne!(bits(&after[6_000..14_000]), bits(&before[6_000..14_000]));
    }
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

#[test]
fn a_fade_preview_follows_the_applied_fade() {
    let session = constant(30_000);
    let span = Span::between(5_000, 25_000);
    for mut effect in [Box::new(FadeIn::new(FadeShape::Linear)) as Box<dyn Effect>, Box::new(FadeOut::new(FadeShape::Linear))] {
        let (applied, _) = apply(&session, span, effect.as_mut()).unwrap();
        let preview = crate::effects::preview(&session, span, effect.as_mut(), 10_000).unwrap();

        let (applied, preview) = (rendered(&applied), rendered(&preview));
        assert_eq!(preview.len(), 20_000);
        for i in [0, 5_000, 9_999] {
            assert_eq!(preview[i * 2], applied[(5_000 + i) * 2], "frame {i}");
        }
    }
}
