use super::{Effect, Planar};
use crate::{Session, Span};
use std::sync::Arc;

#[derive(Debug, Clone, Default)]
pub struct NoisePrint {
    rate: u32,
}

impl NoisePrint {
    pub fn capture(_session: &Session, _span: Span) -> Option<NoisePrint> {
        todo!()
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }
}

#[derive(Debug, Clone)]
pub struct NoiseReduction {
    pub print: Arc<NoisePrint>,
    pub reduction_db: f32,
    pub sensitivity: f32,
}

impl Default for NoiseReduction {
    fn default() -> NoiseReduction {
        NoiseReduction { print: Arc::new(NoisePrint::default()), reduction_db: 12.0, sensitivity: 0.5 }
    }
}

impl Effect for NoiseReduction {
    fn name(&self) -> &str {
        "Noise Reduction"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {
        todo!()
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {
        todo!()
    }
}
