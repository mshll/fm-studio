use crate::app::{Mode, State};
use crate::editor::{Selection, Viewport};
use crate::handles::DRAG_SLOP;
use crate::{keys, sheet};
use fm_studio_engine::{Marker, Session, Span};
use rune::{Key, KeyEvent, PopupItem, PopupMenu, TextEdit};
use std::sync::Arc;

pub struct MarkerUi {
    pub renaming: Option<u64>,
    pub edit: TextEdit,
    pub selected: Option<(Mode, u64)>,
    pub drag: Option<MarkerDrag>,
    pub mode: Mode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkerDrag {
    pub id: u64,
    pub from: u64,
    pub at: u64,
    pub moved: bool,
}

impl MarkerUi {
    pub fn new() -> MarkerUi {
        MarkerUi { renaming: None, edit: TextEdit::new(""), selected: None, drag: None, mode: Mode::Waveform }
    }
}

pub fn session(s: &State) -> Option<&Arc<Session>> {
    match s.mode {
        Mode::Waveform => s.doc.as_ref().map(|d| d.session()),
        Mode::Multitrack => s.multi.session(),
    }
}

pub fn viewport(s: &State) -> &Viewport {
    match s.mode {
        Mode::Waveform => &s.viewport,
        Mode::Multitrack => &s.multi.viewport,
    }
}

pub fn shown(s: &State) -> Vec<Marker> {
    let Some(session) = session(s) else { return Vec::new() };
    let mut markers = session.markers.clone();
    if let Some(d) = s.markers.drag.filter(|d| d.moved && s.markers.mode == s.mode)
        && let Some(m) = markers.iter_mut().find(|m| m.id == d.id)
    {
        m.at = d.at;
        markers.sort_by_key(|m| (m.at, m.id));
    }
    markers
}

pub fn selected(s: &State) -> Option<u64> {
    s.markers.selected.filter(|(mode, _)| *mode == s.mode).map(|(_, id)| id)
}

pub fn renaming(s: &State) -> Option<u64> {
    s.markers
        .renaming
        .filter(|id| s.markers.mode == s.mode && session(s).is_some_and(|x| x.marker(*id).is_some()))
}

pub fn is_renaming(s: &State) -> bool {
    renaming(s).is_some()
}

pub fn editable(s: &State) -> bool {
    !s.rec.is_recording()
        && match s.mode {
            Mode::Waveform => s.doc.is_some() && s.opening.is_none() && !s.fx.busy(),
            Mode::Multitrack => s.multi.session().is_some() && s.multi.opening.is_none(),
        }
}

fn frames(s: &State) -> u64 {
    match s.mode {
        Mode::Waveform => s.frames(),
        Mode::Multitrack => s.multi.extent(),
    }
}

fn selection(s: &State) -> Option<Selection> {
    match s.mode {
        Mode::Waveform => s.selection,
        Mode::Multitrack => s.multi.selection,
    }
    .filter(|x| !x.is_empty())
}

fn edit<R>(s: &mut State, change: impl FnOnce(&mut Session) -> R) -> Option<R> {
    if !editable(s) {
        return None;
    }
    let mut next = Session::clone(session(s)?);
    let result = change(&mut next);
    if session(s).is_some_and(|x| x.markers != next.markers) {
        match s.mode {
            Mode::Waveform => {
                let view = s.viewport.clone();
                s.commit_markers(next.markers);
                s.viewport = view;
            }
            Mode::Multitrack => s.multi.commit_markers(next.markers),
        }
    }
    Some(result)
}

pub fn select(s: &mut State, id: u64) {
    s.markers.selected = Some((s.mode, id));
}

pub fn add(s: &mut State) -> bool {
    let (at, len) = selection(s).map_or((s.marker().min(frames(s)), 0), |x| (x.start, x.len()));
    let Some(id) = edit(s, |x| x.add_marker(at, len)) else { return false };
    select(s, id);
    true
}

pub fn jump(s: &mut State, forward: bool) -> bool {
    let from = s.marker();
    let playing = s.playhead.is_some();
    let Some(session) = session(s) else { return false };
    let grace = u64::from(session.rate) / 2;
    let from = match selected(s).and_then(|id| session.marker(id)) {
        Some(m) if playing && !forward && from >= m.at && from - m.at < grace => m.at,
        _ => from,
    };
    let target = if forward { session.next_marker(from) } else { session.prev_marker(from) };
    let Some((id, at)) = target.map(|m| (m.id, m.at)) else { return true };
    select(s, id);
    go_to(s, at, None);
    true
}

fn go_to(s: &mut State, at: u64, range: Option<Span>) {
    match s.mode {
        Mode::Waveform => {
            s.move_cursor(at);
            s.selection = range;
        }
        Mode::Multitrack => {
            s.multi.move_cursor(at);
            s.multi.selection = range;
        }
    }
    if s.playhead.is_some() && !s.rec.is_recording() {
        s.stop();
        s.toggle_play();
    }
}

pub fn press(s: &mut State, id: u64, clicks: u32) {
    let Some(at) = session(s).and_then(|x| x.marker(id)).map(|m| m.at) else { return };
    select(s, id);
    s.markers.mode = s.mode;
    if clicks >= 2 {
        s.markers.drag = None;
        begin_rename(s, id);
    } else {
        s.markers.drag = Some(MarkerDrag { id, from: at, at, moved: false });
    }
}

pub fn drag_by(s: &mut State, dx: f32) {
    let Some(mut d) = s.markers.drag.filter(|_| s.markers.mode == s.mode) else { return };
    if !d.moved && (dx.abs() < DRAG_SLOP || !editable(s)) {
        return;
    }
    let Some(len) = session(s).and_then(|x| x.marker(d.id)).map(|m| m.len) else { return };
    let v = viewport(s);
    let frame = v.frame_at(v.x_of(d.from as f64) + dx).round().max(0.0) as u64;
    d.at = frame.min(frames(s).saturating_sub(len));
    d.moved = true;
    s.markers.drag = Some(d);
}

pub fn release(s: &mut State, cancelled: bool) {
    let Some(d) = s.markers.drag.take() else { return };
    if cancelled || s.markers.mode != s.mode {
        return;
    }
    if d.moved {
        edit(s, |x| x.move_marker(d.id, d.at));
        return;
    }
    let Some(m) = session(s).and_then(|x| x.marker(d.id)) else { return };
    let range = (m.len > 0).then(|| Span::between(m.at, m.at + m.len));
    go_to(s, m.at, range);
}

pub fn begin_rename(s: &mut State, id: u64) {
    if s.markers.renaming.is_some() {
        commit_rename(s);
    }
    let Some(name) = session(s).and_then(|x| x.marker(id)).map(|m| m.name.clone()) else { return };
    if !editable(s) {
        return;
    }
    let len = name.len();
    s.markers.edit = TextEdit::new(name);
    s.markers.edit.focused = true;
    s.markers.edit.set_selection(0, len);
    s.markers.renaming = Some(id);
    s.markers.mode = s.mode;
}

pub fn commit_rename(s: &mut State) {
    let Some(id) = renaming(s) else { return cancel_rename(s) };
    cancel_rename(s);
    let name = s.markers.edit.text.clone();
    edit(s, |x| x.rename_marker(id, &name));
}

pub fn cancel_rename(s: &mut State) {
    s.markers.renaming = None;
    s.markers.edit.focused = false;
}

pub fn delete(s: &mut State, id: u64) {
    edit(s, |x| x.remove_marker(id));
}

pub fn export_range(s: &mut State, id: u64) {
    let Some(m) = session(s).and_then(|x| x.marker(id)).filter(|m| m.len > 0) else { return };
    let (span, name) = (Span::between(m.at, m.at + m.len), m.name.clone());
    sheet::open_export_range(s, span, name);
}

pub fn menu(s: &State, id: u64) -> PopupMenu {
    let editable = editable(s);
    let menu = PopupMenu::new()
        .item(PopupItem::new("rename", "Rename").enabled(editable))
        .item(PopupItem::new("delete", "Delete").enabled(editable));
    match session(s).and_then(|x| x.marker(id)) {
        Some(m) if m.len > 0 => menu.item(PopupItem::new("export", "Export Range…").enabled(sheet::can_export(s))),
        _ => menu,
    }
}

pub fn picked(s: &mut State, id: u64, item: &str) {
    match item {
        "rename" => begin_rename(s, id),
        "delete" => delete(s, id),
        "export" => export_range(s, id),
        _ => {}
    }
}

pub fn on_key(s: &mut State, e: &KeyEvent) -> bool {
    if is_renaming(s) {
        if e.key == Key::Escape {
            cancel_rename(s);
            return true;
        }
        return false;
    }
    if keys::typing(s) || s.rec.is_recording() {
        return false;
    }
    let chord = e.mods.cmd && e.mods.alt && !e.mods.shift;
    match &e.key {
        _ if keys::is_add_marker(e) => add(s),
        Key::Right if chord => jump(s, true),
        Key::Left if chord => jump(s, false),
        _ => false,
    }
}

#[cfg(test)]
#[path = "markers_ui_tests.rs"]
mod tests;
