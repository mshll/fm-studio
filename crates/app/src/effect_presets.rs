use crate::app::{Doc, State};
use crate::dialog::{Configure, DEFAULT_PRESET, Dialog, Kind, Named, Param, Values};
use crate::dialog_view::changed;
use crate::presets::{self, Preset};
use fm_studio_engine::{FactoryPreset, Rack, Session, factory_presets};
use rune::{PopupItem, PopupMenu, TextEdit};
use std::io;
use std::path::{Path, PathBuf};

const EXTENSION: &str = "json";
const DEFAULT: &str = "default";
const USER: &str = "user:";
const FACTORY: &str = "factory:";
const NO_FILE_RATE: u32 = 48_000;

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

pub fn drop_stale_names(session: &mut Session, data_dir: Option<&Path>) {
    let rate = session.rate;
    let tracks = session.tracks.iter_mut().map(|t| &mut t.rack);
    let buses = session.buses.iter_mut().map(|b| &mut b.rack);
    for rack in tracks.chain(buses).chain([&mut session.master_rack]) {
        drop_stale_rack_names(rack, rate, data_dir);
    }
}

pub fn drop_stale_rack_names(rack: &mut Rack, rate: u32, data_dir: Option<&Path>) {
    for slot in &mut rack.slots {
        if slot.preset.as_deref().is_some_and(|name| !shows_preset(&slot.settings, name, rate, data_dir)) {
            slot.preset = None;
        }
    }
}

fn shows_preset(values: &Values, name: &str, rate: u32, data_dir: Option<&Path>) -> bool {
    let shown = |v: &Values| {
        let mut d = Dialog::new(v.kind);
        d.load(v);
        let texts: Vec<String> = d.params.iter().map(Param::display).collect();
        let Values { choice, bands_on, .. } = d.values();
        (texts, choice, bands_on)
    };
    let factory = factory_presets(values.kind, rate).into_iter().filter(|p| p.name == name).map(|p| p.settings);
    let user = data_dir.and_then(|d| load(&presets::path(&folder(d, values.kind), name, EXTENSION), values.kind).ok());
    let target = shown(values);
    factory.chain(user).any(|v| shown(&v) == target)
}

fn user_folder(s: &State) -> Option<PathBuf> {
    Some(folder(s.data_dir.as_deref()?, s.dialog.as_ref()?.kind))
}

pub fn can_save(s: &State) -> bool {
    s.data_dir.is_some()
}

pub fn rate(s: &State) -> u32 {
    let rate = match s.dialog.as_ref().and_then(|d| d.configure) {
        Some(Configure::Insert { .. } | Configure::Slot { .. }) => s.multi.session().map(|x| x.rate),
        Some(Configure::Add | Configure::Step(_)) => s.dialog.as_ref().map(Dialog::rate),
        None => s.doc.as_ref().map(Doc::rate),
    };
    rate.unwrap_or(NO_FILE_RATE)
}

fn factory(s: &State) -> Vec<FactoryPreset> {
    s.dialog.as_ref().map(|d| factory_presets(d.kind, rate(s))).unwrap_or_default()
}

pub fn menu(s: &State) -> PopupMenu {
    let user = user_folder(s).map(|f| list(&f)).unwrap_or_default();
    let factory = factory(s).into_iter().enumerate().map(|(i, p)| PopupItem::new(format!("{FACTORY}{i}"), p.name));
    let menu = PopupMenu::new().item(PopupItem::new(DEFAULT, DEFAULT_PRESET)).items(factory);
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
    } else if let Some(preset) = id.strip_prefix(FACTORY).and_then(|i| i.parse::<usize>().ok()).and_then(|i| factory(s).into_iter().nth(i))
        && let Some(d) = &mut s.dialog
    {
        d.load(&preset.settings);
        d.hold_preset(Named::ReadOnly(preset.name));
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
                d.hold_preset(Named::User(Preset { name, path: path.to_path_buf() }));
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
                d.preset = Some((Named::User(Preset { name, path }), values));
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
