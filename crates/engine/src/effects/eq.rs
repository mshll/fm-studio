use super::{Effect, Planar};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandKind {
    LowShelf,
    Peak,
    HighShelf,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqBand {
    pub kind: BandKind,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct Eq {
    pub bands: [EqBand; 5],
}

impl Default for Eq {
    fn default() -> Eq {
        let band = |kind, freq, q| EqBand { kind, freq, gain_db: 0.0, q, enabled: true };
        Eq {
            bands: [
                band(BandKind::LowShelf, 100.0, 0.707),
                band(BandKind::Peak, 250.0, 1.0),
                band(BandKind::Peak, 1_000.0, 1.0),
                band(BandKind::Peak, 4_000.0, 1.0),
                band(BandKind::HighShelf, 8_000.0, 0.707),
            ],
        }
    }
}

impl Effect for Eq {
    fn name(&self) -> &str {
        "Parametric EQ"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {
        todo!()
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {
        todo!()
    }
}
