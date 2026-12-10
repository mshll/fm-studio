use crate::app::State;
use crate::dialog::Dialog;
use crate::dialog_view::{changed, flip};
use crate::param_control::{Access, DIALOG, control};
use crate::sheet_view::checkbox;
use crate::theme;
use rune::{El, col, el, row, text};

const LEFT: usize = 0;
const RIGHT: usize = 1;
const LINK: usize = 2;
const LEFT_ACCESS: Access = Access { changed: |s| linked(s, LEFT, RIGHT), ..DIALOG };
const RIGHT_ACCESS: Access = Access { changed: |s| linked(s, RIGHT, LEFT), ..DIALOG };

pub fn body(d: &Dialog) -> El {
    let slider = |a: Access, i: usize| d.params.get(i).map(|p| control(a, i, p, d.typing == Some(i)));
    let on = d.params.get(LINK).is_some_and(|p| p.current() >= 0.5);
    let link = row().gap(12.0).child(el().w(DIALOG.label_w)).child(checkbox("amplify-link", "Link Sliders", on, |s| flip(s, LINK)));
    col()
        .role("group")
        .label("Gain")
        .gap(12.0)
        .child(text("Gain").font(theme::LABEL).color(theme::INK))
        .children(slider(LEFT_ACCESS, LEFT))
        .children(slider(RIGHT_ACCESS, RIGHT))
        .child(link)
}

fn linked(s: &mut State, from: usize, to: usize) {
    if let Some(d) = &mut s.dialog {
        let on = d.params.get(LINK).is_some_and(|p| p.current() >= 0.5);
        d.follow(from, to, on);
    }
    changed(s);
}

#[cfg(test)]
#[path = "amplify_window_tests.rs"]
mod tests;
