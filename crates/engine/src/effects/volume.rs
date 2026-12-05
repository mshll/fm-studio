use super::{Effect, Planar};
use crate::{Session, Span};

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

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {
        todo!()
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {
        todo!()
    }
}

pub fn normalize(_session: &Session, _span: Span, _target: NormalizeTarget) -> Amplify {
    todo!()
}

pub fn peak_db(_session: &Session, _span: Span) -> f32 {
    todo!()
}
