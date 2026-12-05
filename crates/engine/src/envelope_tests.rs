use super::*;

fn envelope(points: &[(u64, f32)]) -> Envelope {
    Envelope { points: points.iter().map(|&(pos, value)| Point { pos, value }).collect() }
}

fn filled(e: &Envelope, from: u64, n: usize) -> Vec<f32> {
    let mut out = vec![f32::NAN; n];
    e.fill(from, &mut out, 7.0);
    out
}

#[test]
fn an_empty_envelope_is_the_default_everywhere() {
    let e = Envelope::default();

    assert!(e.is_empty());
    assert_eq!(e.value_at(0, 0.5), 0.5);
    assert_eq!(e.value_at(u64::MAX, 0.5), 0.5);
    assert_eq!(filled(&e, 3, 4), [7.0; 4]);
}

#[test]
fn value_at_holds_before_the_first_and_after_the_last_point() {
    let e = envelope(&[(10, 0.2), (20, 0.8)]);

    assert_eq!(e.value_at(0, 1.0), 0.2);
    assert_eq!(e.value_at(10, 1.0), 0.2);
    assert_eq!(e.value_at(20, 1.0), 0.8);
    assert_eq!(e.value_at(1_000, 1.0), 0.8);
}

#[test]
fn value_at_interpolates_linearly_between_points() {
    let e = envelope(&[(10, 0.0), (20, 1.0), (30, 0.5)]);

    assert!((e.value_at(15, 9.0) - 0.5).abs() < 1e-7);
    assert!((e.value_at(13, 9.0) - 0.3).abs() < 1e-7);
    assert!((e.value_at(25, 9.0) - 0.75).abs() < 1e-7);
}

#[test]
fn fill_matches_value_at_across_every_point() {
    let e = envelope(&[(5, 0.0), (9, 1.0), (10, 0.25), (16, 0.75)]);

    let out = filled(&e, 2, 18);

    let expected: Vec<f32> = (2..20).map(|pos| e.value_at(pos, 7.0)).collect();
    assert_eq!(out, expected);
    assert_eq!(out[..4], [0.0; 4]);
    assert_eq!(out[15..], [0.75; 3]);
}

#[test]
fn fill_starting_between_points_interpolates_from_the_first_sample() {
    let e = envelope(&[(0, 0.0), (100, 1.0)]);

    let out = filled(&e, 50, 3);

    assert!((out[0] - 0.5).abs() < 1e-7 && (out[1] - 0.51).abs() < 1e-7 && (out[2] - 0.52).abs() < 1e-7);
}

#[test]
fn insert_keeps_points_sorted_and_replaces_the_same_position() {
    let mut e = Envelope::default();

    assert_eq!(e.insert(20, 0.5), 0);
    assert_eq!(e.insert(10, 0.1), 0);
    assert_eq!(e.insert(30, 0.9), 2);
    assert_eq!(e.insert(20, 0.6), 1);

    assert_eq!(e, envelope(&[(10, 0.1), (20, 0.6), (30, 0.9)]));
}

#[test]
fn remove_drops_one_point_and_ignores_a_missing_index() {
    let mut e = envelope(&[(10, 0.1), (20, 0.6)]);

    e.remove(5);
    e.remove(0);

    assert_eq!(e, envelope(&[(20, 0.6)]));
}

#[test]
fn move_point_clamps_between_its_neighbours() {
    let mut e = envelope(&[(10, 0.1), (20, 0.6), (30, 0.9)]);

    e.move_point(1, 5, 0.3);
    assert_eq!(e.points[1], Point { pos: 11, value: 0.3 });
    e.move_point(1, 99, 0.4);
    assert_eq!(e.points[1], Point { pos: 29, value: 0.4 });
    e.move_point(1, 25, 0.5);
    assert_eq!(e.points[1], Point { pos: 25, value: 0.5 });
}

#[test]
fn move_point_at_the_ends_is_bounded_only_by_its_one_neighbour() {
    let mut e = envelope(&[(10, 0.1), (20, 0.6)]);

    e.move_point(0, 0, 0.0);
    e.move_point(1, u64::MAX, 1.0);
    e.move_point(0, 50, 0.2);

    assert_eq!(e, envelope(&[(50, 0.2), (u64::MAX, 1.0)]));
}
