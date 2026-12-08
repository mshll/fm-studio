use crate::app::State;
use crate::dialog::Dialog;
use crate::dialog_view::changed;
use crate::effect_window::choice;
use crate::param_control::{DIALOG, control};
use crate::sheet_view::checkbox;
use rune::{El, col, el, row};

const SLIDERS: [usize; 3] = [0, 1, 2];
const SIBILANCE_ONLY: usize = 3;

pub fn body(d: &Dialog) -> El {
    let sliders = SLIDERS.into_iter().filter_map(|i| d.params.get(i).map(|p| control(DIALOG, i, p, d.typing == Some(i))));
    let on = d.params.get(SIBILANCE_ONLY).is_some_and(|p| p.current() >= 0.5);
    let sibilance = row()
        .gap(12.0)
        .child(el().w(DIALOG.label_w))
        .child(checkbox("deesser-sibilance-only", "Output Sibilance Only", on, flip));
    col().gap(12.0).children(d.choice.as_ref().map(choice)).children(sliders).child(sibilance)
}

fn flip(s: &mut State) {
    if let Some(p) = s.dialog.as_mut().and_then(|d| d.params.get_mut(SIBILANCE_ONLY)) {
        p.set(if p.current() >= 0.5 { 0.0 } else { 1.0 });
    }
    changed(s);
}
