use crate::store::Samples;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq)]
struct Stamp {
    path: PathBuf,
    len: Option<u64>,
    modified: Option<SystemTime>,
}

impl Stamp {
    fn of(path: PathBuf) -> Stamp {
        let meta = std::fs::metadata(&path).ok();
        Stamp { len: meta.as_ref().map(|m| m.len()), modified: meta.and_then(|m| m.modified().ok()), path }
    }

    fn holds(&self) -> bool {
        self.len.is_some() && Stamp::of(self.path.clone()) == *self
    }
}

#[derive(Debug, Default)]
pub struct Origin(Mutex<Option<Stamp>>);

impl Origin {
    pub fn at(path: PathBuf) -> Origin {
        Origin(Mutex::new(Some(Stamp::of(path))))
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.lock().as_ref().map(|s| s.path.clone())
    }

    pub fn current(&self) -> Option<PathBuf> {
        self.lock().as_ref().filter(|s| s.holds()).map(|s| s.path.clone())
    }

    pub fn set(&self, path: PathBuf) {
        *self.lock() = Some(Stamp::of(path));
    }

    pub fn clear(&self) {
        *self.lock() = None;
    }

    fn lock(&self) -> MutexGuard<'_, Option<Stamp>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Clone for Origin {
    fn clone(&self) -> Origin {
        Origin(Mutex::new(self.lock().clone()))
    }
}

#[derive(Debug)]
pub struct AudioData {
    pub rate: u32,
    pub channels: Vec<Samples>,
    pub origin: Origin,
}

impl AudioData {
    pub fn new(rate: u32, channels: Vec<Samples>) -> AudioData {
        AudioData { rate, channels, origin: Origin::default() }
    }

    pub fn from_vecs(rate: u32, channels: Vec<Vec<f32>>) -> AudioData {
        AudioData::new(rate, channels.into_iter().map(Samples::from).collect())
    }

    pub fn frames(&self) -> usize {
        self.channels.first().map_or(0, |c| c.len())
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.rate)
    }

    pub fn sample(&self, channel: usize, frame: usize) -> f32 {
        let ch = &self.channels[channel.min(self.channels.len() - 1)];
        ch.get(frame).copied().unwrap_or(0.0)
    }
}

#[cfg(test)]
#[path = "buffer_tests.rs"]
mod tests;
