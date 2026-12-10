use super::*;
use crate::dialog::Kind;
use rune::{Env, Runtime};

const PEAK: usize = 1;

fn runtime() -> Runtime<State> {
    let mut s = State::new();
    s.dialog = Some(Dialog::new(Kind::Mastering));
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn value(rt: &Runtime<State>, i: usize) -> f32 {
    rt.state.dialog.as_ref().map(|d| d.params[i].current()).expect("dialog")
}

fn bands_on(rt: &Runtime<State>) -> [bool; 3] {
    let on = rt.state.dialog.as_ref().map(|d| d.bands_on).expect("dialog");
    [on[0], on[1], on[2]]
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).expect(key);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

#[test]
fn the_window_shows_the_equalizer_then_each_section_in_audition_order() {
    let rt = runtime();
    let elements = rt.elements();
    let want = ["Equalizer", "Reverb", "Exciter", "Widener", "Loudness Maximizer", "Output Gain"];
    let groups: Vec<_> =
        elements.iter().filter(|e| e.role == "group").filter_map(|e| e.label.as_deref()).filter(|l| want.contains(l)).collect();
    let rows: Vec<_> = elements.iter().filter_map(|e| e.key.as_deref()?.strip_prefix("row-")).collect();

    assert_eq!(groups, want);
    assert_eq!(rows, ["9", "10", "11", "12", "13"]);
    for key in ["mastering-graph", "mastering-band-0", "value-0", "value-8", "choice-2"] {
        assert!(rt.find(key).is_some(), "{key} missing");
    }
}

#[test]
fn only_enabled_bands_have_a_handle() {
    let rt = runtime();
    assert_eq!(bands_on(&rt), [false, true, true]);
    assert!(rt.find("mastering-handle-0").is_none());
    assert!(rt.find("mastering-handle-1").is_some());
    assert!(rt.find("mastering-handle-2").is_some());
}

#[test]
fn an_enable_checkbox_flips_only_its_band() {
    let mut rt = runtime();

    click(&mut rt, "mastering-band-0");
    assert_eq!(bands_on(&rt), [true, true, true]);
    assert!(rt.find("mastering-handle-0").is_some());

    click(&mut rt, "mastering-band-2");
    assert_eq!(bands_on(&rt), [true, true, false]);
    assert!(rt.find("mastering-handle-2").is_none());
}

#[test]
fn dragging_the_peak_handle_right_and_up_raises_only_its_frequency_and_gain() {
    let mut rt = runtime();
    let before: Vec<f32> = (0..14).map(|i| value(&rt, i)).collect();
    let (x, y) = rt.find("mastering-handle-1").expect("handle");

    rt.pointer_down(x, y);
    rt.pointer_move(x + 20.0, y - 10.0);
    rt.pointer_move(x + 40.0, y - 20.0);
    rt.pointer_up(x + 40.0, y - 20.0);
    rt.frame(0.0);

    assert!(value(&rt, freq(PEAK)) > before[freq(PEAK)], "frequency {}", value(&rt, freq(PEAK)));
    let want_db = 20.0 * (TOP_DB - BOTTOM_DB) / GRAPH_H;
    assert!((value(&rt, gain(PEAK)) - want_db).abs() < 0.11, "gain {}", value(&rt, gain(PEAK)));
    for i in (0..14).filter(|i| ![freq(PEAK), gain(PEAK)].contains(i)) {
        assert_eq!(value(&rt, i), before[i], "param {i}");
    }
    assert_eq!(rt.state.dialog.as_ref().and_then(|d| d.graph.grab), None);
}

#[test]
fn the_gain_axis_runs_from_15_db_at_the_top_to_minus_30_at_the_bottom() {
    let a = axes(GRAPH_W, GRAPH_H);
    assert_eq!(y_of(&a, TOP_DB), 0.0);
    assert_eq!(y_of(&a, BOTTOM_DB), GRAPH_H);
    assert!((a.x(TOP_HZ) - GRAPH_W).abs() < 1e-3);
}

#[test]
fn the_wheel_over_a_handle_changes_its_q_even_at_the_bottom_of_the_range() {
    let mut s = State::new();
    let mut d = Dialog::new(Kind::Mastering);
    d.params[q(PEAK)].set(0.2);
    s.dialog = Some(d);
    let a = axes(GRAPH_W, GRAPH_H);
    let h = handles(&s.dialog.as_ref().expect("dialog").values().mastering(), &a)[0];
    let q_now = |s: &State| s.dialog.as_ref().map(|d| d.params[q(PEAK)].current()).expect("dialog");

    assert!(graph_wheel(&mut s, &WheelEvent::new(0.0, -1.0).at(h.x, h.y), a, (0.0, 0.0)));
    assert!((q_now(&s) - 0.3).abs() < 1e-4, "q {}", q_now(&s));
    assert!(graph_wheel(&mut s, &WheelEvent::new(0.0, 1.0).at(h.x, h.y), a, (0.0, 0.0)));
    assert!((q_now(&s) - 0.2).abs() < 1e-4, "q {}", q_now(&s));
}

#[test]
fn the_graph_narrows_to_a_small_window_and_keeps_its_handles_on_the_curve() {
    let mut s = State::new();
    s.dialog = Some(Dialog::new(Kind::Mastering));
    let mut rt = Runtime::new(s, crate::view::view, (720.0, 560.0), Env::new(true, 1.0));
    for t in [0.0, 1.0, 2.0] {
        rt.frame(t);
    }
    let elements = rt.elements();
    let rect = |key: &str| elements.iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key}")).rect;
    let graph = rect("mastering-graph");
    let body = rect("effect-body");

    assert!(graph[2] < GRAPH_W, "{graph:?}");
    assert!(graph[0] >= body[0] && graph[0] + graph[2] + DB_LABEL_W <= body[0] + body[2] + 0.5, "{graph:?} in {body:?}");
    let m = rt.state.dialog.as_ref().expect("dialog").values().mastering();
    let a = axes(graph[2], graph[3]);
    let handle = rect("mastering-handle-1");
    assert!((handle[0] + handle[2] / 2.0 - graph[0] - a.x(m.peak.freq)).abs() < 0.5);
}

#[test]
fn a_handle_drag_in_a_small_window_moves_by_the_narrowed_graph_scale() {
    let mut s = State::new();
    s.dialog = Some(Dialog::new(Kind::Mastering));
    let mut rt = Runtime::new(s, crate::view::view, (720.0, 560.0), Env::new(true, 1.0));
    for t in [0.0, 1.0, 2.0] {
        rt.frame(t);
    }
    let graph = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("mastering-graph")).expect("graph").rect;
    let a = axes(graph[2], graph[3]);
    let from = value(&rt, freq(PEAK));
    let (x, y) = rt.find("mastering-handle-1").expect("handle");

    rt.pointer_down(x, y);
    rt.pointer_move(x + 20.0, y - 10.0);
    rt.pointer_move(x + 40.0, y - 20.0);
    rt.pointer_up(x + 40.0, y - 20.0);
    rt.frame(0.0);

    let want_hz = a.hz(a.x(from) + 40.0);
    assert!((value(&rt, freq(PEAK)) / want_hz - 1.0).abs() < 0.02, "frequency {} want {want_hz}", value(&rt, freq(PEAK)));
    let want_db = 20.0 * (TOP_DB - BOTTOM_DB) / graph[3];
    assert!((value(&rt, gain(PEAK)) - want_db).abs() < 0.11, "gain {}", value(&rt, gain(PEAK)));
}

#[test]
fn every_control_fits_a_window_narrower_than_the_full_strip_without_scrolling_sideways() {
    for width in [640.0, 720.0, 900.0] {
        let mut s = State::new();
        s.dialog = Some(Dialog::new(Kind::Mastering));
        let mut rt = Runtime::new(s, crate::view::view, (width, 560.0), Env::new(true, 1.0));
        for t in [0.0, 1.0, 2.0] {
            rt.frame(t);
        }
        let elements = rt.elements();
        let body = elements.iter().find(|e| e.key.as_deref() == Some("effect-body")).expect("body").rect;
        for key in ["value-8", "row-9", "row-10", "row-11", "row-12", "row-13", "slider-13", "choice-2"] {
            let r = elements.iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key} at {width}")).rect;
            assert!(r[0] >= body[0] && r[0] + r[2] <= body[0] + body[2] + 0.5, "{key} {r:?} outside {body:?} at {width}");
        }
    }
}

#[test]
fn the_exciter_mode_sits_above_its_amount_slider() {
    let rt = runtime();
    let y = |key: &str| rt.find(key).unwrap_or_else(|| panic!("{key}")).1;
    assert!(y("choice-0") < y("slider-10"));
}

#[test]
fn each_section_shows_an_amount_label_left_of_its_slider() {
    let rt = runtime();
    let elements = rt.elements();
    let rect = |key: String| elements.iter().find(|e| e.key.as_deref() == Some(&key)).unwrap_or_else(|| panic!("{key}")).rect;
    let amounts: Vec<[f32; 4]> = elements.iter().filter(|e| e.text.as_deref() == Some("Amount")).map(|e| e.rect).collect();

    for i in 9..=13 {
        let slider = rect(format!("slider-{i}"));
        let on_row = amounts.iter().any(|a| a[0] + a[2] <= slider[0] && a[1] >= slider[1] && a[1] + a[3] <= slider[1] + slider[3]);
        assert!(on_row, "no Amount label left of slider-{i} {slider:?}: {amounts:?}");
    }
}

#[test]
fn the_graph_gives_up_height_before_the_body_scrolls() {
    for (w, h, want) in [(1280.0, 760.0, Some(GRAPH_H)), (1280.0, 600.0, None), (900.0, 700.0, None), (720.0, 560.0, Some(MIN_GRAPH_H))] {
        let mut s = State::new();
        s.dialog = Some(Dialog::new(Kind::Mastering));
        let mut rt = Runtime::new(s, crate::view::view, (w, h), Env::new(true, 1.0));
        for t in [0.0, 1.0, 2.0] {
            rt.frame(t);
        }
        let elements = rt.elements();
        let rect = |key: &str| elements.iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key}")).rect;
        let (graph, body, last) = (rect("mastering-graph"), rect("effect-body"), rect("row-13"));
        let (end, room) = (last[1] + last[3] + theme::SPACE_L, body[1] + body[3]);

        match want {
            Some(want) => assert_eq!(graph[3], want, "graph height at {w}x{h}"),
            None => {
                assert!(graph[3] > MIN_GRAPH_H && graph[3] < GRAPH_H, "graph {} at {w}x{h}", graph[3]);
                assert!((end - room).abs() < 0.5, "body content ends at {end}, body at {room} at {w}x{h}");
            }
        }
        if graph[3] > MIN_GRAPH_H {
            assert!(end <= room + 0.5, "body content ends {} pt below the body at {w}x{h}", end - room);
        }
    }
}
