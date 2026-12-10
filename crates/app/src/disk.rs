use crate::app::{Mode, Shared, State};
use fm_studio_engine::{Session, WavFormat, cache_dir};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(2);
const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];

#[derive(Default)]
pub struct FreeSpace {
    found: Arc<Mutex<Option<(PathBuf, u64)>>>,
    busy: Arc<AtomicBool>,
    asked: Option<(PathBuf, Instant)>,
    shown: Option<(PathBuf, u64)>,
}

impl FreeSpace {
    pub fn poll(&mut self, folder: Option<PathBuf>, shared: &Arc<Shared>) -> bool {
        let landed = self.found.lock().ok().and_then(|f| f.clone());
        let changed = landed != self.shown;
        self.shown = landed;
        let Some(folder) = folder else { return changed };
        let fresh = self.asked.as_ref().is_some_and(|(asked, at)| *asked == folder && at.elapsed() < REFRESH);
        if fresh || self.busy.swap(true, Ordering::AcqRel) {
            return changed;
        }
        self.asked = Some((folder.clone(), Instant::now()));
        let (found, busy, shared) = (self.found.clone(), self.busy.clone(), shared.clone());
        std::thread::spawn(move || {
            match fm_studio_native::free_space(&folder) {
                Ok(free) => {
                    if let Ok(mut slot) = found.lock() {
                        *slot = Some((folder, free));
                    }
                }
                Err(e) => log::warn!("free space of {}: {e}", folder.display()),
            }
            busy.store(false, Ordering::Release);
            shared.wake();
        });
        changed
    }

    #[cfg(test)]
    pub fn showing(folder: PathBuf, free: u64) -> FreeSpace {
        FreeSpace { shown: Some((folder, free)), ..FreeSpace::default() }
    }

    pub fn of(&self, folder: &Path) -> Option<u64> {
        self.shown.as_ref().filter(|(at, _)| at == folder).map(|(_, free)| *free)
    }
}

pub fn poll(s: &mut State) -> bool {
    let folder = folder(s);
    let shared = s.shared.clone();
    s.free.poll(folder, &shared)
}

pub fn folder(s: &State) -> Option<PathBuf> {
    let path = match s.mode {
        Mode::Waveform => s.doc.as_ref().map(|d| d.path.parent())?,
        Mode::Multitrack => s.multi.session().map(|_| s.multi.path().and_then(Path::parent))?,
    };
    Some(path.filter(|p| !p.as_os_str().is_empty()).map_or_else(cache_dir, Path::to_path_buf))
}

pub fn bits(format: Option<WavFormat>) -> u16 {
    match format {
        Some(WavFormat::Int16) => 16,
        Some(WavFormat::Int24) => 24,
        Some(WavFormat::Int32 | WavFormat::Float32) | None => 32,
    }
}

pub fn size(session: &Session, bits: u16) -> u64 {
    session.frames() * session.channels as u64 * u64::from(bits) / 8
}

pub fn size_text(bytes: u64) -> String {
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.2} {}", UNITS[unit])
}

#[cfg(test)]
#[path = "disk_tests.rs"]
mod tests;
