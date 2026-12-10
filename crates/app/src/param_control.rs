use crate::app::State;
use crate::dialog::{Param, format_number, log_ticks_spaced, tick_decimals, ticks_spaced};
use crate::dialog_view::{changed, dialog_edit, dialog_param};
use crate::theme;
use rune::{Color, Cursor, Drag, El, Key, KeyEvent, Phase, TextEdit, Tx, el, row, text, text_input};

pub const SLIDER_W: f32 = 264.0;
pub(crate) const SLIDER_H: f32 = 36.0;
const INSET: f32 = 8.0;
const TRACK_Y: f32 = 24.0;
const THUMB: f32 = 12.0;
const VALUE_W: f32 = 64.0;
const TICK_LABEL_W: f32 = 40.0;
const LABEL_GAP: f32 = 32.0;
const TICK_CHAR_W: f32 = 7.0;
const CLICK_SLOP: f32 = 3.0;

#[derive(Clone, Copy)]
pub struct Access {
    pub prefix: &'static str,
    pub label_w: f32,
    pub slider_w: f32,
    pub param: fn(&mut State, usize) -> Option<&mut Param>,
    pub edit: fn(&mut State, usize) -> &mut TextEdit,
    pub typing: fn(&mut State) -> Option<&mut Option<usize>>,
    pub changed: fn(&mut State),
    pub reset: Option<fn(&mut State, usize)>,
}

pub const DIALOG: Access = Access {
    prefix: "",
    label_w: 132.0,
    slider_w: SLIDER_W,
    param: dialog_param,
    edit: dialog_edit,
    typing: |s| s.dialog.as_mut().map(|d| &mut d.typing),
    changed,
    reset: Some(|s, i| {
        if let Some(d) = &mut s.dialog {
            d.reset(i);
        }
    }),
};

pub fn control(a: Access, i: usize, p: &Param, typing: bool) -> El {
    row()
        .key(format!("{}row-{i}", a.prefix))
        .gap(12.0)
        .items_end()
        .child(el().w(a.label_w).h(theme::FIELD_H).items_center().child(text(p.label).font(theme::LABEL).color(theme::INK_DIM).truncate()))
        .child(slider(a, i, p))
        .child(value_control(a, i, p, typing))
        .child(el().h(theme::FIELD_H).items_center().child(text(p.unit).font(theme::NUM).color(theme::INK_DIM)))
}

pub fn control_off(a: Access, i: usize, p: &Param) -> El {
    let value = el()
        .key(format!("{}value-{i}", a.prefix))
        .role("spinbutton")
        .label(p.label)
        .disabled(true)
        .w(VALUE_W)
        .h(theme::FIELD_H)
        .px(6.0)
        .items_center()
        .justify_end()
        .radius(theme::RADIUS_SM)
        .fill(theme::CONTROL)
        .child(text(p.display()).font(theme::NUM).color(theme::INK_DISABLED));
    row()
        .key(format!("{}row-{i}", a.prefix))
        .gap(12.0)
        .items_end()
        .child(
            el().w(a.label_w)
                .h(theme::FIELD_H)
                .items_center()
                .child(text(p.label).font(theme::LABEL).color(theme::INK_DISABLED).truncate()),
        )
        .child(track(a, i, p).disabled(true).opacity(0.4))
        .child(value)
        .child(el().h(theme::FIELD_H).items_center().child(text(p.unit).font(theme::NUM).color(theme::INK_DISABLED)))
}

fn track_w(a: Access) -> f32 {
    a.slider_w - 2.0 * INSET
}

fn x_of(a: Access, p: &Param, v: f32) -> f32 {
    INSET + p.frac_of(v) * track_w(a)
}

pub fn slider(a: Access, i: usize, p: &Param) -> El {
    track(a, i, p)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| slide(a, s, i, d, tx))
        .on_step(move |s: &mut State, steps, _| nudge(a, s, i, steps, false))
        .on_step_limit(move |s: &mut State, max, _| to_limit(a, s, i, max))
        .on_key(move |s: &mut State, e: &KeyEvent, _| fine_key(a, s, i, e))
}

fn track(a: Access, i: usize, p: &Param) -> El {
    let scale = p.scale as f32;
    let (low, high) = (p.min * scale, p.max * scale);
    let t = match p.log {
        true => log_ticks_spaced(low, high, track_w(a), TICK_CHAR_W),
        false => ticks_spaced(low, high, (high - low) * LABEL_GAP / track_w(a), p.step * scale),
    };
    let tick = |x: f32, top: f32, alpha: f32| el().absolute(x - 0.5, top).w(1.0).h(TRACK_Y - 4.0 - top).fill(theme::INK_DIM.alpha(alpha));
    let at = x_of(a, p, p.value);
    let mut s = el()
        .key(format!("{}slider-{i}", a.prefix))
        .role("slider")
        .label(p.label)
        .range_value(f64::from(p.value) * p.scale, f64::from(p.min) * p.scale, f64::from(p.max) * p.scale)
        .range_step(f64::from(p.step) * p.scale)
        .w(a.slider_w)
        .h(SLIDER_H);
    for v in &t.minor {
        s = s.child(tick(x_of(a, p, *v / scale), 17.0, 0.35));
    }
    for v in &t.major {
        let x = x_of(a, p, *v / scale);
        let decimals = if p.log { tick_decimals(*v) } else { t.decimals };
        s = s.child(tick(x, 14.0, 0.7)).child(
            el().absolute(x - TICK_LABEL_W / 2.0, 0.0)
                .w(TICK_LABEL_W)
                .h(13.0)
                .center()
                .child(text(format_number(*v, decimals)).font(theme::SMALL).color(theme::INK_DIM)),
        );
    }
    s.child(el().absolute(INSET, TRACK_Y - 1.0).w(track_w(a)).h(2.0).radius(1.0).fill(theme::CONTROL_PRESS))
        .child(el().absolute(at - THUMB / 2.0, TRACK_Y - THUMB / 2.0).w(THUMB).h(THUMB).radius(THUMB / 2.0).fill(theme::INK))
}

fn slide(a: Access, s: &mut State, i: usize, d: &Drag, tx: &Tx) {
    if d.phase == Phase::Up {
        return;
    }
    if d.clicks >= 2 {
        if d.phase == Phase::Down
            && let Some(reset) = a.reset
        {
            reset(s, i);
            (a.changed)(s);
        }
        return;
    }
    if let Some(p) = (a.param)(s, i) {
        p.slide((d.x - INSET) / track_w(a), tx.mods().shift);
        (a.changed)(s);
    }
}

pub fn nudge(a: Access, s: &mut State, i: usize, steps: i32, fine: bool) {
    if let Some(p) = (a.param)(s, i) {
        p.nudge(steps, fine);
        (a.changed)(s);
    }
}

pub fn to_limit(a: Access, s: &mut State, i: usize, max: bool) {
    if let Some(p) = (a.param)(s, i) {
        p.set(if max { p.max } else { p.min });
        (a.changed)(s);
    }
}

pub fn fine_key(a: Access, s: &mut State, i: usize, e: &KeyEvent) -> bool {
    if !e.mods.shift || e.mods.cmd || e.mods.ctrl || e.mods.alt {
        return false;
    }
    let steps = match e.key {
        Key::Left | Key::Down => -1,
        Key::Right | Key::Up => 1,
        _ => return false,
    };
    nudge(a, s, i, steps, true);
    true
}

pub fn value_control(a: Access, i: usize, p: &Param, typing: bool) -> El {
    value_control_in(a, i, p, typing, theme::INK)
}

pub fn value_control_in(a: Access, i: usize, p: &Param, typing: bool, ink: Color) -> El {
    if typing { value_input(a, i, p) } else { value(a, i, p, ink) }
}

fn value(a: Access, i: usize, p: &Param, ink: Color) -> El {
    el().key(format!("{}value-{i}", a.prefix))
        .role("spinbutton")
        .label(p.label)
        .range_value(f64::from(p.value) * p.scale, f64::from(p.min) * p.scale, f64::from(p.max) * p.scale)
        .range_step(f64::from(p.step) * p.scale)
        .w(VALUE_W)
        .h(theme::FIELD_H)
        .px(6.0)
        .items_center()
        .justify_end()
        .radius(theme::RADIUS_SM)
        .fill(theme::CONTROL)
        .hover_fill(theme::CONTROL_HOVER)
        .cursor(Cursor::ResizeEw)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| scrub(a, s, i, d, tx))
        .on_step(move |s: &mut State, steps, _| nudge(a, s, i, steps, false))
        .on_key(move |s: &mut State, e: &KeyEvent, tx: &mut Tx| {
            if e.key == Key::Enter && e.mods == rune::Mods::default() {
                start_typing(a, s, i, tx);
                return true;
            }
            fine_key(a, s, i, e)
        })
        .child(text(p.display()).font(theme::NUM).color(ink))
}

fn scrub(a: Access, s: &mut State, i: usize, d: &mut Drag, tx: &mut Tx) {
    let Some(p) = (a.param)(s, i) else { return };
    match d.phase {
        Phase::Down => d.data = p.current(),
        Phase::Move => {
            p.scrub(d.data, d.dx, track_w(a), tx.mods().shift);
            (a.changed)(s);
        }
        Phase::Up if d.cancelled() => {
            p.set(d.data);
            (a.changed)(s);
        }
        Phase::Up if d.dx.abs() < CLICK_SLOP && d.dy.abs() < CLICK_SLOP => start_typing(a, s, i, tx),
        Phase::Up => {}
    }
}

fn value_key(a: Access, i: usize) -> String {
    format!("{}value-edit-{i}", a.prefix)
}

fn start_typing(a: Access, s: &mut State, i: usize, tx: &mut Tx) {
    if let Some(typing) = (a.typing)(s) {
        *typing = Some(i);
    }
    tx.focus_when_shown(value_key(a, i), true);
    tx.select_all_text(value_key(a, i));
}

fn stop_typing(a: Access, s: &mut State, keep: bool) {
    let Some(i) = (a.typing)(s).and_then(Option::take) else { return };
    if let Some(p) = (a.param)(s, i) {
        if keep {
            p.commit_text();
        } else {
            let value = p.value;
            p.set(value);
        }
    }
    (a.changed)(s);
}

fn value_input(a: Access, i: usize, p: &Param) -> El {
    let input = text_input(&p.edit, theme::NUM)
        .key(value_key(a, i))
        .label(p.label)
        .single_line()
        .w_full()
        .on_edit(move |s: &mut State| -> &mut TextEdit { (a.edit)(s, i) })
        .on_input_change(move |s: &mut State, _| (a.changed)(s))
        .on_submit(move |s: &mut State, _: &mut Tx| stop_typing(a, s, true))
        .on_input_key(move |s: &mut State, e: &KeyEvent, _: &mut Tx| {
            let escape = e.key == Key::Escape;
            if escape {
                stop_typing(a, s, false);
            }
            escape
        })
        .on_focus_change(move |s: &mut State, focused, _| {
            if !focused {
                stop_typing(a, s, true);
            }
        });
    el().w(VALUE_W).h(theme::FIELD_H).px(6.0).items_center().radius(theme::RADIUS_SM).fill(theme::LANE).child(input)
}
