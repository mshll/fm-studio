use super::*;
use crate::app::State;
use crate::dialog::Kind;
use rune::{Env, Key, KeyEvent, Mods, Runtime};

fn runtime() -> Runtime<State> {
    let mut s = State::new();
    s.dialog = Some(Dialog::new(Kind::DeReverb));
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn values(rt: &Runtime<State>) -> crate::dialog::Values {
    rt.state.dialog.as_ref().map(Dialog::values).expect("dialog")
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).expect(key);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

#[test]
fn focus_amount_auto_gain_and_gain_show_in_audition_order() {
    let rt = runtime();
    let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
    let wanted = ["choice-0", "choice-4", "row-0", "dereverb-auto-gain", "row-1"];

    let order: Vec<&str> = keys.iter().map(String::as_str).filter(|k| wanted.contains(k)).collect();

    assert_eq!(order, wanted);
}

#[test]
fn a_control_changes_only_its_own_value() {
    let mut rt = runtime();
    let mut want = values(&rt);
    rt.update(|_, tx| tx.focus("slider-0", true));

    rt.key(KeyEvent { key: Key::Right, mods: Mods::default() });
    rt.frame(0.0);

    want.values[AMOUNT] += 1.0;
    assert_eq!(values(&rt), want);
}

#[test]
fn picking_a_focus_segment_sets_the_choice() {
    let mut rt = runtime();
    let mut want = values(&rt);

    click(&mut rt, "choice-3");

    want.choice = 3;
    assert_eq!(values(&rt), want);
}

#[test]
fn the_checkbox_flips_only_auto_gain() {
    let mut rt = runtime();
    let mut want = values(&rt);

    click(&mut rt, "dereverb-auto-gain");

    want.values[AUTO_GAIN] = 0.0;
    assert_eq!(values(&rt), want);
}

#[test]
fn gain_is_dimmed_and_ignores_keys_while_auto_gain_is_on() {
    let mut rt = runtime();
    let want = values(&rt);
    assert_eq!(want.values[AUTO_GAIN], 1.0);
    assert!(rt.find("slider-1").is_some());

    rt.update(|_, tx| tx.focus("slider-1", true));
    rt.key(KeyEvent { key: Key::Right, mods: Mods::default() });
    rt.frame(0.0);

    assert_eq!(values(&rt), want);
}
