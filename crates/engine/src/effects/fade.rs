use super::{Effect, Planar};
use crate::{FadeShape, fade_in_gain, fade_out_gain};

#[derive(Debug, Clone, Default)]
pub struct FadeIn {
    pub shape: FadeShape,
    len: u64,
}

#[derive(Debug, Clone, Default)]
pub struct FadeOut {
    pub shape: FadeShape,
    len: u64,
}

impl FadeIn {
    pub fn new(shape: FadeShape) -> FadeIn {
        FadeIn { shape, len: 0 }
    }
}

impl FadeOut {
    pub fn new(shape: FadeShape) -> FadeOut {
        FadeOut { shape, len: 0 }
    }
}

fn shape_block(block: &mut Planar, pos: u64, gain: impl Fn(u64) -> f32) {
    for c in 0..block.channels() {
        for (i, v) in block.channel_mut(c).iter_mut().enumerate() {
            *v *= gain(pos + i as u64);
        }
    }
}

impl Effect for FadeIn {
    fn name(&self) -> &str {
        "Fade In"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, len: u64, _max_block: usize) {
        self.len = len;
    }

    fn process(&mut self, pos: u64, block: &mut Planar) {
        let (shape, len) = (self.shape, self.len);
        shape_block(block, pos, |i| fade_in_gain(shape, i, len));
    }
}

impl Effect for FadeOut {
    fn name(&self) -> &str {
        "Fade Out"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, len: u64, _max_block: usize) {
        self.len = len;
    }

    fn process(&mut self, pos: u64, block: &mut Planar) {
        let (shape, len) = (self.shape, self.len);
        shape_block(block, pos, |i| fade_out_gain(shape, i, len));
    }
}

#[cfg(test)]
#[path = "fade_tests.rs"]
mod tests;
