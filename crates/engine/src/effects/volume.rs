use super::{Effect, Live, Planar, target};
use crate::chain::cancelled;
use crate::mix::Mixdown;
use crate::{EffectSettings, Session, Span, db_to_gain, gain_to_db};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

const BLOCK: usize = 4096;

#[derive(Debug, Clone, Default)]
pub struct Amplify {
    pub gains_db: [f32; 2],
}

impl Amplify {
    pub fn by(gain_db: f32) -> Amplify {
        Amplify { gains_db: [gain_db; 2] }
    }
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
        let gains = self.gains_db.map(db_to_gain);
        for c in 0..block.channels() {
            let gain = gains[c.min(1)];
            for v in block.channel_mut(c) {
                *v *= gain;
            }
        }
    }
}

impl Live for Amplify {
    fn retune(&mut self, settings: &EffectSettings, _rate: u32) {
        self.gains_db = settings.amplify().gains_db;
    }

    fn clear(&mut self) {}
}

pub fn normalize(session: &Session, span: Span, to: NormalizeTarget) -> Option<Amplify> {
    normalize_cancellable(session, span, to, &AtomicBool::new(false)).ok().flatten()
}

pub(crate) fn normalize_cancellable(
    session: &Session,
    span: Span,
    to: NormalizeTarget,
    cancel: &AtomicBool,
) -> io::Result<Option<Amplify>> {
    let change = match to {
        NormalizeTarget::Peak(db) => f64::from(db) - f64::from(peak(session, span, cancel)?),
        NormalizeTarget::Loudness(lufs) => f64::from(lufs) - super::loudness::measure(session, span, cancel)?,
    };
    Ok(change.is_finite().then_some(Amplify::by(change as f32)))
}

pub fn peak_db(session: &Session, span: Span) -> f32 {
    peak(session, span, &AtomicBool::new(false)).unwrap_or(f32::NEG_INFINITY)
}

fn peak(session: &Session, span: Span, cancel: &AtomicBool) -> io::Result<f32> {
    let mut peak = 0f32;
    blocks(session, span, cancel, |block| peak = block.iter().fold(peak, |p, v| p.max(v.abs())))?;
    Ok(gain_to_db(peak))
}

pub(super) fn blocks(session: &Session, span: Span, cancel: &AtomicBool, mut f: impl FnMut(&[f32])) -> io::Result<()> {
    let span = target(session, span);
    let channels = session.channels.max(1);
    let mix = Mixdown::new(session);
    let mut buf = vec![0.0; BLOCK * channels];
    let mut pos = span.start;
    while pos < span.end {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let n = (span.end - pos).min(BLOCK as u64) as usize;
        let block = &mut buf[..n * channels];
        mix.render_all(pos, block, channels);
        f(block);
        pos += n as u64;
    }
    Ok(())
}

#[cfg(test)]
#[path = "volume_tests.rs"]
mod tests;
