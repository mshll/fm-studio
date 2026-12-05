use super::{Effect, Planar};
use crate::{DEFAULT_CEILING_DBTP, Session, Span};

#[derive(Debug, Clone)]
pub struct TruePeakLimiter {
    pub ceiling_dbtp: f32,
}

impl Default for TruePeakLimiter {
    fn default() -> TruePeakLimiter {
        TruePeakLimiter { ceiling_dbtp: DEFAULT_CEILING_DBTP }
    }
}

impl Effect for TruePeakLimiter {
    fn name(&self) -> &str {
        "True Peak Limiter"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {
        unimplemented!()
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {
        unimplemented!()
    }
}

pub fn true_peak_db(_session: &Session, _span: Span) -> f32 {
    unimplemented!()
}
