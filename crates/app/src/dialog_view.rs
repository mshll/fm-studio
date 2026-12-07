use crate::app::State;
use crate::dialog::{Configure, Dialog, Param};
use crate::{effect_window, multi, theme};
use rune::{El, Phase, TextEdit, Tx, el, row, text, text_input};

const SLIDER_W: f32 = 168.0;
const FIELD_W: f32 = 64.0;

pub fn view(s: &State, d: &Dialog) -> El {
    effect_window::view(s, d)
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

#[derive(Clone, Copy)]
pub struct Access {
    pub key: &'static str,
    pub i: usize,
    pub param: fn(&mut State, usize) -> Option<&mut Param>,
    pub edit: fn(&mut State, usize) -> &mut TextEdit,
    pub changed: fn(&mut State),
}

pub fn changed(s: &mut State) {
    if s.dialog.as_ref().is_some_and(|d| matches!(d.configure, Some(Configure::Insert { .. } | Configure::Slot { .. }))) {
        multi::rack_dialog_changed(s);
    }
}

pub fn dialog_param(s: &mut State, i: usize) -> Option<&mut Param> {
    s.dialog.as_mut().and_then(|d| d.params.get_mut(i))
}

pub fn dialog_edit(s: &mut State, i: usize) -> &mut TextEdit {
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
