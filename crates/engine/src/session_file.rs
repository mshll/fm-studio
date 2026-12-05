use crate::{
    Clip, Fade, FadeShape, LoadError, Peaks, Session, Track, WavFormat, db_to_gain, gain_to_db, load, save_wav,
};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FORMAT: &str = "fm-studio-session";
const VERSION: u32 = 1;
const MAX_CHANNELS: usize = 32;
pub(crate) const MAX_RATE: u32 = 768_000;
pub(crate) const MAX_FRAMES: u64 = 1 << 40;

#[derive(Debug)]
pub enum SessionError {
    Io(io::Error),
    Parse(String),
    Source { path: PathBuf, error: LoadError },
    RateMismatch { path: PathBuf, rate: u32, session: u32 },
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionError::Io(e) => write!(f, "could not read or write the session: {e}"),
            SessionError::Parse(e) => write!(f, "the session file is damaged: {e}"),
            SessionError::Source { path, error } => write!(f, "{}: {error}", path.display()),
            SessionError::RateMismatch { path, rate, session } => {
                write!(f, "{} is {rate} Hz and the session is {session} Hz", path.display())
            }
        }
    }
}

impl std::error::Error for SessionError {}

impl From<io::Error> for SessionError {
    fn from(e: io::Error) -> SessionError {
        SessionError::Io(e)
    }
}

#[derive(Serialize, Deserialize)]
struct FileV1 {
    format: String,
    version: u32,
    rate: u32,
    channels: usize,
    #[serde(default = "unity_db")]
    master_db: Option<f32>,
    sources: Vec<SourceV1>,
    tracks: Vec<TrackV1>,
}

#[derive(Serialize, Deserialize)]
struct SourceV1 {
    path: String,
}

#[derive(Serialize, Deserialize)]
struct TrackV1 {
    name: String,
    #[serde(default = "unity_db")]
    gain_db: Option<f32>,
    pan: f32,
    mute: bool,
    solo: bool,
    armed: bool,
    clips: Vec<ClipV1>,
}

#[derive(Serialize, Deserialize)]
struct ClipV1 {
    source: Option<usize>,
    offset: u64,
    len: u64,
    at: u64,
    fade_in: FadeV1,
    fade_out: FadeV1,
    #[serde(default = "unity_db")]
    gain_db: Option<f32>,
}

#[derive(Serialize, Deserialize)]
struct FadeV1 {
    len: u64,
    shape: FadeShape,
    #[serde(default)]
    skip: u64,
}

impl From<Fade> for FadeV1 {
    fn from(f: Fade) -> FadeV1 {
        FadeV1 { len: f.len, shape: f.shape, skip: f.skip }
    }
}

impl From<FadeV1> for Fade {
    fn from(f: FadeV1) -> Fade {
        Fade { len: f.len, shape: f.shape, skip: f.skip }
    }
}

fn unity_db() -> Option<f32> {
    Some(0.0)
}

fn to_db(gain: f32) -> Option<f32> {
    Some(gain_to_db(gain)).filter(|db| db.is_finite())
}

fn from_db(db: Option<f32>) -> f32 {
    db.map_or(0.0, db_to_gain)
}

pub fn write_session(
    session: &Session,
    path: &Path,
    source: &mut dyn FnMut(&Arc<Peaks>) -> io::Result<PathBuf>,
) -> Result<(), SessionError> {
    let path = &std::path::absolute(path)?;
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut seen: Vec<(Arc<Peaks>, usize)> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    let mut tracks = Vec::with_capacity(session.tracks.len());
    for track in &session.tracks {
        let mut clips = Vec::with_capacity(track.clips.len());
        for clip in &track.clips {
            let source = match &clip.source {
                None => None,
                Some(peaks) => Some(match seen.iter().find(|(s, _)| Arc::ptr_eq(s, peaks)) {
                    Some(&(_, i)) => i,
                    None => {
                        let path = stored(&source(peaks)?, dir);
                        let i = paths.iter().position(|p| *p == path).unwrap_or_else(|| {
                            paths.push(path);
                            paths.len() - 1
                        });
                        seen.push((peaks.clone(), i));
                        i
                    }
                }),
            };
            clips.push(ClipV1 {
                source,
                offset: clip.offset,
                len: clip.len,
                at: clip.at,
                fade_in: clip.fade_in.into(),
                fade_out: clip.fade_out.into(),
                gain_db: to_db(clip.gain),
            });
        }
        tracks.push(TrackV1 {
            name: track.name.clone(),
            gain_db: to_db(track.gain),
            pan: track.pan,
            mute: track.mute,
            solo: track.solo,
            armed: track.armed,
            clips,
        });
    }
    let file = FileV1 {
        format: FORMAT.into(),
        version: VERSION,
        rate: session.rate,
        channels: session.channels,
        master_db: to_db(session.master),
        sources: paths.into_iter().map(|path| SourceV1 { path }).collect(),
        tracks,
    };
    let json = serde_json::to_vec_pretty(&file).map_err(|e| SessionError::Io(io::Error::other(e)))?;
    write_atomic(path, &json)?;
    Ok(())
}

pub fn save_session(session: &Session, path: &Path) -> Result<(), SessionError> {
    let path = &std::path::absolute(path)?;
    let dir = path.parent().unwrap_or(Path::new(""));
    let stem = path.file_stem().map_or_else(Default::default, |s| s.to_string_lossy().into_owned());
    let track_of = |peaks: &Arc<Peaks>| {
        session
            .tracks
            .iter()
            .find(|t| t.clips.iter().any(|c| c.source.as_ref().is_some_and(|s| Arc::ptr_eq(s, peaks))))
            .map_or("", |t| t.name.as_str())
    };
    write_session(session, path, &mut |peaks| origin(peaks, dir, &stem, track_of(peaks)))
}

fn origin(peaks: &Arc<Peaks>, dir: &Path, stem: &str, track: &str) -> io::Result<PathBuf> {
    let data = peaks.data();
    if let Some(origin) = data.origin.current() {
        return Ok(origin);
    }
    let folder = dir.join(format!("{stem} Recorded"));
    std::fs::create_dir_all(&folder)?;
    let name: String =
        track.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    let target = (1..)
        .map(|n| folder.join(format!("{name}_{n}.wav")))
        .find(|p| !p.exists())
        .ok_or_else(|| io::Error::other("no free file name for the recording"))?;
    save_wav(&Session::single(peaks.clone(), name), WavFormat::Float32, &target)?;
    data.origin.set(target.clone());
    Ok(target)
}

fn stored(origin: &Path, dir: &Path) -> String {
    match origin.strip_prefix(dir) {
        Ok(relative) if !dir.as_os_str().is_empty() => {
            relative.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
        }
        _ => origin.to_string_lossy().into_owned(),
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path.file_name().map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
    let tmp = path.with_file_name(format!(".{name}.fm-studio-tmp"));
    let result = File::create(&tmp)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        match std::fs::remove_file(&tmp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                log::warn!("could not remove {}: {e}", tmp.display())
            }
            _ => {}
        }
    }
    result
}

pub fn load_session(path: &Path) -> Result<Session, SessionError> {
    let path = &std::path::absolute(path)?;
    let bytes = std::fs::read(path)?;
    let file: FileV1 = serde_json::from_slice(&bytes).map_err(|e| SessionError::Parse(e.to_string()))?;
    if file.format != FORMAT {
        return Err(SessionError::Parse(format!("not a session file (format \"{}\")", file.format)));
    }
    if file.version != VERSION {
        return Err(SessionError::Parse(format!("version {} is not supported", file.version)));
    }
    if !(1..=MAX_CHANNELS).contains(&file.channels) {
        return Err(SessionError::Parse(format!("{} channels (1 to {MAX_CHANNELS} are supported)", file.channels)));
    }
    if !(1..=MAX_RATE).contains(&file.rate) {
        return Err(SessionError::Parse(format!("a rate of {} Hz (1 to {MAX_RATE} Hz are supported)", file.rate)));
    }
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut decoded: Vec<(PathBuf, Arc<Peaks>)> = Vec::new();
    let mut sources = Vec::with_capacity(file.sources.len());
    for source in &file.sources {
        let full = dir.join(&source.path);
        let peaks = match decoded.iter().find(|(p, _)| *p == full) {
            Some((_, peaks)) => peaks.clone(),
            None => {
                let peaks = Arc::new(load(&full).map_err(|error| SessionError::Source { path: full.clone(), error })?);
                let rate = peaks.data().rate;
                if rate != file.rate {
                    return Err(SessionError::RateMismatch { path: full, rate, session: file.rate });
                }
                decoded.push((full, peaks.clone()));
                peaks
            }
        };
        sources.push(peaks);
    }
    let tracks = file.tracks.into_iter().map(|t| track(t, &sources)).collect::<Result<_, _>>()?;
    Ok(Session { rate: file.rate, channels: file.channels, tracks, master: from_db(file.master_db) })
}

fn track(t: TrackV1, sources: &[Arc<Peaks>]) -> Result<Track, SessionError> {
    let mut clips = t
        .clips
        .into_iter()
        .map(|c| {
            let source = c
                .source
                .map(|i| {
                    sources.get(i).cloned().ok_or_else(|| SessionError::Parse(format!("clip uses missing source {i}")))
                })
                .transpose()?;
            let frames = source.as_ref().map_or(u64::MAX, |s| s.data().frames() as u64);
            if c.len == 0
                || c.offset.checked_add(c.len).is_none_or(|end| end > frames)
                || c.at.checked_add(c.len).is_none_or(|end| end > MAX_FRAMES)
            {
                return Err(SessionError::Parse(format!("a clip on \"{}\" lies outside its source", t.name)));
            }
            if [&c.fade_in, &c.fade_out].iter().any(|f| f.len > 0 && f.skip >= f.len) {
                return Err(SessionError::Parse(format!("a fade on \"{}\" skips its whole curve", t.name)));
            }
            Ok(Clip {
                source,
                offset: c.offset,
                len: c.len,
                at: c.at,
                fade_in: c.fade_in.into(),
                fade_out: c.fade_out.into(),
                gain: from_db(c.gain_db),
            })
        })
        .collect::<Result<Vec<Clip>, SessionError>>()?;
    clips.sort_by_key(|c| c.at);
    if clips.windows(2).any(|w| w[0].end() > w[1].at) {
        return Err(SessionError::Parse(format!("clips on \"{}\" overlap", t.name)));
    }
    Ok(Track {
        name: t.name,
        clips,
        gain: from_db(t.gain_db),
        pan: t.pan.clamp(-1.0, 1.0),
        mute: t.mute,
        solo: t.solo,
        armed: t.armed,
    })
}

#[cfg(test)]
#[path = "session_file_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mixdown_tests.rs"]
mod mixdown_tests;
