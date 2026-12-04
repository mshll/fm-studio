use crate::{Session, mix};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const MAX_BLOCK: usize = 8192;

enum Cmd {
    Session(Arc<Session>),
    Play(u64),
    Stop,
}

#[derive(Debug)]
pub enum PlayerError {
    NoDevice,
    NoConfig(u32),
    Device(cpal::Error),
}

impl fmt::Display for PlayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlayerError::NoDevice => write!(f, "no audio output device"),
            PlayerError::NoConfig(rate) => write!(f, "the output device cannot play at {rate} Hz"),
            PlayerError::Device(e) => write!(f, "audio device error: {e}"),
        }
    }
}

impl std::error::Error for PlayerError {}

impl From<cpal::Error> for PlayerError {
    fn from(e: cpal::Error) -> Self {
        PlayerError::Device(e)
    }
}

pub struct Player {
    _stream: cpal::Stream,
    commands: rtrb::Producer<Cmd>,
    garbage: rtrb::Consumer<Arc<Session>>,
    position: Arc<AtomicU64>,
    playing: Arc<AtomicBool>,
    pub device: String,
    pub rate: u32,
}

struct Callback {
    commands: rtrb::Consumer<Cmd>,
    garbage: rtrb::Producer<Arc<Session>>,
    session: Option<Arc<Session>>,
    position: Arc<AtomicU64>,
    playing: Arc<AtomicBool>,
    scratch: Vec<f32>,
    channels: usize,
}

impl Callback {
    fn drain(&mut self) {
        while let Ok(cmd) = self.commands.pop() {
            match cmd {
                Cmd::Session(s) => {
                    if let Some(old) = self.session.replace(s) {
                        let _ = self.garbage.push(old);
                    }
                }
                Cmd::Play(at) => {
                    self.position.store(at, Ordering::Relaxed);
                    self.playing.store(true, Ordering::Relaxed);
                }
                Cmd::Stop => self.playing.store(false, Ordering::Relaxed),
            }
        }
    }

    fn fill<T: SizedSample + FromSample<f32>>(&mut self, out: &mut [T]) {
        self.drain();
        for chunk in out.chunks_mut(MAX_BLOCK * self.channels) {
            let scratch = &mut self.scratch[..chunk.len()];
            match (&self.session, self.playing.load(Ordering::Relaxed)) {
                (Some(session), true) => {
                    let pos = self.position.load(Ordering::Relaxed);
                    mix::render(session, pos, scratch, self.channels);
                    let next = pos + (chunk.len() / self.channels) as u64;
                    self.position.store(next, Ordering::Relaxed);
                    if next >= session.frames() {
                        self.playing.store(false, Ordering::Relaxed);
                    }
                }
                _ => scratch.fill(0.0),
            }
            for (o, s) in chunk.iter_mut().zip(scratch.iter()) {
                *o = T::from_sample(*s);
            }
        }
    }
}

impl Player {
    pub fn open(rate: u32) -> Result<Player, PlayerError> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or(PlayerError::NoDevice)?;
        let exact = device
            .supported_output_configs()?
            .filter(|c| c.channels() == 2)
            .filter_map(|c| c.try_with_sample_rate(rate))
            .min_by_key(|c| format_rank(c.sample_format()));
        let supported = match exact {
            Some(c) => c,
            None => device.default_output_config()?,
        };
        let format = supported.sample_format();
        let mut config: StreamConfig = supported.into();
        config.sample_rate = rate;
        let position = Arc::new(AtomicU64::new(0));
        let playing = Arc::new(AtomicBool::new(false));
        let (commands, rx) = rtrb::RingBuffer::new(256);
        let (gtx, garbage) = rtrb::RingBuffer::new(256);
        let cb = Callback {
            commands: rx,
            garbage: gtx,
            session: None,
            position: position.clone(),
            playing: playing.clone(),
            scratch: vec![0.0; MAX_BLOCK * usize::from(config.channels)],
            channels: usize::from(config.channels),
        };
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, config, cb)?,
            SampleFormat::I32 => build::<i32>(&device, config, cb)?,
            SampleFormat::I16 => build::<i16>(&device, config, cb)?,
            _ => return Err(PlayerError::NoConfig(rate)),
        };
        stream.play()?;
        let device = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Audio output".into());
        Ok(Player { _stream: stream, commands, garbage, position, playing, device, rate })
    }

    pub fn set_session(&mut self, session: Arc<Session>) {
        while self.garbage.pop().is_ok() {}
        let _ = self.commands.push(Cmd::Session(session));
    }

    pub fn play(&mut self, from: u64) {
        self.position.store(from, Ordering::Relaxed);
        self.playing.store(true, Ordering::Relaxed);
        let _ = self.commands.push(Cmd::Play(from));
    }

    pub fn stop(&mut self) {
        self.playing.store(false, Ordering::Relaxed);
        let _ = self.commands.push(Cmd::Stop);
    }

    pub fn position(&self) -> u64 {
        self.position.load(Ordering::Relaxed)
    }

    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }
}

fn format_rank(f: SampleFormat) -> u8 {
    match f {
        SampleFormat::F32 => 0,
        SampleFormat::I32 => 1,
        SampleFormat::I16 => 2,
        _ => 3,
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    mut cb: Callback,
) -> Result<cpal::Stream, cpal::Error> {
    device.build_output_stream(
        config,
        move |out: &mut [T], _| cb.fill(out),
        |e| eprintln!("audio stream: {e}"),
        None,
    )
}
