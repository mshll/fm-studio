use crate::app::State;
use crate::multi;
use crate::plugins;
use crate::presets::{self, Preset};
use fm_studio_engine::{FactoryRack, Rack, RackTarget, factory_rack_presets, read_rack_preset, write_rack_preset};
use rune::{PopupItem, PopupMenu, TextEdit};
use std::io;
use std::path::{Path, PathBuf};

const FOLDER: &str = "Rack Presets";
const EXTENSION: &str = "fmrack";
const SAVE: &str = "rack-preset-save";
const APPLY: &str = "rack-preset-apply:";
const DELETE: &str = "rack-preset-delete:";
const FACTORY: &str = "rack-preset-factory:";

pub fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join(FOLDER)
}

pub fn list(folder: &Path) -> Vec<Preset> {
    presets::list(folder, EXTENSION)
}

pub fn save(folder: &Path, name: &str, rack: &Rack) -> io::Result<PathBuf> {
    presets::save(folder, name, EXTENSION, &write_rack_preset(rack)?)
}

pub fn load(path: &Path) -> io::Result<Rack> {
    read_rack_preset(&std::fs::read(path)?)
}

fn user(s: &State) -> Vec<Preset> {
    s.data_dir.as_deref().map(|d| list(&folder(d))).unwrap_or_default()
}

fn items(presets: &[Preset], prefix: &str) -> Vec<PopupItem> {
    presets.iter().map(|p| PopupItem::new(format!("{prefix}{}", p.path.display()), p.name.clone())).collect()
}

fn factory(s: &State) -> Vec<FactoryRack> {
    s.multi.session().map(|x| factory_rack_presets(x.rate)).unwrap_or_default()
}

pub fn menu(s: &State) -> PopupMenu {
    let user = user(s);
    let factory = factory(s).into_iter().enumerate().map(|(i, p)| PopupItem::new(format!("{FACTORY}{i}"), p.name));
    let menu = PopupMenu::new().items(factory).separator().items(items(&user, APPLY));
    let menu = if user.is_empty() { menu } else { menu.separator() };
    let menu = menu.item(PopupItem::new(SAVE, "Save Rack as Preset…").enabled(s.data_dir.is_some()));
    if user.is_empty() {
        return menu;
    }
    menu.submenu("Delete Preset", PopupMenu::new().items(items(&user, DELETE)))
}

pub fn is_save(id: &str) -> bool {
    id == SAVE
}

pub fn pick(s: &mut State, target: RackTarget, id: &str, confirm: impl FnOnce(String, &str) -> bool) {
    if is_save(id) {
        start_naming(s);
    } else if let Some(path) = id.strip_prefix(APPLY) {
        apply(s, target, Path::new(path));
    } else if let Some(path) = id.strip_prefix(DELETE) {
        delete(s, Path::new(path), confirm);
    } else if let Some(preset) = id.strip_prefix(FACTORY).and_then(|i| i.parse::<usize>().ok()).and_then(|i| factory(s).into_iter().nth(i))
        && multi::apply_rack(s, target, preset.rack)
    {
        s.multi.name_rack(target, preset.name);
    }
}

pub fn current(s: &State, target: RackTarget) -> String {
    s.multi.rack_preset_name(target)
}

fn name_of(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn apply(s: &mut State, target: RackTarget, path: &Path) {
    if !multi::editable(s) {
        return;
    }
    match load(path) {
        Ok(rack) => {
            if multi::apply_rack(s, target, rack) {
                s.multi.name_rack(target, name_of(path));
            }
        }
        Err(e) => s.error = Some(format!("{}: {e}", name_of(path))),
    }
}

pub fn start_naming(s: &mut State) {
    if let Some(target) = s.multi.rack.filter(|_| s.data_dir.is_some()) {
        s.multi.rack_naming = Some((target, TextEdit::new("")));
    }
}

pub fn stop_naming(s: &mut State) {
    s.multi.rack_naming = None;
}

pub fn naming(s: &mut State) -> &mut TextEdit {
    let State { multi, spare_edit, .. } = s;
    multi.rack_naming.as_mut().map_or(spare_edit, |(_, edit)| edit)
}

pub fn save_as(s: &mut State, confirm: impl FnOnce(String, &str) -> bool) {
    let Some((target, name)) = s.multi.rack_naming.as_ref().map(|(t, e)| (*t, e.text.trim().to_string())).filter(|(_, n)| !n.is_empty())
    else {
        return;
    };
    let Some(folder) = s.data_dir.as_deref().map(folder) else { return };
    plugins::flush(s);
    let Some(rack) = s.multi.session().and_then(|x| x.rack(target)).cloned() else { return };
    if presets::path(&folder, &name, EXTENSION).exists() && !confirm(format!("Replace {}?", presets::file_name(&name)), "Replace") {
        return;
    }
    match save(&folder, &name, &rack) {
        Ok(path) => {
            s.multi.rack_naming = None;
            s.multi.forget_rack_name(&name_of(&path));
            s.multi.name_rack(target, name_of(&path));
        }
        Err(e) => s.error = Some(format!("{name}: {e}")),
    }
}

pub fn delete(s: &mut State, path: &Path, confirm: impl FnOnce(String, &str) -> bool) {
    let name = name_of(path);
    if !confirm(format!("Delete {name}?"), "Delete") {
        return;
    }
    match std::fs::remove_file(path) {
        Ok(()) => s.multi.forget_rack_name(&name),
        Err(e) => s.error = Some(format!("{name}: {e}")),
    }
}

#[cfg(test)]
#[path = "rack_presets_tests.rs"]
mod tests;
