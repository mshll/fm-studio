use super::{Effect, Live, Planar};
use crate::EffectSettings;

pub const DEREVERB_AMOUNT: (f32, f32) = (0.0, 100.0);
pub const DEREVERB_GAIN_DB: (f32, f32) = (-24.0, 24.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeReverbFocus {
    #[default]
    None,
    Low,
    Mid,
    InverseMid,
    High,
}

impl DeReverbFocus {
    pub const ALL: [DeReverbFocus; 5] =
        [DeReverbFocus::None, DeReverbFocus::Low, DeReverbFocus::Mid, DeReverbFocus::InverseMid, DeReverbFocus::High];

    pub fn name(self) -> &'static str {
        match self {
            DeReverbFocus::None => "None",
            DeReverbFocus::Low => "Low",
            DeReverbFocus::Mid => "Mid",
            DeReverbFocus::InverseMid => "Inverse Mid",
            DeReverbFocus::High => "High",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DeReverb {
    pub amount: f32,
    pub focus: DeReverbFocus,
    pub gain_db: f32,
    pub auto_gain: bool,
}

impl Default for DeReverb {
    fn default() -> DeReverb {
        DeReverb { amount: 50.0, focus: DeReverbFocus::None, gain_db: 0.0, auto_gain: false }
    }
}

pub(crate) fn dereverb_latency(_rate: u32) -> u64 {
    0
}

impl Effect for DeReverb {
    fn name(&self) -> &str {
        "DeReverb"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {}

    fn latency(&self) -> u64 {
        0
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {}
}

impl Live for DeReverb {
    fn retune(&mut self, settings: &EffectSettings, _rate: u32) {
        let from = settings.dereverb();
        (self.amount, self.focus, self.gain_db, self.auto_gain) = (from.amount, from.focus, from.gain_db, from.auto_gain);
    }

    fn clear(&mut self) {}
}
