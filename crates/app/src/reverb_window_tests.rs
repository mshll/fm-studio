use super::*;
use crate::app::State;
use crate::dialog::Kind;
use rune::{Env, Key, KeyEvent, Mods, Runtime};

fn runtime() -> Runtime<State> {
    let mut s = State::new();
    s.dialog = Some(Dialog::new(Kind::Reverb));
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn values(rt: &Runtime<State>) -> Vec<f32> {
    rt.state.dialog.as_ref().map(|d| d.values().values).expect("dialog")
}

#[test]
fn both_groups_show_their_controls_in_audition_order() {
    let rt = runtime();
    let elements = rt.elements();
    let groups: Vec<_> = elements.iter().filter(|e| e.role == "group").filter_map(|e| e.label.as_deref()).collect();
    let rows: Vec<_> = elements.iter().filter_map(|e| e.key.as_deref()?.strip_prefix("row-")).collect();

    assert_eq!(groups, ["Characteristics", "Output Level"]);
    assert_eq!(rows, ["2", "6", "7", "3", "1", "0", "5", "4", "9", "10"]);
}

#[test]
fn a_control_changes_only_its_own_value() {
    let mut rt = runtime();
    let mut want = values(&rt);
    rt.update(|_, tx| tx.focus("slider-2", true));

    rt.key(KeyEvent { key: Key::Right, mods: Mods::default() });
    rt.frame(0.0);

    want[2] += 1.0;
    assert_eq!(values(&rt), want);
}
