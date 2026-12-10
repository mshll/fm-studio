use super::*;
use crate::dialog::Kind;
use fm_studio_engine::MAX_POINTS;
use rune::{Env, Mods, Runtime};

fn runtime() -> Runtime<State> {
    let mut s = State::new();
    s.dialog = Some(Dialog::new(Kind::DynamicsProcessing));
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn dialog(rt: &Runtime<State>) -> &Dialog {
    rt.state.dialog.as_ref().expect("dialog")
}

fn values(rt: &Runtime<State>) -> Vec<f32> {
    dialog(rt).values().values
}

fn curve(rt: &Runtime<State>) -> Vec<Point> {
    curve_of(dialog(rt))
}

fn at(rt: &Runtime<State>, (input, output): Point) -> (f32, f32) {
    let (cx, cy) = rt.find("dp-graph").expect("graph");
    (cx - GRAPH / 2.0 + AXES.x(input), cy - GRAPH / 2.0 + AXES.y(output))
}

fn handle(rt: &Runtime<State>, k: usize) -> (f32, f32) {
    rt.find(&format!("dp-point-{k}")).expect("handle")
}

fn click(rt: &mut Runtime<State>, (x, y): (f32, f32)) {
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

fn right_click(rt: &mut Runtime<State>, (x, y): (f32, f32)) {
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.0);
}

fn drag(rt: &mut Runtime<State>, (x, y): (f32, f32), (dx, dy): (f32, f32)) {
    rt.pointer_down(x, y);
    rt.pointer_move(x + dx / 2.0, y + dy / 2.0);
    rt.pointer_move(x + dx, y + dy);
    rt.pointer_up(x + dx, y + dy);
    rt.frame(0.0);
}

fn near(a: Point, b: Point) -> bool {
    (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05
}

fn changed_indices(before: &[f32], after: &[f32]) -> Vec<usize> {
    before.iter().zip(after).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect()
}

fn settings_tab(rt: &mut Runtime<State>) {
    let tab = rt.find("dp-tab-1").expect("settings tab");
    click(rt, tab);
}

fn keys(rt: &Runtime<State>) -> Vec<String> {
    rt.elements().iter().filter_map(|e| e.key.clone()).collect()
}

#[test]
fn the_dynamics_tab_shows_the_curve_spline_and_make_up_gain_only() {
    let rt = runtime();
    let tabs: Vec<_> = rt.elements().iter().filter(|e| e.role == "tab").filter_map(|e| e.label.clone()).collect();
    let rows: Vec<_> = keys(&rt).into_iter().filter_map(|k| k.strip_prefix("row-").map(str::to_string)).collect();

    assert_eq!(tabs, ["Dynamics", "Settings"]);
    assert_eq!(rows, ["13"]);
    assert!(rt.find("dp-spline").is_some());
    assert_eq!((0..4).filter(|k| rt.find(&format!("dp-point-{k}")).is_some()).count(), 3);
    assert_eq!(values(&rt)[SPLINE], 0.0);
}

#[test]
fn the_settings_tab_shows_the_four_groups_in_audition_order() {
    let mut rt = runtime();
    settings_tab(&mut rt);
    let elements: Vec<_> = rt.elements().into_iter().filter(|e| !e.exiting).collect();
    let groups: Vec<_> = elements.iter().filter(|e| e.role == "group" && e.key.is_none()).filter_map(|e| e.label.as_deref()).collect();
    let rows: Vec<_> = elements.iter().filter_map(|e| e.key.as_deref()?.strip_prefix("row-")).collect();
    let toggles: Vec<_> =
        elements.iter().filter_map(|e| e.key.as_deref()).filter(|k| k.starts_with("dp-detect-") || k.starts_with("dp-flag-")).collect();
    let headers: Vec<_> = elements.iter().filter_map(|e| e.text.as_deref()).filter(|t| t.ends_with(':')).collect();

    assert_eq!(groups, ["General", "Level Detector", "Gain Processor", "Frequency Range"]);
    assert_eq!(rows, ["4", "5", "0", "1", "6", "2", "3", "7", "8"]);
    assert_eq!(toggles, ["dp-flag-12", "dp-detect-0", "dp-detect-1", "dp-flag-9"]);
    assert_eq!(headers, ["Attack/Release:", "Band Limiting:"]);
    assert!(rt.find("dp-graph").is_none());
}

#[test]
fn the_tab_survives_a_param_change_and_switches_back() {
    let mut rt = runtime();
    settings_tab(&mut rt);
    let rms = rt.find("dp-detect-1").expect("rms");
    click(&mut rt, rms);
    assert!(rt.find("row-4").is_some());

    let tab = rt.find("dp-tab-0").expect("dynamics tab");
    click(&mut rt, tab);

    assert!(rt.find("dp-graph").is_some());
    assert!(rt.find("row-4").is_none());
}

#[test]
fn a_click_on_the_graph_adds_a_point_in_input_order() {
    let mut rt = runtime();
    let spot = at(&rt, (-60.0, -40.0));

    click(&mut rt, spot);

    let points = curve(&rt);
    assert_eq!(points.len(), 4);
    assert!(near(points[1], (-60.0, -40.0)), "{points:?}");
    assert_eq!(points[2], (-20.0, -20.0));
}

#[test]
fn an_eighth_point_is_refused() {
    let mut rt = runtime();
    for input in [-90.0, -80.0, -70.0, -50.0] {
        let spot = at(&rt, (input, -60.0));
        click(&mut rt, spot);
    }
    assert_eq!(curve(&rt).len(), MAX_POINTS);
    let full = values(&rt);
    let spot = at(&rt, (-35.0, -60.0));

    click(&mut rt, spot);

    assert_eq!(values(&rt), full);
}

#[test]
fn dragging_an_interior_point_changes_only_its_two_values() {
    let mut rt = runtime();
    let before = values(&rt);
    let from = handle(&rt, 1);

    drag(&mut rt, from, (GRAPH / 10.0, -GRAPH / 10.0));

    assert!(near(curve(&rt)[1], (-10.0, -10.0)), "{:?}", curve(&rt));
    assert_eq!(changed_indices(&before, &values(&rt)), [FIRST_POINT + 2, FIRST_POINT + 3]);
    assert_eq!(dialog(&rt).curve.grab, None);
}

#[test]
fn an_interior_point_stops_short_of_its_neighbours() {
    let mut rt = runtime();
    let from = handle(&rt, 1);

    drag(&mut rt, from, (GRAPH, 0.0));
    assert!(near(curve(&rt)[1], (-0.1, -20.0)), "{:?}", curve(&rt));
    let from = handle(&rt, 1);
    drag(&mut rt, from, (-2.0 * GRAPH, 0.0));

    assert!(near(curve(&rt)[1], (-99.9, -20.0)), "{:?}", curve(&rt));
}

#[test]
fn the_end_points_move_only_vertically() {
    let mut rt = runtime();
    let (first, last) = (handle(&rt, 0), handle(&rt, 2));

    drag(&mut rt, first, (GRAPH / 4.0, -GRAPH / 5.0));
    drag(&mut rt, last, (-GRAPH / 4.0, GRAPH / 10.0));

    let points = curve(&rt);
    assert!(near(points[0], (-100.0, -80.0)) && near(points[2], (0.0, -10.0)), "{points:?}");
}

#[test]
fn a_cancelled_drag_puts_the_curve_back() {
    let mut rt = runtime();
    let before = values(&rt);
    let (x, y) = at(&rt, (-60.0, -40.0));

    rt.pointer_down(x, y);
    rt.pointer_move(x + 30.0, y + 30.0);
    rt.cancel_pointer();
    rt.frame(0.0);

    assert_eq!(values(&rt), before);
}

#[test]
fn a_double_click_removes_an_interior_point_but_never_an_end() {
    let mut rt = runtime();
    let first = handle(&rt, 0);
    click(&mut rt, first);
    click(&mut rt, first);
    assert_eq!(curve(&rt).len(), 3);
    let middle = handle(&rt, 1);

    click(&mut rt, middle);
    click(&mut rt, middle);

    assert_eq!(curve(&rt), [(-100.0, -100.0), (0.0, 0.0)]);
}

#[test]
fn a_right_click_removes_an_interior_point_but_never_an_end() {
    let mut rt = runtime();
    let last = handle(&rt, 2);
    right_click(&mut rt, last);
    assert_eq!(curve(&rt).len(), 3);
    let middle = handle(&rt, 1);

    right_click(&mut rt, middle);

    assert_eq!(curve(&rt), [(-100.0, -100.0), (0.0, 0.0)]);
}

#[test]
fn adding_then_removing_a_point_gives_back_the_defaults() {
    let mut rt = runtime();
    let spot = at(&rt, (-60.0, -40.0));
    click(&mut rt, spot);
    let added = handle(&rt, 1);

    right_click(&mut rt, added);

    assert_eq!(&dialog(&rt).values(), dialog(&rt).defaults());
}

#[test]
fn arrow_keys_move_a_focused_point_and_shift_moves_it_finely() {
    let mut rt = runtime();
    rt.update(|_, tx| tx.focus("dp-point-1", true));

    rt.key(KeyEvent { key: Key::Right, mods: Mods::default() });
    rt.key(KeyEvent { key: Key::Up, mods: Mods { shift: true, ..Mods::default() } });
    rt.frame(0.0);

    assert!(near(curve(&rt)[1], (-19.0, -19.9)), "{:?}", curve(&rt));
}

#[test]
fn hovering_a_point_shows_its_values() {
    let mut rt = runtime();
    let (x, y) = handle(&rt, 1);

    rt.pointer_move(x, y);
    rt.frame(0.0);

    assert_eq!(dialog(&rt).curve.shown(), Some(1));
}

#[test]
fn the_spline_checkbox_toggles_its_param() {
    let mut rt = runtime();
    let spline = rt.find("dp-spline").expect("spline");

    click(&mut rt, spline);
    assert_eq!(values(&rt)[SPLINE], 1.0);
    click(&mut rt, spline);

    assert_eq!(values(&rt)[SPLINE], 0.0);
}

#[test]
fn peak_and_rms_write_the_detection_param() {
    let mut rt = runtime();
    settings_tab(&mut rt);
    let (peak, rms) = (rt.find("dp-detect-0").expect("peak"), rt.find("dp-detect-1").expect("rms"));

    click(&mut rt, peak);
    assert_eq!(values(&rt)[RMS], 0.0);
    click(&mut rt, rms);

    assert_eq!(values(&rt)[RMS], 1.0);
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

#[test]
fn the_graph_scale_labels_stay_apart_at_the_corner() {
    let rt = runtime();
    let elements = rt.elements();
    let graph = elements.iter().find(|e| e.key.as_deref() == Some("dp-graph")).expect("graph").rect;
    let labels: Vec<(&str, [f32; 4])> = elements
        .iter()
        .filter(|e| e.rect[0] < graph[0] + graph[2] && e.rect[1] < graph[1] + graph[3] + IN_LABEL_H)
        .filter_map(|e| Some((e.text.as_deref().filter(|t| t.replace('\u{2212}', "").parse::<i32>().is_ok())?, e.rect)))
        .collect();

    assert_eq!(labels.iter().filter(|(t, _)| *t == "\u{2212}100").count(), 2);
    for (i, (a, ra)) in labels.iter().enumerate() {
        for (b, rb) in &labels[i + 1..] {
            assert!(!overlap(*ra, *rb), "{a} {ra:?} overlaps {b} {rb:?}");
        }
    }
}

#[test]
fn the_peak_rms_switch_is_only_as_wide_as_its_options() {
    let mut rt = runtime();
    settings_tab(&mut rt);
    let elements = rt.elements();
    let switch = elements.iter().find(|e| e.label.as_deref() == Some("Peak/RMS")).expect("switch").rect;
    let rms = elements.iter().find(|e| e.key.as_deref() == Some("dp-detect-1")).expect("RMS").rect;

    assert!((switch[0] + switch[2] - (rms[0] + rms[2] + theme::SEGMENT_PAD)).abs() < 0.5, "{switch:?} vs {rms:?}");
}

#[test]
fn the_settings_tab_shows_whole_in_the_default_window() {
    let mut rt = runtime();
    rt.update(|s, _| {
        if let Some(d) = &mut s.dialog {
            d.tab = 1;
        }
    });
    for t in [0.0, 1.0, 2.0] {
        rt.frame(t);
    }
    let elements = rt.elements();
    let rect = |key: &str| elements.iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key}")).rect;
    let (body, settings) = (rect("effect-body"), rect("dp-settings"));

    let (bottom, room) = (settings[1] + settings[3], body[1] + body[3]);
    println!("settings tab ends at {bottom}, body ends at {room}");
    assert!(bottom + theme::SPACE_L <= room, "settings tab ends {} pt below the body", bottom + theme::SPACE_L - room);
}
