use crate::{Peak, Peaks};
use cpal::traits::{DeviceTrait, HostTrait};
use std::fmt;
use std::io;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub struct InputInfo {
    pub name: String,
    pub is_default: bool,
}

pub fn input_devices() -> Vec<InputInfo> {
    let host = cpal::default_host();
    let default = host.default_input_device().and_then(|d| d.id().ok());
    let Ok(devices) = host.input_devices() else { return Vec::new() };
    devices
        .map(|d| InputInfo {
            name: d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| "Audio input".into()),
            is_default: default.is_some() && d.id().ok() == default,
        })
        .collect()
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

pub struct Recorder {
    name: String,
    rate: u32,
    channels: usize,
}

pub struct Push;

impl Recorder {
    pub fn open(_input: Input, _rate: Option<u32>) -> Result<Recorder, RecordError> {
        todo!()
    }

    pub fn manual(_rate: u32, _channels: usize) -> (Recorder, Push) {
        todo!()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn meter(&self) -> [f32; 2] {
        todo!()
    }

    pub fn start(&mut self) -> io::Result<()> {
        todo!()
    }

    pub fn is_recording(&self) -> bool {
        todo!()
    }

    pub fn recorded(&self) -> u64 {
        todo!()
    }

    pub fn dropped(&self) -> u64 {
        todo!()
    }

    pub fn take_peaks(&self, _out: &mut Vec<Vec<Peak>>) {
        todo!()
    }

    pub fn stop(&mut self) -> io::Result<Option<Arc<Peaks>>> {
        todo!()
    }
}

impl Push {
    pub fn push(&mut self, _interleaved: &[f32]) {
        todo!()
    }
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
