use crate::dialog::Dialog;
use crate::dialog_view::flip;
use crate::effect_window::choice;
use crate::param_control::{DIALOG, control};
use crate::sheet_view::checkbox;
use rune::{El, col, el, row};

const SLIDERS: [usize; 4] = [0, 1, 2, 3];
const LINK: usize = 4;

pub fn body(d: &Dialog) -> El {
    let sliders = SLIDERS.into_iter().filter_map(|i| d.params.get(i).map(|p| control(DIALOG, i, p, d.typing == Some(i))));
    let on = d.params.get(LINK).is_some_and(|p| p.current() >= 0.5);
    let link = row().gap(12.0).child(el().w(DIALOG.label_w)).child(checkbox("limiter-link", "Link Channels", on, |s| flip(s, LINK)));
    col().gap(12.0).children(d.choice.as_ref().map(choice)).children(sliders).child(link)
}

#[cfg(test)]
#[path = "limiter_window_tests.rs"]
mod tests;
