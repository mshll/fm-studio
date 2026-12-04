use crate::AudioData;
use std::fmt;
use std::fs::File;
use std::path::Path;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

#[derive(Debug)]
pub enum LoadError {
    Io(std::io::Error),
    Format(SymError),
    NoAudioTrack,
    Empty,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Io(e) => write!(f, "could not read the file: {e}"),
            LoadError::Format(_) => write!(f, "not an audio file this app can open, or the file is damaged"),
            LoadError::NoAudioTrack => write!(f, "the file has no audio track"),
            LoadError::Empty => write!(f, "the file has no audio"),
        }
    }
}

impl std::error::Error for LoadError {}

pub fn load(path: &Path) -> Result<AudioData, LoadError> {
    let file = File::open(path).map_err(LoadError::Io)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(LoadError::Format)?;
    let track = format.default_track(TrackType::Audio).ok_or(LoadError::NoAudioTrack)?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or(LoadError::NoAudioTrack)?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(LoadError::Format)?;
    let track_id = track.id;
    let expected = track.num_frames.unwrap_or(0) as usize;

    let mut rate = 0;
    let mut channels: Vec<Vec<f32>> = Vec::new();
    let mut planes: Vec<Vec<f32>> = Vec::new();
    while let Some(packet) = format.next_packet().map_err(LoadError::Format)? {
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buf) => {
                rate = buf.spec().rate();
                buf.copy_to_vecs_planar(&mut planes);
                if channels.is_empty() {
                    channels = planes.iter().map(|_| Vec::with_capacity(expected)).collect();
                }
                for (dst, src) in channels.iter_mut().zip(&planes) {
                    dst.extend_from_slice(src);
                }
            }
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(LoadError::Format(e)),
        }
    }
    for ch in &mut channels {
        ch.shrink_to_fit();
    }
    if channels.is_empty() || channels[0].is_empty() {
        return Err(LoadError::Empty);
    }
    Ok(AudioData { rate, channels })
}

#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;
