use crate::app::State;
use crate::dialog::{Dialog, Kind};
use rune::{Env, Runtime};

fn runtime() -> Runtime<State> {
    let mut s = State::new();
    s.dialog = Some(Dialog::new(Kind::Limiter));
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

#[test]
fn link_channels_shows_under_the_sliders_and_toggles_only_its_own_value() {
    let mut rt = runtime();
    let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
    let wanted = ["choice-0", "row-0", "row-1", "row-2", "row-3", "limiter-link"];
    let order: Vec<&str> = keys.iter().map(String::as_str).filter(|k| wanted.contains(k)).collect();
    assert_eq!(order, wanted);
    let before = rt.state.dialog.as_ref().map(Dialog::values).expect("dialog");
    assert_eq!(before.values[4], 1.0, "linked by default");

    let (x, y) = rt.find("limiter-link").expect("checkbox");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);

    let mut want = before;
    want.values[4] = 0.0;
    assert_eq!(rt.state.dialog.as_ref().map(Dialog::values), Some(want));
}
