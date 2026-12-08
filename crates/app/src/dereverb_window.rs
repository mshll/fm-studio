use crate::app::State;
use crate::dialog::Dialog;
use crate::dialog_view::changed;
use crate::effect_window::choice;
use crate::param_control::{DIALOG, control};
use crate::sheet_view::checkbox;
use rune::{El, col, el, row};

const AMOUNT: usize = 0;
const GAIN: usize = 1;
const AUTO_GAIN: usize = 2;

pub fn body(d: &Dialog) -> El {
    let slider = |i: usize| d.params.get(i).map(|p| control(DIALOG, i, p, d.typing == Some(i)));
    let on = d.params.get(AUTO_GAIN).is_some_and(|p| p.current() >= 0.5);
    let auto = row().gap(12.0).child(el().w(DIALOG.label_w)).child(checkbox("dereverb-auto-gain", "Auto Gain", on, flip));
    col().gap(12.0).children(slider(AMOUNT)).children(d.choice.as_ref().map(choice)).children(slider(GAIN)).child(auto)
}

fn flip(s: &mut State) {
    if let Some(p) = s.dialog.as_mut().and_then(|d| d.params.get_mut(AUTO_GAIN)) {
        p.set(if p.current() >= 0.5 { 0.0 } else { 1.0 });
    }
    changed(s);
}

#[cfg(test)]
#[path = "dereverb_window_tests.rs"]
mod tests;
