use crate::app::State;
use crate::dialog::{Dialog, Param};
use crate::dialog_view::changed;
use crate::effect_window::light;
use crate::param_control::{Access, DIALOG, slider, value_control};
use crate::theme;
use rune::{El, col, el, row, text};
use std::ops::Range;

pub const WIDTH: f32 = 760.0;
const COLUMN_W: f32 = 224.0;
const COLUMN_GAP: f32 = 24.0;
const SECTION: Access = Access { slider_w: COLUMN_W, ..DIALOG };
const SECTIONS: [(&str, Range<usize>); 4] = [("AutoGate", 0..4), ("Compressor", 4..9), ("Expander", 9..11), ("Limiter", 11..13)];
const COLUMNS: [Range<usize>; 3] = [0..1, 1..2, 2..4];

pub fn body(d: &Dialog) -> El {
    COLUMNS.iter().fold(row().gap(COLUMN_GAP).items_start(), |r, sections| {
        r.child(sections.clone().fold(col().w(COLUMN_W).gap(20.0), |c, k| c.child(section(d, k))))
    })
}

fn section(d: &Dialog, k: usize) -> El {
    let (name, params) = &SECTIONS[k];
    params.clone().fold(col().gap(10.0).child(toggle(k, name, d.bands_on[k])), |c, i| match d.params.get(i) {
        Some(p) => c.child(control(i, p, d.typing == Some(i))),
        None => c,
    })
}

fn control(i: usize, p: &Param, typing: bool) -> El {
    col()
        .key(format!("row-{i}"))
        .gap(2.0)
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(el().grow(1.0).min_w(0.0).child(text(p.label).font(theme::LABEL).color(theme::INK_DIM).truncate()))
                .child(value_control(SECTION, i, p, typing))
                .child(el().w(28.0).child(text(p.unit).font(theme::NUM).color(theme::INK_DIM))),
        )
        .child(slider(SECTION, i, p))
}

fn toggle(k: usize, name: &'static str, on: bool) -> El {
    let b = el()
        .key(format!("section-{k}"))
        .role("checkbox")
        .label(name)
        .checked(on)
        .w_full()
        .h(theme::CONTROL_H)
        .px(theme::BUTTON_PX)
        .gap(theme::SPACE_M)
        .items_center()
        .radius(theme::RADIUS)
        .focusable(true)
        .hover_fill(theme::CONTROL_HOVER)
        .on_press(move |s: &mut State| {
            if let Some(d) = &mut s.dialog {
                d.bands_on[k] = !d.bands_on[k];
            }
            changed(s);
        })
        .child(light(on))
        .child(text(name).font(theme::LABEL).color(if on { theme::INK } else { theme::INK_DIM }));
    if on { b.fill(theme::CONTROL_PRESS) } else { b.fill(theme::CONTROL) }
}

#[cfg(test)]
#[path = "dynamics_window_tests.rs"]
mod tests;
