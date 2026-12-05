use super::{Effect, Planar};
use crate::FadeShape;

#[derive(Debug, Clone, Default)]
pub struct FadeIn {
    pub shape: FadeShape,
}

#[derive(Debug, Clone, Default)]
pub struct FadeOut {
    pub shape: FadeShape,
}

impl Effect for FadeIn {
    fn name(&self) -> &str {
        "Fade In"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {
        todo!()
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {
        todo!()
    }
}

impl Effect for FadeOut {
    fn name(&self) -> &str {
        "Fade Out"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {
        todo!()
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {
        todo!()
    }
}
