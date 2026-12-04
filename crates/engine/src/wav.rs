use crate::{Session, render_all};
use std::io;
use std::path::{Path, PathBuf};

const BLOCK: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavFormat {
    Int16,
    Int24,
    Int32,
    Float32,
}

impl WavFormat {
    pub const DEFAULT: WavFormat = WavFormat::Int24;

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
    let tmp = temp_path(path);
    match write(session, format, &tmp).and_then(|()| std::fs::rename(&tmp, path)) {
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
    path.with_file_name(format!(".{name}.takes-tmp"))
}

fn write(session: &Session, format: WavFormat, path: &Path) -> io::Result<()> {
    let channels = session.channels;
    let mut writer = hound::WavWriter::create(path, format.spec(session.rate, channels)).map_err(to_io)?;
    let mut dither = Dither(0x9E37_79B9_7F4A_7C15);
    let mut buf = vec![0.0; BLOCK * channels];
    let frames = session.frames();
    let mut pos = 0;
    while pos < frames {
        let n = (frames - pos).min(BLOCK as u64) as usize;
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
    writer.finalize().map_err(to_io)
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
