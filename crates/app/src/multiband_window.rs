use crate::app::State;
use crate::dialog::{Dialog, Param};
use crate::dialog_view::{changed, flip};
use crate::effect_window::light;
use crate::param_control::{Access, DIALOG, slider, value_control};
use crate::sheet_view::checkbox;
use crate::theme;
use rune::{El, col, el, row, text};
use std::ops::Range;

pub const WIDTH: f32 = 1000.0;
const COLUMN_W: f32 = 168.0;
const MASTER_W: f32 = 192.0;
const COLUMN_GAP: f32 = 24.0;
const SOLO_W: f32 = 52.0;
const UNIT_W: f32 = 28.0;
const COLUMN: Access = Access { slider_w: COLUMN_W, ..DIALOG };
const MASTER: Access = Access { slider_w: MASTER_W, ..DIALOG };
const BANDS: usize = 4;
const OUTPUT: usize = 0;
const CROSSOVERS: [usize; 3] = [1, 2, 3];
const BAND_PARAMS: usize = 5;
const FIRST_BAND: usize = 4;
const BAND_ORDER: [usize; BAND_PARAMS] = [0, 4, 1, 2, 3];
const LIMITER: Range<usize> = 24..28;
const BRICKWALL: usize = 28;
const SOLO_FLAG: usize = 4;
const LIMITER_FLAG: usize = 8;

pub fn body(d: &Dialog) -> El {
    let columns = (0..BANDS).fold(row().gap(COLUMN_GAP).items_start(), |r, b| r.child(band(d, b)));
    col().gap(20.0).child(crossovers(d)).child(columns.child(master(d)))
}

fn crossovers(d: &Dialog) -> El {
    let title = el().w(COLUMN_W).child(text("Crossover").font(theme::LABEL).color(theme::INK));
    CROSSOVERS.into_iter().fold(row().gap(COLUMN_GAP).items_center().child(title), |r, i| match d.params.get(i) {
        Some(p) => r.child(
            row()
                .key(format!("row-{i}"))
                .gap(6.0)
                .items_center()
                .child(text(p.label).font(theme::LABEL).color(theme::INK_DIM))
                .child(value_control(COLUMN, i, p, d.typing == Some(i)))
                .child(text(p.unit).font(theme::NUM).color(theme::INK_DIM)),
        ),
        None => r,
    })
}

fn band(d: &Dialog, b: usize) -> El {
    let header = row()
        .gap(6.0)
        .child(toggle(d, format!("band-{b}"), format!("Band {}", b + 1), b, true).grow(1.0).min_w(0.0))
        .child(toggle(d, format!("solo-{b}"), "Solo".to_string(), SOLO_FLAG + b, false).w(SOLO_W));
    let base = FIRST_BAND + BAND_PARAMS * b;
    controls(d, COLUMN, BAND_ORDER.map(|k| base + k), col().w(COLUMN_W).gap(10.0).child(header))
}

fn master(d: &Dialog) -> El {
    let limiter = col().gap(10.0).child(toggle(d, "limiter".to_string(), "Limiter".to_string(), LIMITER_FLAG, true).w_full());
    let brickwall = d.params.get(BRICKWALL).is_some_and(|p| p.current() >= 0.5);
    let options = col()
        .role("group")
        .label("Options")
        .gap(10.0)
        .child(text("Options").font(theme::LABEL).color(theme::INK))
        .child(checkbox("multiband-brickwall", "Brickwall Limiter", brickwall, |s| flip(s, BRICKWALL)));
    controls(d, MASTER, [OUTPUT], col().w(MASTER_W).gap(20.0)).child(controls(d, MASTER, LIMITER, limiter)).child(options)
}

fn controls(d: &Dialog, a: Access, indices: impl IntoIterator<Item = usize>, into: El) -> El {
    indices.into_iter().fold(into, |c, i| match d.params.get(i) {
        Some(p) => c.child(control(a, i, p, d.typing == Some(i))),
        None => c,
    })
}

fn control(a: Access, i: usize, p: &Param, typing: bool) -> El {
    col()
        .key(format!("row-{i}"))
        .gap(2.0)
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(el().grow(1.0).min_w(0.0).child(text(p.label).font(theme::LABEL).color(theme::INK_DIM).truncate()))
                .child(value_control(a, i, p, typing))
                .child(el().w(UNIT_W).child(text(p.unit).font(theme::NUM).color(theme::INK_DIM))),
        )
        .child(slider(a, i, p))
}

fn toggle(d: &Dialog, key: String, name: String, flag: usize, lit: bool) -> El {
    let on = d.bands_on[flag];
    let b = el()
        .key(key)
        .role("checkbox")
        .label(name.clone())
        .checked(on)
        .h(theme::CONTROL_H)
        .px(theme::BUTTON_PX)
        .gap(theme::SPACE_M)
        .items_center()
        .radius(theme::RADIUS)
        .focusable(true)
        .hover_fill(theme::CONTROL_HOVER)
        .on_press(move |s: &mut State| {
            if let Some(d) = &mut s.dialog {
                d.bands_on[flag] = !d.bands_on[flag];
            }
            changed(s);
        })
        .children(lit.then(|| light(on)))
        .child(text(name).font(theme::LABEL).color(if on { theme::INK } else { theme::INK_DIM }));
    if on { b.fill(theme::CONTROL_PRESS) } else { b.fill(theme::CONTROL) }
}

#[cfg(test)]
#[path = "multiband_window_tests.rs"]
mod tests;
