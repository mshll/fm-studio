use super::*;
use crate::dialog::Kind;
use rune::{Env, Runtime};

const RATIO: usize = 5;

fn runtime() -> Runtime<State> {
    let mut s = State::new();
    s.dialog = Some(Dialog::new(Kind::Dynamics));
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn sections_on(rt: &Runtime<State>) -> Vec<bool> {
    rt.state.dialog.as_ref().map(|d| d.values().bands_on[..4].to_vec()).expect("dialog")
}

fn click(rt: &mut Runtime<State>, x: f32, y: f32) {
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

#[test]
fn dynamics_opens_in_the_shared_frame_with_four_sections_and_every_control() {
    let rt = runtime();
    let keys: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key).collect();
    let sections = (0..4).map(|k| format!("section-{k}"));
    let controls = (0..13).flat_map(|i| [format!("slider-{i}"), format!("value-{i}")]);
    for want in ["effect-presets".to_string()].into_iter().chain(sections).chain(controls) {
        assert!(keys.contains(&want), "{want} missing");
    }
}

#[test]
fn a_section_header_turns_only_that_section_on_or_off() {
    let mut rt = runtime();
    let before = sections_on(&rt);
    let (x, y) = rt.find("section-0").expect("AutoGate");

    click(&mut rt, x, y);

    let mut want = before.clone();
    want[0] = !want[0];
    assert_eq!(sections_on(&rt), want);
}

#[test]
fn a_column_slider_spans_its_whole_range_across_the_column() {
    let mut rt = runtime();
    let (x, y) = rt.find(&format!("slider-{RATIO}")).expect("ratio slider");

    click(&mut rt, x + COLUMN_W / 2.0 - 9.0, y + 6.0);

    let ratio = rt.state.dialog.as_ref().map(|d| d.params[RATIO].current()).expect("dialog");
    assert!(ratio > 7.9, "{ratio}");
}
