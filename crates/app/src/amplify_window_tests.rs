use crate::app::State;
use crate::dialog::{Dialog, Kind, Values};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

fn runtime() -> Runtime<State> {
    let mut s = State::new();
    s.dialog = Some(Dialog::new(Kind::Amplify));
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn values(rt: &Runtime<State>) -> Values {
    rt.state.dialog.as_ref().map(Dialog::values).expect("dialog")
}

fn nudge(rt: &mut Runtime<State>, slider: &str) {
    rt.update(|_, tx| tx.focus(slider, true));
    rt.key(KeyEvent { key: Key::Right, mods: Mods::default() });
    rt.frame(0.0);
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).expect(key);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

#[test]
fn left_right_and_link_sliders_show_in_audition_order_with_link_on() {
    let rt = runtime();
    let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
    let wanted = ["row-0", "row-1", "amplify-link"];
    let order: Vec<&str> = keys.iter().map(String::as_str).filter(|k| wanted.contains(k)).collect();
    assert_eq!(order, wanted);
    assert_eq!(values(&rt).values, [0.0, 0.0, 1.0]);
}

#[test]
fn linked_sliders_move_together_and_unlinked_ones_alone() {
    let mut rt = runtime();
    nudge(&mut rt, "slider-1");
    assert_eq!(values(&rt).values, [0.5, 0.5, 1.0]);

    click(&mut rt, "amplify-link");
    nudge(&mut rt, "slider-0");

    assert_eq!(values(&rt).values, [1.0, 0.5, 0.0]);
}

#[test]
fn turning_link_on_keeps_the_offset_and_a_linked_nudge_moves_both_by_one_step() {
    let mut rt = runtime();
    click(&mut rt, "amplify-link");
    for _ in 0..6 {
        nudge(&mut rt, "slider-0");
    }
    nudge(&mut rt, "slider-1");
    nudge(&mut rt, "slider-1");

    click(&mut rt, "amplify-link");
    assert_eq!(values(&rt).values, [3.0, 1.0, 1.0]);
    nudge(&mut rt, "slider-0");

    assert_eq!(values(&rt).values, [3.5, 1.5, 1.0]);
}

#[test]
fn typing_a_linked_value_moves_the_other_by_the_same_amount() {
    let mut rt = runtime();
    click(&mut rt, "amplify-link");
    nudge(&mut rt, "slider-1");
    nudge(&mut rt, "slider-1");
    click(&mut rt, "amplify-link");

    rt.update(|s, _| {
        if let Some(d) = &mut s.dialog {
            d.params[0].edit.replace_text("4");
        }
        super::linked(s, 0, 1);
    });

    assert_eq!(values(&rt).values, [4.0, 5.0, 1.0]);
}
