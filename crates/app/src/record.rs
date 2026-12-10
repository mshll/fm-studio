use crate::app::AudioMode;
use fm_studio_engine::{AudioHost, Input, Peak, Peaks, Recorder, input_devices};
use rune::Live;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const FLOOR_DB: f32 = -60.0;
pub const WARN_DB: f32 = -18.1;
pub const HOT_DB: f32 = -6.0;
pub const HOLD_SECONDS: f64 = 1.5;
pub const SIMULATED: &str = "Simulated input";
pub const DEFAULT_INPUT: &str = "Default input";
pub const BLOCK: u64 = 64;
pub const METER_W: f32 = 120.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Wave { doc: u64, at: u64, limit: Option<u64> },
    Multi { at: u64, tracks: Vec<usize> },
}

impl Target {
    pub fn at(&self) -> u64 {
        match self {
            Target::Wave { at, .. } | Target::Multi { at, .. } => *at,
        }
    }
}

pub struct Stopped {
    pub target: Option<Target>,
    pub take: Result<Option<Arc<Peaks>>, String>,
    pub problem: Option<String>,
}

pub struct Rec {
    pub input: Input,
    pub input_name: String,
    pub target: Option<Target>,
    pub live: Vec<Vec<Peak>>,
    pub cover: [Live<f32>; 2],
    pub hold: [Live<[f32; 2]>; 2],
    pub clip: Live<f32>,
    recorder: Option<Recorder>,
    requested: Option<u32>,
    levels: [f32; 2],
    held: [(f32, f64); 2],
    clipped_at: Option<f64>,
    epoch: Instant,
}

impl Rec {
    pub fn new() -> Rec {
        Rec {
            input: Input::Default,
            input_name: DEFAULT_INPUT.into(),
            target: None,
            live: Vec::new(),
            cover: [Live::new(1.0), Live::new(1.0)],
            hold: [Live::new([hold_x(0.0), 0.0]), Live::new([hold_x(0.0), 0.0])],
            clip: Live::new(0.0),
            recorder: None,
            requested: None,
            levels: [0.0; 2],
            held: [(0.0, 0.0); 2],
            clipped_at: None,
            epoch: Instant::now(),
        }
    }

    pub fn shown_name(&self, audio: AudioMode) -> &str {
        match audio {
            AudioMode::Simulated => SIMULATED,
            AudioMode::Device(_) => &self.input_name,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.target.is_some()
    }

    pub fn is_open(&self) -> bool {
        self.recorder.is_some()
    }

    pub fn meter(&self) -> [f32; 2] {
        self.levels
    }

    pub fn rate(&self) -> Option<u32> {
        self.recorder.as_ref().map(Recorder::rate)
    }

    pub fn channels(&self) -> usize {
        self.recorder.as_ref().map_or(1, Recorder::channels)
    }

    pub fn input_latency(&self) -> Option<Duration> {
        self.recorder.as_ref().and_then(Recorder::input_latency)
    }

    pub fn recorded(&self) -> u64 {
        self.recorder.as_ref().filter(|_| self.is_recording()).map_or(0, Recorder::recorded)
    }

    pub fn choose(&mut self, audio: AudioMode, id: &str) -> Result<(), String> {
        let Some((input, name)) = inputs(audio).into_iter().find(|(_, name)| item_id(name) == id) else { return Ok(()) };
        let reopen = self.is_open() && self.input != input;
        self.input = input;
        self.input_name = name;
        if !reopen {
            return Ok(());
        }
        self.reopen(audio)
    }

    pub fn reset_input(&mut self, audio: AudioMode) -> Result<(), String> {
        self.input = Input::Default;
        self.input_name = DEFAULT_INPUT.into();
        if !self.is_open() {
            return Ok(());
        }
        self.reopen(audio)
    }

    fn reopen(&mut self, audio: AudioMode) -> Result<(), String> {
        let rate = self.requested;
        self.close();
        self.open(audio, rate)
    }

    pub fn open(&mut self, audio: AudioMode, rate: Option<u32>) -> Result<(), String> {
        let usable = |r: &Recorder| r.failure().is_none() && rate.map_or(self.requested.is_none(), |rate| r.rate() == rate);
        if self.recorder.as_ref().is_some_and(usable) {
            return Ok(());
        }
        self.close();
        let (host, input) = match audio {
            AudioMode::Simulated => (AudioHost::System, Input::Simulated),
            AudioMode::Device(host) => (host, self.input.clone()),
        };
        let recorder = Recorder::open(host, input, rate).map_err(|e| match rate {
            Some(rate) => format!("{} cannot record at {rate} Hz: {e}", self.input_name),
            None => format!("{}: {e}", self.input_name),
        })?;
        self.recorder = Some(recorder);
        self.requested = rate;
        Ok(())
    }

    pub fn close(&mut self) {
        if !self.is_recording() {
            self.recorder = None;
            self.reset_meter();
        }
    }

    pub fn start(&mut self, target: Target, backup: Option<PathBuf>) -> Result<(), String> {
        let Some(recorder) = &mut self.recorder else { return Err("No input is open".into()) };
        recorder.start(backup).map_err(|e| format!("Recording could not start: {e}"))?;
        self.live = vec![Vec::new(); recorder.channels().max(1)];
        self.target = Some(target);
        Ok(())
    }

    pub fn failed(&self) -> bool {
        self.recorder.as_ref().is_some_and(|r| self.is_recording() && r.failure().is_some())
    }

    pub fn stop(&mut self) -> Stopped {
        let target = self.target.take();
        self.live.clear();
        let Some(recorder) = &mut self.recorder else { return Stopped { target, take: Ok(None), problem: None } };
        let failure = recorder.failure();
        let take = recorder.stop().map_err(|e| format!("The recording could not be finished: {e}"));
        let lost = (recorder.dropped() * 1_000).div_ceil(u64::from(recorder.device_rate().max(1)));
        let problem = match &failure {
            Some(failure) => Some(format!("Recording stopped: {failure}")),
            None => (lost > 0).then(|| format!("{lost} ms of audio was lost")),
        };
        if failure.is_some() {
            self.close();
        }
        Stopped { target, take, problem }
    }

    pub fn poll(&mut self) -> bool {
        let Some(recorder) = &self.recorder else { return false };
        let now = self.epoch.elapsed().as_secs_f64();
        let peaks = recorder.meter();
        for (c, peak) in peaks.into_iter().enumerate() {
            let level = meter_frac(peak);
            self.levels[c] = level;
            self.cover[c].set(1.0 - level);
            self.held[c] = hold_step(self.held[c], level, now);
            self.hold[c].set([hold_x(self.held[c].0), 0.0]);
        }
        if peaks.iter().any(|p| *p >= 1.0) {
            self.clipped_at = Some(now);
        }
        let lit = self.clipped_at.is_some_and(|t| now - t < HOLD_SECONDS);
        self.clip.set(if lit { 1.0 } else { 0.0 });
        if !self.is_recording() {
            return false;
        }
        let before: usize = self.live.iter().map(Vec::len).sum();
        recorder.take_peaks(&mut self.live);
        self.live.iter().map(Vec::len).sum::<usize>() != before
    }

    fn reset_meter(&mut self) {
        self.held = [(0.0, 0.0); 2];
        self.clipped_at = None;
        for c in 0..2 {
            self.levels[c] = 0.0;
            self.cover[c].set(1.0);
            self.hold[c].set([hold_x(0.0), 0.0]);
        }
        self.clip.set(0.0);
    }
}

pub fn inputs(audio: AudioMode) -> Vec<(Input, String)> {
    match audio {
        AudioMode::Simulated => vec![(Input::Simulated, SIMULATED.into())],
        AudioMode::Device(host) => input_devices(host)
            .into_iter()
            .map(|d| if d.is_default { (Input::Default, d.name) } else { (Input::Named(d.name.clone()), d.name) })
            .collect(),
    }
}

pub fn hold_x(frac: f32) -> f32 {
    if frac > 0.0 { frac * METER_W - 1.0 } else { -METER_W }
}

pub fn item_id(name: &str) -> String {
    format!("in:{name}")
}

pub fn meter_frac(peak: f32) -> f32 {
    if peak <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * peak.log10();
    ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0)
}

pub fn hold_step((held, at): (f32, f64), level: f32, now: f64) -> (f32, f64) {
    if level >= held || now - at > HOLD_SECONDS { (level, now) } else { (held, at) }
}

pub fn live_column(base: &[Peak], at: u64, a: f64, b: f64) -> Option<Peak> {
    let from = ((a - at as f64) / BLOCK as f64).floor().max(0.0) as usize;
    let to = (((b - at as f64) / BLOCK as f64).ceil().max(0.0) as usize).min(base.len());
    let blocks = base.get(from..to.max(from))?;
    blocks.iter().copied().reduce(|p, q| Peak { min: p.min.min(q.min), max: p.max.max(q.max) })
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
