use crate::store::Samples;
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Debug)]
pub struct AudioData {
    pub rate: u32,
    pub channels: Vec<Samples>,
    pub origin: OnceLock<PathBuf>,
}

impl AudioData {
    pub fn new(rate: u32, channels: Vec<Samples>) -> AudioData {
        AudioData { rate, channels, origin: OnceLock::new() }
    }

    pub fn from_vecs(rate: u32, channels: Vec<Vec<f32>>) -> AudioData {
        AudioData::new(rate, channels.into_iter().map(Samples::from).collect())
    }

    pub fn frames(&self) -> usize {
        self.channels.first().map_or(0, |c| c.len())
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.rate)
    }

    pub fn sample(&self, channel: usize, frame: usize) -> f32 {
        let ch = &self.channels[channel.min(self.channels.len() - 1)];
        ch.get(frame).copied().unwrap_or(0.0)
    }
}
