use crate::{ExportError, ExportSettings, Session, Span, export, load};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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

pub fn batch_output(input: &Path, out_dir: &Path, extension: &str, overwrite: bool) -> PathBuf {
    let stem = input.file_stem().map_or_else(|| "Untitled".into(), |s| s.to_string_lossy());
    let named = |suffix: &str| out_dir.join(format!("{stem}{suffix}.{extension}"));
    let mut path = named("");
    let mut n = 1;
    while !overwrite && path.exists() {
        n += 1;
        path = named(&format!(" {n}"));
    }
    path
}

pub fn run_batch(
    settings: &BatchSettings,
    process: &mut dyn FnMut(Session) -> io::Result<Session>,
    progress: &mut dyn FnMut(BatchProgress),
    cancel: &AtomicBool,
) -> BatchReport {
    let mut report = BatchReport::default();
    let files = settings.inputs.len();
    for (file, input) in settings.inputs.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        progress(BatchProgress { file, files, fraction: file as f32 / files as f32 });
        let mut exported = |fraction: f32| {
            progress(BatchProgress { file, files, fraction: (file as f32 + fraction) / files as f32 });
            !cancel.load(Ordering::Relaxed)
        };
        match convert(settings, input, process, &mut exported) {
            Ok(path) => report.written.push(path),
            Err(ExportError::Cancelled) => {
                report.cancelled = true;
                break;
            }
            Err(e) => report.failed.push((input.clone(), e.to_string())),
        }
    }
    report
}

fn convert(
    settings: &BatchSettings,
    input: &Path,
    process: &mut dyn FnMut(Session) -> io::Result<Session>,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<PathBuf, ExportError> {
    let source = load(input).map_err(|e| ExportError::Io(io::Error::other(e.to_string())))?;
    let name = input.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let session = process(Session::single(Arc::new(source), name))?;
    let out = batch_output(input, &settings.out_dir, settings.export.format.extension(), settings.overwrite);
    export(&session, Span::between(0, session.frames()), &settings.export, &out, progress)?;
    Ok(out)
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
