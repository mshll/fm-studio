use crate::app::State;
use crate::icons::{self, Glyph};
use crate::multi::{self, Multi, Param, RackDrag};
use crate::multi_view;
use crate::plugins::{self, Status};
use crate::preset_bar::{self, Actions, Bar};
use crate::rack_presets;
use crate::theme;
use crate::view::button;
use fm_studio_engine::{RackTarget, Session, Slot};
use rune::{Drag, El, Phase, PopupItem, PopupMenu, Tx, canvas, col, el, row, text};

pub const RACK_W: f32 = 264.0;
const ROW_H: f32 = 28.0;
const STEP_W: f32 = 22.0;
const LIST_GAP: f32 = 2.0;
const PITCH: f32 = ROW_H + LIST_GAP;
const LINE: f32 = 2.0;
const OUTPUT_W: f32 = 84.0;
const PRESETS: &str = "rack-presets";
const NAMING: &str = "rack-";

pub fn panel(s: &State, session: &Session, target: RackTarget) -> El {
    let name = multi::target_name(session, target);
    let slots = session.rack(target).map_or(&[][..], |r| &r.slots[..]);
    let head = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(name).font(theme::TITLE).color(theme::INK).truncate())
                .child(text("Effects Rack").font(theme::LABEL).color(theme::INK_DIM)),
        )
        .child(button("rack-close", "Close", true, |s, _| {
            s.multi.rack = None;
            s.multi.rack_naming = None;
        }));
    let drag = s.multi.rack_drag.filter(|d| d.target == target);
    let list = slots.iter().enumerate().fold(col().w_full().gap(LIST_GAP), |list, (i, slot)| {
        let lifted = drag.is_some_and(|d| d.id == slot.id);
        list.child(slot_row(target, slot, i, slots.len(), face(s, slot, session.rate), lifted))
    });
    let list = match drag.filter(|d| multi::drop_index(d.from, d.gap).is_some()) {
        Some(d) => list.child(insert_line(d.gap, slots.len())),
        None => list,
    };
    let print = multi::rack_print(s).is_some();
    let add = button("rack-add", "Add effect", true, move |s: &mut State, tx: &mut Tx| {
        let menu = multi::rack_menu(print, &s.settings.favorites, plugins::menu(&s.plugins));
        tx.popup_menu(menu, "rack-add", move |s: &mut State, picked, tx| {
            if let Some(id) = picked {
                multi::rack_pick(s, target, id);
                s.sync_title(tx);
            }
        });
    });
    col()
        .key("rack")
        .w(RACK_W)
        .h_full()
        .padding(12.0)
        .gap(12.0)
        .fill(theme::PANEL)
        .child(col().w_full().gap(8.0).child(head).child(presets(s, target)))
        .child(list)
        .child(row().child(add))
        .child(el().grow(1.0))
        .child(output(s, session, target))
}

fn output(s: &State, session: &Session, target: RackTarget) -> El {
    let db = session.rack(target).map_or(0.0, |r| r.output_db);
    let field = multi_view::value(s, Param::RackOutput(target), OUTPUT_W, multi::db_label(db), [0.0, multi_view::volume_frac(db)]);
    row().w_full().gap(8.0).items_center().child(text("Output").font(theme::LABEL).color(theme::INK_DIM)).child(el().grow(1.0)).child(field)
}

fn presets(s: &State, target: RackTarget) -> El {
    if let Some((_, edit)) = s.multi.rack_naming.as_ref().filter(|(t, _)| *t == target) {
        let bar = Bar { prefix: NAMING, current: "", placeholder: true, naming: Some(edit), can_save: true, can_delete: false };
        return row().w_full().child(preset_bar::view(bar, naming_actions()));
    }
    el().key(PRESETS)
        .role("button")
        .label("Rack presets")
        .help("Rack presets")
        .w_full()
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
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            tx.popup_menu(rack_presets::menu(s), PRESETS, move |s: &mut State, picked, tx| {
                let Some(id) = picked else { return };
                rack_presets::pick(s, target, id, preset_bar::confirm);
                if rack_presets::is_save(id) {
                    tx.focus_when_shown(preset_bar::name_key(NAMING), true);
                }
                s.sync_title(tx);
            });
        })
        .child(el().grow(1.0).min_w(0.0).child(text(rack_presets::current(s, target)).font(theme::BODY).color(theme::INK).truncate()))
        .child(canvas(icons::glyph(Glyph::Chevron, theme::INK_DIM)).w(icons::SIZE).h(icons::SIZE))
}

fn naming_actions() -> Actions {
    Actions {
        owner: 0,
        menu: |_, _, _| {},
        name: |_, _, _| {},
        delete: |_, _| {},
        edit: |s, _| rack_presets::naming(s),
        save: |s, _| rack_presets::save_as(s, preset_bar::confirm),
        cancel: |s, _| rack_presets::stop_naming(s),
    }
}

struct Face {
    name: String,
    help: String,
    runs: bool,
}

fn face(s: &State, slot: &Slot, rate: u32) -> Face {
    if let Some(imported) = &slot.imported {
        let help = "Not available in FM Studio yet: audio passes through".to_string();
        return Face { name: imported.name.clone(), help, runs: false };
    }
    let Some(plugin) = slot.plugin.as_ref() else {
        let runs = multi::slot_runs(slot, rate);
        let help = if runs { "Edit the effect" } else { multi::STALE_PRINT };
        return Face { name: slot.settings.kind.name().to_string(), help: help.to_string(), runs };
    };
    let name = plugin.info.name.clone();
    match s.plugins.status(slot.id, &plugin.info.path) {
        Some(Status::Failed(why)) => Face { name, help: why.clone(), runs: false },
        _ => Face { name, help: "Edit the effect".to_string(), runs: true },
    }
}

fn insert_line(gap: usize, count: usize) -> El {
    let height = count as f32 * PITCH - LIST_GAP;
    let top = (gap as f32 * PITCH - LIST_GAP).clamp(0.0, (height - LINE).max(0.0));
    el().key("rack-insert").absolute(0.0, top).w_full().h(LINE).fill(theme::WAVE)
}

fn slot_row(target: RackTarget, slot: &Slot, i: usize, count: usize, face: Face, lifted: bool) -> El {
    let id = slot.id;
    let on = !slot.bypass;
    let check = el()
        .key(format!("rack-on-{id}"))
        .role("checkbox")
        .label(format!("{} on", face.name))
        .help("Turn the effect on or off")
        .checked(on)
        .w(STEP_W)
        .h(ROW_H)
        .center()
        .focusable(true)
        .keyboard_focus_only()
        .on_press_tx(change(move |m| m.toggle_bypass(target, id)))
        .child(el().w(theme::CHECK).h(theme::CHECK).radius(3.0).border(1.0, theme::INK_DIM).fill(if on {
            theme::WAVE
        } else {
            theme::LANE
        }));
    let ink = if on && face.runs { theme::INK } else { theme::INK_DIM };
    let name = el()
        .key(format!("rack-slot-{id}"))
        .label(face.name.clone())
        .help(face.help)
        .grow(1.0)
        .min_w(0.0)
        .h(ROW_H)
        .px(6.0)
        .items_center()
        .radius(theme::RADIUS_SM)
        .role("button")
        .focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .on_press(move |s: &mut State| multi::edit_effect(s, target, id))
        .child(text(face.name).font(theme::LABEL).color(ink).truncate());
    let row = row()
        .key(format!("rack-row-{id}"))
        .w_full()
        .h(ROW_H)
        .gap(2.0)
        .items_center()
        .radius(theme::RADIUS_SM)
        .claims_drag_axis(false)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| drag_slot(s, d, tx, RackDrag { target, id, from: i, gap: i }, count))
        .on_secondary_press(move |_: &mut State, at, tx: &mut Tx| {
            tx.popup_menu(slot_menu(i, count), at, move |s: &mut State, picked, tx| {
                if let Some(item) = picked {
                    slot_pick(s, target, id, i, item);
                    s.sync_title(tx);
                }
            });
        });
    let row = if lifted { row.fill(theme::CONTROL) } else { row };
    let (up, down) = (format!("rack-up-{id}"), format!("rack-down-{id}"));
    let up_to = (i > 0).then(|| i - 1);
    let down_to = (i + 1 < count).then_some(i + 1);
    row.child(check)
        .child(name)
        .child(step(up.clone(), "↑", "Move up", up_to, None, target, id))
        .child(step(down, "↓", "Move down", down_to, (i + 2 == count).then_some(up), target, id))
        .child(remove(target, id))
}

fn step(key: String, glyph: &str, label: &str, to: Option<usize>, back: Option<String>, target: RackTarget, id: u64) -> El {
    let b = el().key(key.clone()).role("button").label(label).help(label).w(STEP_W).h(ROW_H).center().radius(theme::RADIUS_SM);
    let Some(to) = to else {
        return b.disabled(true).child(text(glyph).font(theme::LABEL).color(theme::INK_DISABLED));
    };
    let moved = change(move |m| m.move_effect(target, id, to));
    b.focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            let held = tx.focused() == Some(key.as_str()) && multi::editable(s);
            moved(s, tx);
            if let Some(back) = back.clone().filter(|_| held) {
                tx.focus(back, true);
            }
        })
        .child(text(glyph).font(theme::LABEL).color(theme::INK_DIM))
}

fn remove(target: RackTarget, id: u64) -> El {
    el().key(format!("rack-remove-{id}"))
        .role("button")
        .label("Remove")
        .help("Remove")
        .w(STEP_W)
        .h(ROW_H)
        .center()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .on_press_tx(change(move |m| m.remove_effect(target, id)))
        .child(text("×").font(theme::LABEL).color(theme::INK_DIM))
}

fn drag_slot(s: &mut State, d: &mut Drag, tx: &mut Tx, start: RackDrag, count: usize) {
    let gap = (((start.from as f32 + 0.5) + d.dy / PITCH).round().max(0.0) as usize).min(count);
    match d.phase {
        Phase::Down => s.multi.rack_drag = Some(start),
        Phase::Move => {
            if let Some(drag) = s.multi.rack_drag.as_mut() {
                drag.gap = gap;
            }
        }
        Phase::Up => {
            let Some(drag) = s.multi.rack_drag.take() else { return };
            if d.cancelled() {
                return;
            }
            if let Some(index) = multi::drop_index(drag.from, gap) {
                multi::rack_edit(s, |m| m.move_effect(drag.target, drag.id, index));
                s.sync_title(tx);
            }
        }
    }
}

pub(crate) fn slot_menu(i: usize, count: usize) -> PopupMenu {
    PopupMenu::new().item(PopupItem::new("up", "Move Up").enabled(i > 0)).item(PopupItem::new("down", "Move Down").enabled(i + 1 < count))
}

pub(crate) fn slot_pick(s: &mut State, target: RackTarget, id: u64, i: usize, item: &str) {
    let index = match item {
        "up" => i.checked_sub(1),
        "down" => Some(i + 1),
        _ => None,
    };
    if let Some(index) = index {
        multi::rack_edit(s, |m| m.move_effect(target, id, index));
    }
}

fn change(edit: impl Fn(&mut Multi) -> bool + 'static) -> impl Fn(&mut State, &mut Tx) + 'static {
    move |s, tx| {
        multi::rack_edit(s, &edit);
        s.sync_title(tx);
    }
}
