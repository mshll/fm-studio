use crate::{Session, Span, WavFormat};
use std::fmt;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mp3Mode {
    Cbr(u32),
    Vbr(u8),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExportFormat {
    Wav(WavFormat),
    Mp3(Mp3Mode),
    Flac { bits: u8 },
    Vorbis { quality: f32 },
}

impl ExportFormat {
    pub fn extension(&self) -> &'static str {
        unimplemented!()
    }

    pub fn label(&self) -> &'static str {
        unimplemented!()
    }
}

pub const DEFAULT_CEILING_DBTP: f32 = -1.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoudnessTarget {
    pub lufs: f32,
    pub ceiling_dbtp: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoudnessPreset {
    Podcast,
    Broadcast,
    Music,
}

impl LoudnessPreset {
    pub const ALL: [LoudnessPreset; 3] = [LoudnessPreset::Podcast, LoudnessPreset::Broadcast, LoudnessPreset::Music];

    pub fn lufs(self) -> f32 {
        unimplemented!()
    }

    pub fn label(self) -> &'static str {
        unimplemented!()
    }

    pub fn target(self, ceiling_dbtp: f32) -> LoudnessTarget {
        LoudnessTarget { lufs: self.lufs(), ceiling_dbtp }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExportSettings {
    pub format: ExportFormat,
    pub loudness: Option<LoudnessTarget>,
}

#[derive(Debug)]
pub enum ExportError {
    Io(io::Error),
    Cancelled,
    Unmeasurable,
    Unsupported(String),
}

impl fmt::Display for ExportError {
    fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        unimplemented!()
    }
}

impl std::error::Error for ExportError {}

impl From<io::Error> for ExportError {
    fn from(e: io::Error) -> ExportError {
        ExportError::Io(e)
    }
}

pub fn export(
    _session: &Session,
    _span: Span,
    _settings: &ExportSettings,
    _path: &Path,
    _progress: &mut dyn FnMut(f32) -> bool,
) -> Result<(), ExportError> {
    unimplemented!()
}
