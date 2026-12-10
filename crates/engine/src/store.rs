use crate::AudioData;
use memmap2::Mmap;
use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, BufWriter, Write};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

const SAMPLE_BYTES: usize = size_of::<f32>();
const LOCK: &str = "lock";

static NEXT: AtomicU64 = AtomicU64::new(0);
static OWNED: Mutex<Option<Owned>> = Mutex::new(None);

pub fn cache_dir() -> PathBuf {
    std::env::temp_dir().join("fm-studio-cache")
}

pub fn sweep_cache() {
    sweep(&cache_dir());
}

struct Owned {
    dir: PathBuf,
    _lock: File,
}

pub(crate) fn process_dir() -> io::Result<PathBuf> {
    let mut owned = OWNED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(owned) = owned.as_ref() {
        return Ok(owned.dir.clone());
    }
    let (claimed, _) = claim_and_sweep(cache_dir())?;
    let dir = claimed.dir.clone();
    *owned = Some(claimed);
    Ok(dir)
}

fn claim_and_sweep(cache: PathBuf) -> io::Result<(Owned, JoinHandle<()>)> {
    let claimed = claim(&cache)?;
    Ok((claimed, std::thread::spawn(move || sweep(&cache))))
}

fn claim(cache: &Path) -> io::Result<Owned> {
    std::fs::create_dir_all(cache)?;
    loop {
        let dir = cache.join(format!("{}-{}", std::process::id(), nonce()));
        match std::fs::create_dir(&dir) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            result => result?,
        }
        let path = dir.join(LOCK);
        let lock = match OpenOptions::new().read(true).write(true).create_new(true).open(&path) {
            Ok(lock) => lock,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        match lock.try_lock() {
            Ok(()) if path.exists() => return Ok(Owned { dir, _lock: lock }),
            Ok(()) | Err(TryLockError::WouldBlock) => continue,
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
}

fn nonce() -> u64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    nanos ^ NEXT.fetch_add(1, Ordering::Relaxed).rotate_left(48)
}

fn sweep(cache: &Path) {
    let Ok(entries) = std::fs::read_dir(cache) else { return };
    for dir in entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()) {
        let lock = match OpenOptions::new().read(true).write(true).open(dir.join(LOCK)) {
            Ok(lock) => lock,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                log::warn!("cache sweep: {}: {e}", dir.display());
                continue;
            }
        };
        match lock.try_lock() {
            Ok(()) => {
                if let Err(e) = std::fs::remove_dir_all(&dir) {
                    log::warn!("cache sweep: {}: {e}", dir.display());
                }
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => log::warn!("cache sweep: {}: {e}", dir.display()),
        }
    }
}

pub struct Samples(Repr);

enum Repr {
    Memory(Vec<f32>),
    Mapped(Mapped),
}

struct Mapped {
    map: Option<Mmap>,
    path: PathBuf,
    len: usize,
}

impl Mapped {
    fn samples(&self) -> &[f32] {
        let Some(map) = &self.map else { return &[] };
        // WARNING: the cache file is never written after mapping and the map is page aligned, so it holds `len` f32s.
        unsafe { std::slice::from_raw_parts(map.as_ptr().cast::<f32>(), self.len) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        drop(self.map.take());
        if let Err(e) = std::fs::remove_file(&self.path) {
            log::warn!("cache file {}: {e}", self.path.display());
        }
    }
}

impl From<Vec<f32>> for Samples {
    fn from(v: Vec<f32>) -> Samples {
        Samples(Repr::Memory(v))
    }
}

impl Deref for Samples {
    type Target = [f32];

    fn deref(&self) -> &[f32] {
        match &self.0 {
            Repr::Memory(v) => v,
            Repr::Mapped(m) => m.samples(),
        }
    }
}

impl fmt::Debug for Samples {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match &self.0 {
            Repr::Memory(_) => "memory",
            Repr::Mapped(_) => "mapped",
        };
        f.debug_struct("Samples").field("kind", &kind).field("len", &self.len()).finish()
    }
}

struct Pending {
    out: Option<BufWriter<File>>,
    path: PathBuf,
}

impl Pending {
    fn create() -> io::Result<Pending> {
        let dir = process_dir()?;
        loop {
            let path = dir.join(format!("{}.f32", NEXT.fetch_add(1, Ordering::Relaxed)));
            match OpenOptions::new().read(true).write(true).create_new(true).open(&path) {
                Ok(file) => return Ok(Pending { out: Some(BufWriter::with_capacity(1 << 16, file)), path }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        match &mut self.out {
            Some(out) => out.write_all(bytes),
            None => Err(io::Error::other("cache file already finished")),
        }
    }

    fn finish(&mut self, frames: usize) -> io::Result<Samples> {
        let out = self.out.take().ok_or_else(|| io::Error::other("cache file already finished"))?;
        let file = out.into_inner().map_err(io::IntoInnerError::into_error)?;
        self.map(file, frames)
    }

    fn salvage(&mut self) -> io::Result<File> {
        let out = self.out.take().ok_or_else(|| io::Error::other("cache file already finished"))?;
        Ok(out.into_inner().unwrap_or_else(|e| e.into_inner().into_parts().0))
    }

    fn map(&mut self, file: File, frames: usize) -> io::Result<Samples> {
        if frames == 0 {
            return Ok(Samples::from(Vec::new()));
        }
        // WARNING: nothing writes this file after this point; Samples relies on it for the map's validity.
        let map = unsafe { Mmap::map(&file)? };
        if map.len() != frames * SAMPLE_BYTES {
            return Err(io::Error::other("cache file has the wrong length"));
        }
        let path = std::mem::take(&mut self.path);
        Ok(Samples(Repr::Mapped(Mapped { map: Some(map), path, len: frames })))
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        drop(self.out.take());
        if !self.path.as_os_str().is_empty()
            && let Err(e) = std::fs::remove_file(&self.path)
        {
            log::warn!("cache file {}: {e}", self.path.display());
        }
    }
}

pub struct SampleWriter {
    rate: u32,
    files: Vec<Pending>,
    frames: u64,
    plane: Vec<f32>,
    bytes: Vec<u8>,
}

impl SampleWriter {
    pub fn new(rate: u32, channels: usize) -> io::Result<SampleWriter> {
        if channels == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "audio needs at least one channel"));
        }
        let files = (0..channels).map(|_| Pending::create()).collect::<io::Result<_>>()?;
        Ok(SampleWriter { rate, files, frames: 0, plane: Vec::new(), bytes: Vec::new() })
    }

    pub fn write_interleaved(&mut self, samples: &[f32]) -> io::Result<()> {
        let channels = self.files.len();
        if !samples.len().is_multiple_of(channels) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "a partial frame"));
        }
        for c in 0..channels {
            let mut plane = std::mem::take(&mut self.plane);
            plane.clear();
            plane.extend(samples.iter().skip(c).step_by(channels));
            let written = self.write_channel(c, &plane);
            self.plane = plane;
            written?;
        }
        self.frames += (samples.len() / channels) as u64;
        Ok(())
    }

    pub fn write_planar(&mut self, channels: &[&[f32]]) -> io::Result<()> {
        let frames = channels.first().map_or(0, |c| c.len());
        if channels.len() != self.files.len() || channels.iter().any(|c| c.len() != frames) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "planar channels do not match the writer"));
        }
        for (c, samples) in channels.iter().enumerate() {
            self.write_channel(c, samples)?;
        }
        self.frames += frames as u64;
        Ok(())
    }

    fn write_channel(&mut self, channel: usize, samples: &[f32]) -> io::Result<()> {
        self.bytes.clear();
        self.bytes.extend(samples.iter().flat_map(|v| v.to_ne_bytes()));
        self.files[channel].write(&self.bytes)
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub(crate) fn channels(&self) -> usize {
        self.files.len()
    }

    pub fn finish(mut self) -> io::Result<AudioData> {
        let frames = usize::try_from(self.frames).map_err(io::Error::other)?;
        let channels = self.files.iter_mut().map(|f| f.finish(frames)).collect::<io::Result<_>>()?;
        Ok(AudioData::new(self.rate, channels))
    }

    pub(crate) fn salvage(mut self) -> io::Result<AudioData> {
        let files = self.files.iter_mut().map(Pending::salvage).collect::<io::Result<Vec<File>>>()?;
        let lens = files.iter().map(|f| Ok(f.metadata()?.len())).collect::<io::Result<Vec<u64>>>()?;
        let frames = lens.iter().map(|len| len / SAMPLE_BYTES as u64).fold(self.frames, u64::min);
        let bytes = frames * SAMPLE_BYTES as u64;
        for (file, _) in files.iter().zip(&lens).filter(|(_, len)| **len > bytes) {
            file.set_len(bytes)?;
        }
        let frames = usize::try_from(frames).map_err(io::Error::other)?;
        let channels = files.into_iter().zip(&mut self.files).map(|(file, p)| p.map(file, frames)).collect::<io::Result<_>>()?;
        Ok(AudioData::new(self.rate, channels))
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
