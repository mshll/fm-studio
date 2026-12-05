use super::{Effect, Planar};

#[derive(Debug, Clone)]
pub struct Compressor {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
}

impl Default for Compressor {
    fn default() -> Compressor {
        Compressor { threshold_db: -20.0, ratio: 4.0, attack_ms: 10.0, release_ms: 100.0, makeup_db: 0.0 }
    }
}

#[derive(Debug, Clone)]
pub struct Limiter {
    pub ceiling_db: f32,
    pub input_gain_db: f32,
    pub lookahead_ms: f32,
    pub release_ms: f32,
}

impl Default for Limiter {
    fn default() -> Limiter {
        Limiter { ceiling_db: -1.0, input_gain_db: 0.0, lookahead_ms: 5.0, release_ms: 50.0 }
    }
}

impl Effect for Compressor {
    fn name(&self) -> &str {
        "Compressor"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {
        todo!()
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {
        todo!()
    }
}

impl Effect for Limiter {
    fn name(&self) -> &str {
        "Hard Limiter"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {
        todo!()
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {
        todo!()
    }
}
