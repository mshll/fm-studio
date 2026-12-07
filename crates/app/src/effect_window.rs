use crate::app::State;
use crate::dialog::{Configure, Dialog, Kind, Param, format_number, ticks};
use crate::dialog_view::{button, changed, dialog_edit, dialog_param};
use crate::icons::{self, Glyph};
use crate::preset_bar::{self, Actions, Bar};
use crate::{effect_presets, eq_window, multi, sheet, theme};
use rune::{Cursor, Drag, El, Key, KeyEvent, Phase, TextEdit, Tx, canvas, col, el, row, text, text_input};

const WIDTH: f32 = 560.0;
const LABEL_W: f32 = 132.0;
const SLIDER_W: f32 = 264.0;
const SLIDER_H: f32 = 36.0;
const INSET: f32 = 8.0;
const TRACK_Y: f32 = 24.0;
const THUMB: f32 = 12.0;
const VALUE_W: f32 = 64.0;
const VALUE_H: f32 = 24.0;
const TICK_LABEL_W: f32 = 40.0;
const MAJOR_TICKS: usize = 5;
const CLICK_SLOP: f32 = 3.0;
const PREFIX: &str = "effect-";

pub fn view(s: &State, d: &Dialog) -> El {
    let (width, body) = match d.kind {
        Kind::Eq => (eq_window::WIDTH, eq_window::body(s, d)),
        _ => (WIDTH, params(d)),
    };
    let panel = col()
        .key("effect-dialog")
        .role("dialog")
        .label(d.kind.name())
        .w(width)
        .padding(20.0)
        .gap(20.0)
        .radius(theme::PANEL_RADIUS)
        .fill(theme::PANEL)
        .border(1.0, theme::HAIRLINE)
        .modal(false, |s: &mut State| s.close_dialog())
        .child(header(s, d))
        .child(body)
        .child(footer(s, d));
    el().key("effect-scrim").absolute(0.0, 0.0).w_full().h_full().fill(theme::SCRIM).center().child(panel)
}

fn params(d: &Dialog) -> El {
    let mut body = col().gap(12.0);
    if let Some(note) = &d.note {
        body = body.child(text(format!("Noise print: {note}")).font(theme::NUM).color(theme::INK_DIM).truncate());
    }
    if let Some(c) = &d.choice {
        body = body.child(
            row()
                .items_center()
                .child(text(c.label).font(theme::LABEL).color(theme::INK_DIM).w(LABEL_W))
                .child(segmented(c.options, c.index)),
        );
    }
    d.shown().into_iter().fold(body, |b, i| match d.params.get(i) {
        Some(p) => b.child(control(i, p, d.typing == Some(i))),
        None => b,
    })
}

fn header(s: &State, d: &Dialog) -> El {
    let name = d.preset_name();
    let bar = Bar {
        prefix: PREFIX,
        current: &name,
        placeholder: false,
        naming: d.naming.as_ref(),
        can_save: effect_presets::can_save(s),
        can_delete: d.user_preset().is_some(),
    };
    let actions = Actions {
        owner: 0,
        menu: |s, _, tx| show_presets(s, tx),
        name: |s, _, tx| {
            effect_presets::start_naming(s);
            tx.focus_when_shown(preset_bar::name_key(PREFIX), true);
        },
        delete: |s, _| effect_presets::delete(s, preset_bar::confirm),
        edit: |s, _| effect_presets::naming(s),
        save: |s, _| effect_presets::save_as(s, preset_bar::confirm),
        cancel: |s, _| effect_presets::stop_naming(s),
    };
    row()
        .w_full()
        .gap(12.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0).child(text(d.kind.name()).font(theme::TITLE).color(theme::INK).truncate()))
        .child(preset_bar::view(bar, actions))
}

fn show_presets(s: &mut State, tx: &mut Tx) {
    let menu = effect_presets::menu(s);
    tx.popup_menu(menu, preset_bar::menu_key(PREFIX), move |s: &mut State, picked, _| {
        if let Some(id) = picked {
            effect_presets::pick(s, id);
        }
    });
}

fn footer(s: &State, d: &Dialog) -> El {
    let bar = row().w_full().gap(8.0).items_center();
    match d.configure {
        Some(Configure::Insert { .. } | Configure::Slot { .. }) => {
            let place = slot_place(s, d).unwrap_or_default();
            bar.child(power(d))
                .child(text(place).font(theme::LABEL).color(theme::INK_DIM).truncate())
                .child(el().grow(1.0))
                .child(button("dialog-cancel", "Cancel", |s, _| s.close_dialog()))
                .child(button("dialog-ok", "OK", |s, _| sheet::confirm_configure(s)).default_button())
        }
        Some(Configure::Add | Configure::Step(_)) => bar
            .child(el().grow(1.0))
            .child(button("dialog-cancel", "Cancel", |s, _| s.close_dialog()))
            .child(button("dialog-ok", "OK", |s, _| sheet::confirm_configure(s)).default_button()),
        None => {
            let previewing = s.fx.previewing || s.fx.rendering_preview;
            bar.child(button("dialog-preview", if previewing { "Stop" } else { "Preview" }, |s, _| s.toggle_preview()))
                .child(el().grow(1.0))
                .child(button("dialog-cancel", "Cancel", |s, _| s.close_dialog()))
                .child(button("dialog-apply", "Apply", |s, tx| {
                    s.apply_dialog();
                    s.sync_title(tx);
                })
                .default_button())
        }
    }
}

fn slot_place(s: &State, d: &Dialog) -> Option<String> {
    let session = s.multi.session()?;
    let (target, index) = match d.configure? {
        Configure::Slot { target, id } => (target, session.rack(target)?.slots.iter().position(|x| x.id == id)?),
        Configure::Insert { target, index } => (target, index),
        Configure::Add | Configure::Step(_) => return None,
    };
    Some(format!("{} · Slot {}", multi::target_name(session, target), index + 1))
}

fn power(d: &Dialog) -> El {
    el().key("effect-power")
        .role("checkbox")
        .label(format!("{} on", d.kind.name()))
        .checked(d.on)
        .w(preset_bar::CONTROL_H)
        .h(preset_bar::CONTROL_H)
        .center()
        .radius(theme::RADIUS)
        .focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press(|s: &mut State| {
            if let Some(d) = &mut s.dialog {
                d.on = !d.on;
            }
            multi::rack_dialog_changed(s);
        })
        .child(canvas(icons::glyph(Glyph::Power, if d.on { theme::WAVE } else { theme::INK_DIM })).w(icons::SIZE).h(icons::SIZE))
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

fn control(i: usize, p: &Param, typing: bool) -> El {
    row()
        .key(format!("effect-row-{i}"))
        .gap(12.0)
        .items_end()
        .child(el().w(LABEL_W).h(VALUE_H).items_center().child(text(p.label).font(theme::LABEL).color(theme::INK_DIM).truncate()))
        .child(slider(i, p))
        .child(value_control(i, p, typing))
        .child(el().h(VALUE_H).items_center().child(text(p.unit).font(theme::NUM).color(theme::INK_DIM)))
}

fn track_w() -> f32 {
    SLIDER_W - 2.0 * INSET
}

fn x_of(p: &Param, v: f32) -> f32 {
    let span = p.max - p.min;
    let frac = if span > 0.0 { ((v - p.min) / span).clamp(0.0, 1.0) } else { 0.0 };
    INSET + frac * track_w()
}

fn slider(i: usize, p: &Param) -> El {
    let t = ticks(p.min, p.max, MAJOR_TICKS, p.step);
    let tick = |x: f32, top: f32, alpha: f32| el().absolute(x - 0.5, top).w(1.0).h(TRACK_Y - 4.0 - top).fill(theme::INK_DIM.alpha(alpha));
    let at = x_of(p, p.value);
    let mut s = el()
        .key(format!("slider-{i}"))
        .role("slider")
        .label(p.label)
        .range_value(f64::from(p.value), f64::from(p.min), f64::from(p.max))
        .range_step(f64::from(p.step))
        .w(SLIDER_W)
        .h(SLIDER_H);
    for v in &t.minor {
        s = s.child(tick(x_of(p, *v), 17.0, 0.35));
    }
    for v in &t.major {
        let x = x_of(p, *v);
        s = s.child(tick(x, 14.0, 0.7)).child(
            el().absolute(x - TICK_LABEL_W / 2.0, 0.0)
                .w(TICK_LABEL_W)
                .h(13.0)
                .center()
                .child(text(format_number(*v, t.decimals)).font(theme::SMALL).color(theme::INK_DIM)),
        );
    }
    s.child(el().absolute(INSET, TRACK_Y - 1.0).w(track_w()).h(2.0).radius(1.0).fill(theme::HAIRLINE))
        .child(el().absolute(at - THUMB / 2.0, TRACK_Y - THUMB / 2.0).w(THUMB).h(THUMB).radius(THUMB / 2.0).fill(theme::INK))
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| slide(s, i, d, tx))
        .on_step(move |s: &mut State, steps, _| nudge(s, i, steps, false))
        .on_step_limit(move |s: &mut State, max, _| to_limit(s, i, max))
        .on_key(move |s: &mut State, e: &KeyEvent, _| fine_key(s, i, e))
}

fn slide(s: &mut State, i: usize, d: &Drag, tx: &Tx) {
    if d.phase == Phase::Up {
        return;
    }
    if d.clicks >= 2 {
        if d.phase == Phase::Down
            && let Some(dialog) = &mut s.dialog
        {
            dialog.reset(i);
            changed(s);
        }
        return;
    }
    if let Some(p) = dialog_param(s, i) {
        p.slide((d.x - INSET) / track_w(), tx.mods().shift);
        changed(s);
    }
}

pub(crate) fn nudge(s: &mut State, i: usize, steps: i32, fine: bool) {
    if let Some(p) = dialog_param(s, i) {
        p.nudge(steps, fine);
        changed(s);
    }
}

pub(crate) fn to_limit(s: &mut State, i: usize, max: bool) {
    if let Some(p) = dialog_param(s, i) {
        p.set(if max { p.max } else { p.min });
        changed(s);
    }
}

pub(crate) fn fine_key(s: &mut State, i: usize, e: &KeyEvent) -> bool {
    if !e.mods.shift || e.mods.cmd || e.mods.ctrl || e.mods.alt {
        return false;
    }
    let steps = match e.key {
        Key::Left | Key::Down => -1,
        Key::Right | Key::Up => 1,
        _ => return false,
    };
    nudge(s, i, steps, true);
    true
}

pub(crate) fn value_control(i: usize, p: &Param, typing: bool) -> El {
    if typing { value_input(i, p) } else { value(i, p) }
}

fn value(i: usize, p: &Param) -> El {
    el().key(format!("value-{i}"))
        .role("spinbutton")
        .label(p.label)
        .range_value(f64::from(p.value), f64::from(p.min), f64::from(p.max))
        .range_step(f64::from(p.step))
        .w(VALUE_W)
        .h(VALUE_H)
        .px(6.0)
        .items_center()
        .justify_end()
        .radius(4.0)
        .fill(theme::CONTROL)
        .hover_fill(theme::CONTROL_HOVER)
        .cursor(Cursor::ResizeEw)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| scrub(s, i, d, tx))
        .on_step(move |s: &mut State, steps, _| nudge(s, i, steps, false))
        .on_key(move |s: &mut State, e: &KeyEvent, tx: &mut Tx| {
            if e.key == Key::Enter && e.mods == rune::Mods::default() {
                start_typing(s, i, tx);
                return true;
            }
            fine_key(s, i, e)
        })
        .child(text(p.display()).font(theme::NUM).color(theme::INK))
}

fn scrub(s: &mut State, i: usize, d: &mut Drag, tx: &mut Tx) {
    let Some(p) = dialog_param(s, i) else { return };
    match d.phase {
        Phase::Down => d.data = p.current(),
        Phase::Move => {
            p.scrub(d.data, d.dx, track_w(), tx.mods().shift);
            changed(s);
        }
        Phase::Up if d.cancelled() => {
            p.set(d.data);
            changed(s);
        }
        Phase::Up if d.dx.abs() < CLICK_SLOP && d.dy.abs() < CLICK_SLOP => start_typing(s, i, tx),
        Phase::Up => {}
    }
}

fn value_key(i: usize) -> String {
    format!("value-edit-{i}")
}

fn start_typing(s: &mut State, i: usize, tx: &mut Tx) {
    if let Some(d) = &mut s.dialog {
        d.typing = Some(i);
    }
    tx.focus_when_shown(value_key(i), true);
    tx.select_all_text(value_key(i));
}

fn stop_typing(s: &mut State, keep: bool) {
    let Some(d) = &mut s.dialog else { return };
    let Some(i) = d.typing.take() else { return };
    if let Some(p) = d.params.get_mut(i) {
        if keep {
            p.commit_text();
        } else {
            let value = p.value;
            p.set(value);
        }
    }
    changed(s);
}

fn value_input(i: usize, p: &Param) -> El {
    let input = text_input(&p.edit, theme::NUM)
        .key(value_key(i))
        .label(p.label)
        .single_line()
        .w_full()
        .on_edit(move |s: &mut State| -> &mut TextEdit { dialog_edit(s, i) })
        .on_input_change(|s: &mut State, _| changed(s))
        .on_submit(|s: &mut State, _: &mut Tx| stop_typing(s, true))
        .on_input_key(|s: &mut State, e: &KeyEvent, _: &mut Tx| {
            let escape = e.key == Key::Escape;
            if escape {
                stop_typing(s, false);
            }
            escape
        })
        .on_focus_change(|s: &mut State, focused, _| {
            if !focused {
                stop_typing(s, true);
            }
        });
    el().w(VALUE_W).h(VALUE_H).px(6.0).items_center().radius(4.0).fill(theme::LANE).border(1.0, theme::HAIRLINE).child(input)
}

#[cfg(test)]
#[path = "effect_window_tests.rs"]
mod tests;
