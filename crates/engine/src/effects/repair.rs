use super::biquad::Glide;
use super::volume::blocks;
use super::{Biquad, Effect, Live, Planar, settle, target};
use crate::{EffectSettings, Session, Span};
use std::io;
use std::sync::atomic::AtomicBool;

const MAX_HARMONICS: usize = 10;

fn glide_frames(rate: u32) -> u32 {
    (rate / 100).max(1)
}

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
    notches: Vec<Vec<Glide>>,
    active: usize,
    used: usize,
}

impl Default for HumRemoval {
    fn default() -> HumRemoval {
        HumRemoval { mains: Mains::Hz60, harmonics: 8, q: 30.0, notches: Vec::new(), active: 0, used: 0 }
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
    fn chain(&self, rate: u32) -> impl Iterator<Item = Biquad> + use<> {
        let (hz, q, nyquist) = (self.mains.hz(), self.q.max(0.01), rate as f32 / 2.0);
        (1..=self.harmonics).map(move |k| k as f32 * hz).take_while(move |f| *f < nyquist).map(move |f| Biquad::notch(rate, f, q))
    }

    fn tune(&mut self, rate: u32, frames: u32) {
        let mut wanted = [Biquad::identity(); MAX_HARMONICS];
        let mut used = 0;
        for (k, notch) in self.chain(rate).take(MAX_HARMONICS).enumerate() {
            wanted[k] = notch;
            used = k + 1;
        }
        for chain in &mut self.notches {
            for (k, (glide, to)) in chain.iter_mut().zip(&wanted).enumerate() {
                if k < used {
                    glide.retune(to, frames);
                } else if k < self.active {
                    glide.leave(frames);
                }
            }
        }
        self.used = used;
        self.active = if frames == 0 { used } else { used.max(self.active) };
    }

    fn drop_settled(&mut self) {
        while self.active > self.used && self.notches.iter().all(|chain| chain[self.active - 1].is_settled()) {
            self.active -= 1;
            let k = self.active;
            self.notches.iter_mut().for_each(|chain| chain[k].reset());
        }
    }
}

impl Effect for HumRemoval {
    fn name(&self) -> &str {
        "Hum Removal"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        let chain: Vec<Glide> = self.chain(rate).map(Glide::new).collect();
        (self.active, self.used) = (chain.len(), chain.len());
        self.notches = vec![chain; channels];
    }

    fn preroll(&self, rate: u32) -> u64 {
        self.chain(rate).map(|n| settle(n.radius())).max().unwrap_or(0)
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        for (c, chain) in self.notches.iter_mut().enumerate().take(block.channels()) {
            let chain = &mut chain[..self.active];
            for v in block.channel_mut(c) {
                *v = chain.iter_mut().fold(*v, |x, notch| notch.process(x));
            }
        }
        self.drop_settled();
    }
}

impl Live for HumRemoval {
    fn prepare_live(&mut self, rate: u32, channels: usize, _max_block: usize) {
        self.notches = vec![vec![Glide::new(Biquad::identity()); MAX_HARMONICS]; channels];
        self.active = 0;
        self.tune(rate, 0);
    }

    fn retune(&mut self, settings: &EffectSettings, rate: u32) {
        let from = settings.hum();
        (self.mains, self.harmonics, self.q) = (from.mains, from.harmonics, from.q);
        self.tune(rate, glide_frames(rate));
    }

    fn clear(&mut self) {
        self.notches.iter_mut().flatten().for_each(Glide::reset);
        self.active = self.used;
    }
}

#[cfg(test)]
#[path = "repair_tests.rs"]
mod tests;
