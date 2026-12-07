use crate::app::State;
use crate::dialog::{DEFAULT_PRESET, Kind, Values};
use crate::dialog_view::changed;
use crate::presets::{self, Preset};
use rune::{PopupItem, PopupMenu, TextEdit};
use std::io;
use std::path::{Path, PathBuf};

const EXTENSION: &str = "json";
const DEFAULT: &str = "default";
const USER: &str = "user:";

pub fn folder(data_dir: &Path, kind: Kind) -> PathBuf {
    presets::folder(data_dir, kind.name())
}

pub fn list(folder: &Path) -> Vec<Preset> {
    presets::list(folder, EXTENSION)
}

pub fn save(folder: &Path, name: &str, values: &Values) -> io::Result<PathBuf> {
    let bytes = serde_json::to_vec_pretty(values).map_err(io::Error::other)?;
    presets::save(folder, name, EXTENSION, &bytes)
}

pub fn load(path: &Path, kind: Kind) -> io::Result<Values> {
    let values: Values = serde_json::from_slice(&std::fs::read(path)?).map_err(io::Error::other)?;
    if values.kind != kind {
        return Err(io::Error::other(format!("the preset is for {}", values.kind.name())));
    }
    Ok(values)
}

fn user_folder(s: &State) -> Option<PathBuf> {
    Some(folder(s.data_dir.as_deref()?, s.dialog.as_ref()?.kind))
}

pub fn can_save(s: &State) -> bool {
    s.data_dir.is_some()
}

pub fn menu(s: &State) -> PopupMenu {
    let user = user_folder(s).map(|f| list(&f)).unwrap_or_default();
    let menu = PopupMenu::new().item(PopupItem::new(DEFAULT, DEFAULT_PRESET));
    let menu = if user.is_empty() { menu } else { menu.separator() };
    menu.items(user.into_iter().map(|p| PopupItem::new(format!("{USER}{}", p.path.display()), p.name)))
}

pub fn pick(s: &mut State, id: &str) {
    if id == DEFAULT {
        if let Some(d) = &mut s.dialog {
            let defaults = d.defaults().clone();
            d.load(&defaults);
            d.preset = None;
        }
    } else if let Some(path) = id.strip_prefix(USER) {
        load_user(s, Path::new(path));
        return;
    }
    changed(s);
}

fn load_user(s: &mut State, path: &Path) {
    let Some(kind) = s.dialog.as_ref().map(|d| d.kind) else { return };
    match load(path, kind) {
        Ok(values) => {
            if let Some(d) = &mut s.dialog {
                d.load(&values);
                let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                d.preset = Some((Preset { name, path: path.to_path_buf() }, d.values()));
            }
            changed(s);
        }
        Err(e) => s.error = Some(format!("{}: {e}", kind.name())),
    }
}

pub fn start_naming(s: &mut State) {
    if let Some(d) = &mut s.dialog {
        let name = d.user_preset().map(|p| p.name.clone()).unwrap_or_default();
        d.naming = Some(TextEdit::new(name));
    }
}

pub fn stop_naming(s: &mut State) {
    if let Some(d) = &mut s.dialog {
        d.naming = None;
    }
}

pub fn naming(s: &mut State) -> &mut TextEdit {
    let State { dialog, spare_edit, .. } = s;
    match dialog.as_mut().and_then(|d| d.naming.as_mut()) {
        Some(edit) => edit,
        None => spare_edit,
    }
}

pub fn save_as(s: &mut State, confirm: impl FnOnce(String, &str) -> bool) {
    let Some(name) = s.dialog.as_ref().and_then(|d| d.naming.as_ref()).map(|e| e.text.trim().to_string()) else { return };
    let (Some(folder), Some(values)) = (user_folder(s), s.dialog.as_ref().map(|d| d.values())) else { return };
    if name.is_empty() {
        return;
    }
    if presets::path(&folder, &name, EXTENSION).exists() && !confirm(format!("Replace {}?", presets::file_name(&name)), "Replace") {
        return;
    }
    match save(&folder, &name, &values) {
        Ok(path) => {
            if let Some(d) = &mut s.dialog {
                let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                d.preset = Some((Preset { name, path }, values));
                d.naming = None;
            }
        }
        Err(e) => s.error = Some(format!("{}: {e}", values.kind.name())),
    }
}

pub fn delete(s: &mut State, confirm: impl FnOnce(String, &str) -> bool) {
    let Some(preset) = s.dialog.as_ref().and_then(|d| d.user_preset()).cloned() else { return };
    if !confirm(format!("Delete {}?", preset.name), "Delete") {
        return;
    }
    match std::fs::remove_file(&preset.path) {
        Ok(()) => {
            if let Some(d) = &mut s.dialog {
                d.preset = None;
            }
        }
        Err(e) => s.error = Some(format!("{}: {e}", preset.name)),
    }
}

#[cfg(test)]
#[path = "effect_presets_tests.rs"]
mod tests;
