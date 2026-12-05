use crate::effects::{LoudnessMeter, TruePeakMeter};
use crate::wav::{Dither, WavSink, quantise, wav_spec};
use crate::{
    Effect, Planar, PluginError, Renderer, Resampler, Session, Span, TruePeakLimiter, WavFormat, db_to_gain,
};
use flacenc::component::{BitRepr, Stream, StreamInfo};
use flacenc::error::{Verified, Verify};
use flacenc::source::{Context, Fill, FrameBuf};
use std::fmt;
use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::num::{NonZeroU8, NonZeroU32};
use std::path::{Path, PathBuf};

const BLOCK_SAMPLES: usize = 65_536;
const MIN_MEASURED_SECONDS: f64 = 0.4;
const MAX_ROUNDS: usize = 10;
const TOLERANCE_LU: f64 = 0.1;
const MIN_SLOPE: f64 = 0.25;
const MAX_SLOPE: f64 = 2.0;
const MAX_STEP_DB: f64 = 24.0;
const QUANTISE_MARGIN_DB: f32 = 0.05;
const LOSSY_MARGIN_DB: f32 = 0.5;
const MP3_RATES: [u32; 9] = [8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000];
const FLAC_MAX_CHANNELS: usize = 8;
const FLAC_MAX_RATE: u32 = 96_000;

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
        match self {
            ExportFormat::Wav(_) => "wav",
            ExportFormat::Mp3(_) => "mp3",
            ExportFormat::Flac { .. } => "flac",
            ExportFormat::Vorbis { .. } => "ogg",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ExportFormat::Wav(_) => "WAV",
            ExportFormat::Mp3(_) => "MP3",
            ExportFormat::Flac { .. } => "FLAC",
            ExportFormat::Vorbis { .. } => "OGG Vorbis",
        }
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
        match self {
            LoudnessPreset::Podcast => -16.0,
            LoudnessPreset::Broadcast => -23.0,
            LoudnessPreset::Music => -14.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LoudnessPreset::Podcast => "-16 LUFS podcast",
            LoudnessPreset::Broadcast => "-23 LUFS EBU R128",
            LoudnessPreset::Music => "-14 LUFS music",
        }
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
    Plugin { name: String, error: PluginError },
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportError::Io(e) => write!(f, "{e}"),
            ExportError::Cancelled => write!(f, "cancelled"),
            ExportError::Unmeasurable => write!(f, "too short or too quiet to measure its loudness"),
            ExportError::Unsupported(why) => write!(f, "{why}"),
            ExportError::Plugin { name, error } => write!(f, "{name} could not load: {error}"),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<io::Error> for ExportError {
    fn from(e: io::Error) -> ExportError {
        ExportError::Io(e)
    }
}

fn other(e: impl fmt::Display) -> ExportError {
    ExportError::Io(io::Error::other(e.to_string()))
}

pub fn export(
    session: &Session,
    span: Span,
    settings: &ExportSettings,
    path: &Path,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<(), ExportError> {
    check(settings.format, session.rate, session.channels, span.len())?;
    let mut passes = Passes { progress, done: 0, planned: 1, last: 0.0 };
    let stage = match settings.loudness {
        Some(target) => {
            passes.planned += MAX_ROUNDS + 1;
            let margin = match settings.format {
                ExportFormat::Mp3(_) | ExportFormat::Vorbis { .. } => LOSSY_MARGIN_DB,
                ExportFormat::Wav(_) | ExportFormat::Flac { .. } => QUANTISE_MARGIN_DB,
            };
            let stage = level(session, span, target, margin, &mut passes)?;
            passes.done = passes.planned - 1;
            Some(stage)
        }
        None => None,
    };
    let tmp = temp_path(path);
    let written = write(session, span, settings.format, stage, &tmp, &mut passes)
        .and_then(|()| std::fs::rename(&tmp, path).map_err(ExportError::Io));
    match written {
        Ok(()) => Ok(()),
        Err(e) => match std::fs::remove_file(&tmp) {
            Err(r) if r.kind() != io::ErrorKind::NotFound => match e {
                ExportError::Io(e) => Err(ExportError::Io(io::Error::new(
                    e.kind(),
                    format!("{e}; the temporary file {} remains: {r}", tmp.display()),
                ))),
                e => {
                    log::warn!("could not remove {}: {r}", tmp.display());
                    Err(e)
                }
            },
            _ => Err(e),
        },
    }
}

fn temp_path(path: &Path) -> PathBuf {
    let name = path.file_name().map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
    path.with_file_name(format!(".{name}.fm-studio-tmp"))
}

fn check(format: ExportFormat, rate: u32, channels: usize, frames: u64) -> Result<(), ExportError> {
    let unsupported = |why: &str| Err(ExportError::Unsupported(why.to_string()));
    match format {
        _ if frames == 0 => unsupported("there is no audio to export"),
        ExportFormat::Wav(format) => wav_spec(format, rate, channels, frames).map(drop).map_err(ExportError::Io),
        ExportFormat::Mp3(_) if !(1..=2).contains(&channels) => unsupported("MP3 holds mono or stereo only"),
        ExportFormat::Mp3(Mp3Mode::Cbr(kbps)) if !(64..=320).contains(&kbps) => {
            unsupported("MP3 bitrate must be 64 to 320 kbps")
        }
        ExportFormat::Mp3(Mp3Mode::Cbr(kbps)) if buffers_whole_stream(rate, kbps) => {
            unsupported("MP3 constant bitrate needs 320 kbps; use VBR for smaller files")
        }
        ExportFormat::Mp3(Mp3Mode::Vbr(q)) if q > 9 => unsupported("MP3 VBR quality must be V0 to V9"),
        ExportFormat::Flac { bits } if bits != 16 && bits != 24 => unsupported("FLAC export is 16-bit or 24-bit"),
        ExportFormat::Flac { .. } if !(1..=FLAC_MAX_CHANNELS).contains(&channels) => {
            unsupported("FLAC holds 1 to 8 channels")
        }
        ExportFormat::Flac { .. } if rate > FLAC_MAX_RATE => unsupported("FLAC export goes up to 96 kHz"),
        ExportFormat::Vorbis { quality } if !(0.0..=10.0).contains(&quality) => {
            unsupported("Vorbis quality must be 0 to 10")
        }
        ExportFormat::Vorbis { .. } if !(1..=255).contains(&channels) => unsupported("Vorbis holds 1 to 255 channels"),
        _ if rate == 0 => unsupported("the audio has no sample rate"),
        _ => Ok(()),
    }
}

struct Passes<'p> {
    progress: &'p mut dyn FnMut(f32) -> bool,
    done: usize,
    planned: usize,
    last: f32,
}

impl Passes<'_> {
    fn report(&mut self, fraction: f32) -> bool {
        let overall = (self.done as f32 + fraction) / self.planned.max(self.done + 1) as f32;
        self.last = self.last.max(overall.min(1.0));
        (self.progress)(self.last)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Stage {
    pre_db: f32,
    ceiling_dbtp: f32,
    post_db: f32,
}

fn pass(
    session: &Session,
    span: Span,
    stage: Option<Stage>,
    passes: &mut Passes,
    sink: &mut dyn FnMut(&[f32]) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    let channels = session.channels;
    let len = span.len();
    let block_frames = (BLOCK_SAMPLES / channels.max(1)).max(1);
    let mut limiter = stage.map(|stage| {
        let mut limiter = TruePeakLimiter::default();
        limiter.ceiling_dbtp = stage.ceiling_dbtp;
        limiter.prepare(session.rate, channels, len, block_frames);
        (stage, limiter)
    });
    let latency = limiter.as_ref().map_or(0, |(_, l)| l.latency());
    let total = len + latency;
    let mut renderer = Renderer::new(session, span.start, channels)?;
    let mut rendered = vec![0.0; block_frames * channels];
    let mut planar = Planar::new(channels, block_frames);
    let mut out = Vec::with_capacity(block_frames * channels);
    let mut skip = latency;
    let mut pos = 0;
    while pos < total {
        let n = (total - pos).min(block_frames as u64) as usize;
        let live = len.saturating_sub(pos).min(n as u64) as usize;
        let block = &mut rendered[..n * channels];
        renderer.render(&mut block[..live * channels]);
        block[live * channels..].fill(0.0);
        match &mut limiter {
            Some((stage, limiter)) => {
                let (pre, post) = (db_to_gain(stage.pre_db), db_to_gain(stage.post_db));
                planar.set_frames(n);
                for c in 0..channels {
                    for (v, x) in planar.channel_mut(c).iter_mut().zip(block.iter().skip(c).step_by(channels)) {
                        *v = x * pre;
                    }
                }
                limiter.process(pos, &mut planar);
                let dropped = skip.min(n as u64) as usize;
                skip -= dropped as u64;
                out.clear();
                for i in dropped..n {
                    out.extend((0..channels).map(|c| planar.channel(c)[i] * post));
                }
                if !out.is_empty() {
                    sink(&out)?;
                }
            }
            None => sink(block)?,
        }
        pos += n as u64;
        if !passes.report(pos as f32 / total as f32) {
            return Err(ExportError::Cancelled);
        }
    }
    Ok(())
}

fn measure(
    session: &Session,
    span: Span,
    stage: Option<Stage>,
    passes: &mut Passes,
) -> Result<(f64, f32), ExportError> {
    let mut loudness = LoudnessMeter::new(session.rate, session.channels);
    let mut peak = TruePeakMeter::new(session.channels);
    pass(session, span, stage, passes, &mut |block| {
        loudness.push(block);
        peak.push(block);
        Ok(())
    })?;
    passes.done += 1;
    Ok((loudness.lufs(), peak.db()))
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Trial {
    pre_db: f32,
    post_db: f32,
    lufs: f64,
}

fn level(
    session: &Session,
    span: Span,
    target: LoudnessTarget,
    margin_db: f32,
    passes: &mut Passes,
) -> Result<Stage, ExportError> {
    if (span.len() as f64) < MIN_MEASURED_SECONDS * f64::from(session.rate) {
        return Err(ExportError::Unmeasurable);
    }
    let (input, _) = measure(session, span, None, passes)?;
    if !input.is_finite() {
        return Err(ExportError::Unmeasurable);
    }
    let ceiling = target.ceiling_dbtp - margin_db;
    let goal = f64::from(target.lufs);
    let mut trials: Vec<Trial> = Vec::with_capacity(MAX_ROUNDS);
    let mut pre_db = (goal - input) as f32;
    for _ in 0..MAX_ROUNDS {
        let (lufs, peak) = measure(session, span, Some(Stage { pre_db, ceiling_dbtp: ceiling, post_db: 0.0 }), passes)?;
        let post_db = (ceiling - peak).min(0.0);
        let trial = Trial { pre_db, post_db, lufs: lufs + f64::from(post_db) };
        trials.push(trial);
        if !trial.lufs.is_finite() || (trial.lufs - goal).abs() <= TOLERANCE_LU {
            break;
        }
        pre_db = next_gain(&trials, trial, goal);
    }
    let miss = |t: &Trial| (t.lufs - goal).abs();
    let best = trials.iter().copied().fold(trials[0], |b, t| if miss(&t) < miss(&b) { t } else { b });
    Ok(Stage { pre_db: best.pre_db, ceiling_dbtp: ceiling, post_db: best.post_db })
}

fn next_gain(trials: &[Trial], last: Trial, goal: f64) -> f32 {
    let below = trials.iter().filter(|t| t.lufs < goal).max_by(|a, b| a.pre_db.total_cmp(&b.pre_db));
    let above = trials.iter().filter(|t| t.lufs > goal).min_by(|a, b| a.pre_db.total_cmp(&b.pre_db));
    if let (Some(lo), Some(hi)) = (below, above) {
        let (a, b) = (f64::from(lo.pre_db), f64::from(hi.pre_db));
        let x = a + (goal - lo.lufs) * (b - a) / (hi.lufs - lo.lufs);
        let (left, right) = (a.min(b), a.max(b));
        let inset = 0.1 * (right - left);
        return x.clamp(left + inset, right - inset) as f32;
    }
    let base = below.or(above).copied().unwrap_or(last);
    let slope = match trials.iter().rev().nth(1) {
        Some(prev) if prev.pre_db != last.pre_db => {
            (last.lufs - prev.lufs) / f64::from(last.pre_db - prev.pre_db)
        }
        _ => 1.0,
    };
    let step = ((goal - base.lufs) / slope.clamp(MIN_SLOPE, MAX_SLOPE)).clamp(-MAX_STEP_DB, MAX_STEP_DB);
    (f64::from(base.pre_db) + step) as f32
}

fn write(
    session: &Session,
    span: Span,
    format: ExportFormat,
    stage: Option<Stage>,
    tmp: &Path,
    passes: &mut Passes,
) -> Result<(), ExportError> {
    let file = File::create(tmp)?;
    let mut encoder = encoder(format, session.rate, session.channels, span.len(), &file)?;
    pass(session, span, stage, passes, &mut |block| encoder.write(block))?;
    encoder.finish()?;
    file.sync_all()?;
    Ok(())
}

trait Encode {
    fn write(&mut self, interleaved: &[f32]) -> Result<(), ExportError>;
    fn finish(self: Box<Self>) -> Result<(), ExportError>;
}

fn encoder<'f>(
    format: ExportFormat,
    rate: u32,
    channels: usize,
    frames: u64,
    file: &'f File,
) -> Result<Box<dyn Encode + 'f>, ExportError> {
    let out = BufWriter::new(file);
    Ok(match format {
        ExportFormat::Wav(format) => Box::new(WavSink::new(out, wav_spec(format, rate, channels, frames)?, format)?),
        ExportFormat::Mp3(mode) => Box::new(Mp3::new(out, mode, rate, channels)?),
        ExportFormat::Flac { bits } => Box::new(Flac::new(out, bits, rate, channels)?),
        ExportFormat::Vorbis { quality } => Box::new(Vorbis::new(out, quality, rate, channels)?),
    })
}

impl<W: Write + Seek> Encode for WavSink<W> {
    fn write(&mut self, interleaved: &[f32]) -> Result<(), ExportError> {
        Ok(WavSink::write(self, interleaved)?)
    }

    fn finish(self: Box<Self>) -> Result<(), ExportError> {
        Ok(WavSink::finish(*self)?)
    }
}

fn mp3_rate(rate: u32) -> u32 {
    match rate {
        r if MP3_RATES.contains(&r) => r,
        r if r > 48_000 && r % 44_100 == 0 => 44_100,
        r if r > 48_000 => 48_000,
        r => MP3_RATES.into_iter().min_by_key(|m| m.abs_diff(r)).unwrap_or(48_000),
    }
}

fn buffers_whole_stream(rate: u32, kbps: u32) -> bool {
    mp3_rate(rate) >= 32_000 && rusty_mp3::snap_bitrate(rusty_mp3::header::MpegVersion::V1, kbps) <= 256
}

struct Mp3<'f> {
    out: BufWriter<&'f File>,
    encoder: rusty_mp3::Mp3Encoder,
    resampler: Option<Resampler>,
    resampled: Vec<f32>,
    rate: u32,
    channels: u16,
}

impl<'f> Mp3<'f> {
    fn new(out: BufWriter<&'f File>, mode: Mp3Mode, rate: u32, channels: usize) -> Result<Mp3<'f>, ExportError> {
        let config = match mode {
            Mp3Mode::Cbr(kbps) => rusty_mp3::Mp3EncoderConfig { bitrate_kbps: kbps, vbr_quality: None },
            Mp3Mode::Vbr(q) => rusty_mp3::Mp3EncoderConfig {
                bitrate_kbps: 0,
                vbr_quality: Some(rusty_mp3::vbr_quality_index(f32::from(q))),
            },
        };
        let to = mp3_rate(rate);
        let resampler = if to == rate { None } else { Some(Resampler::new(rate, to, channels)?) };
        let channels = u16::try_from(channels).map_err(other)?;
        Ok(Mp3 { out, encoder: rusty_mp3::Mp3Encoder::new(config), resampler, resampled: Vec::new(), rate: to, channels })
    }

    fn push(&mut self, interleaved: &[f32]) -> Result<(), ExportError> {
        self.encoder.push_pcm_f32(interleaved, self.channels, self.rate).map_err(other)?;
        self.drain()
    }

    fn drain(&mut self) -> Result<(), ExportError> {
        loop {
            match self.encoder.next_packet() {
                Ok(packet) => self.out.write_all(&packet)?,
                Err(rusty_mp3::error::Error::Again | rusty_mp3::error::Error::Eof) => return Ok(()),
                Err(e) => return Err(other(e)),
            }
        }
    }
}

impl Encode for Mp3<'_> {
    fn write(&mut self, interleaved: &[f32]) -> Result<(), ExportError> {
        match &mut self.resampler {
            Some(resampler) => {
                let mut resampled = std::mem::take(&mut self.resampled);
                resampled.clear();
                resampler.process(interleaved, &mut resampled);
                let pushed = self.push(&resampled);
                self.resampled = resampled;
                pushed
            }
            None => self.push(interleaved),
        }
    }

    fn finish(self: Box<Self>) -> Result<(), ExportError> {
        let mut this = *self;
        if let Some(resampler) = &mut this.resampler {
            let mut tail = Vec::new();
            resampler.finish(&mut tail);
            this.push(&tail)?;
        }
        this.encoder.finish();
        this.drain()?;
        let mut file = this.out.into_inner().map_err(io::IntoInnerError::into_error)?;
        if let Some(tag) = this.encoder.lame_tag_frame() {
            file.seek(SeekFrom::Start(0))?;
            file.write_all(tag)?;
        }
        Ok(())
    }
}

struct Flac<'f> {
    out: BufWriter<&'f File>,
    config: Verified<flacenc::config::Encoder>,
    info: StreamInfo,
    frame: FrameBuf,
    context: Context,
    pending: Vec<i32>,
    channels: usize,
    bits: u8,
    dither: Dither,
    bytes: flacenc::bitsink::ByteSink,
}

impl<'f> Flac<'f> {
    fn new(mut out: BufWriter<&'f File>, bits: u8, rate: u32, channels: usize) -> Result<Flac<'f>, ExportError> {
        let config = flacenc::config::Encoder::default().into_verified().map_err(|(_, e)| other(e))?;
        let block = config.block_size;
        let mut info = StreamInfo::new(rate as usize, channels, usize::from(bits)).map_err(other)?;
        info.set_block_sizes(block, block).map_err(other)?;
        info.set_frame_sizes(0, 0).map_err(other)?;
        out.write_all(&header(&info)?)?;
        Ok(Flac {
            out,
            frame: FrameBuf::with_size(channels, block).map_err(other)?,
            context: Context::new(usize::from(bits), channels),
            pending: Vec::with_capacity(block * channels),
            config,
            info,
            channels,
            bits,
            dither: Dither::default(),
            bytes: flacenc::bitsink::ByteSink::new(),
        })
    }

    fn encode(&mut self) -> Result<(), ExportError> {
        self.frame.fill_interleaved(&self.pending).map_err(other)?;
        self.context.fill_interleaved(&self.pending).map_err(other)?;
        self.pending.clear();
        let number = self.context.current_frame_number().unwrap_or_default();
        let frame = flacenc::encode_fixed_size_frame(&self.config, &self.frame, number, &self.info).map_err(other)?;
        self.info.update_frame_info(&frame);
        self.bytes.clear();
        frame.write(&mut self.bytes).map_err(other)?;
        self.out.write_all(self.bytes.as_slice())?;
        Ok(())
    }
}

fn header(info: &StreamInfo) -> Result<Vec<u8>, ExportError> {
    let mut bytes = flacenc::bitsink::ByteSink::new();
    Stream::with_stream_info(info.clone()).write(&mut bytes).map_err(other)?;
    Ok(bytes.as_slice().to_vec())
}

impl Encode for Flac<'_> {
    fn write(&mut self, interleaved: &[f32]) -> Result<(), ExportError> {
        let block = self.config.block_size * self.channels;
        for &v in interleaved {
            let sample = match self.bits {
                16 => i32::from(self.dither.quantise16(v)),
                _ => quantise(v, 8_388_608.0),
            };
            self.pending.push(sample);
            if self.pending.len() == block {
                self.encode()?;
            }
        }
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<(), ExportError> {
        let mut this = *self;
        if !this.pending.is_empty() {
            this.encode()?;
        }
        let block = this.config.block_size;
        // WARNING: decoders need min == max block size here; flacenc lowers min to the short last frame.
        this.info.set_block_sizes(block, block).map_err(other)?;
        this.info.set_md5_digest(&this.context.md5_digest());
        this.info.set_total_samples(this.context.total_samples());
        let header = header(&this.info)?;
        let mut file = this.out.into_inner().map_err(io::IntoInnerError::into_error)?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&header)?;
        Ok(())
    }
}

struct Vorbis<'f> {
    encoder: vorbis_rs::VorbisEncoder<BufWriter<&'f File>>,
    planar: Vec<Vec<f32>>,
}

impl<'f> Vorbis<'f> {
    fn new(out: BufWriter<&'f File>, quality: f32, rate: u32, channels: usize) -> Result<Vorbis<'f>, ExportError> {
        let rate = NonZeroU32::new(rate).ok_or_else(|| other("the audio has no sample rate"))?;
        let count = u8::try_from(channels).ok().and_then(NonZeroU8::new).ok_or_else(|| other("too many channels"))?;
        let encoder = vorbis_rs::VorbisEncoderBuilder::new(rate, count, out)
            .map_err(other)?
            .bitrate_management_strategy(vorbis_rs::VorbisBitrateManagementStrategy::QualityVbr {
                target_quality: quality / 10.0,
            })
            .build()
            .map_err(other)?;
        Ok(Vorbis { encoder, planar: vec![Vec::new(); channels] })
    }
}

impl Encode for Vorbis<'_> {
    fn write(&mut self, interleaved: &[f32]) -> Result<(), ExportError> {
        let channels = self.planar.len();
        for (c, plane) in self.planar.iter_mut().enumerate() {
            plane.clear();
            plane.extend(interleaved.iter().skip(c).step_by(channels));
        }
        self.encoder.encode_audio_block(&self.planar).map_err(other)
    }

    fn finish(self: Box<Self>) -> Result<(), ExportError> {
        let mut out = self.encoder.finish().map_err(other)?;
        out.flush()?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
