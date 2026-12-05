use crate::{Session, Span, render_all};
use std::fs::File;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};

const BLOCK: usize = 65_536;
const MAX_DATA_BYTES: u64 = u32::MAX as u64 - 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavFormat {
    Int16,
    Int24,
    Int32,
    Float32,
}

impl WavFormat {
    pub const DEFAULT: WavFormat = WavFormat::Int24;

    fn bytes_per_sample(self) -> u16 {
        self.spec(0, 0).bits_per_sample / 8
    }

    fn spec(self, rate: u32, channels: usize) -> hound::WavSpec {
        let (bits_per_sample, sample_format) = match self {
            WavFormat::Int16 => (16, hound::SampleFormat::Int),
            WavFormat::Int24 => (24, hound::SampleFormat::Int),
            WavFormat::Int32 => (32, hound::SampleFormat::Int),
            WavFormat::Float32 => (32, hound::SampleFormat::Float),
        };
        hound::WavSpec { channels: channels as u16, sample_rate: rate, bits_per_sample, sample_format }
    }
}

pub fn wav_format(path: &Path) -> Option<WavFormat> {
    let spec = hound::WavReader::open(path).ok()?.spec();
    Some(match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, _) => WavFormat::Float32,
        (hound::SampleFormat::Int, 0..=16) => WavFormat::Int16,
        (hound::SampleFormat::Int, 17..=24) => WavFormat::Int24,
        (hound::SampleFormat::Int, _) => WavFormat::Int32,
    })
}

pub fn save_wav(session: &Session, format: WavFormat, path: &Path) -> io::Result<()> {
    save_wav_span(session, Span::between(0, session.frames()), format, path)
}

pub fn save_wav_span(session: &Session, span: Span, format: WavFormat, path: &Path) -> io::Result<()> {
    let bytes = span.len() * session.channels as u64 * u64::from(format.bytes_per_sample());
    if bytes > MAX_DATA_BYTES {
        return Err(io::Error::new(io::ErrorKind::FileTooLarge, "too long for a WAV file (4 GB limit)"));
    }
    let tmp = temp_path(path);
    match write(session, span, format, &tmp).and_then(|()| std::fs::rename(&tmp, path)) {
        Ok(()) => Ok(()),
        Err(e) => match std::fs::remove_file(&tmp) {
            Err(r) if r.kind() != io::ErrorKind::NotFound => {
                Err(io::Error::new(e.kind(), format!("{e}; the temporary file {} remains: {r}", tmp.display())))
            }
            _ => Err(e),
        },
    }
}

fn temp_path(path: &Path) -> PathBuf {
    let name = path.file_name().map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
    path.with_file_name(format!(".{name}.fm-studio-tmp"))
}

fn write(session: &Session, span: Span, format: WavFormat, path: &Path) -> io::Result<()> {
    let channels = session.channels;
    let file = File::create(path)?;
    let mut writer = hound::WavWriter::new(BufWriter::new(&file), format.spec(session.rate, channels)).map_err(to_io)?;
    let mut dither = Dither(0x9E37_79B9_7F4A_7C15);
    let mut buf = vec![0.0; BLOCK * channels];
    let mut pos = span.start;
    while pos < span.end {
        let n = (span.end - pos).min(BLOCK as u64) as usize;
        let out = &mut buf[..n * channels];
        render_all(session, pos, out, channels);
        for &v in out.iter() {
            match format {
                WavFormat::Int16 => writer.write_sample(dither.quantise16(v)),
                WavFormat::Int24 => writer.write_sample(quantise(v, 8_388_608.0)),
                WavFormat::Int32 => writer.write_sample(quantise(v, 2_147_483_648.0)),
                WavFormat::Float32 => writer.write_sample(v),
            }
            .map_err(to_io)?;
        }
        pos += n as u64;
    }
    writer.finalize().map_err(to_io)?;
    file.sync_all()
}

fn quantise(v: f32, scale: f64) -> i32 {
    (f64::from(v.clamp(-1.0, 1.0)) * scale).round().clamp(-scale, scale - 1.0) as i32
}

struct Dither(u64);

impl Dither {
    fn quantise16(&mut self, v: f32) -> i16 {
        let x = f64::from(v.clamp(-1.0, 1.0)) * 32_768.0;
        let x = if x.fract() == 0.0 { x } else { (x + self.uniform() + self.uniform()).round() };
        x.clamp(-32_768.0, 32_767.0) as i16
    }

    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64 - 0.5
    }
}

fn to_io(e: hound::Error) -> io::Error {
    match e {
        hound::Error::IoError(e) => e,
        e => io::Error::other(e),
    }
}

#[cfg(test)]
#[path = "wav_tests.rs"]
mod tests;
