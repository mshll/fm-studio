use super::*;

const RATE: u32 = 48_000;

fn axes() -> Axes {
    Axes { w: 600.0, h: 240.0, nyquist: 24_000.0, range_db: 30.0 }
}

#[test]
fn frequency_maps_onto_a_log_axis_from_20_hz_to_nyquist() {
    let a = axes();
    assert_eq!(a.x(20.0), 0.0);
    assert!((a.x(24_000.0) - a.w).abs() < 1e-3);
    let decade = a.x(200.0) - a.x(20.0);
    assert!((a.x(2_000.0) - a.x(200.0) - decade).abs() < 1e-3, "every decade is as wide");
    for hz in [31.5, 440.0, 9_000.0] {
        assert!((a.hz(a.x(hz)) - hz).abs() / hz < 1e-4, "{hz} Hz round trip");
    }
}

#[test]
fn frequencies_off_the_axis_clamp_to_its_ends() {
    let a = axes();
    assert_eq!(a.x(5.0), 0.0);
    assert_eq!(a.x(30_000.0), a.w);
    assert_eq!(a.hz(-40.0), MIN_HZ);
}

#[test]
fn gain_maps_onto_the_chosen_range_with_0_db_in_the_middle() {
    let mut a = axes();
    assert_eq!(a.y(0.0), a.h / 2.0);
    assert_eq!(a.y(15.0), 0.0);
    assert_eq!(a.y(-15.0), a.h);
    assert!((a.db(a.y(6.0)) - 6.0).abs() < 1e-4);
    a.range_db = 96.0;
    assert_eq!(a.y(48.0), 0.0);
    assert_eq!(a.y(60.0), 0.0, "past the range the handle stays on the edge");
}

fn defaults() -> EffectSettings {
    EffectSettings::of(fm_studio_engine::EffectKind::Eq)
}

#[test]
fn only_switched_on_bands_get_a_handle() {
    let bands: Vec<usize> = handles(&defaults(), RATE, &axes()).iter().map(|h| h.band).collect();
    assert_eq!(bands, vec![1, 2, 3, 4, 5, 6, 7]);
}

#[test]
fn a_peak_handle_sits_at_its_gain_and_a_pass_handle_on_the_curve() {
    let mut v = defaults();
    v.values[gain(4)] = 6.0;
    v.bands_on[0] = true;
    v.values[freq(0)] = 100.0;
    let a = axes();

    let hs = handles(&v, RATE, &a);
    let at = |band: usize| hs.iter().find(|h| h.band == band).copied().expect("handle");

    assert_eq!((at(4).x, at(4).y), (a.x(800.0), a.y(6.0)));
    assert!((a.db(at(0).y) + 3.0).abs() < 0.2, "a pass handle sits about 3 dB down: {}", a.db(at(0).y));
}

#[test]
fn a_steep_shelf_handle_sits_at_the_audition_frequency_not_the_shifted_one() {
    let mut v = defaults();
    v.values[gain(7)] = -15.0;
    v.values[q(7)] = 2.0;
    let a = axes();

    let h = handles(&v, RATE, &a).into_iter().find(|h| h.band == 7).expect("handle");

    assert!(v.eq().bands[7].freq < 12_000.0, "the filter is built lower: {}", v.eq().bands[7].freq);
    assert_eq!((h.x, h.y), (a.x(18_000.0), a.y(-15.0)));
}

#[test]
fn alt_dragging_a_shelf_keeps_its_order() {
    let moved = drag(&grab(), BandKind::LowShelf, &axes(), (0.0, -40.0), false, true);
    assert_eq!(moved.q, None);
}

#[test]
fn a_press_picks_the_nearest_handle_within_reach() {
    let hs = [Handle { band: 2, x: 100.0, y: 100.0 }, Handle { band: 3, x: 110.0, y: 100.0 }];
    assert_eq!(hit(&hs, 103.0, 101.0), Some(2));
    assert_eq!(hit(&hs, 108.0, 99.0), Some(3));
    assert_eq!(hit(&hs, 100.0, 100.0 + HIT_RADIUS + 1.0), None);
    assert_eq!(hit(&[], 0.0, 0.0), None);
}

fn grab() -> Grab {
    let a = axes();
    Grab { band: 4, x: a.x(800.0), y: a.y(0.0), freq: 800.0, gain_db: 0.0, q: 2.0 }
}

#[test]
fn dragging_a_peak_moves_frequency_sideways_and_gain_up_and_down() {
    let a = axes();
    let decade = a.x(8_000.0) - a.x(800.0);

    let moved = drag(&grab(), BandKind::Peak, &a, (decade, -a.h / 6.0), false, false);

    assert!((moved.freq - 8_000.0).abs() < 1.0, "{}", moved.freq);
    assert!((moved.gain_db.expect("gain") - 5.0).abs() < 1e-4);
    assert_eq!(moved.q, None);
}

#[test]
fn shift_drags_a_tenth_as_far() {
    let a = axes();
    let decade = a.x(8_000.0) - a.x(800.0);

    let moved = drag(&grab(), BandKind::Peak, &a, (decade * 10.0, 0.0), true, false);

    assert!((moved.freq - 8_000.0).abs() < 1.0, "{}", moved.freq);
}

#[test]
fn a_pass_band_drags_only_sideways() {
    let moved = drag(&grab(), BandKind::HighPass, &axes(), (0.0, -50.0), false, false);
    assert_eq!(moved.gain_db, None);
    assert!((moved.freq - 800.0).abs() < 1e-2);
}

#[test]
fn the_q_drag_doubles_q_every_40_points_up_and_leaves_the_rest() {
    let moved = drag(&grab(), BandKind::Peak, &axes(), (90.0, -40.0), false, true);
    assert_eq!((moved.freq, moved.gain_db), (800.0, None));
    assert!((moved.q.expect("q") - 4.0).abs() < 1e-4);
}

#[test]
fn four_wheel_notches_double_q() {
    assert!((wheel_q(2.0, 4.0) - 4.0).abs() < 1e-4);
    assert!((wheel_q(2.0, -4.0) - 1.0).abs() < 1e-4);
}

#[test]
fn the_curve_spans_the_graph_and_follows_the_response() {
    let mut eq = Eq::default();
    eq.bands[4].gain_db = 6.0;
    let a = axes();

    let points = curve(&eq, RATE, &a, 200);

    assert_eq!(points.len(), 200);
    assert_eq!(points[0][0], 0.0);
    assert_eq!(points[199][0], a.w);
    let peak = points.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
    assert!((a.db(peak) - 6.0).abs() < 0.3, "{}", a.db(peak));
}

#[test]
fn the_grid_stops_at_nyquist_and_marks_each_decade() {
    let grid = freq_grid(22_050.0);
    assert_eq!(grid.first(), Some(&(20.0, false)));
    assert_eq!(grid.last(), Some(&(20_000.0, false)));
    assert_eq!(grid.iter().filter(|(_, major)| *major).map(|(hz, _)| *hz).collect::<Vec<_>>(), vec![100.0, 1_000.0, 10_000.0]);
    assert_eq!(hz_label(2_000.0), "2k");
    assert_eq!(hz_label(500.0), "500");
}

#[test]
fn the_db_grid_fits_each_range() {
    assert_eq!(db_grid(30.0), vec![-15.0, -10.0, -5.0, 0.0, 5.0, 10.0, 15.0]);
    assert_eq!(db_grid(96.0), vec![-48.0, -36.0, -24.0, -12.0, 0.0, 12.0, 24.0, 36.0, 48.0]);
}
