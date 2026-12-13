use super::*;

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn linear_fades_run_from_silence_to_full_and_back() {
    assert_eq!(fade_in_gain(FadeShape::Linear, 0, 5), 0.0);
    assert_eq!(fade_in_gain(FadeShape::Linear, 2, 5), 0.5);
    assert_eq!(fade_in_gain(FadeShape::Linear, 4, 5), 1.0);
    assert_eq!(fade_out_gain(FadeShape::Linear, 0, 5), 1.0);
    assert_eq!(fade_out_gain(FadeShape::Linear, 1, 5), 0.75);
    assert_eq!(fade_out_gain(FadeShape::Linear, 4, 5), 0.0);
}

#[test]
fn logarithmic_fades_are_convex() {
    assert_eq!(fade_in_gain(FadeShape::Logarithmic, 0, 3), 0.0);
    assert!(close(fade_in_gain(FadeShape::Logarithmic, 1, 3), 0.740_363));
    assert!(close(fade_in_gain(FadeShape::Logarithmic, 2, 3), 1.0));
    assert!(close(fade_out_gain(FadeShape::Logarithmic, 0, 3), 1.0));
    assert!(close(fade_out_gain(FadeShape::Logarithmic, 1, 3), 0.740_363));
    assert_eq!(fade_out_gain(FadeShape::Logarithmic, 2, 3), 0.0);
}

#[test]
fn s_curve_fades_cross_the_middle_at_half() {
    assert_eq!(fade_in_gain(FadeShape::SCurve, 0, 3), 0.0);
    assert!(close(fade_in_gain(FadeShape::SCurve, 1, 3), 0.5));
    assert_eq!(fade_in_gain(FadeShape::SCurve, 2, 3), 1.0);
    assert_eq!(fade_out_gain(FadeShape::SCurve, 0, 3), 1.0);
    assert!(close(fade_out_gain(FadeShape::SCurve, 1, 3), 0.5));
    assert_eq!(fade_out_gain(FadeShape::SCurve, 2, 3), 0.0);
}

#[test]
fn a_one_frame_fade_leaves_the_frame_at_full_gain() {
    for shape in [FadeShape::Linear, FadeShape::Logarithmic, FadeShape::SCurve] {
        assert!(close(fade_in_gain(shape, 0, 1), 1.0), "{shape:?}");
        assert!(close(fade_out_gain(shape, 0, 1), 1.0), "{shape:?}");
    }
}

#[test]
fn decibels_convert_both_ways() {
    assert_eq!(db_to_gain(0.0), 1.0);
    assert!(close(db_to_gain(-20.0), 0.1));
    assert!(close(db_to_gain(6.0), 1.995_262));
    assert!(close(gain_to_db(0.5), -6.020_6));
    assert_eq!(gain_to_db(0.0), f32::NEG_INFINITY);
}

#[test]
fn shapes_serialise_in_snake_case() {
    assert_eq!(serde_json::to_string(&FadeShape::SCurve).unwrap(), "\"s_curve\"");
    assert_eq!(serde_json::to_string(&FadeShape::Logarithmic).unwrap(), "\"logarithmic\"");
    assert_eq!(serde_json::from_str::<FadeShape>("\"linear\"").unwrap(), FadeShape::Linear);
}

#[test]
fn the_two_sides_of_a_linear_or_cosine_crossfade_sum_to_one_at_every_length() {
    for shape in [FadeShape::Linear, FadeShape::SCurve] {
        for n in [1, 2, 3, 7, 480] {
            for i in 0..n {
                let sum = crossfade_gain(shape, i, n, true) + crossfade_gain(shape, i, n, false);
                assert!((sum - 1.0).abs() < 1e-12, "{shape:?} {i}/{n}: {sum}");
            }
        }
    }
    assert_eq!(crossfade_gain(FadeShape::Linear, 0, 1, true), 0.5);
    assert_eq!((crossfade_gain(FadeShape::Linear, 0, 2, true), crossfade_gain(FadeShape::Linear, 1, 2, true)), (1.0 / 3.0, 2.0 / 3.0));
}
