use crate::app::{Mode, State};
use crate::spectral::Tool;
use crate::{favorites, markers_ui, multi, sheet};
use rune::{Key, KeyEvent, Keybind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Open,
    SelectAll,
    Cut,
    Copy,
    Paste,
    Undo,
    Redo,
    Save,
    SaveAs,
    NewFile,
    NewSession,
    Export,
    Quit,
    Close,
    DeselectAll,
    Repeat,
    Split,
    SplitAll,
    Crop,
    Loop,
    AutoHeal,
}

pub fn command(e: &KeyEvent) -> Option<Command> {
    if e.mods.alt {
        return Keybind::new("mod+alt+shift+k").matches(e).then_some(Command::SplitAll);
    }
    let c = ['o', 'a', 'x', 'c', 'v', 'z', 's', 'n', 'e', 'q', 'w', 'r', 'k', 't', 'l', 'u'].into_iter().find(|c| e.is_command(*c))?;
    match (c, e.mods.shift) {
        ('z', true) => Some(Command::Redo),
        ('s', true) => Some(Command::SaveAs),
        ('n', true) => Some(Command::NewFile),
        ('e', true) => Some(Command::Export),
        ('a', true) => Some(Command::DeselectAll),
        (_, true) | ('e', false) => None,
        ('q', false) if cfg!(target_os = "macos") => None,
        ('q', false) => Some(Command::Quit),
        ('n', false) => Some(Command::NewSession),
        ('w', false) => Some(Command::Close),
        ('r', false) => Some(Command::Repeat),
        ('o', false) => Some(Command::Open),
        ('a', false) => Some(Command::SelectAll),
        ('x', false) => Some(Command::Cut),
        ('c', false) => Some(Command::Copy),
        ('v', false) => Some(Command::Paste),
        ('z', false) => Some(Command::Undo),
        ('k', false) => Some(Command::Split),
        ('t', false) => Some(Command::Crop),
        ('l', false) => Some(Command::Loop),
        ('u', false) => Some(Command::AutoHeal),
        (_, false) => Some(Command::Save),
    }
}

pub fn view(e: &KeyEvent) -> Option<Mode> {
    match &e.key {
        Key::Text(t) if t == "9" => Some(Mode::Waveform),
        Key::Text(t) if t == "0" => Some(Mode::Multitrack),
        _ => None,
    }
}

pub fn is_toggle(e: &KeyEvent) -> bool {
    match &e.key {
        Key::Text(t) => t == " ",
        Key::Command(_) => e.is_command('l') && !e.mods.shift,
        _ => false,
    }
}

pub fn ignores_repeat(e: &KeyEvent, repeat: bool, typing: bool) -> bool {
    repeat && (is_toggle(e) || (!typing && is_add_marker(e)))
}

pub fn is_add_marker(e: &KeyEvent) -> bool {
    let plain = !e.mods.cmd && !e.mods.ctrl && !e.mods.alt && !e.mods.shift;
    plain && matches!(&e.key, Key::Text(t) if t.eq_ignore_ascii_case("m"))
}

pub fn tool(e: &KeyEvent) -> Option<Tool> {
    if e.mods.cmd || e.mods.ctrl || e.mods.alt || e.mods.shift {
        return None;
    }
    match &e.key {
        Key::Text(t) if t.eq_ignore_ascii_case("t") => Some(Tool::Time),
        Key::Text(t) if t.eq_ignore_ascii_case("e") => Some(Tool::Marquee),
        Key::Text(t) if t.eq_ignore_ascii_case("b") => Some(Tool::Heal),
        _ => None,
    }
}

pub fn is_delete(e: &KeyEvent, typing: bool) -> bool {
    !typing && !e.mods.cmd && !e.mods.ctrl && !e.mods.alt && matches!(e.key, Key::Delete | Key::Backspace)
}

pub fn favorite(e: &KeyEvent) -> Option<usize> {
    if !e.mods.alt || e.mods.cmd || e.mods.ctrl || e.mods.shift {
        return None;
    }
    let Key::Text(t) = &e.key else { return None };
    let digit = t.parse::<usize>().ok().filter(|d| (1..=favorites::SHORTCUTS).contains(d))?;
    Some(digit - 1)
}

pub fn clip_nudge(e: &KeyEvent) -> Option<bool> {
    if Keybind::new("alt+comma").matches(e) {
        Some(false)
    } else if Keybind::new("alt+period").matches(e) {
        Some(true)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalZoom {
    In,
    Out,
    Fit,
}

pub fn vertical_zoom(e: &KeyEvent) -> Option<VerticalZoom> {
    if !e.mods.alt || e.mods.cmd || e.mods.ctrl || e.mods.shift {
        return None;
    }
    match &e.key {
        Key::Text(t) if t == "=" => Some(VerticalZoom::In),
        Key::Text(t) if t == "-" => Some(VerticalZoom::Out),
        Key::Text(t) if t == "\\" => Some(VerticalZoom::Fit),
        _ => None,
    }
}

pub fn typing(s: &State) -> bool {
    s.multi.editing.is_some()
        || s.dialog.is_some()
        || sheet::is_open(s)
        || s.spare_edit.focused
        || markers_ui::is_renaming(s)
        || s.multi.rack_naming.is_some()
}

pub fn delete_key(s: &mut State, e: &KeyEvent) -> bool {
    if !is_delete(e, typing(s)) || s.rec.is_recording() {
        return false;
    }
    match s.mode {
        Mode::Waveform if s.doc.is_some() => s.delete(),
        Mode::Waveform => return false,
        Mode::Multitrack if s.multi.session().is_some() => multi::delete_clip(s),
        Mode::Multitrack => return false,
    }
    true
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
