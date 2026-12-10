use super::{MAX_DEPTH, PluginInfo};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const FORBIDDEN: &str = "\\*?/:<>|";
const EXTENSION: &str = "vstpreset";
const CATEGORY: &str = " / ";

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shelved {
    pub(super) name: String,
    pub(super) path: PathBuf,
}

pub(super) fn roots(documents: Option<PathBuf>, env: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let roots = if cfg!(target_os = "windows") {
        let documents = documents.or_else(|| env("USERPROFILE").map(|p| p.join("Documents")));
        vec![documents, env("APPDATA"), env("PROGRAMDATA")].into_iter().map(|p| p.map(|p| p.join("VST3 Presets"))).collect()
    } else if cfg!(target_os = "macos") {
        vec![
            env("HOME").map(|h| h.join("Library/Audio/Presets")),
            Some(PathBuf::from("/Library/Audio/Presets")),
            Some(PathBuf::from("/Network/Library/Audio/Presets")),
        ]
    } else {
        vec![
            env("HOME").map(|h| h.join(".vst3/presets")),
            Some(PathBuf::from("/usr/share/vst3/presets")),
            Some(PathBuf::from("/usr/local/share/vst3/presets")),
        ]
    };
    roots.into_iter().flatten().collect()
}

fn folder_name(name: &str) -> String {
    name.chars().map(|c| if FORBIDDEN.contains(c) { '_' } else { c }).collect()
}

pub(super) fn folders_in(roots: &[PathBuf], info: &PluginInfo) -> Vec<PathBuf> {
    let (vendor, name) = (info.vendor.trim(), info.name.trim());
    let standard =
        roots.iter().filter(|_| !vendor.is_empty() && !name.is_empty()).map(|root| root.join(folder_name(vendor)).join(folder_name(name)));
    standard.chain([info.path.join("Contents").join("Resources").join("Presets")]).collect()
}

pub(super) fn folders(info: &PluginInfo) -> Vec<PathBuf> {
    folders_in(&roots(documents(), |key| std::env::var_os(key).map(PathBuf::from)), info)
}

pub(super) fn find(folders: &[PathBuf]) -> Vec<Shelved> {
    let mut found = Vec::new();
    for folder in folders {
        collect(folder, &mut Vec::new(), MAX_DEPTH, &mut found);
    }
    let mut seen = HashSet::new();
    found.retain(|p: &Shelved| seen.insert(p.name.to_lowercase()));
    found.sort_by_key(|p| p.name.to_lowercase());
    found
}

fn collect(dir: &Path, categories: &mut Vec<String>, depth: usize, found: &mut Vec<Shelved>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return,
        Err(e) => {
            log::debug!("skipped preset folder {}: {e}", dir.display());
            return;
        }
    };
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(e) => {
                log::debug!("skipped an entry in {}: {e}", dir.display());
                continue;
            }
        };
        if path.is_dir() {
            if let Some(category) = path.file_name().filter(|_| depth > 0) {
                categories.push(category.to_string_lossy().into_owned());
                collect(&path, categories, depth - 1, found);
                categories.pop();
            }
        } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case(EXTENSION))
            && let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().into_owned())
        {
            let name = categories.iter().map(String::as_str).chain([stem.as_str()]).collect::<Vec<_>>().join(CATEGORY);
            found.push(Shelved { name, path });
        }
    }
}

#[cfg(target_os = "windows")]
fn documents() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    let mut raw = std::ptr::null_mut();
    let result = unsafe { SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT as u32, std::ptr::null_mut(), &mut raw) };
    let path = (result == 0 && !raw.is_null()).then(|| {
        // SAFETY: on success the shell returns a NUL-terminated UTF-16 string that stays valid until CoTaskMemFree.
        let len = (0..).take_while(|&i| unsafe { *raw.add(i) } != 0).count();
        PathBuf::from(std::ffi::OsString::from_wide(unsafe { std::slice::from_raw_parts(raw, len) }))
    });
    unsafe { CoTaskMemFree(raw.cast()) };
    if path.is_none() {
        log::debug!("the Documents folder could not be found ({result})");
    }
    path
}

#[cfg(not(target_os = "windows"))]
fn documents() -> Option<PathBuf> {
    None
}

#[cfg(test)]
#[path = "preset_folders_tests.rs"]
mod tests;
