use super::*;
use crate::dialog::Kind;
use rune::{Env, Mods, Runtime};

const PEAK_3: usize = 4;

fn runtime() -> Runtime<State> {
    let mut s = State::new();
    s.dialog = Some(Dialog::new(Kind::Eq));
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn value(rt: &Runtime<State>, i: usize) -> f32 {
    rt.state.dialog.as_ref().map(|d| d.params[i].current()).expect("dialog")
}

fn handle(rt: &Runtime<State>, band: usize) -> Option<(f32, f32)> {
    rt.find(&format!("eq-handle-{band}"))
}

fn key(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(0.0);
}

#[test]
fn the_eq_opens_in_the_shared_frame_with_a_graph_and_band_columns() {
    let rt = runtime();
    let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
    for want in ["effect-presets", "eq-graph", "band-0", "band-8", "eq-slope-0", "eq-range-1", "slider-27"] {
        assert!(keys.iter().any(|k| k == want), "{want} missing");
    }
}

#[test]
fn dragging_a_handle_right_and_up_raises_its_frequency_and_gain() {
    let mut rt = runtime();
    let (x, y) = handle(&rt, PEAK_3).expect("handle");

    rt.pointer_down(x, y);
    rt.pointer_move(x + 30.0, y - 20.0);
    rt.pointer_move(x + 60.0, y - 40.0);
    rt.pointer_up(x + 60.0, y - 40.0);
    rt.frame(0.0);

    assert!(value(&rt, PEAK_3 * 3) > 1_000.0, "frequency {}", value(&rt, PEAK_3 * 3));
    assert!(value(&rt, PEAK_3 * 3 + 1) > 3.0, "gain {}", value(&rt, PEAK_3 * 3 + 1));
    assert_eq!(rt.state.dialog.as_ref().and_then(|d| d.graph.grab), None);
}

#[test]
fn a_press_away_from_every_handle_changes_nothing() {
    let mut rt = runtime();
    let (x, y) = handle(&rt, PEAK_3).expect("handle");
    let before = rt.state.dialog.as_ref().map(Dialog::values);

    rt.pointer_down(x, y + 60.0);
    rt.pointer_move(x + 60.0, y);
    rt.pointer_up(x + 60.0, y);
    rt.frame(0.0);

    assert_eq!(rt.state.dialog.as_ref().map(Dialog::values), before);
}

#[test]
fn the_wheel_over_a_handle_changes_its_q_and_over_a_pass_handle_its_slope() {
    let mut s = State::new();
    let mut d = Dialog::new(Kind::Eq);
    d.bands_on[0] = true;
    s.dialog = Some(d);
    let axes = Axes { w: GRAPH_W, h: GRAPH_H, nyquist: 24_000.0, range_db: 30.0 };
    let at = |s: &State, band: usize| {
        let values = s.dialog.as_ref().map(Dialog::values).expect("dialog");
        eq_graph::handles(&values, 48_000, &axes).into_iter().find(|h| h.band == band).expect("handle")
    };
    let notch_up = |s: &mut State, band: usize| {
        let h = at(s, band);
        graph_wheel(s, &WheelEvent::new(0.0, -1.0).at(h.x, h.y), 48_000, axes, (0.0, 0.0))
    };

    assert!(notch_up(&mut s, PEAK_3));
    assert!(notch_up(&mut s, 0));
    if let Some(d) = &mut s.dialog {
        d.params[PEAK_3 * 3 + 1].set(12.0);
        d.params[PEAK_3 * 3 + 2].set(4.0);
    }
    assert!(notch_up(&mut s, PEAK_3));
    assert!(notch_up(&mut s, 1));

    let d = s.dialog.as_ref().expect("dialog");
    assert!((d.params[PEAK_3 * 3 + 2].current() - 4.76).abs() < 0.01, "q {}", d.params[PEAK_3 * 3 + 2].current());
    assert_eq!(d.params[1].current(), 30.0);
    assert_eq!(d.params[5].current(), 1.0, "a shelf keeps its order");
}

#[test]
fn the_shelf_order_toggle_picks_first_or_second_order() {
    let mut rt = runtime();
    assert_eq!((value(&rt, 5), value(&rt, 23)), (1.0, 1.0));
    let (x, y) = rt.find("eq-order-7-2").expect("second order");

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);

    assert_eq!((value(&rt, 5), value(&rt, 23)), (1.0, 2.0));
    assert!(rt.find("eq-order-1").is_some());
}

#[test]
fn arrow_keys_on_a_handle_move_frequency_gain_and_with_alt_q() {
    let mut rt = runtime();
    rt.update(|_, tx| tx.focus(format!("eq-handle-{PEAK_3}"), true));

    key(&mut rt, Key::Right, Mods::default());
    key(&mut rt, Key::Up, Mods::default());
    key(&mut rt, Key::Up, Mods { alt: true, ..Mods::default() });

    assert!(value(&rt, PEAK_3 * 3) > 800.0);
    assert!((value(&rt, PEAK_3 * 3 + 1) - 0.1).abs() < 1e-4);
    assert!(value(&rt, PEAK_3 * 3 + 2) > 2.0);
}

#[test]
fn switching_a_band_off_hides_its_handle() {
    let mut rt = runtime();
    let (x, y) = rt.find(&format!("band-{PEAK_3}")).expect("band button");

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);

    assert_eq!(rt.state.dialog.as_ref().map(|d| d.bands_on[PEAK_3]), Some(false));
    assert!(handle(&rt, PEAK_3).is_none());
}

#[test]
fn the_96_db_range_draws_a_gain_closer_to_the_middle() {
    let mut rt = runtime();
    rt.update(|s, _| {
        if let Some(d) = &mut s.dialog {
            d.params[PEAK_3 * 3 + 1].set(12.0);
        }
    });
    rt.frame(5.0);
    let narrow = handle(&rt, PEAK_3).expect("handle").1;
    let (x, y) = rt.find("eq-range-1").expect("range");

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(10.0);

    assert!(handle(&rt, PEAK_3).expect("handle").1 > narrow);
}

#[test]
fn a_batch_step_draws_the_graph_at_the_rate_it_will_run_at() {
    let at = |rate: u32| {
        let mut s = State::new();
        let mut d = Dialog::configure(&Values::of(Kind::Eq), crate::dialog::Configure::Step(0));
        d.set_rate(rate);
        s.dialog = Some(d);
        let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
        rt.frame(0.0);
        handle(&rt, PEAK_3).expect("handle").0
    };

    assert!(at(22_050) > at(48_000) + 1.0, "{} vs {}", at(22_050), at(48_000));
}
