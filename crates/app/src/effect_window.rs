use crate::app::State;
use crate::dialog::{Choice, Configure, Dialog, Kind};
use crate::dialog_view::{button, changed, primary_button};
use crate::icons::{self, Glyph};
use crate::param_control::{DIALOG, control};
use crate::preset_bar::{self, Actions, Bar};
use crate::{
    amplify_window, deesser_window, delay_window, dereverb_window, dynamics_processing_window, dynamics_window, effect_presets, eq_window,
    limiter_window, mastering_window, multi, multiband_window, reverb_window, sheet, theme,
};
use rune::{El, Tx, canvas, col, el, row, text};

const WIDTH: f32 = 560.0;
const PREFIX: &str = "effect-";
const LIGHT: f32 = 6.0;
const EDGE: f32 = 16.0;
const CHROME_H: f32 = 2.0 * (theme::SPACE_XL + theme::CONTROL_H + theme::SPACE_L + 1.0);

pub fn view(s: &State, d: &Dialog) -> El {
    let (width, body) = match d.kind {
        Kind::Eq => (eq_window::WIDTH, eq_window::body(s, d)),
        Kind::Amplify => (WIDTH, amplify_window::body(d)),
        Kind::Delay => (WIDTH, delay_window::body(d)),
        Kind::Limiter => (WIDTH, limiter_window::body(d)),
        Kind::Dynamics => (dynamics_window::WIDTH, dynamics_window::body(d)),
        Kind::DynamicsProcessing => (dynamics_processing_window::WIDTH, dynamics_processing_window::body(d)),
        Kind::Multiband => (multiband_window::WIDTH, multiband_window::body(d)),
        Kind::DeEsser => (WIDTH, deesser_window::body(d)),
        Kind::DeReverb => (WIDTH, dereverb_window::body(d)),
        Kind::Reverb => (WIDTH, reverb_window::body(d)),
        Kind::Mastering => (mastering_window::WIDTH, mastering_window::body(s, d)),
        _ => (WIDTH, params(s, d)),
    };
    let panel = col()
        .key("effect-dialog")
        .role("dialog")
        .label(d.kind.name())
        .w(fit(width, s.window_w))
        .shrink()
        .min_h(0.0)
        .radius(theme::PANEL_RADIUS)
        .fill(theme::PANEL)
        .border(1.0, theme::OUTLINE)
        .modal(false, |s: &mut State| s.close_dialog())
        .child(header(s, d).px(theme::SPACE_XL).pt(theme::SPACE_XL).pb(theme::SPACE_L))
        .child(separator())
        .child(
            col()
                .key("effect-body")
                .w_full()
                .shrink()
                .min_h(0.0)
                .scroll_xy()
                .child(col().w(content_w(d.kind, width, s.window_w)).px(theme::SPACE_XL).py(theme::SPACE_L).child(body)),
        )
        .child(separator())
        .child(footer(s, d).px(theme::SPACE_XL).pt(theme::SPACE_L).pb(theme::SPACE_XL));
    col()
        .key("effect-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .padding(EDGE)
        .fill(theme::SCRIM)
        .items_center()
        .justify_center()
        .child(panel)
}

fn content_w(kind: Kind, width: f32, window_w: f32) -> f32 {
    match kind {
        Kind::Mastering => mastering_window::content_w(window_w),
        _ => width,
    }
}

pub(crate) fn fit(width: f32, window_w: f32) -> f32 {
    if window_w > 0.0 { width.min(window_w - 2.0 * EDGE) } else { width }
}

pub(crate) fn body_room(window_h: f32) -> f32 {
    if window_h > 0.0 { window_h - 2.0 * EDGE - CHROME_H - 2.0 * theme::SPACE_L } else { f32::INFINITY }
}

fn separator() -> El {
    el().w_full().h(1.0).fill(theme::OUTLINE)
}

pub(crate) fn light(on: bool) -> El {
    el().w(LIGHT).h(LIGHT).radius(LIGHT / 2.0).fill(if on { theme::WAVE } else { theme::INK_DISABLED })
}

fn params(s: &State, d: &Dialog) -> El {
    let mut body = col().gap(12.0);
    if let Some(note) = &d.note {
        let take = multi::can_take_print(s).then(|| button("take-print", "Use Current Print", |s, _| multi::take_current_print(s)));
        let line = text(format!("Noise print: {note}")).font(theme::NUM).color(theme::INK_DIM).truncate();
        body = body.child(row().gap(theme::SPACE_L).items_center().child(el().grow(1.0).min_w(0.0).child(line)).children(take));
    }
    if let Some(c) = &d.choice {
        body = body.child(choice(c));
    }
    d.shown().into_iter().fold(body, |b, i| match d.params.get(i) {
        Some(p) => b.child(control(DIALOG, i, p, d.typing == Some(i))),
        None => b,
    })
}

pub(crate) fn choice(c: &Choice) -> El {
    row()
        .items_center()
        .child(text(c.label).font(theme::LABEL).color(theme::INK_DIM).w(DIALOG.label_w))
        .child(segmented(c.options, c.index))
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
                .child(primary_button("dialog-ok", "OK", |s, _| sheet::confirm_configure(s)))
        }
        Some(Configure::Add | Configure::Step(_)) => bar
            .child(el().grow(1.0))
            .child(button("dialog-cancel", "Cancel", |s, _| s.close_dialog()))
            .child(primary_button("dialog-ok", "OK", |s, _| sheet::confirm_configure(s))),
        None => {
            let previewing = s.fx.previewing || s.fx.rendering_preview;
            bar.child(button("dialog-preview", if previewing { "Stop" } else { "Preview" }, |s, _| s.toggle_preview()))
                .child(el().grow(1.0))
                .child(button("dialog-cancel", "Cancel", |s, _| s.close_dialog()))
                .child(primary_button("dialog-apply", "Apply", |s, tx| {
                    s.apply_dialog();
                    s.sync_title(tx);
                }))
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
        .w(theme::CONTROL_H)
        .h(theme::CONTROL_H)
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

pub(crate) fn segmented(options: &'static [&'static str], index: usize) -> El {
    options.iter().enumerate().fold(
        row()
            .role("radiogroup")
            .h(theme::CONTROL_H)
            .padding(theme::SEGMENT_PAD)
            .gap(theme::SEGMENT_PAD)
            .items_center()
            .radius(theme::RADIUS)
            .fill(theme::CONTROL),
        |r, (i, label)| {
            let on = i == index;
            let b = el()
                .key(format!("choice-{i}"))
                .role("radio")
                .label(*label)
                .checked(on)
                .h(theme::SEGMENT_H)
                .px(theme::BUTTON_PX)
                .items_center()
                .radius(theme::RADIUS_SEGMENT)
                .focusable(true)
                .child(text(label.to_string()).font(theme::LABEL).color(if on { theme::INK } else { theme::INK_DIM }));
            let b = if on { b.fill(theme::CONTROL_PRESS) } else { b.hover_fill(theme::CONTROL_HOVER) };
            r.child(b.on_press(move |s: &mut State| {
                if let Some(d) = &mut s.dialog {
                    d.choose(i);
                }
                changed(s);
            }))
        },
    )
}

#[cfg(test)]
#[path = "effect_window_tests.rs"]
mod tests;
