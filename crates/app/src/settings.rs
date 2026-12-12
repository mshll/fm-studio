use fm_studio_engine::{AudioHost, Chain, default_plugin_dirs};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const DATA_DIR_ENV: &str = "FM_STUDIO_DATA_DIR";
pub const MIN_LATENCY_MS: i32 = -1000;
pub const MAX_LATENCY_MS: i32 = 1000;
const FILE: &str = "settings.json";

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub latency_ms: i32,
    pub audio_host: AudioHost,
    pub favorites: Vec<Favorite>,
    pub plugin_folders: Option<Vec<PathBuf>>,
    pub auto_crossfade: bool,
    unreadable: Vec<Value>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            latency_ms: 0,
            audio_host: AudioHost::default(),
            favorites: Vec::new(),
            plugin_folders: None,
            auto_crossfade: true,
            unreadable: Vec::new(),
        }
    }
}

#[derive(Serialize)]
struct Stored {
    latency_ms: i32,
    audio_host: Option<Value>,
    favorites: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plugin_folders: Option<Value>,
    auto_crossfade: bool,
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
        let stored = match serde_json::from_slice::<serde_json::Map<String, Value>>(&bytes) {
            Ok(stored) => stored,
            Err(e) => {
                log::warn!("settings: {} is damaged ({e}); using defaults", path.display());
                return Settings::default();
            }
        };
        let field = |name: &str| stored.get(name).filter(|v| !v.is_null());
        let latency_ms = field("latency_ms").map_or(0, |raw| {
            i32::deserialize(raw).unwrap_or_else(|e| {
                log::warn!("settings: the latency could not be read ({e}); using the default");
                0
            })
        });
        let audio_host = field("audio_host").map_or_else(AudioHost::default, |raw| {
            AudioHost::deserialize(raw).unwrap_or_else(|e| {
                log::warn!("settings: the audio system could not be read ({e}); using the default");
                AudioHost::default()
            })
        });
        let plugin_folders = field("plugin_folders").and_then(|raw| {
            Vec::<PathBuf>::deserialize(raw)
                .map_err(|e| log::warn!("settings: the plugin folders could not be read ({e}); using the defaults"))
                .ok()
        });
        let auto_crossfade = field("auto_crossfade").is_none_or(|raw| {
            bool::deserialize(raw).unwrap_or_else(|e| {
                log::warn!("settings: automatic crossfades could not be read ({e}); using the default");
                true
            })
        });
        let favorites = field("favorites").map_or_else(Vec::new, |raw| {
            Vec::<Value>::deserialize(raw).unwrap_or_else(|e| {
                log::warn!("settings: the favorites could not be read ({e}); none are loaded");
                Vec::new()
            })
        });
        let mut settings =
            Settings { latency_ms: clamp_latency(latency_ms), audio_host, plugin_folders, auto_crossfade, ..Settings::default() };
        for raw in favorites {
            match Favorite::deserialize(&raw) {
                Ok(favorite) => settings.favorites.push(favorite),
                Err(e) => {
                    log::warn!("settings: a favorite could not be read ({e}); it is kept as it is");
                    settings.unreadable.push(raw);
                }
            }
        }
        settings
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let readable = self.favorites.iter().map(serde_json::to_value).collect::<Result<Vec<_>, _>>().map_err(io::Error::other)?;
        let stored = Stored {
            latency_ms: self.latency_ms,
            audio_host: Some(serde_json::to_value(self.audio_host).map_err(io::Error::other)?),
            favorites: readable.into_iter().chain(self.unreadable.iter().cloned()).collect(),
            plugin_folders: self.plugin_folders.as_ref().map(serde_json::to_value).transpose().map_err(io::Error::other)?,
            auto_crossfade: self.auto_crossfade,
        };
        let json = serde_json::to_vec_pretty(&stored).map_err(io::Error::other)?;
        write_atomic(&dir.join(FILE), &json)
    }

    pub fn plugin_folders(&self) -> Vec<PathBuf> {
        self.plugin_folders.clone().unwrap_or_else(default_plugin_dirs)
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
    data_home().map(|d| d.join("fm-studio"))
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn data_home() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = || std::env::var_os("HOME").filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join(".local/share"));
    xdg.or_else(home)
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path.file_name().map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
    let tmp = path.with_file_name(format!(".{name}.fm-studio-tmp"));
    let result =
        File::create(&tmp).and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all())).and_then(|()| std::fs::rename(&tmp, path));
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
