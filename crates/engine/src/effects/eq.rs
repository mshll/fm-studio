use super::{Biquad, Effect, Live, Planar, settle};
use crate::{EffectSettings, db_to_gain};

pub const MAX_SLOPE: f32 = 60.0;
const MAX_SECTIONS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandKind {
    HighPass,
    LowShelf,
    Peak,
    HighShelf,
    LowPass,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqBand {
    pub kind: BandKind,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
    pub slope: f32,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct Eq {
    pub bands: [EqBand; 9],
    pub gain_db: f32,
    chains: Vec<Vec<Biquad>>,
}

impl Default for Eq {
    fn default() -> Eq {
        let band = |kind, freq, q, enabled| EqBand { kind, freq, gain_db: 0.0, q, slope: 24.0, enabled };
        let peak = |freq| band(BandKind::Peak, freq, 2.0, true);
        Eq {
            bands: [
                band(BandKind::HighPass, 40.0, 0.707, false),
                band(BandKind::LowShelf, 40.0, 0.707, true),
                peak(50.0),
                peak(200.0),
                peak(800.0),
                peak(3_200.0),
                peak(12_800.0),
                band(BandKind::HighShelf, 18_000.0, 0.707, true),
                band(BandKind::LowPass, 18_000.0, 0.707, false),
            ],
            gain_db: 0.0,
            chains: Vec::new(),
        }
    }
}

impl BandKind {
    pub fn is_pass(self) -> bool {
        matches!(self, BandKind::HighPass | BandKind::LowPass)
    }
}

impl EqBand {
    fn sections(&self) -> usize {
        match self.kind {
            BandKind::HighPass | BandKind::LowPass => MAX_SECTIONS,
            _ => 1,
        }
    }

    fn tune(&self, rate: u32, out: &mut [Biquad]) {
        out.iter_mut().for_each(|f| f.retune(&Biquad::identity()));
        if !self.enabled {
            return;
        }
        let freq = self.freq.min(rate as f32 * 0.4995).max(1.0);
        let q = self.q.max(0.01);
        let order = (self.slope.clamp(6.0, MAX_SLOPE) / 6.0).round() as usize;
        let pass = |out: &mut [Biquad], second: fn(u32, f32, f32) -> Biquad, first: fn(u32, f32) -> Biquad| {
            for (k, f) in out.iter_mut().take(order / 2).enumerate() {
                let angle = std::f32::consts::PI * (2 * k + 1 + order % 2) as f32 / (2 * order) as f32;
                f.retune(&second(rate, freq, 1.0 / (2.0 * angle.cos())));
            }
            if order % 2 == 1 {
                out[order / 2].retune(&first(rate, freq));
            }
        };
        match self.kind {
            BandKind::HighPass => pass(out, Biquad::high_pass, Biquad::high_pass_1),
            BandKind::LowPass => pass(out, Biquad::low_pass, Biquad::low_pass_1),
            _ if self.gain_db == 0.0 => {}
            BandKind::LowShelf => out[0].retune(&Biquad::low_shelf(rate, freq, q, self.gain_db)),
            BandKind::Peak => out[0].retune(&Biquad::peaking(rate, freq, q, self.gain_db)),
            BandKind::HighShelf => out[0].retune(&Biquad::high_shelf(rate, freq, q, self.gain_db)),
        }
    }
}

impl Effect for Eq {
    fn name(&self) -> &str {
        "Parametric EQ"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.prepare_live(rate, channels, 0);
    }

    fn preroll(&self, rate: u32) -> u64 {
        let mut filters = self.filters();
        self.tune_into(rate, &mut filters);
        filters.iter().map(|f| settle(f.radius())).max().unwrap_or(0)
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let gain = db_to_gain(self.gain_db);
        for (c, chain) in self.chains.iter_mut().enumerate().take(block.channels()) {
            for v in block.channel_mut(c) {
                *v = chain.iter_mut().fold(*v, |x, f| f.process(x)) * gain;
            }
        }
    }
}

impl Live for Eq {
    fn prepare_live(&mut self, rate: u32, channels: usize, _max_block: usize) {
        self.chains = vec![self.filters(); channels];
        self.tune(rate);
    }

    fn retune(&mut self, settings: &EffectSettings, rate: u32) {
        let eq = settings.eq();
        (self.bands, self.gain_db) = (eq.bands, eq.gain_db);
        self.tune(rate);
    }

    fn clear(&mut self) {
        self.chains.iter_mut().flatten().for_each(Biquad::reset);
    }
}

impl Eq {
    fn filters(&self) -> Vec<Biquad> {
        vec![Biquad::identity(); self.bands.iter().map(EqBand::sections).sum()]
    }

    fn tune_into(&self, rate: u32, filters: &mut [Biquad]) {
        let mut at = 0;
        for band in &self.bands {
            let n = band.sections();
            band.tune(rate, &mut filters[at..at + n]);
            at += n;
        }
    }

    fn tune(&mut self, rate: u32) {
        let mut chains = std::mem::take(&mut self.chains);
        for chain in &mut chains {
            self.tune_into(rate, chain);
        }
        self.chains = chains;
    }
}

#[cfg(test)]
#[path = "eq_tests.rs"]
mod tests;
