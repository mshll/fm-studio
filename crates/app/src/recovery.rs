use crate::settings::write_atomic;
use fm_studio_engine::{PanLaw, Peaks, Session, WavFormat, load, load_session, read_markers, save_wav, wav_format, write_session};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const EVERY: Duration = Duration::from_secs(10);
const FOLDER: &str = "Recovery";
const LOCK: &str = "lock";
const WAVE: &str = "waveform.fmsession";
const WAVE_META: &str = "waveform.json";
const MULTI: &str = "multitrack.fmsession";
const MULTI_META: &str = "multitrack.json";
pub const TAKE: &str = "take.wav";
const TAKE_META: &str = "take.json";
const LANDED_PREFIX: &str = "take-";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaveMeta {
    pub name: String,
    pub path: PathBuf,
    pub format: Option<String>,
    pub rate: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiMeta {
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TakeTarget {
    Waveform,
    Multitrack,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TakeMeta {
    pub target: TakeTarget,
    pub at: u64,
    pub tracks: Vec<usize>,
    pub rate: u32,
    pub latency_ms: f64,
    pub file: Option<String>,
    pub limit: Option<u64>,
    pub document: Option<PathBuf>,
}

#[derive(Default)]
pub struct Want {
    pub wave: Option<(Arc<Session>, WaveMeta)>,
    pub multi: Option<(Arc<Session>, MultiMeta)>,
}

#[derive(Default)]
pub struct Recovered {
    pub wave: Option<(Session, WaveMeta)>,
    pub multi: Option<(Session, MultiMeta)>,
    pub takes: Vec<(Arc<Peaks>, TakeMeta)>,
    pub problems: Vec<String>,
    pub read: Vec<PathBuf>,
    pub take_records: Vec<(Option<String>, PathBuf)>,
}

#[derive(Clone)]
enum Seen {
    Unknown,
    Removed,
    Saved(Arc<Session>),
}

impl Seen {
    fn matches<M>(&self, want: Option<&(Arc<Session>, M)>) -> bool {
        match (self, want) {
            (Seen::Removed, None) => true,
            (Seen::Saved(a), Some((b, _))) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    fn of<M>(want: Option<&(Arc<Session>, M)>) -> Seen {
        want.map_or(Seen::Removed, |(s, _)| Seen::Saved(s.clone()))
    }
}

struct Source {
    peaks: Weak<Peaks>,
    path: PathBuf,
    whole: bool,
}

impl Source {
    fn holds(&self, peaks: &Arc<Peaks>) -> bool {
        std::ptr::eq(self.peaks.as_ptr(), Arc::as_ptr(peaks))
    }
}

type Sources = Arc<Mutex<Vec<Source>>>;

type Landed = Vec<(u64, Arc<Peaks>)>;

pub struct Recovery {
    dir: PathBuf,
    lock: Option<File>,
    sources: Sources,
    next: Arc<AtomicU64>,
    busy: Arc<AtomicBool>,
    writing: Arc<Mutex<bool>>,
    failed: Arc<Mutex<Option<String>>>,
    timer: Arc<AtomicBool>,
    landing: Arc<Mutex<Landed>>,
    take: Option<TakeMeta>,
    wave: Seen,
    multi: Seen,
    last: Option<Instant>,
    force: bool,
}

impl Recovery {
    pub fn claim(data_dir: &Path) -> io::Result<Recovery> {
        let root = data_dir.join(FOLDER);
        std::fs::create_dir_all(&root)?;
        loop {
            let dir = root.join(format!("{}-{}", std::process::id(), nonce()));
            match std::fs::create_dir(&dir) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                result => result?,
            }
            let lock = OpenOptions::new().read(true).write(true).create_new(true).open(dir.join(LOCK))?;
            match lock.try_lock() {
                Ok(()) => return Ok(Recovery::at(dir, lock)),
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(e)) => return Err(e),
            }
        }
    }

    fn at(dir: PathBuf, lock: File) -> Recovery {
        Recovery {
            dir,
            lock: Some(lock),
            sources: Arc::default(),
            next: Arc::default(),
            busy: Arc::default(),
            writing: Arc::default(),
            failed: Arc::default(),
            timer: Arc::default(),
            landing: Arc::default(),
            take: None,
            wave: Seen::Removed,
            multi: Seen::Removed,
            last: None,
            force: false,
        }
    }

    pub fn take_path(&self) -> PathBuf {
        self.dir.join(TAKE)
    }

    pub fn soon(&mut self) {
        self.force = true;
    }

    pub fn start_take(&mut self, meta: &TakeMeta) -> io::Result<()> {
        self.take = Some(meta.clone());
        self.force = true;
        describe_take(&self.dir.join(TAKE_META), meta)
    }

    pub fn adopt_take(&mut self, take: &Arc<Peaks>) {
        let data = take.data();
        let bytes = (data.frames() * data.channels.len() * size_of::<f32>()) as u64;
        let whole = std::fs::metadata(self.dir.join(TAKE)).is_ok_and(|m| m.len() >= bytes);
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        let name = format!("src-{n}.wav");
        let path = self.dir.join(&name);
        let Some(mut meta) = self.take.take() else {
            if whole {
                self.keep_backup(take, path, whole);
            }
            self.end_take();
            return;
        };
        meta.file = Some(name);
        if let Err(e) = describe_take(&self.dir.join(TAKE_META), &meta) {
            log::warn!("recovery: could not describe the landed take: {e}");
        }
        if self.keep_backup(take, path, whole) {
            self.landing.lock().unwrap_or_else(PoisonError::into_inner).push((n, take.clone()));
            match describe_take(&self.dir.join(landed_meta(n)), &meta) {
                Ok(()) => remove(&self.dir.join(TAKE_META)),
                Err(e) => log::warn!("recovery: could not keep the description of the landed take: {e}"),
            }
        }
        self.force = true;
    }

    fn keep_backup(&self, take: &Arc<Peaks>, path: PathBuf, whole: bool) -> bool {
        match std::fs::rename(self.dir.join(TAKE), &path) {
            Ok(()) => {
                lock(&self.sources).push(Source { peaks: Arc::downgrade(take), path, whole });
                true
            }
            Err(e) => {
                log::warn!("recovery: could not keep the take backup: {e}");
                false
            }
        }
    }

    pub fn end_take(&mut self) {
        self.take = None;
        for name in [TAKE_META, TAKE] {
            remove(&self.dir.join(name));
        }
        self.force = true;
    }

    pub fn problem(&mut self) -> Option<String> {
        let problem = self.failed.lock().unwrap_or_else(PoisonError::into_inner).take();
        if problem.is_some() {
            self.wave = Seen::Unknown;
            self.multi = Seen::Unknown;
        }
        problem
    }

    pub fn settled(&self, want: &Want) -> bool {
        !self.busy.load(Ordering::Acquire) && self.wave.matches(want.wave.as_ref()) && self.multi.matches(want.multi.as_ref())
    }

    pub fn due(&self, want: &Want) -> bool {
        !self.settled(want) && (self.force || self.last.is_none_or(|t| t.elapsed() >= EVERY))
    }

    pub fn tick(&mut self, want: Want, wake: impl Fn() + Send + 'static) {
        if self.busy.load(Ordering::Acquire) {
            return;
        }
        if self.settled(&want) {
            if self.failed.lock().unwrap_or_else(PoisonError::into_inner).is_none() {
                forget_landed(&self.dir, &self.landing, None);
            }
            return;
        }
        let wait = self.last.map_or(Duration::ZERO, |t| EVERY.saturating_sub(t.elapsed()));
        if !self.force && !wait.is_zero() {
            if !self.timer.swap(true, Ordering::AcqRel) {
                let timer = self.timer.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(wait);
                    timer.store(false, Ordering::Release);
                    wake();
                });
            }
            return;
        }
        self.force = false;
        self.last = Some(Instant::now());
        self.wave = Seen::of(want.wave.as_ref());
        self.multi = Seen::of(want.multi.as_ref());
        self.busy.store(true, Ordering::Release);
        let job = Job { dir: self.dir.clone(), sources: self.sources.clone(), next: self.next.clone() };
        let landing = self.landing.clone();
        let landed: Vec<u64> = landing.lock().unwrap_or_else(PoisonError::into_inner).iter().map(|(n, _)| *n).collect();
        let (busy, writing, failed) = (self.busy.clone(), self.writing.clone(), self.failed.clone());
        std::thread::spawn(move || {
            let closed = writing.lock().unwrap_or_else(PoisonError::into_inner);
            if !*closed {
                match job.write(want) {
                    Ok(()) => forget_landed(&job.dir, &landing, Some(&landed)),
                    Err(e) => {
                        log::warn!("recovery: autosave failed: {e}");
                        *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(e.to_string());
                    }
                }
            }
            drop(closed);
            busy.store(false, Ordering::Release);
            wake();
        });
    }

    pub fn close(mut self) {
        let mut closed = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        *closed = true;
        drop(self.lock.take());
        if let Err(e) = std::fs::remove_dir_all(&self.dir) {
            log::warn!("recovery: could not remove {}: {e}", self.dir.display());
        }
        drop(closed);
    }
}

struct Job {
    dir: PathBuf,
    sources: Sources,
    next: Arc<AtomicU64>,
}

impl Job {
    fn write(&self, want: Want) -> io::Result<()> {
        match want.wave {
            Some((session, meta)) => self.snapshot(&session, WAVE, WAVE_META, &meta)?,
            None => [WAVE, WAVE_META].iter().for_each(|n| remove(&self.dir.join(n))),
        }
        match want.multi {
            Some((session, meta)) => self.snapshot(&session, MULTI, MULTI_META, &meta)?,
            None => [MULTI, MULTI_META].iter().for_each(|n| remove(&self.dir.join(n))),
        }
        lock(&self.sources).retain(|source| {
            let alive = source.peaks.strong_count() > 0;
            if !alive {
                remove(&source.path);
            }
            alive
        });
        Ok(())
    }

    fn snapshot(&self, session: &Session, name: &str, meta_name: &str, meta: &impl Serialize) -> io::Result<()> {
        write_session(session, &self.dir.join(name), &mut |peaks| self.source(peaks)).map_err(io::Error::other)?;
        let json = serde_json::to_vec_pretty(meta).map_err(io::Error::other)?;
        write_atomic(&self.dir.join(meta_name), &json)
    }

    fn source(&self, peaks: &Arc<Peaks>) -> io::Result<PathBuf> {
        if let Some(path) = peaks.data().origin.current() {
            return Ok(path);
        }
        let known = lock(&self.sources).iter().find(|s| s.holds(peaks)).map(|s| (s.path.clone(), s.whole));
        let path = match known {
            Some((path, true)) => return Ok(path),
            Some((partial, false)) => partial,
            None => self.dir.join(format!("src-{}.wav", self.next.fetch_add(1, Ordering::Relaxed))),
        };
        save_wav(&Session::single(peaks.clone(), ""), WavFormat::Float32, &path)?;
        let mut sources = lock(&self.sources);
        match sources.iter_mut().find(|s| s.holds(peaks)) {
            Some(source) => source.whole = true,
            None => sources.push(Source { peaks: Arc::downgrade(peaks), path: path.clone(), whole: true }),
        }
        Ok(path)
    }
}

fn describe_take(path: &Path, meta: &TakeMeta) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(meta).map_err(io::Error::other)?;
    write_atomic(path, &json)
}

fn landed_meta(n: u64) -> String {
    format!("{LANDED_PREFIX}{n}.json")
}

fn landed_number(name: &str) -> Option<u64> {
    name.strip_prefix(LANDED_PREFIX)?.strip_suffix(".json")?.parse().ok()
}

fn forget_landed(dir: &Path, landing: &Mutex<Landed>, written: Option<&[u64]>) {
    landing.lock().unwrap_or_else(PoisonError::into_inner).retain(|(n, _)| {
        let covered = written.is_none_or(|ns| ns.contains(n));
        if covered {
            remove(&dir.join(landed_meta(*n)));
        }
        !covered
    });
}

fn lock(sources: &Sources) -> std::sync::MutexGuard<'_, Vec<Source>> {
    sources.lock().unwrap_or_else(PoisonError::into_inner)
}

fn remove(path: &Path) {
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != io::ErrorKind::NotFound
    {
        log::warn!("recovery: could not remove {}: {e}", path.display());
    }
}

fn nonce() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64)
}

pub fn found(data_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(data_dir.join(FOLDER)) else { return Vec::new() };
    let mut dead: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|dir| abandoned(dir))
        .filter_map(|dir| {
            if has_work(&dir) {
                let modified = std::fs::metadata(&dir).and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
                Some((modified, dir))
            } else {
                discard(&dir);
                None
            }
        })
        .collect();
    dead.sort_by_key(|a| std::cmp::Reverse(a.0));
    dead.into_iter().map(|(_, dir)| dir).collect()
}

fn abandoned(dir: &Path) -> bool {
    match OpenOptions::new().read(true).write(true).open(dir.join(LOCK)) {
        Ok(lock) => matches!(lock.try_lock(), Ok(())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(e) => {
            log::warn!("recovery: {}: {e}", dir.display());
            false
        }
    }
}

pub fn names(dir: &Path) -> Vec<String> {
    let wave = meta::<WaveMeta>(&dir.join(WAVE_META)).map(|m| m.name);
    let multi = meta::<MultiMeta>(&dir.join(MULTI_META)).map(|m| {
        m.path.as_deref().and_then(Path::file_name).map_or_else(|| "an untitled session".to_string(), |n| n.to_string_lossy().into_owned())
    });
    wave.into_iter().chain(multi).collect()
}

fn meta<M: for<'a> Deserialize<'a>>(path: &Path) -> Option<M> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

fn has_work(dir: &Path) -> bool {
    [WAVE_META, MULTI_META, TAKE_META].iter().any(|n| dir.join(n).is_file()) || !landed_records(dir).is_empty()
}

pub fn forget(dir: &Path, read: &[PathBuf]) {
    read.iter().for_each(|path| remove(path));
    if !has_work(dir) {
        discard(dir);
    }
}

pub fn discard(dir: &Path) {
    if let Err(e) = std::fs::remove_dir_all(dir) {
        log::warn!("recovery: could not remove {}: {e}", dir.display());
    }
}

pub fn read(dir: &Path) -> Recovered {
    let mut problems = Vec::new();
    let mut wave = part(dir, WAVE, WAVE_META, &mut problems).map(|(session, meta)| (Session { pan_law: PanLaw::Balance, ..session }, meta));
    let mut multi = part(dir, MULTI, MULTI_META, &mut problems);
    let read: Vec<PathBuf> = [(wave.is_some(), WAVE_META), (multi.is_some(), MULTI_META)]
        .into_iter()
        .filter(|(loaded, _)| *loaded)
        .map(|(_, name)| dir.join(name))
        .collect();
    let mut take_records = Vec::new();
    let mut takes: Vec<(Arc<Peaks>, TakeMeta)> = Vec::new();
    for path in landed_records(dir).into_iter().chain([dir.join(TAKE_META)]) {
        if let Some((peaks, meta)) = take(dir, &path, &mut problems) {
            take_records.push((meta.file.clone(), path));
            if meta.file.is_none() || takes.iter().all(|(_, landed)| landed.file != meta.file) {
                takes.push((peaks, meta));
            }
        }
    }
    for (_, meta) in &takes {
        let Some(path) = meta.document.as_deref() else { continue };
        match meta.target {
            TakeTarget::Waveform if wave.is_none() => wave = file_on_disk(path, &mut problems),
            TakeTarget::Multitrack if multi.is_none() => multi = session_on_disk(path, &mut problems),
            _ => {}
        }
    }
    let root = dir.parent().unwrap_or(dir);
    let sessions = || wave.iter().map(|(s, _)| s).chain(multi.iter().map(|(s, _)| s));
    let sources = || sessions().flat_map(|s| &s.tracks).flat_map(|t| &t.clips).filter_map(|c| c.source.as_ref());
    takes.retain(|(_, meta)| {
        let landed = meta.file.as_deref().map(|file| dir.join(file));
        !landed.is_some_and(|file| sources().any(|p| p.data().origin.path().is_some_and(|path| same_file(&path, &file))))
    });
    for peaks in sources().chain(takes.iter().map(|(p, _)| p)) {
        let origin = &peaks.data().origin;
        if origin.path().is_some_and(|p| p.starts_with(root)) {
            origin.clear();
        }
    }
    Recovered { wave, multi, takes, problems, read, take_records }
}

fn landed_records(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut records: Vec<(u64, PathBuf)> =
        entries.flatten().filter_map(|e| landed_number(&e.file_name().to_string_lossy()).map(|n| (n, e.path()))).collect();
    records.sort();
    records.into_iter().map(|(_, path)| path).collect()
}

fn part<M: for<'a> Deserialize<'a>>(dir: &Path, name: &str, meta_name: &str, problems: &mut Vec<String>) -> Option<(Session, M)> {
    let meta_path = dir.join(meta_name);
    if !meta_path.is_file() {
        return None;
    }
    let meta = std::fs::read(&meta_path).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()));
    let session = load_session(&dir.join(name)).map_err(|e| e.to_string());
    match (session, meta) {
        (Ok(session), Ok(meta)) => Some((session, meta)),
        (Err(e), _) | (_, Err(e)) => {
            problems.push(format!("{name}: {e}"));
            None
        }
    }
}

fn file_on_disk(path: &Path, problems: &mut Vec<String>) -> Option<(Session, WaveMeta)> {
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    match load(path) {
        Ok(peaks) => {
            let rate = peaks.data().rate;
            let mut session = Session::single(Arc::new(peaks), name.clone());
            session.markers = read_markers(path, rate).unwrap_or_else(|e| {
                log::warn!("recovery: could not read the markers of {}: {e}", path.display());
                Vec::new()
            });
            let format = wav_format(path).map(format_name);
            Some((Session { pan_law: PanLaw::Balance, ..session }, WaveMeta { name, path: path.to_path_buf(), format, rate }))
        }
        Err(e) => {
            problems.push(format!("{name}: {e}"));
            None
        }
    }
}

fn session_on_disk(path: &Path, problems: &mut Vec<String>) -> Option<(Session, MultiMeta)> {
    match load_session(path) {
        Ok(session) => Some((session, MultiMeta { path: Some(path.to_path_buf()) })),
        Err(e) => {
            problems.push(format!("{}: {e}", path.display()));
            None
        }
    }
}

pub fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn take(dir: &Path, meta_path: &Path, problems: &mut Vec<String>) -> Option<(Arc<Peaks>, TakeMeta)> {
    if !meta_path.is_file() {
        return None;
    }
    let meta: Result<TakeMeta, String> =
        std::fs::read(meta_path).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()));
    let landed = meta.as_ref().ok().and_then(|m| m.file.as_deref()).map(|file| dir.join(file)).filter(|p| p.is_file());
    let peaks = load(&landed.unwrap_or_else(|| dir.join(TAKE))).map(Arc::new).map_err(|e| e.to_string());
    match (peaks, meta) {
        (Ok(peaks), Ok(meta)) => Some((peaks, meta)),
        (Err(e), _) | (_, Err(e)) => {
            problems.push(format!("{TAKE}: {e}"));
            None
        }
    }
}

pub fn format_name(format: WavFormat) -> String {
    match format {
        WavFormat::Int16 => "int16",
        WavFormat::Int24 => "int24",
        WavFormat::Int32 => "int32",
        WavFormat::Float32 => "float32",
    }
    .to_string()
}

pub fn parse_format(name: &str) -> Option<WavFormat> {
    match name {
        "int16" => Some(WavFormat::Int16),
        "int24" => Some(WavFormat::Int24),
        "int32" => Some(WavFormat::Int32),
        "float32" => Some(WavFormat::Float32),
        _ => None,
    }
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
