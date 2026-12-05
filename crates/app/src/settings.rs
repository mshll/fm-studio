use fm_studio_engine::Chain;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const DATA_DIR_ENV: &str = "FM_STUDIO_DATA_DIR";
pub const MIN_LATENCY_MS: i32 = -1000;
pub const MAX_LATENCY_MS: i32 = 1000;
const FILE: &str = "settings.json";

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub latency_ms: i32,
    pub favorites: Vec<Favorite>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Favorite {
    pub name: String,
    pub chain: Chain,
}

impl Settings {
    pub fn load(dir: &Path) -> Settings {
        let path = dir.join(FILE);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => {
                log::info!("settings: {}: {e}; using defaults", path.display());
                return Settings::default();
            }
        };
        match serde_json::from_slice::<Settings>(&bytes) {
            Ok(settings) => Settings { latency_ms: clamp_latency(settings.latency_ms), ..settings },
            Err(e) => {
                log::warn!("settings: {} is damaged ({e}); using defaults", path.display());
                Settings::default()
            }
        }
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        write_atomic(&dir.join(FILE), &json)
    }
}

pub fn clamp_latency(ms: i32) -> i32 {
    ms.clamp(MIN_LATENCY_MS, MAX_LATENCY_MS)
}

pub fn data_dir() -> Option<PathBuf> {
    pick_data_dir(std::env::var_os(DATA_DIR_ENV), rune::is_headless(), platform_dir)
}

pub fn pick_data_dir(env: Option<OsString>, headless: bool, platform: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    match env.filter(|v| !v.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None if headless => None,
        None => platform(),
    }
}

#[cfg(windows)]
fn platform_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map(|a| PathBuf::from(a).join("FM Studio"))
}

#[cfg(target_os = "macos")]
fn platform_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join("Library/Application Support/FM Studio"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_dir() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = || std::env::var_os("HOME").filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join(".local/share"));
    xdg.or_else(home).map(|d| d.join("fm-studio"))
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path.file_name().map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
    let tmp = path.with_file_name(format!(".{name}.fm-studio-tmp"));
    let result = File::create(&tmp)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err()
        && let Err(e) = std::fs::remove_file(&tmp)
        && e.kind() != io::ErrorKind::NotFound
    {
        log::warn!("could not remove {}: {e}", tmp.display());
    }
    result
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
