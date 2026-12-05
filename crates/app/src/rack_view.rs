use crate::app::State;
use crate::multi::{self, Multi};
use crate::plugins::{self, Status};
use crate::theme;
use crate::view::button;
use fm_studio_engine::{RackTarget, Session, Slot};
use rune::{El, Tx, col, el, row, text};

pub const RACK_W: f32 = 264.0;
const ROW_H: f32 = 28.0;
const STEP_W: f32 = 22.0;
const CHECK: f32 = 12.0;

pub fn panel(s: &State, session: &Session, target: RackTarget) -> El {
    let name = match target {
        RackTarget::Track(t) => session.tracks.get(t).map_or_else(String::new, |t| t.name.clone()),
        RackTarget::Master => "Master".to_string(),
    };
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
        .child(button("rack-close", "Close", true, |s, _| s.multi.rack = None));
    let list = slots.iter().enumerate().fold(col().w_full().gap(2.0), |list, (i, slot)| {
        list.child(slot_row(target, slot, i, slots.len(), face(s, slot, session.rate)))
    });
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
        .fill(theme::GROUND)
        .child(head)
        .child(list)
        .child(row().child(add))
}

struct Face {
    name: String,
    help: Option<String>,
    runs: bool,
    opens: bool,
}

fn face(s: &State, slot: &Slot, rate: u32) -> Face {
    let Some(plugin) = slot.plugin.as_ref() else {
        let runs = multi::slot_runs(slot, rate);
        let help = if runs { "Edit the effect" } else { multi::STALE_PRINT };
        return Face { name: slot.settings.kind.name().to_string(), help: Some(help.to_string()), runs, opens: true };
    };
    let name = plugin.info.name.clone();
    match s.plugins.status(slot.id, &plugin.info.path) {
        Some(Status::Failed(why)) => Face { name, help: Some(why.clone()), runs: false, opens: false },
        Some(Status::Live { editor: false }) => Face { name, help: None, runs: true, opens: false },
        _ => Face { name, help: Some("Edit the effect".to_string()), runs: true, opens: true },
    }
}

fn slot_row(target: RackTarget, slot: &Slot, i: usize, count: usize, face: Face) -> El {
    let id = slot.id;
    let on = !slot.bypass;
    let check = el()
        .key(format!("rack-on-{i}"))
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
        .child(el().w(CHECK).h(CHECK).radius(3.0).border(1.0, theme::INK_DIM).fill(if on { theme::WAVE } else { theme::LANE }));
    let ink = if on && face.runs { theme::INK } else { theme::INK_DIM };
    let name = el().key(format!("rack-slot-{i}")).label(face.name.clone()).grow(1.0).min_w(0.0).h(ROW_H).px(6.0).items_center().radius(4.0);
    let name = match face.help {
        Some(help) => name.help(help),
        None => name,
    };
    let name = if face.opens {
        name.role("button")
            .focusable(true)
            .keyboard_focus_only()
            .hover_fill(theme::CONTROL_HOVER)
            .on_press(move |s: &mut State| multi::edit_effect(s, target, id))
    } else {
        name
    };
    let name = name.child(text(face.name).font(theme::LABEL).color(ink).truncate());
    row()
        .key(format!("rack-row-{i}"))
        .w_full()
        .h(ROW_H)
        .gap(2.0)
        .items_center()
        .child(check)
        .child(name)
        .child(step(format!("rack-up-{i}"), "↑", "Move up", (i > 0).then(|| i - 1), target, id))
        .child(step(format!("rack-down-{i}"), "↓", "Move down", (i + 1 < count).then_some(i + 1), target, id))
        .child(remove(i, target, id))
}

fn step(key: String, glyph: &str, label: &str, to: Option<usize>, target: RackTarget, id: u64) -> El {
    let b = el().key(key).role("button").label(label).help(label).w(STEP_W).h(ROW_H).center().radius(4.0);
    let Some(to) = to else {
        return b.disabled(true).child(text(glyph).font(theme::LABEL).color(theme::INK_DIM.alpha(0.35)));
    };
    b.focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .on_press_tx(change(move |m| m.move_effect(target, id, to)))
        .child(text(glyph).font(theme::LABEL).color(theme::INK_DIM))
}

fn remove(i: usize, target: RackTarget, id: u64) -> El {
    el().key(format!("rack-remove-{i}"))
        .role("button")
        .label("Remove")
        .help("Remove")
        .w(STEP_W)
        .h(ROW_H)
        .center()
        .radius(4.0)
        .focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .on_press_tx(change(move |m| m.remove_effect(target, id)))
        .child(text("×").font(theme::LABEL).color(theme::INK_DIM))
}

fn change(edit: impl Fn(&mut Multi) -> bool + 'static) -> impl Fn(&mut State, &mut Tx) + 'static {
    move |s, tx| {
        multi::rack_edit(s, &edit);
        s.sync_title(tx);
    }
}
