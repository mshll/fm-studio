use super::*;

const AXES: Axes = Axes { w: 300.0, h: 200.0 };
const DEFAULT: [Point; 3] = [(-100.0, -100.0), (-20.0, -20.0), (0.0, 0.0)];

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn input_runs_left_to_right_and_output_bottom_to_top() {
    assert_eq!((AXES.x(-100.0), AXES.x(0.0), AXES.x(-50.0)), (0.0, 300.0, 150.0));
    assert_eq!((AXES.y(-100.0), AXES.y(0.0), AXES.y(-50.0)), (200.0, 0.0, 100.0));
    for db in [-100.0, -63.5, -0.1] {
        assert!(near(AXES.in_db(AXES.x(db)), db));
        assert!(near(AXES.out_db(AXES.y(db)), db));
    }
}

#[test]
fn points_off_the_axes_clamp_to_their_ends() {
    assert_eq!((AXES.x(-120.0), AXES.y(12.0)), (0.0, 0.0));
    assert_eq!((AXES.in_db(-40.0), AXES.out_db(900.0)), (-100.0, -100.0));
}

#[test]
fn the_grid_falls_every_10_db() {
    let lines: Vec<f32> = grid().collect();
    assert_eq!(lines.len(), 11);
    assert_eq!((lines[0], lines[10], lines[3]), (-100.0, 0.0, -70.0));
}

#[test]
fn a_hit_picks_the_nearest_point_within_its_radius() {
    let (x, y) = (AXES.x(-20.0), AXES.y(-20.0));
    assert_eq!(hit(&DEFAULT, &AXES, x + 4.0, y - 4.0), Some(1));
    assert_eq!(hit(&DEFAULT, &AXES, x + HIT_RADIUS + 1.0, y), None);
    assert_eq!(hit(&DEFAULT, &AXES, 1.0, 199.0), Some(0));
}

#[test]
fn an_added_point_lands_in_input_order() {
    let (next, i) = insert(&DEFAULT, (-60.0, -40.0)).expect("added");
    assert_eq!(i, 1);
    assert_eq!(next, [(-100.0, -100.0), (-60.0, -40.0), (-20.0, -20.0), (0.0, 0.0)]);
}

#[test]
fn an_add_keeps_clear_of_its_neighbours_and_stops_at_seven_points() {
    let (next, _) = insert(&DEFAULT, (-20.0, -10.0)).expect("added");
    assert!(near(next[2].0, -19.9), "{next:?}");
    assert_eq!(insert(&DEFAULT, (0.0, -10.0)), None);
    let full: Vec<Point> = (0..MAX_POINTS).map(|k| (-100.0 + k as f32 * 100.0 / 6.0, -50.0)).collect();
    assert_eq!(insert(&full, (-55.0, -50.0)), None);
    assert_eq!(insert(&[(-100.0, -100.0), (-99.85, -50.0), (0.0, 0.0)], (-99.9, -50.0)), None);
}

#[test]
fn only_an_interior_point_can_be_removed() {
    assert_eq!(remove(&DEFAULT, 1), Some(vec![(-100.0, -100.0), (0.0, 0.0)]));
    assert_eq!(remove(&DEFAULT, 0), None);
    assert_eq!(remove(&DEFAULT, 2), None);
}

#[test]
fn the_end_points_move_only_vertically_and_outputs_stay_on_the_axis() {
    assert_eq!(place(&DEFAULT, 0, (-50.0, -80.0)), (-100.0, -80.0));
    assert_eq!(place(&DEFAULT, 2, (-50.0, 10.0)), (0.0, 0.0));
    assert_eq!(place(&DEFAULT, 1, (-40.0, -130.0)), (-40.0, -100.0));
}

#[test]
fn an_interior_point_stays_between_its_neighbours() {
    assert!(near(place(&DEFAULT, 1, (-100.0, -20.0)).0, -99.9));
    assert!(near(place(&DEFAULT, 1, (5.0, -20.0)).0, -0.1));
    let crowded = [(-100.0, -100.0), (-99.95, -50.0), (-99.9, -40.0), (0.0, 0.0)];
    assert!(place(&crowded, 1, (-50.0, -50.0)).0.is_finite());
    let stacked = [(-100.0, -100.0), (-50.0, -60.0), (-50.0, -50.0), (-50.0, -40.0), (0.0, 0.0)];
    assert_eq!(place(&stacked, 2, (-90.0, -50.0)).0, -50.0);
}

#[test]
fn a_fine_drag_moves_a_tenth_as_far() {
    let grab = Grab { index: 1, x: AXES.x(-20.0), y: AXES.y(-20.0), before: [0.0; SLOTS] };
    let (input, output) = dragged(&grab, &AXES, (30.0, 0.0), false);
    assert!(near(input, -10.0) && near(output, -20.0));
    let (input, output) = dragged(&grab, &AXES, (30.0, -20.0), true);
    assert!(near(input, -19.0) && near(output, -19.0));
}

#[test]
fn the_drawn_curve_follows_the_engine_curve_across_the_whole_input_range() {
    let line = curve(&[(-100.0, -100.0), (-25.0, -25.0), (0.0, -25.0)], false, &AXES, 5);
    assert_eq!(line.len(), 5);
    assert_eq!(line[0], [0.0, 200.0]);
    assert_eq!(line[4], [300.0, AXES.y(-25.0)]);
    assert!(near(line[2][1], AXES.y(-50.0)));
}
