use crate::dialog::Dialog;
use crate::dialog_view::flip;
use crate::effect_window::choice;
use crate::param_control::{DIALOG, control};
use crate::sheet_view::checkbox;
use rune::{El, col, el, row};

const SLIDERS: [usize; 3] = [0, 1, 2];
const SIBILANCE_ONLY: usize = 3;

pub fn body(d: &Dialog) -> El {
    let sliders = SLIDERS.into_iter().filter_map(|i| d.params.get(i).map(|p| control(DIALOG, i, p, d.typing == Some(i))));
    let on = d.params.get(SIBILANCE_ONLY).is_some_and(|p| p.current() >= 0.5);
    let sibilance =
        row()
            .gap(12.0)
            .child(el().w(DIALOG.label_w))
            .child(checkbox("deesser-sibilance-only", "Output Sibilance Only", on, |s| flip(s, SIBILANCE_ONLY)));
    col().gap(12.0).children(d.choice.as_ref().map(choice)).children(sliders).child(sibilance)
}
