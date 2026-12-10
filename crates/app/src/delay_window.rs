use crate::app::State;
use crate::dialog::Dialog;
use crate::dialog_view::changed;
use crate::effect_window::choice;
use crate::param_control::{DIALOG, control};
use crate::sheet_view::checkbox;
use crate::theme;
use rune::{El, col, el, row, text};

const CHANNELS: [(&str, usize); 2] = [("Left Channel", 0), ("Right Channel", 3)];

pub fn body(d: &Dialog) -> El {
    let body = CHANNELS.into_iter().fold(col().gap(20.0), |body, (title, base)| body.child(channel(d, title, base)));
    body.children(d.choice.as_ref().map(choice))
}

fn channel(d: &Dialog, title: &'static str, base: usize) -> El {
    let slider = |i: usize| d.params.get(i).map(|p| control(DIALOG, i, p, d.typing == Some(i)));
    let invert = base + 1;
    let on = d.params.get(invert).is_some_and(|p| p.current() >= 0.5);
    let toggle = row().gap(12.0).child(el().w(DIALOG.label_w)).child(checkbox(
        &format!("delay-invert-{base}"),
        "Invert",
        on,
        move |s: &mut State| flip(s, invert),
    ));
    col()
        .role("group")
        .label(title)
        .gap(12.0)
        .child(text(title).font(theme::LABEL).color(theme::INK))
        .children(slider(base))
        .children(slider(base + 2))
        .child(toggle)
}

fn flip(s: &mut State, i: usize) {
    if let Some(p) = s.dialog.as_mut().and_then(|d| d.params.get_mut(i)) {
        p.set(if p.current() >= 0.5 { 0.0 } else { 1.0 });
    }
    changed(s);
}
