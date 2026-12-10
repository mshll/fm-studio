use crate::app::State;
use crate::icons::{self, Glyph};
use crate::message;
use crate::theme;
use rune::{El, Key, KeyEvent, MessageButton, MessageDialog, MessageResult, TextEdit, Tx, canvas, el, row, text, text_input};

const DROPDOWN_W: f32 = 200.0;

#[derive(Clone, Copy)]
pub struct Actions {
    pub owner: u64,
    pub menu: fn(&mut State, u64, &mut Tx),
    pub name: fn(&mut State, u64, &mut Tx),
    pub delete: fn(&mut State, u64),
    pub edit: fn(&mut State, u64) -> &mut TextEdit,
    pub save: fn(&mut State, u64),
    pub cancel: fn(&mut State, u64),
}

pub struct Bar<'a> {
    pub prefix: &'static str,
    pub current: &'a str,
    pub placeholder: bool,
    pub naming: Option<&'a TextEdit>,
    pub can_save: bool,
    pub can_delete: bool,
}

pub fn menu_key(prefix: &str) -> String {
    format!("{prefix}presets")
}

pub fn name_key(prefix: &str) -> String {
    format!("{prefix}preset-name")
}

pub fn view(bar: Bar, a: Actions) -> El {
    let p = bar.prefix;
    let owner = a.owner;
    if let Some(edit) = bar.naming {
        let typed = !edit.text.trim().is_empty();
        return row()
            .grow(1.0)
            .min_w(0.0)
            .gap(6.0)
            .items_center()
            .child(name_field(edit, p, a))
            .child(button(format!("{p}preset-save"), "Save", typed, move |s, _| (a.save)(s, owner)))
            .child(button(format!("{p}preset-cancel"), "Cancel", true, move |s, _| (a.cancel)(s, owner)));
    }
    let ink = if bar.placeholder { theme::INK_DIM } else { theme::INK };
    let dropdown = el()
        .key(menu_key(p))
        .role("button")
        .label("Presets")
        .help("Presets")
        .w(DROPDOWN_W)
        .h(theme::CONTROL_H)
        .pl(10.0)
        .pr(6.0)
        .gap(6.0)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL)
        .focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(move |s: &mut State, tx: &mut Tx| (a.menu)(s, owner, tx))
        .child(el().grow(1.0).min_w(0.0).child(text(bar.current.to_string()).font(theme::BODY).color(ink).truncate()))
        .child(canvas(icons::glyph(Glyph::Chevron, theme::INK_DIM)).w(icons::SIZE).h(icons::SIZE));
    row()
        .gap(2.0)
        .items_center()
        .child(dropdown)
        .child(el().w(4.0))
        .child(icon(format!("{p}save-preset"), Glyph::Save, "Save preset", bar.can_save, move |s, tx| (a.name)(s, owner, tx)))
        .child(icon(format!("{p}delete-preset"), Glyph::Delete, "Delete preset", bar.can_delete, move |s, _| (a.delete)(s, owner)))
}

fn icon(key: String, glyph: Glyph, label: &str, enabled: bool, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let b = el().key(key).role("button").label(label).help(label).w(theme::CONTROL_H).h(theme::CONTROL_H).center().radius(theme::RADIUS);
    if !enabled {
        return b.disabled(true).child(canvas(icons::glyph(glyph, theme::INK_DISABLED)).w(icons::SIZE).h(icons::SIZE));
    }
    b.focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(on)
        .child(canvas(icons::glyph(glyph, theme::INK_DIM)).w(icons::SIZE).h(icons::SIZE))
}

fn button(key: String, label: &str, enabled: bool, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let b = el()
        .key(key)
        .role("button")
        .label(label)
        .h(theme::CONTROL_H)
        .px(theme::BUTTON_PX)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL);
    if !enabled {
        return b.disabled(true).child(text(label.to_string()).font(theme::LABEL).color(theme::INK_DISABLED));
    }
    b.focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(on)
        .child(text(label.to_string()).font(theme::LABEL).color(theme::INK))
}

fn name_field(edit: &TextEdit, prefix: &str, a: Actions) -> El {
    let owner = a.owner;
    let field = text_input(edit, theme::BODY)
        .key(name_key(prefix))
        .single_line()
        .w_full()
        .placeholder("Preset name", theme::INK_DIM)
        .on_edit(move |s: &mut State| (a.edit)(s, owner))
        .on_submit(move |s: &mut State, _: &mut Tx| (a.save)(s, owner))
        .on_input_key(move |s: &mut State, e: &KeyEvent, _: &mut Tx| {
            let escape = e.key == Key::Escape;
            if escape {
                (a.cancel)(s, owner);
            }
            escape
        });
    el().grow(1.0)
        .min_w(0.0)
        .h(theme::CONTROL_H)
        .px(theme::SPACE_M)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::LANE)
        .clip_rounded(theme::RADIUS)
        .child(field)
}

pub fn confirm(question: String, action: &str) -> bool {
    let answer =
        message::show(&MessageDialog::warning(question).button(MessageButton::destructive(action)).button(MessageButton::cancel("Cancel")));
    answer == MessageResult::Clicked(0)
}
