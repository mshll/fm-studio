use super::{Effect, Live, Planar};
use crate::EffectSettings;

pub const MAX_DELAY_MS: f32 = 500.0;
const DRY: Tap = Tap { time_ms: 0.0, invert: false, mix: 0.0 };
const GLIDE_PER_SECOND: u32 = 100;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tap {
    pub time_ms: f32,
    pub invert: bool,
    pub mix: f32,
}

#[derive(Debug, Clone, Copy, Default)]
struct Glide {
    from: usize,
    to: usize,
    left: usize,
}

#[derive(Debug, Clone)]
pub struct Delay {
    pub left: Tap,
    pub right: Tap,
    mono: bool,
    rate: u32,
    latency: usize,
    lines: Vec<Vec<f32>>,
    glides: Vec<Glide>,
    at: usize,
}

impl Default for Delay {
    fn default() -> Delay {
        let left = Tap { time_ms: 120.0, invert: false, mix: 0.75 };
        let right = Tap { time_ms: 180.0, invert: false, mix: 0.65 };
        Delay { left, right, mono: false, rate: 0, latency: 0, lines: Vec::new(), glides: Vec::new(), at: 0 }
    }
}

fn frames(ms: f32, rate: u32) -> isize {
    (f64::from(ms) * f64::from(rate) / 1000.0).round() as isize
}

impl Delay {
    pub(crate) fn narrowed(self, width: usize) -> Delay {
        Delay { mono: width == 1, ..self }
    }

    pub(crate) fn latency_at(&self, rate: u32) -> u64 {
        let early = self.left.time_ms < 0.0 || self.right.time_ms < 0.0;
        if early { frames(MAX_DELAY_MS, rate) as u64 } else { 0 }
    }

    fn tap(&self, channel: usize) -> Tap {
        match channel {
            0 => self.left,
            1 if self.mono => self.left,
            1 => self.right,
            _ => DRY,
        }
    }

    fn back(&self, channel: usize) -> usize {
        let len = self.lines.first().map_or(1, Vec::len);
        let time = self.tap(channel).time_ms.clamp(-MAX_DELAY_MS, MAX_DELAY_MS);
        (self.latency as isize + frames(time, self.rate)).clamp(0, len as isize - 1) as usize
    }

    fn glide_frames(&self) -> usize {
        (self.rate / GLIDE_PER_SECOND).max(1) as usize
    }
}

impl Effect for Delay {
    fn name(&self) -> &str {
        "Delay"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.rate = rate;
        self.latency = self.latency_at(rate) as usize;
        let len = self.latency + frames(MAX_DELAY_MS, rate) as usize + 1;
        self.lines = vec![vec![0.0; len]; channels];
        self.glides = (0..channels).map(|c| Glide { from: 0, to: self.back(c), left: 0 }).collect();
        self.at = 0;
    }

    fn latency(&self) -> u64 {
        self.latency as u64
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let len = self.lines.first().map_or(1, Vec::len);
        let span = self.glide_frames() as f32;
        for c in 0..block.channels().min(self.lines.len()) {
            let tap = self.tap(c);
            let mix = tap.mix.clamp(0.0, 1.0);
            let wet_gain = if tap.invert { -mix } else { mix };
            let (line, glide) = (&mut self.lines[c], &mut self.glides[c]);
            let mut at = self.at;
            for v in block.channel_mut(c) {
                line[at] = *v;
                let dry = line[(at + len - self.latency) % len];
                let mut wet = line[(at + len - glide.to) % len];
                if glide.left > 0 {
                    let old = glide.left as f32 / span;
                    wet = old * line[(at + len - glide.from) % len] + (1.0 - old) * wet;
                    glide.left -= 1;
                }
                *v = (1.0 - mix) * dry + wet_gain * wet;
                at = if at + 1 == len { 0 } else { at + 1 };
            }
        }
        self.at = (self.at + block.frames()) % len;
    }
}

impl Live for Delay {
    fn retune(&mut self, settings: &EffectSettings, _rate: u32) {
        let from = settings.delay();
        (self.left, self.right) = (from.left, from.right);
        let span = self.glide_frames();
        for c in 0..self.glides.len() {
            let to = self.back(c);
            let glide = &mut self.glides[c];
            if to != glide.to {
                *glide = Glide { from: glide.to, to, left: span };
            }
        }
    }

    fn clear(&mut self) {
        self.lines.iter_mut().for_each(|l| l.fill(0.0));
        self.glides.iter_mut().for_each(|g| g.left = 0);
        self.at = 0;
    }
}

#[cfg(test)]
#[path = "delay_tests.rs"]
mod tests;
