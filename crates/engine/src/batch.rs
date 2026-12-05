use crate::{ExportSettings, Session};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone)]
pub struct BatchSettings {
    pub inputs: Vec<PathBuf>,
    pub out_dir: PathBuf,
    pub export: ExportSettings,
    pub overwrite: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BatchProgress {
    pub file: usize,
    pub files: usize,
    pub fraction: f32,
}

#[derive(Debug, Default)]
pub struct BatchReport {
    pub written: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, String)>,
    pub cancelled: bool,
}

pub fn batch_output(_input: &Path, _out_dir: &Path, _extension: &str, _overwrite: bool) -> PathBuf {
    unimplemented!()
}

pub fn run_batch(
    _settings: &BatchSettings,
    _process: &mut dyn FnMut(Session) -> io::Result<Session>,
    _progress: &mut dyn FnMut(BatchProgress),
    _cancel: &AtomicBool,
) -> BatchReport {
    unimplemented!()
}
