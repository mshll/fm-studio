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
    numbered(input, out_dir, extension, |path| !overwrite && path.exists())
}

fn numbered(input: &Path, out_dir: &Path, extension: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let stem = input.file_stem().map_or_else(|| "Untitled".into(), |s| s.to_string_lossy());
    let named = |suffix: &str| out_dir.join(format!("{stem}{suffix}.{extension}"));
    let mut path = named("");
    let mut n = 1;
    while taken(&path) {
        n += 1;
        path = named(&format!(" {n}"));
    }
    path
}

fn identity(path: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| {
        let parent = path.parent().and_then(|p| std::fs::canonicalize(p).ok());
        match (parent, path.file_name()) {
            (Some(parent), Some(name)) => parent.join(name),
            _ => path.to_path_buf(),
        }
    });
    if cfg!(windows) { PathBuf::from(resolved.to_string_lossy().to_lowercase()) } else { resolved }
}

fn plan(settings: &BatchSettings) -> Vec<PathBuf> {
    let extension = settings.export.format.extension();
    let inputs: Vec<PathBuf> = settings.inputs.iter().map(|p| identity(p)).collect();
    let mut planned: Vec<PathBuf> = Vec::with_capacity(inputs.len());
    let mut outputs = Vec::with_capacity(inputs.len());
    for (i, input) in settings.inputs.iter().enumerate() {
        let out = numbered(input, &settings.out_dir, extension, |path| {
            let id = identity(path);
            let other_input = inputs.iter().enumerate().any(|(j, p)| j != i && *p == id);
            other_input || planned.contains(&id) || (!settings.overwrite && path.exists())
        });
        planned.push(identity(&out));
        outputs.push(out);
    }
    outputs
}

pub fn run_batch(
    settings: &BatchSettings,
    process: &mut dyn FnMut(Session) -> io::Result<Session>,
    progress: &mut dyn FnMut(BatchProgress),
    cancel: &AtomicBool,
) -> BatchReport {
    let mut report = BatchReport::default();
    let files = settings.inputs.len();
    let outputs = plan(settings);
    for (file, (input, out)) in settings.inputs.iter().zip(outputs).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        progress(BatchProgress { file, files, fraction: file as f32 / files as f32 });
        let mut exported = |fraction: f32| {
            progress(BatchProgress { file, files, fraction: (file as f32 + fraction) / files as f32 });
            !cancel.load(Ordering::Relaxed)
        };
        match convert(&settings.export, input, out, process, &mut exported) {
            Ok(path) => report.written.push(path),
            Err(e) if matches!(e, ExportError::Cancelled) || cancel.load(Ordering::Relaxed) => {
                report.cancelled = true;
                break;
            }
            Err(e) => report.failed.push((input.clone(), e.to_string())),
        }
    }
    report
}

fn convert(
    settings: &ExportSettings,
    input: &Path,
    out: PathBuf,
    process: &mut dyn FnMut(Session) -> io::Result<Session>,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<PathBuf, ExportError> {
    let source = load(input).map_err(|e| ExportError::Io(io::Error::other(e.to_string())))?;
    let name = input.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let session = process(Session::single(Arc::new(source), name))?;
    export(&session, Span::between(0, session.frames()), settings, &out, progress)?;
    Ok(out)
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
