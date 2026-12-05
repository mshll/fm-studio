use crate::app::State;
use crate::dialog::{Configure, Dialog, EQ_BANDS, Kind, Param};
use crate::{multi, sheet, theme};
use fm_studio_engine::{BandKind, Eq};
use rune::{El, Phase, TextEdit, Tx, col, el, row, text, text_input};

const WIDTH: f32 = 440.0;
const EQ_WIDTH: f32 = 600.0;
const LABEL_W: f32 = 128.0;
const SLIDER_W: f32 = 168.0;
const FIELD_W: f32 = 64.0;
const EQ_FIELD_W: f32 = 76.0;

pub fn view(s: &State, d: &Dialog) -> El {
    let mut panel = col()
        .key("effect-dialog")
        .role("dialog")
        .label(d.kind.name())
        .w(if d.kind == Kind::Eq { EQ_WIDTH } else { WIDTH })
        .padding(20.0)
        .gap(16.0)
        .radius(theme::PANEL_RADIUS)
        .fill(theme::PANEL)
        .border(1.0, theme::HAIRLINE)
        .modal(false, |s: &mut State| s.close_dialog())
        .child(text(d.kind.name()).font(theme::TITLE).color(theme::INK));
    if let Some(note) = &d.note {
        panel = panel.child(text(format!("Noise print: {note}")).font(theme::NUM).color(theme::INK_DIM).truncate());
    }
    if let Some(c) = &d.choice {
        panel = panel.child(
            row()
                .items_center()
                .child(text(c.label).font(theme::LABEL).color(theme::INK_DIM).w(LABEL_W))
                .child(segmented(c.options, c.index)),
        );
    }
    panel = if d.kind == Kind::Eq {
        panel.child(eq_grid(d))
    } else {
        d.shown().into_iter().fold(panel, |p, i| match d.params.get(i) {
            Some(param) => p.child(param_row(Access::dialog(i), param, LABEL_W)),
            None => p,
        })
    };
    let footer = if d.configure.is_some() {
        row()
            .gap(8.0)
            .items_center()
            .child(el().grow(1.0))
            .child(button("dialog-cancel", "Cancel", |s, _| s.close_dialog()))
            .child(button("dialog-ok", "OK", |s, _| sheet::confirm_configure(s)).default_button())
    } else {
        let previewing = s.fx.previewing || s.fx.rendering_preview;
        row()
            .gap(8.0)
            .items_center()
            .child(button("dialog-preview", if previewing { "Stop" } else { "Preview" }, |s, _| s.toggle_preview()))
            .child(el().grow(1.0))
            .child(button("dialog-cancel", "Cancel", |s, _| s.close_dialog()))
            .child(button("dialog-apply", "Apply", |s, tx| {
                s.apply_dialog();
                s.sync_title(tx);
            })
            .default_button())
    };
    el().key("effect-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(theme::SCRIM)
        .center()
        .child(panel.child(footer))
}

pub fn button(key: &str, label: &str, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(12.0)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL)
        .focusable(true)
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(on)
        .child(text(label.to_string()).font(theme::LABEL).color(theme::INK))
}

fn segmented(options: &'static [&'static str], index: usize) -> El {
    options.iter().enumerate().fold(
        row().role("radiogroup").h(28.0).padding(2.0).gap(2.0).items_center().radius(theme::RADIUS).fill(theme::CONTROL),
        |r, (i, label)| {
            let on = i == index;
            let b = el()
                .key(format!("choice-{i}"))
                .role("radio")
                .label(*label)
                .checked(on)
                .h(24.0)
                .px(10.0)
                .items_center()
                .radius(theme::RADIUS - 2.0)
                .focusable(true)
                .child(text(label.to_string()).font(theme::LABEL).color(if on { theme::INK } else { theme::INK_DIM }));
            let b = if on { b.fill(theme::CONTROL_PRESS) } else { b.hover_fill(theme::CONTROL_HOVER) };
            r.child(b.on_press(move |s: &mut State| {
                if let Some(c) = s.dialog.as_mut().and_then(|d| d.choice.as_mut()) {
                    c.index = i;
                }
                changed(s);
            }))
        },
    )
}

#[derive(Clone, Copy)]
pub struct Access {
    pub key: &'static str,
    pub i: usize,
    pub param: fn(&mut State, usize) -> Option<&mut Param>,
    pub edit: fn(&mut State, usize) -> &mut TextEdit,
    pub changed: fn(&mut State),
}

impl Access {
    fn dialog(i: usize) -> Access {
        Access { key: "", i, param: dialog_param, edit: dialog_edit, changed }
    }
}

pub fn changed(s: &mut State) {
    if s.dialog.as_ref().is_some_and(|d| matches!(d.configure, Some(Configure::Insert { .. } | Configure::Slot { .. }))) {
        multi::rack_dialog_changed(s);
    }
}

fn dialog_param(s: &mut State, i: usize) -> Option<&mut Param> {
    s.dialog.as_mut().and_then(|d| d.params.get_mut(i))
}

fn dialog_edit(s: &mut State, i: usize) -> &mut TextEdit {
    let State { dialog, spare_edit, .. } = s;
    match dialog.as_mut().and_then(|d| d.params.get_mut(i)) {
        Some(p) => &mut p.edit,
        None => spare_edit,
    }
}

pub fn field(a: Access, p: &Param, w: f32) -> El {
    let input = text_input(&p.edit, theme::NUM)
        .key(format!("{}field-{}", a.key, a.i))
        .label(p.label)
        .single_line()
        .w_full()
        .on_edit(move |s: &mut State| (a.edit)(s, a.i))
        .on_input_change(move |s: &mut State, _| (a.changed)(s))
        .on_step(move |s: &mut State, steps, _| step(a, s, steps))
        .on_focus_change(move |s: &mut State, focused, _| {
            if !focused && let Some(p) = (a.param)(s, a.i) {
                p.commit_text();
                (a.changed)(s);
            }
        });
    el().w(w).h(24.0).px(6.0).items_center().radius(4.0).fill(theme::LANE).border(1.0, theme::HAIRLINE).child(input)
}

fn slider(a: Access, p: &Param) -> El {
    let frac = p.frac();
    let x = frac * (SLIDER_W - 10.0);
    el().key(format!("{}slider-{}", a.key, a.i))
        .role("slider")
        .label(p.label)
        .range_value(f64::from(p.value), f64::from(p.min), f64::from(p.max))
        .range_step(f64::from(p.step))
        .w(SLIDER_W)
        .h(20.0)
        .child(el().w(SLIDER_W - 10.0).h(2.0).radius(1.0).fill(theme::HAIRLINE).absolute(5.0, 9.0))
        .child(el().w(x).h(2.0).radius(1.0).fill(theme::INK_DIM).absolute(5.0, 9.0))
        .child(el().w(10.0).h(10.0).radius(5.0).fill(theme::INK).absolute(x, 5.0))
        .on_drag(move |s: &mut State, d: &mut rune::Drag, _| {
            if d.phase != Phase::Up
                && let Some(p) = (a.param)(s, a.i)
            {
                p.set_frac((d.x - 5.0) / (d.w - 10.0).max(1.0));
                (a.changed)(s);
            }
        })
        .on_step(move |s: &mut State, steps, _| step(a, s, steps))
}

fn step(a: Access, s: &mut State, steps: i32) {
    if let Some(p) = (a.param)(s, a.i) {
        p.step_by(steps);
        (a.changed)(s);
    }
}

pub fn param_row(a: Access, p: &Param, label_w: f32) -> El {
    row()
        .gap(10.0)
        .items_center()
        .child(text(p.label).font(theme::LABEL).color(theme::INK_DIM).w(label_w - 10.0))
        .child(slider(a, p))
        .child(field(a, p, FIELD_W))
        .child(text(p.unit).font(theme::NUM).color(theme::INK_DIM))
}

fn band_name(kind: BandKind) -> &'static str {
    match kind {
        BandKind::LowShelf => "Low shelf",
        BandKind::Peak => "Peak",
        BandKind::HighShelf => "High shelf",
    }
}

fn eq_grid(d: &Dialog) -> El {
    let kinds = Eq::default().bands.map(|b| b.kind);
    let header = (0..EQ_BANDS).fold(row().gap(8.0).child(el().w(LABEL_W - 8.0)), |r, b| {
        let on = d.bands_on[b];
        let check = el()
            .w(12.0)
            .h(12.0)
            .radius(3.0)
            .border(1.0, theme::INK_DIM)
            .fill(if on { theme::WAVE } else { theme::LANE });
        r.child(
            row()
                .key(format!("band-{b}"))
                .role("checkbox")
                .label(band_name(kinds[b]))
                .checked(on)
                .focusable(true)
                .w(EQ_FIELD_W)
                .gap(6.0)
                .items_center()
                .child(check)
                .child(text(band_name(kinds[b])).font(theme::LABEL).color(if on { theme::INK } else { theme::INK_DIM }))
                .on_press(move |s: &mut State| {
                    if let Some(d) = &mut s.dialog {
                        d.bands_on[b] = !d.bands_on[b];
                    }
                    changed(s);
                }),
        )
    });
    let rows = [("Frequency", "Hz"), ("Gain", "dB"), ("Q", "")].into_iter().enumerate().map(|(k, (label, unit))| {
        (0..EQ_BANDS).fold(
            row().gap(8.0).items_center().child(
                row()
                    .w(LABEL_W - 8.0)
                    .gap(4.0)
                    .child(text(label).font(theme::LABEL).color(theme::INK_DIM))
                    .child(text(unit).font(theme::NUM).color(theme::INK_DIM)),
            ),
            |r, b| match d.params.get(b * 3 + k) {
                Some(p) => r.child(field(Access::dialog(b * 3 + k), p, EQ_FIELD_W)),
                None => r,
            },
        )
    });
    rows.fold(col().gap(8.0).child(header), El::child)
}
