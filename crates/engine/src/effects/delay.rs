use super::{Effect, Live, Planar};
use crate::EffectSettings;

pub const MAX_DELAY_MS: f32 = 500.0;
const DRY: Tap = Tap { time_ms: 0.0, invert: false, mix: 0.0 };

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tap {
    pub time_ms: f32,
    pub invert: bool,
    pub mix: f32,
}

#[derive(Debug, Clone)]
pub struct Delay {
    pub left: Tap,
    pub right: Tap,
    mono: bool,
    rate: u32,
    lines: Vec<Vec<f32>>,
    at: usize,
}

impl Default for Delay {
    fn default() -> Delay {
        let tap = Tap { time_ms: 250.0, invert: false, mix: 0.5 };
        Delay { left: tap, right: tap, mono: false, rate: 0, lines: Vec::new(), at: 0 }
    }
}

fn frames(ms: f32, rate: u32) -> isize {
    (f64::from(ms) * f64::from(rate) / 1000.0).round() as isize
}

pub(crate) fn delay_latency(rate: u32) -> u64 {
    frames(MAX_DELAY_MS, rate) as u64
}

impl Delay {
    pub(crate) fn narrowed(self, width: usize) -> Delay {
        Delay { mono: width == 1, ..self }
    }

    fn tap(&self, channel: usize) -> Tap {
        match channel {
            0 => self.left,
            1 if self.mono => self.left,
            1 => self.right,
            _ => DRY,
        }
    }
}

impl Effect for Delay {
    fn name(&self) -> &str {
        "Delay"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.rate = rate;
        self.lines = vec![vec![0.0; 2 * delay_latency(rate) as usize + 1]; channels];
        self.at = 0;
    }

    fn latency(&self) -> u64 {
        delay_latency(self.rate)
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let latency = self.latency() as usize;
        let len = 2 * latency + 1;
        for c in 0..block.channels().min(self.lines.len()) {
            let tap = self.tap(c);
            let wet_back = (latency as isize + frames(tap.time_ms.clamp(-MAX_DELAY_MS, MAX_DELAY_MS), self.rate)) as usize;
            let mix = tap.mix.clamp(0.0, 1.0);
            let wet_gain = if tap.invert { -mix } else { mix };
            let line = &mut self.lines[c];
            let mut at = self.at;
            for v in block.channel_mut(c) {
                line[at] = *v;
                let dry = line[(at + len - latency) % len];
                let wet = line[(at + len - wet_back) % len];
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
    }

    fn clear(&mut self) {
        self.lines.iter_mut().for_each(|l| l.fill(0.0));
        self.at = 0;
    }
}

#[cfg(test)]
#[path = "delay_tests.rs"]
mod tests;
