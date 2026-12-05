use super::{Biquad, Effect, Live, Planar, settle};
use crate::EffectSettings;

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
    chains: Vec<Vec<Biquad>>,
}

impl Default for Eq {
    fn default() -> Eq {
        let band = |kind, freq, q| EqBand {
            kind,
            freq,
            gain_db: 0.0,
            q,
            enabled: true,
        };
        Eq {
            bands: [
                band(BandKind::LowShelf, 100.0, 0.707),
                band(BandKind::Peak, 250.0, 1.0),
                band(BandKind::Peak, 1_000.0, 1.0),
                band(BandKind::Peak, 4_000.0, 1.0),
                band(BandKind::HighShelf, 8_000.0, 0.707),
            ],
            chains: Vec::new(),
        }
    }
}

impl EqBand {
    fn filter(&self, rate: u32) -> Option<Biquad> {
        if !self.enabled || self.gain_db == 0.0 {
            return None;
        }
        let freq = self.freq.min(rate as f32 * 0.4995).max(1.0);
        let q = self.q.max(0.01);
        Some(match self.kind {
            BandKind::LowShelf => Biquad::low_shelf(rate, freq, q, self.gain_db),
            BandKind::Peak => Biquad::peaking(rate, freq, q, self.gain_db),
            BandKind::HighShelf => Biquad::high_shelf(rate, freq, q, self.gain_db),
        })
    }
}

impl Effect for Eq {
    fn name(&self) -> &str {
        "Parametric EQ"
    }

    fn prepare(&mut self, rate: u32, channels: usize, _len: u64, _max_block: usize) {
        let chain: Vec<Biquad> = self.bands.iter().filter_map(|b| b.filter(rate)).collect();
        self.chains = vec![chain; channels];
    }

    fn preroll(&self, rate: u32) -> u64 {
        self.bands.iter().filter_map(|b| b.filter(rate)).map(|f| settle(f.radius())).max().unwrap_or(0)
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        for (c, chain) in self.chains.iter_mut().enumerate().take(block.channels()) {
            for v in block.channel_mut(c) {
                *v = chain.iter_mut().fold(*v, |x, f| f.process(x));
            }
        }
    }
}

impl Live for Eq {
    fn prepare_live(&mut self, rate: u32, channels: usize, _max_block: usize) {
        self.chains = vec![vec![Biquad::identity(); self.bands.len()]; channels];
        self.tune(rate);
    }

    fn retune(&mut self, settings: &EffectSettings, rate: u32) {
        self.bands = settings.eq().bands;
        self.tune(rate);
    }

    fn clear(&mut self) {
        self.chains.iter_mut().flatten().for_each(Biquad::reset);
    }
}

impl Eq {
    fn tune(&mut self, rate: u32) {
        for chain in &mut self.chains {
            for (filter, band) in chain.iter_mut().zip(&self.bands) {
                filter.retune(&band.filter(rate).unwrap_or_else(Biquad::identity));
            }
        }
    }
}

#[cfg(test)]
#[path = "eq_tests.rs"]
mod tests;
