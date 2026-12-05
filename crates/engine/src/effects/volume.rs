use super::{Effect, Planar, target};
use crate::{Session, Span, db_to_gain, gain_to_db, render_all};

const BLOCK: usize = 4096;

#[derive(Debug, Clone, Default)]
pub struct Amplify {
    pub gain_db: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NormalizeTarget {
    Peak(f32),
    Loudness(f32),
}

impl Effect for Amplify {
    fn name(&self) -> &str {
        "Amplify"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {}

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let gain = db_to_gain(self.gain_db);
        for c in 0..block.channels() {
            for v in block.channel_mut(c) {
                *v *= gain;
            }
        }
    }
}

pub fn normalize(session: &Session, span: Span, to: NormalizeTarget) -> Amplify {
    let change = match to {
        NormalizeTarget::Peak(db) => f64::from(db) - f64::from(peak_db(session, span)),
        NormalizeTarget::Loudness(lufs) => f64::from(lufs) - super::loudness(session, span),
    };
    Amplify { gain_db: if change.is_finite() { change as f32 } else { 0.0 } }
}

pub fn peak_db(session: &Session, span: Span) -> f32 {
    let mut peak = 0f32;
    blocks(session, span, |block| peak = block.iter().fold(peak, |p, v| p.max(v.abs())));
    gain_to_db(peak)
}

pub(super) fn blocks(session: &Session, span: Span, mut f: impl FnMut(&[f32])) {
    let span = target(session, span);
    let channels = session.channels.max(1);
    let mut buf = vec![0.0; BLOCK * channels];
    let mut pos = span.start;
    while pos < span.end {
        let n = (span.end - pos).min(BLOCK as u64) as usize;
        let block = &mut buf[..n * channels];
        render_all(session, pos, block, channels);
        f(block);
        pos += n as u64;
    }
}

#[cfg(test)]
#[path = "volume_tests.rs"]
mod tests;
