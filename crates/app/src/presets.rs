use crate::settings::write_atomic;
use std::io;
use std::path::{Path, PathBuf};

const FOLDER: &str = "Presets";
const FORBIDDEN: &str = r#"<>:"/\|?*"#;
const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
const NUMBERED: [&str; 2] = ["COM", "LPT"];

pub fn folder(data_dir: &Path, plugin: &str) -> PathBuf {
    data_dir.join(FOLDER).join(file_name(plugin))
}

pub fn file_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_control() || FORBIDDEN.contains(c) { '_' } else { c }).collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    if trimmed.is_empty() {
        return "_".into();
    }
    let stem = trimmed.split('.').next().unwrap_or(trimmed).trim_end();
    if reserved(stem) { format!("_{trimmed}") } else { trimmed.to_string() }
}

fn reserved(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    let numbered = NUMBERED.iter().any(|p| upper.strip_prefix(p).is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9'])));
    numbered || DEVICES.contains(&upper.as_str())
}

pub fn path(folder: &Path, name: &str, extension: &str) -> PathBuf {
    folder.join(format!("{}.{extension}", file_name(name)))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub name: String,
    pub path: PathBuf,
}

pub fn list(folder: &Path, extension: &str) -> Vec<Preset> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            log::warn!("presets: {}: {e}", folder.display());
            return Vec::new();
        }
    };
    let mut presets: Vec<Preset> = entries
        .filter_map(|e| e.map_err(|err| log::warn!("presets: {}: {err}", folder.display())).ok())
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case(extension)))
        .filter_map(|path| Some(Preset { name: path.file_stem()?.to_string_lossy().into_owned(), path }))
        .collect();
    presets.sort_by_key(|p| p.name.to_lowercase());
    presets
}

pub fn save(folder: &Path, name: &str, extension: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let path = path(folder, name, extension);
    std::fs::create_dir_all(folder)?;
    write_atomic(&path, bytes)?;
    Ok(path)
}

#[cfg(test)]
#[path = "presets_tests.rs"]
mod tests;
