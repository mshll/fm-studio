use crate::{AudioData, Origin, PeakBuilder, Peaks, SampleWriter};
use std::fmt;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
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

fn probe(path: &Path) -> Result<Box<dyn FormatReader>, LoadError> {
    let file = File::open(path).map_err(LoadError::Io)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default()).map_err(LoadError::Format)
}

pub fn sample_rate(path: &Path) -> Result<u32, LoadError> {
    let format = probe(path)?;
    let track = format.default_track(TrackType::Audio).ok_or(LoadError::NoAudioTrack)?;
    track.codec_params.as_ref().and_then(|p| p.audio()).and_then(|a| a.sample_rate).ok_or(LoadError::NoAudioTrack)
}

pub fn load(path: &Path) -> Result<Peaks, LoadError> {
    let mut format = probe(path)?;
    let track = format.default_track(TrackType::Audio).ok_or(LoadError::NoAudioTrack)?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or(LoadError::NoAudioTrack)?;
    let mut decoder =
        symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).map_err(LoadError::Format)?;
    let track_id = track.id;

    let mut planes: Vec<Vec<f32>> = Vec::new();
    let mut sink: Option<(SampleWriter, PeakBuilder)> = None;
    while let Some(packet) = format.next_packet().map_err(LoadError::Format)? {
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buf) => {
                let rate = buf.spec().rate();
                buf.copy_to_vecs_planar(&mut planes);
                let (writer, peaks) = match &mut sink {
                    Some(sink) => sink,
                    None => sink.insert((SampleWriter::new(rate, planes.len()).map_err(LoadError::Io)?, PeakBuilder::new(planes.len()))),
                };
                fit(&mut planes, writer.channels());
                let slices: Vec<&[f32]> = planes.iter().map(Vec::as_slice).collect();
                writer.write_planar(&slices).map_err(LoadError::Io)?;
                peaks.push_planar(&slices);
            }
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(LoadError::Format(e)),
        }
    }
    let Some((writer, peaks)) = sink.filter(|(w, _)| w.frames() > 0) else { return Err(LoadError::Empty) };
    let data = writer.finish().map_err(LoadError::Io)?;
    let data = AudioData { origin: Origin::at(path.to_path_buf()), ..data };
    Ok(peaks.finish(Arc::new(data)))
}

fn fit(planes: &mut Vec<Vec<f32>>, channels: usize) {
    let frames = planes.first().map_or(0, Vec::len);
    planes.truncate(channels);
    planes.resize_with(channels, Vec::new);
    for plane in planes.iter_mut() {
        plane.resize(frames, 0.0);
    }
}

#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;
