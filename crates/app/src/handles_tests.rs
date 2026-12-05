use super::*;

#[test]
fn the_left_handle_fades_in_from_the_file_start_to_the_pointer() {
    let d = drag(Edge::In, 48_000, 12_000, 0.0);
    assert_eq!(d.len, 12_000);
    assert_eq!(d.span(48_000), Span::between(0, 12_000));
}

#[test]
fn the_right_handle_fades_out_from_the_pointer_to_the_end() {
    let d = drag(Edge::Out, 48_000, 40_000, 0.0);
    assert_eq!(d.len, 8_000);
    assert_eq!(d.span(48_000), Span::between(40_000, 48_000));
}

#[test]
fn dragging_past_the_end_is_held_to_the_file() {
    assert_eq!(drag(Edge::In, 1_000, 5_000, 0.0).len, 1_000);
    assert_eq!(drag(Edge::Out, 1_000, 5_000, 0.0).len, 0);
}

#[test]
fn up_is_logarithmic_level_is_linear_down_is_an_s_curve() {
    assert_eq!(drag(Edge::In, 100, 50, -30.0).shape, FadeShape::Logarithmic);
    assert_eq!(drag(Edge::In, 100, 50, 5.0).shape, FadeShape::Linear);
    assert_eq!(drag(Edge::In, 100, 50, 30.0).shape, FadeShape::SCurve);
}
