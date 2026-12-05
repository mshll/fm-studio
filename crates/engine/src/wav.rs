use crate::{ExportError, ExportFormat, ExportSettings, Session, Span, export};
use std::io::{self, Seek, Write};
use std::path::Path;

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

    fn sample(self) -> (u16, hound::SampleFormat) {
        match self {
            WavFormat::Int16 => (16, hound::SampleFormat::Int),
            WavFormat::Int24 => (24, hound::SampleFormat::Int),
            WavFormat::Int32 => (32, hound::SampleFormat::Int),
            WavFormat::Float32 => (32, hound::SampleFormat::Float),
        }
    }

    fn spec(self, rate: u32, channels: usize) -> io::Result<hound::WavSpec> {
        let (bits_per_sample, sample_format) = self.sample();
        let block_align = usize::from(bits_per_sample / 8).checked_mul(channels).and_then(|b| u16::try_from(b).ok());
        let fits = rate > 0 && block_align.is_some_and(|b| b > 0 && u32::from(b).checked_mul(rate).is_some());
        match u16::try_from(channels) {
            Ok(channels) if fits => Ok(hound::WavSpec { channels, sample_rate: rate, bits_per_sample, sample_format }),
            _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "a WAV file cannot hold this many channels at this rate")),
        }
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
    let settings = ExportSettings { format: ExportFormat::Wav(format), loudness: None };
    export(session, span, &settings, path, &mut |_| true).map_err(|e| match e {
        ExportError::Io(e) => e,
        e => io::Error::other(e.to_string()),
    })
}

pub(crate) fn wav_spec(format: WavFormat, rate: u32, channels: usize, frames: u64) -> io::Result<hound::WavSpec> {
    let spec = format.spec(rate, channels)?;
    let bytes = frames.checked_mul(u64::from(spec.channels) * u64::from(spec.bits_per_sample / 8));
    if bytes.is_none_or(|b| b > MAX_DATA_BYTES) {
        return Err(io::Error::new(io::ErrorKind::FileTooLarge, "too long for a WAV file (4 GB limit)"));
    }
    Ok(spec)
}

pub(crate) struct WavSink<W: Write + Seek> {
    writer: hound::WavWriter<W>,
    format: WavFormat,
    dither: Dither,
}

impl<W: Write + Seek> WavSink<W> {
    pub(crate) fn new(out: W, spec: hound::WavSpec, format: WavFormat) -> io::Result<WavSink<W>> {
        Ok(WavSink { writer: hound::WavWriter::new(out, spec).map_err(to_io)?, format, dither: Dither::default() })
    }

    pub(crate) fn write(&mut self, interleaved: &[f32]) -> io::Result<()> {
        for &v in interleaved {
            match self.format {
                WavFormat::Int16 => self.writer.write_sample(self.dither.quantise16(v)),
                WavFormat::Int24 => self.writer.write_sample(quantise(v, 8_388_608.0)),
                WavFormat::Int32 => self.writer.write_sample(quantise(v, 2_147_483_648.0)),
                WavFormat::Float32 => self.writer.write_sample(v),
            }
            .map_err(to_io)?;
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> io::Result<()> {
        self.writer.finalize().map_err(to_io)
    }
}

pub(crate) fn quantise(v: f32, scale: f64) -> i32 {
    (f64::from(v.clamp(-1.0, 1.0)) * scale).round().clamp(-scale, scale - 1.0) as i32
}

pub(crate) struct Dither(u64);

impl Default for Dither {
    fn default() -> Dither {
        Dither(0x9E37_79B9_7F4A_7C15)
    }
}

impl Dither {
    pub(crate) fn quantise16(&mut self, v: f32) -> i16 {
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
