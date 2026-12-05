use crate::{AudioHost, Peak, PeakBuilder, Peaks, Resampler, SampleWriter};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig, StreamInstant};
use std::f64::consts::TAU;
use std::fmt;
use std::fs::File;
use std::io::{self, BufWriter};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const RING_SECONDS: usize = 4;
const READ_FRAMES: usize = 16_384;
const POLL: Duration = Duration::from_millis(2);
const SIM_RATE: u32 = 48_000;
const SIM_CHANNELS: usize = 2;
const SIM_BLOCKS_PER_SECOND: u32 = 100;
const SIMULATED: &str = "Simulated input";
const DEVICE_LOST: &str = "the input device stopped working";
const BACKUP_BYTES: u64 = u32::MAX as u64 - (1 << 16);

#[derive(Default)]
pub(crate) struct Latency(AtomicU64);

impl Latency {
    pub(crate) fn note(&self, later: StreamInstant, earlier: StreamInstant) {
        if let Some(d) = later.checked_duration_since(earlier) {
            self.0.store(u64::try_from(d.as_nanos()).unwrap_or(u64::MAX).max(1), Ordering::Relaxed);
        }
    }

    pub(crate) fn get(&self) -> Option<Duration> {
        Some(self.0.load(Ordering::Relaxed)).filter(|&n| n > 0).map(Duration::from_nanos)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct InputInfo {
    pub name: String,
    pub is_default: bool,
}

pub fn input_devices(host: AudioHost) -> Vec<InputInfo> {
    let host = host.cpal();
    let default = host.default_input_device().and_then(|d| d.id().ok());
    let Ok(devices) = host.input_devices() else { return Vec::new() };
    devices
        .map(|d| InputInfo { name: device_name(&d), is_default: default.is_some() && d.id().ok() == default })
        .collect()
}

fn device_name(device: &cpal::Device) -> String {
    device.description().map(|x| x.name().to_string()).unwrap_or_else(|_| "Audio input".into())
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Default,
    Named(String),
    Simulated,
}

#[derive(Debug)]
pub enum RecordError {
    NoDevice,
    NoConfig(u32),
    Device(String),
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecordError::NoDevice => write!(f, "no audio input device"),
            RecordError::NoConfig(rate) => write!(f, "the input device cannot record at {rate} Hz"),
            RecordError::Device(e) => write!(f, "audio input error: {e}"),
        }
    }
}

impl std::error::Error for RecordError {}

impl From<cpal::Error> for RecordError {
    fn from(e: cpal::Error) -> Self {
        RecordError::Device(e.to_string())
    }
}

#[derive(Default)]
struct Shared {
    meter: [AtomicU32; 2],
    recording: AtomicBool,
    busy: AtomicBool,
    ending: AtomicBool,
    recorded: AtomicU64,
    dropped: AtomicU64,
    backed_up: AtomicU64,
    latency: Latency,
    device_lost: AtomicBool,
    disk_error: Mutex<Option<String>>,
    fresh: Mutex<Vec<Vec<Peak>>>,
}

fn is_fatal(kind: cpal::ErrorKind) -> bool {
    !matches!(kind, cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::RealtimeDenied)
}

fn device_failed(shared: &Shared) {
    shared.recording.store(false, Ordering::SeqCst);
    shared.device_lost.store(true, Ordering::Release);
}

pub struct Push {
    ring: rtrb::Producer<f32>,
    shared: Arc<Shared>,
    channels: usize,
}

impl Push {
    pub fn push(&mut self, interleaved: &[f32]) {
        self.feed(interleaved);
    }

    fn feed<T: Sample>(&mut self, interleaved: &[T])
    where
        f32: FromSample<T>,
    {
        let channels = self.channels;
        let data = &interleaved[..interleaved.len() - interleaved.len() % channels];
        let mut peak = [0.0f32; 2];
        for frame in data.chunks_exact(channels) {
            peak[0] = peak[0].max(f32::from_sample(frame[0]).abs());
            peak[1] = peak[1].max(f32::from_sample(frame[1.min(channels - 1)]).abs());
        }
        for (m, p) in self.shared.meter.iter().zip(peak) {
            m.fetch_max(p.to_bits(), Ordering::Relaxed);
        }
        self.shared.busy.store(true, Ordering::SeqCst);
        if self.shared.recording.load(Ordering::SeqCst) {
            match self.ring.write_chunk_uninit(data.len()) {
                Ok(chunk) => {
                    chunk.fill_from_iter(data.iter().map(|&s| f32::from_sample(s)));
                }
                Err(_) => {
                    self.shared.dropped.fetch_add((data.len() / channels) as u64, Ordering::Relaxed);
                }
            }
        }
        self.shared.busy.store(false, Ordering::SeqCst);
    }
}

type Take = io::Result<Option<Arc<Peaks>>>;

struct Backup {
    wav: hound::WavWriter<BufWriter<File>>,
    path: PathBuf,
    channels: usize,
    every: u64,
    unflushed: u64,
}

impl Backup {
    fn create(path: PathBuf, rate: u32, channels: usize) -> hound::Result<Backup> {
        let spec = hound::WavSpec {
            channels: u16::try_from(channels).unwrap_or(u16::MAX),
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let wav = hound::WavWriter::create(&path, spec)?;
        Ok(Backup { wav, path, channels, every: u64::from(rate / 2).max(1), unflushed: 0 })
    }

    fn write(&mut self, block: &[f32], backed_up: &AtomicU64) -> hound::Result<()> {
        let mut rest = block;
        while !rest.is_empty() {
            let room = (self.every - self.unflushed) as usize * self.channels;
            let (now, later) = rest.split_at(room.min(rest.len()));
            if (u64::from(self.wav.len()) + now.len() as u64) * 4 > BACKUP_BYTES {
                return Err(hound::Error::IoError(io::Error::other("the backup reached the WAV size limit")));
            }
            for &s in now {
                self.wav.write_sample(s)?;
            }
            self.unflushed += (now.len() / self.channels) as u64;
            if self.unflushed == self.every {
                self.wav.flush()?;
                self.unflushed = 0;
                backed_up.store(u64::from(self.wav.duration()), Ordering::Release);
            }
            rest = later;
        }
        Ok(())
    }

    fn finish(self) {
        let path = self.path;
        if let Err(e) = self.wav.finalize() {
            log::warn!("recorder: could not finish the backup {}: {e}", path.display());
        }
    }
}

fn back_up(slot: &mut Option<Backup>, block: &[f32], backed_up: &AtomicU64) {
    let Some(backup) = slot else { return };
    if let Err(e) = backup.write(block, backed_up) {
        log::warn!("recorder: the backup {} stopped: {e}", backup.path.display());
        if let Some(backup) = slot.take() {
            backup.finish();
        }
    }
}

struct Writer {
    ring: rtrb::Consumer<f32>,
    out: SampleWriter,
    peaks: PeakBuilder,
    published: usize,
    failed: bool,
    shared: Arc<Shared>,
    buf: Vec<f32>,
    resampler: Option<Resampler>,
    resampled: Vec<f32>,
    backup: Option<Backup>,
}

impl Writer {
    fn new(
        ring: rtrb::Consumer<f32>,
        out: SampleWriter,
        channels: usize,
        shared: Arc<Shared>,
        resampler: Option<Resampler>,
        backup: Option<Backup>,
    ) -> Writer {
        Writer {
            ring,
            out,
            peaks: PeakBuilder::new(channels),
            published: 0,
            failed: false,
            shared,
            buf: vec![0.0; READ_FRAMES * channels],
            resampled: Vec::with_capacity(if resampler.is_some() { 2 * READ_FRAMES * channels } else { 0 }),
            resampler,
            backup,
        }
    }

    fn run(mut self) -> (rtrb::Consumer<f32>, Take) {
        loop {
            let ending = self.shared.ending.load(Ordering::Acquire);
            if !self.step() {
                if ending {
                    break;
                }
                std::thread::sleep(POLL);
            }
        }
        if !self.failed
            && let Err(e) = self.drain_resampler()
        {
            self.fail(&e);
        }
        if !self.failed && self.out.frames() > 0 {
            self.publish(true);
        }
        let Writer { ring, out, peaks, failed, backup, .. } = self;
        if let Some(backup) = backup {
            backup.finish();
        }
        let take = if failed { salvage(out) } else { finish(out, peaks) };
        (ring, take)
    }

    fn step(&mut self) -> bool {
        let n = self.ring.slots().min(self.buf.len());
        if n == 0 {
            return false;
        }
        if let Ok(chunk) = self.ring.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            self.buf[..a.len()].copy_from_slice(a);
            self.buf[a.len()..n].copy_from_slice(b);
            chunk.commit_all();
        }
        if !self.failed
            && let Err(e) = self.write(n)
        {
            self.fail(&e);
        }
        true
    }

    fn fail(&mut self, e: &io::Error) {
        self.shared.recording.store(false, Ordering::SeqCst);
        self.failed = true;
        *self.shared.disk_error.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(format!("could not write the recording to disk: {e}"));
    }

    fn write(&mut self, n: usize) -> io::Result<()> {
        let block = match &mut self.resampler {
            Some(resampler) => {
                self.resampled.clear();
                resampler.process(&self.buf[..n], &mut self.resampled);
                &self.resampled[..]
            }
            None => &self.buf[..n],
        };
        self.out.write_interleaved(block)?;
        self.peaks.push_interleaved(block);
        back_up(&mut self.backup, block, &self.shared.backed_up);
        self.publish(false);
        self.shared.recorded.store(self.out.frames(), Ordering::Release);
        Ok(())
    }

    fn drain_resampler(&mut self) -> io::Result<()> {
        let Some(resampler) = &mut self.resampler else { return Ok(()) };
        self.resampled.clear();
        resampler.finish(&mut self.resampled);
        self.out.write_interleaved(&self.resampled)?;
        self.peaks.push_interleaved(&self.resampled);
        back_up(&mut self.backup, &self.resampled, &self.shared.backed_up);
        self.shared.recorded.store(self.out.frames(), Ordering::Release);
        Ok(())
    }

    fn publish(&mut self, all: bool) {
        let base = self.peaks.base();
        let len = base.first().map_or(0, Vec::len);
        let end = if all { len } else { len.saturating_sub(1) };
        if end <= self.published {
            return;
        }
        let mut fresh = self.shared.fresh.lock().unwrap_or_else(PoisonError::into_inner);
        for (f, b) in fresh.iter_mut().zip(base) {
            f.extend_from_slice(&b[self.published..end]);
        }
        self.published = end;
    }
}

fn salvage(out: SampleWriter) -> Take {
    let data = out.salvage()?;
    if data.frames() == 0 {
        return Ok(None);
    }
    Ok(Some(Arc::new(Peaks::build(Arc::new(data)))))
}

fn finish(out: SampleWriter, peaks: PeakBuilder) -> Take {
    if out.frames() == 0 {
        return Ok(None);
    }
    let data = Arc::new(out.finish()?);
    Ok(Some(Arc::new(peaks.finish(data))))
}

pub struct Recorder {
    name: String,
    rate: u32,
    device_rate: u32,
    channels: usize,
    shared: Arc<Shared>,
    ring: Option<rtrb::Consumer<f32>>,
    writer: Option<JoinHandle<(rtrb::Consumer<f32>, Take)>>,
    generator: Option<(JoinHandle<()>, Arc<AtomicBool>)>,
    _stream: Option<cpal::Stream>,
}

impl Recorder {
    pub fn open(host: AudioHost, input: Input, rate: Option<u32>) -> Result<Recorder, RecordError> {
        match input {
            Input::Simulated => Ok(Recorder::simulated(rate.unwrap_or(SIM_RATE))),
            Input::Default => Recorder::open_device(host, None, rate),
            Input::Named(name) => Recorder::open_device(host, Some(name), rate),
        }
    }

    pub fn manual(rate: u32, channels: usize) -> (Recorder, Push) {
        Recorder::manual_at(rate, rate, channels)
    }

    pub fn manual_at(device_rate: u32, rate: u32, channels: usize) -> (Recorder, Push) {
        Recorder::parts(device_rate, rate, channels.max(1), "Manual".into())
    }

    fn parts(device_rate: u32, rate: u32, channels: usize, name: String) -> (Recorder, Push) {
        let shared = Arc::new(Shared::default());
        let (producer, consumer) = rtrb::RingBuffer::new(device_rate.max(1) as usize * RING_SECONDS * channels);
        let push = Push { ring: producer, shared: shared.clone(), channels };
        let recorder = Recorder {
            name,
            rate,
            device_rate,
            channels,
            shared,
            ring: Some(consumer),
            writer: None,
            generator: None,
            _stream: None,
        };
        (recorder, push)
    }

    fn simulated(rate: u32) -> Recorder {
        let (mut recorder, push) = Recorder::parts(SIM_RATE, rate, SIM_CHANNELS, SIMULATED.into());
        let alive = Arc::new(AtomicBool::new(true));
        let running = alive.clone();
        let generator = std::thread::Builder::new()
            .name("fm-studio simulated input".into())
            .spawn(move || simulate(push, SIM_RATE, &running))
            .ok();
        recorder.generator = generator.map(|g| (g, alive));
        recorder
    }

    fn open_device(host: AudioHost, name: Option<String>, rate: Option<u32>) -> Result<Recorder, RecordError> {
        let host = host.cpal();
        let device = match name {
            Some(name) => host.input_devices()?.find(|d| device_name(d) == name),
            None => host.default_input_device(),
        }
        .ok_or(RecordError::NoDevice)?;
        let default = device.default_input_config()?;
        let target = rate.unwrap_or(default.sample_rate());
        let exact = device
            .supported_input_configs()?
            .filter_map(|c| c.try_with_sample_rate(target))
            .filter(|c| format_rank(c.sample_format()) < UNSUPPORTED)
            .min_by_key(|c| (format_rank(c.sample_format()), c.channels() != default.channels()));
        let usable = || -> Result<Option<cpal::SupportedStreamConfig>, RecordError> {
            Ok(device
                .supported_input_configs()?
                .filter(|c| format_rank(c.sample_format()) < UNSUPPORTED)
                .min_by_key(|c| format_rank(c.sample_format()))
                .map(|c| c.try_with_sample_rate(default.sample_rate()).unwrap_or_else(|| c.with_max_sample_rate())))
        };
        let supported = match exact {
            Some(c) => c,
            None if format_rank(default.sample_format()) < UNSUPPORTED => default,
            None => usable()?.ok_or(RecordError::NoConfig(target))?,
        };
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let (mut recorder, push) =
            Recorder::parts(config.sample_rate, target, usize::from(config.channels).max(1), device_name(&device));
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, config, push)?,
            SampleFormat::I32 => build::<i32>(&device, config, push)?,
            SampleFormat::I16 => build::<i16>(&device, config, push)?,
            _ => return Err(RecordError::NoConfig(target)),
        };
        stream.play()?;
        recorder._stream = Some(stream);
        Ok(recorder)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn device_rate(&self) -> u32 {
        self.device_rate
    }

    pub fn input_latency(&self) -> Option<Duration> {
        self.shared.latency.get()
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn meter(&self) -> [f32; 2] {
        self.shared.meter.each_ref().map(|m| f32::from_bits(m.swap(0, Ordering::Relaxed)))
    }

    pub fn start(&mut self, backup: Option<PathBuf>) -> io::Result<()> {
        if self.writer.is_some() {
            return Ok(());
        }
        if self.shared.device_lost.load(Ordering::Acquire) {
            return Err(io::Error::other(DEVICE_LOST));
        }
        let out = SampleWriter::new(self.rate, self.channels)?;
        let resampler =
            (self.device_rate != self.rate).then(|| Resampler::new(self.device_rate, self.rate, self.channels)).transpose()?;
        let backup = backup.and_then(|path| {
            Backup::create(path.clone(), self.rate, self.channels)
                .inspect_err(|e| log::warn!("recorder: could not create the backup {}: {e}", path.display()))
                .ok()
        });
        let mut ring = self.ring.take().ok_or_else(|| io::Error::other("the recording ring was lost"))?;
        if let Ok(stale) = ring.read_chunk(ring.slots()) {
            stale.commit_all();
        }
        *self.shared.fresh.lock().unwrap_or_else(PoisonError::into_inner) = vec![Vec::new(); self.channels];
        self.shared.recorded.store(0, Ordering::Release);
        self.shared.dropped.store(0, Ordering::Relaxed);
        self.shared.backed_up.store(0, Ordering::Release);
        self.shared.ending.store(false, Ordering::Release);
        *self.shared.disk_error.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let writer = Writer::new(ring, out, self.channels, self.shared.clone(), resampler, backup);
        let handle = std::thread::Builder::new().name("fm-studio recorder".into()).spawn(move || writer.run())?;
        self.writer = Some(handle);
        self.shared.recording.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub fn is_recording(&self) -> bool {
        self.writer.is_some()
    }

    pub fn recorded(&self) -> u64 {
        self.shared.recorded.load(Ordering::Acquire)
    }

    pub fn dropped(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }

    pub fn failure(&self) -> Option<String> {
        if self.shared.device_lost.load(Ordering::Acquire) {
            return Some(DEVICE_LOST.into());
        }
        self.shared.disk_error.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn take_peaks(&self, out: &mut Vec<Vec<Peak>>) {
        let mut fresh = self.shared.fresh.lock().unwrap_or_else(PoisonError::into_inner);
        if out.len() < fresh.len() {
            out.resize_with(fresh.len(), Vec::new);
        }
        for (o, f) in out.iter_mut().zip(fresh.iter_mut()) {
            o.append(f);
        }
    }

    pub fn stop(&mut self) -> io::Result<Option<Arc<Peaks>>> {
        // WARNING: `ending` must be set only after no push can still be writing, or the final drain misses samples.
        self.shared.recording.store(false, Ordering::SeqCst);
        let Some(writer) = self.writer.take() else { return Ok(None) };
        while self.shared.busy.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        self.shared.ending.store(true, Ordering::Release);
        let (ring, take) = writer.join().map_err(|_| io::Error::other("the recording writer thread panicked"))?;
        self.ring = Some(ring);
        take
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some((generator, alive)) = self.generator.take() {
            alive.store(false, Ordering::Relaxed);
            if generator.join().is_err() {
                log::warn!("recorder: the simulated input thread panicked");
            }
        }
        if let Err(e) = self.stop() {
            log::warn!("recorder: {e}");
        }
    }
}

fn simulate(mut push: Push, rate: u32, alive: &AtomicBool) {
    let frames = (rate / SIM_BLOCKS_PER_SECOND).max(1) as usize;
    let period = Duration::from_secs_f64(frames as f64 / f64::from(rate.max(1)));
    let mut block = vec![0.0f32; frames * SIM_CHANNELS];
    let mut n = 0u64;
    let mut noise = 0x2545_f491u32;
    let mut next = Instant::now();
    while alive.load(Ordering::Relaxed) {
        for [left, right] in block.as_chunks_mut::<SIM_CHANNELS>().0 {
            let tone = (TAU * 440.0 * n as f64 / f64::from(rate.max(1))).sin() as f32 * 0.5;
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = ((noise >> 8) as f32 / (1 << 24) as f32 - 0.5) * 0.02;
            *left = tone + hiss;
            *right = tone * 0.8 - hiss;
            n += 1;
        }
        push.push(&block);
        next += period;
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}

const UNSUPPORTED: u8 = 3;

fn format_rank(f: SampleFormat) -> u8 {
    match f {
        SampleFormat::F32 => 0,
        SampleFormat::I32 => 1,
        SampleFormat::I16 => 2,
        _ => UNSUPPORTED,
    }
}

fn build<T: SizedSample>(device: &cpal::Device, config: StreamConfig, mut push: Push) -> Result<cpal::Stream, cpal::Error>
where
    f32: FromSample<T>,
{
    let shared = push.shared.clone();
    device.build_input_stream(
        config,
        move |data: &[T], info: &cpal::InputCallbackInfo| {
            let at = info.timestamp();
            push.shared.latency.note(at.callback, at.capture);
            push.feed(data);
        },
        move |e: cpal::Error| {
            if is_fatal(e.kind()) {
                device_failed(&shared);
            }
        },
        None,
    )
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
