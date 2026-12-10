use crate::app::State;
use crate::dialog::{Configure, Dialog, Param};
use crate::param_control::Access;
use crate::{effect_window, multi, theme};
use rune::{El, TextEdit, Tx, el, text, text_input};

pub fn view(s: &State, d: &Dialog) -> El {
    effect_window::view(s, d)
}

pub fn button(key: &str, label: &str, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .h(theme::CONTROL_H)
        .min_w(theme::DIALOG_BUTTON_MIN_W)
        .px(theme::DIALOG_BUTTON_PX)
        .items_center()
        .justify_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL)
        .focusable(true)
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(on)
        .child(text(label.to_string()).font(theme::LABEL).color(theme::INK))
}

pub fn primary_button(key: &str, label: &str, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .h(theme::CONTROL_H)
        .min_w(theme::DIALOG_BUTTON_MIN_W)
        .px(theme::DIALOG_BUTTON_PX)
        .items_center()
        .justify_center()
        .radius(theme::RADIUS)
        .fill(theme::PRIMARY)
        .focusable(true)
        .hover_fill(theme::PRIMARY_HOVER)
        .press_fill(theme::PRIMARY_PRESS)
        .on_press_tx(on)
        .default_button()
        .child(text(label.to_string()).font(theme::LABEL).color(theme::PRIMARY_INK))
}

pub fn changed(s: &mut State) {
    if s.dialog.as_ref().is_some_and(|d| matches!(d.configure, Some(Configure::Insert { .. } | Configure::Slot { .. }))) {
        multi::rack_dialog_changed(s);
    }
}

pub fn flip(s: &mut State, i: usize) {
    if let Some(p) = dialog_param(s, i) {
        p.set(if p.current() >= 0.5 { 0.0 } else { 1.0 });
    }
    changed(s);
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

pub fn field(a: Access, i: usize, p: &Param, w: f32) -> El {
    let input = text_input(&p.edit, theme::NUM)
        .key(format!("{}field-{i}", a.prefix))
        .label(p.label)
        .single_line()
        .w_full()
        .on_edit(move |s: &mut State| (a.edit)(s, i))
        .on_input_change(move |s: &mut State, _| (a.changed)(s))
        .on_step(move |s: &mut State, steps, _| {
            if let Some(p) = (a.param)(s, i) {
                p.step_by(steps);
                (a.changed)(s);
            }
        })
        .on_focus_change(move |s: &mut State, focused, _| {
            if !focused && let Some(p) = (a.param)(s, i) {
                p.commit_text();
                (a.changed)(s);
            }
        });
    el().w(w).h(theme::FIELD_H).px(6.0).items_center().radius(theme::RADIUS_SM).fill(theme::LANE).child(input)
}
