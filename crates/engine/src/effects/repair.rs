use super::volume::blocks;
use super::{Biquad, Effect, Planar, settle, target};
use crate::{Session, Span};
use std::io;
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone, Default)]
pub struct DcRemove {
    pub offsets: Vec<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mains {
    Hz50,
    Hz60,
}

impl Mains {
    fn hz(self) -> f32 {
        match self {
            Mains::Hz50 => 50.0,
            Mains::Hz60 => 60.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HumRemoval {
    pub mains: Mains,
    pub harmonics: usize,
    pub q: f32,
    notches: Vec<Vec<Biquad>>,
}

impl Default for HumRemoval {
    fn default() -> HumRemoval {
        HumRemoval { mains: Mains::Hz50, harmonics: 5, q: 30.0, notches: Vec::new() }
    }
}

pub fn dc_offset(session: &Session, span: Span) -> DcRemove {
    dc_offset_cancellable(session, span, &AtomicBool::new(false)).unwrap_or_default()
}

pub(crate) fn dc_offset_cancellable(session: &Session, span: Span, cancel: &AtomicBool) -> io::Result<DcRemove> {
    let span = target(session, span);
    let channels = session.channels.max(1);
    let mut sums = vec![0.0f64; channels];
    blocks(session, span, cancel, |block| {
        for frame in block.chunks_exact(channels) {
            sums.iter_mut().zip(frame).for_each(|(s, v)| *s += f64::from(*v));
        }
    })?;
    let frames = span.len().max(1) as f64;
    Ok(DcRemove { offsets: sums.iter().map(|s| (s / frames) as f32).collect() })
}

impl Effect for DcRemove {
    fn name(&self) -> &str {
        "DC Offset Removal"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {}

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        for (c, offset) in self.offsets.iter().enumerate().take(block.channels()) {
            block.channel_mut(c).iter_mut().for_each(|v| *v -= offset);
        }
    }
}

impl HumRemoval {
    fn chain(&self, rate: u32) -> Vec<Biquad> {
        let nyquist = rate as f32 / 2.0;
        (1..=self.harmonics)
            .map(|k| k as f32 * self.mains.hz())
            .take_while(|f| *f < nyquist)
            .map(|f| Biquad::notch(rate, f, self.q.max(0.01)))
            .collect()
    }
}

impl Effect for HumRemoval {
    fn name(&self) -> &str {
        "Hum Removal"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.notches = vec![self.chain(rate); channels];
    }

    fn preroll(&self, rate: u32) -> u64 {
        self.chain(rate).iter().map(|n| settle(n.radius())).max().unwrap_or(0)
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        for (c, chain) in self.notches.iter_mut().enumerate().take(block.channels()) {
            for v in block.channel_mut(c) {
                *v = chain.iter_mut().fold(*v, |x, notch| notch.process(x));
            }
        }
    }
}

#[cfg(test)]
#[path = "repair_tests.rs"]
mod tests;
