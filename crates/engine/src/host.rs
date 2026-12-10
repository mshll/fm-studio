use crate::marker::marked;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

static DRIVER_MARKER: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn set_driver_marker(path: Option<PathBuf>) {
    *DRIVER_MARKER.lock().unwrap_or_else(PoisonError::into_inner) = path;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioHost {
    #[default]
    System,
    Asio,
}

impl AudioHost {
    pub fn name(self) -> &'static str {
        match self {
            AudioHost::System => SYSTEM_NAME,
            AudioHost::Asio => "ASIO",
        }
    }

    pub fn available() -> Vec<AudioHost> {
        std::iter::once(AudioHost::System).chain(asio_listed().then_some(AudioHost::Asio)).collect()
    }

    pub(crate) fn opening<T>(self, open: impl FnOnce() -> T) -> T {
        if self == AudioHost::System {
            return open();
        }
        let marker = DRIVER_MARKER.lock().unwrap_or_else(PoisonError::into_inner).clone();
        marked(marker.as_deref(), self.name(), open)
    }

    pub(crate) fn cpal(self) -> cpal::Host {
        match self {
            AudioHost::System => cpal::default_host(),
            AudioHost::Asio => asio_host().unwrap_or_else(|| {
                log::warn!("audio host: ASIO is not available; using {SYSTEM_NAME}");
                cpal::default_host()
            }),
        }
    }
}

#[cfg(windows)]
const SYSTEM_NAME: &str = "WASAPI";
#[cfg(target_os = "macos")]
const SYSTEM_NAME: &str = "Core Audio";
#[cfg(all(unix, not(target_os = "macos")))]
const SYSTEM_NAME: &str = "ALSA";

#[cfg(all(windows, feature = "asio"))]
fn asio_listed() -> bool {
    cpal::available_hosts().contains(&cpal::HostId::Asio)
}

#[cfg(not(all(windows, feature = "asio")))]
fn asio_listed() -> bool {
    false
}

#[cfg(all(windows, feature = "asio"))]
fn asio_host() -> Option<cpal::Host> {
    cpal::host_from_id(cpal::HostId::Asio).inspect_err(|e| log::warn!("audio host: ASIO could not start: {e}")).ok()
}

#[cfg(not(all(windows, feature = "asio")))]
fn asio_host() -> Option<cpal::Host> {
    None
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
