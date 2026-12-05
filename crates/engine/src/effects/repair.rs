use super::{Effect, Planar};
use crate::{Session, Span};

#[derive(Debug, Clone, Default)]
pub struct DcRemove {
    pub offsets: Vec<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mains {
    Hz50,
    Hz60,
}

#[derive(Debug, Clone)]
pub struct HumRemoval {
    pub mains: Mains,
    pub harmonics: usize,
    pub q: f32,
}

impl Default for HumRemoval {
    fn default() -> HumRemoval {
        HumRemoval { mains: Mains::Hz50, harmonics: 5, q: 30.0 }
    }
}

pub fn dc_offset(_session: &Session, _span: Span) -> DcRemove {
    todo!()
}

impl Effect for DcRemove {
    fn name(&self) -> &str {
        "DC Offset Removal"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {
        todo!()
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {
        todo!()
    }
}

impl Effect for HumRemoval {
    fn name(&self) -> &str {
        "Hum Removal"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {
        todo!()
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {
        todo!()
    }
}
