use super::*;
use crate::dialog::Kind;
use rune::{Env, Runtime};

fn runtime() -> Runtime<State> {
    let mut s = State::new();
    s.dialog = Some(Dialog::new(Kind::Multiband));
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn keys(rt: &Runtime<State>) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.key).collect()
}

fn flags(rt: &Runtime<State>) -> [bool; 9] {
    rt.state.dialog.as_ref().map(|d| d.values().bands_on).expect("dialog")
}

fn flips_only(key: &str, flag: usize) {
    let mut rt = runtime();
    let before = flags(&rt);
    let (x, y) = rt.find(key).expect(key);

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);

    let mut want = before;
    want[flag] = !want[flag];
    assert_eq!(flags(&rt), want, "{key}");
}

#[test]
fn every_band_column_shows_both_toggles_and_its_five_controls() {
    let keys = keys(&runtime());
    for b in 0..4 {
        let base = 4 + 5 * b;
        let controls = (base..base + 5).flat_map(|i| [format!("slider-{i}"), format!("value-{i}")]);
        for want in [format!("band-{b}"), format!("solo-{b}")].into_iter().chain(controls) {
            assert!(keys.contains(&want), "{want} missing");
        }
    }
}

#[test]
fn the_crossover_row_has_a_field_for_each_crossover() {
    let keys = keys(&runtime());
    for i in [1, 2, 3] {
        assert!(keys.contains(&format!("value-{i}")), "crossover {i} missing");
    }
}

#[test]
fn the_master_column_shows_output_gain_and_the_limiter() {
    let keys = keys(&runtime());
    let controls = std::iter::once(0).chain(24..28).flat_map(|i| [format!("slider-{i}"), format!("value-{i}")]);
    for want in std::iter::once("limiter".to_string()).chain(controls) {
        assert!(keys.contains(&want), "{want} missing");
    }
}

#[test]
fn a_band_header_bypasses_only_that_band() {
    for b in 0..4 {
        flips_only(&format!("band-{b}"), b);
    }
}

#[test]
fn solo_flips_only_that_band_solo() {
    for b in 0..4 {
        flips_only(&format!("solo-{b}"), 4 + b);
    }
}

#[test]
fn the_limiter_header_flips_only_the_limiter() {
    flips_only("limiter", 8);
}

#[test]
fn the_brickwall_option_toggles_only_the_limiter_mode() {
    let mut rt = runtime();
    let before = rt.state.dialog.as_ref().map(Dialog::values).expect("dialog");
    assert_eq!(before.values[28], 0.0, "off by default, as in Audition");
    let (x, y) = rt.find("multiband-brickwall").expect("checkbox");

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);

    let mut want = before;
    want.values[28] = 1.0;
    assert_eq!(rt.state.dialog.as_ref().map(Dialog::values), Some(want));
}
