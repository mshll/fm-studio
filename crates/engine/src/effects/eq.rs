use super::{Biquad, Effect, Live, Planar, settle};
use crate::{EffectSettings, db_to_gain};
use std::f32::consts::FRAC_1_SQRT_2;

pub const MAX_SLOPE: f32 = 60.0;
pub const FIRST_ORDER: f32 = 1.0;
pub const SECOND_ORDER: f32 = 2.0;
const GENTLE_DB: f32 = 6.0;
const MAX_SECTIONS: usize = 5;
const BANDS: usize = 9;
const SECTIONS: usize = 2 * MAX_SECTIONS + BANDS - 2;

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

#[derive(Debug, Clone, Copy, Default)]
struct Lane {
    at: usize,
    used: usize,
    level: usize,
}

#[derive(Debug, Clone)]
pub struct Eq {
    pub bands: [EqBand; BANDS],
    pub gain_db: f32,
    chains: Vec<Vec<Biquad>>,
    lanes: [Lane; BANDS],
    fade: usize,
}

impl Default for Eq {
    fn default() -> Eq {
        let band = |kind, freq, q, enabled| EqBand { kind, freq, gain_db: 0.0, q, slope: 24.0, enabled };
        let peak = |freq| band(BandKind::Peak, freq, 2.0, true);
        Eq {
            bands: [
                band(BandKind::HighPass, 40.0, 0.707, false),
                band(BandKind::LowShelf, 40.0, 0.5, true),
                peak(50.0),
                peak(200.0),
                peak(800.0),
                peak(3_200.0),
                peak(12_800.0),
                band(BandKind::HighShelf, 18_000.0, 0.5, true),
                band(BandKind::LowPass, 18_000.0, 0.707, false),
            ],
            gain_db: 0.0,
            chains: Vec::new(),
            lanes: [Lane::default(); BANDS],
            fade: 1,
        }
    }
}

impl BandKind {
    pub fn is_pass(self) -> bool {
        matches!(self, BandKind::HighPass | BandKind::LowPass)
    }

    pub fn is_shelf(self) -> bool {
        matches!(self, BandKind::LowShelf | BandKind::HighShelf)
    }
}

fn steep_edges(gain_db: f32) -> Option<(f32, f32)> {
    let g = gain_db.abs();
    (g > GENTLE_DB).then(|| (10f32.powf(g / 40.0), 10f32.powf((g - 3.0) / 10.0)))
}

pub(crate) fn peak_q(q: f32, gain_db: f32) -> f32 {
    steep_edges(gain_db).map_or(q, |(a, l2)| {
        let g = a * a;
        q * ((g - l2 / g) / (l2 - 1.0)).sqrt()
    })
}

pub(crate) fn shelf(freq: f32, gain_db: f32, second_order: bool, kind: BandKind) -> (f32, f32) {
    let a = 10f32.powf(gain_db.abs() / 40.0);
    let (q, shift) = if second_order {
        (FRAC_1_SQRT_2, steep_edges(gain_db).map_or(1.0, |(a, l2)| ((a.powi(4) - l2) / (a * a * (l2 - 1.0))).sqrt().sqrt().recip()))
    } else {
        (a.sqrt() / (a + 1.0), steep_edges(gain_db).map_or(1.0, |(a, l2)| a * ((l2 - 1.0) / (a.powi(4) - l2)).sqrt()))
    };
    let freq = if kind == BandKind::LowShelf { freq * shift } else { freq / shift };
    (freq, q)
}

impl EqBand {
    pub(crate) fn with_audition(self, freq: f32, level: f32, shape: f32, enabled: bool) -> EqBand {
        let band = EqBand { freq, enabled, ..self };
        match self.kind {
            BandKind::HighPass | BandKind::LowPass => EqBand { slope: level, q: shape, ..band },
            BandKind::Peak => EqBand { gain_db: level, q: peak_q(shape, level), ..band },
            BandKind::LowShelf | BandKind::HighShelf => {
                let (freq, q) = shelf(freq, level, shape > (FIRST_ORDER + SECOND_ORDER) / 2.0, self.kind);
                EqBand { freq, gain_db: level, q, ..band }
            }
        }
    }

    fn sections(&self) -> usize {
        match self.kind {
            BandKind::HighPass | BandKind::LowPass => MAX_SECTIONS,
            _ => 1,
        }
    }

    fn tune(&self, rate: u32, out: &mut [Biquad]) -> usize {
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
            order.div_ceil(2)
        };
        let design = match self.kind {
            BandKind::HighPass => return pass(out, Biquad::high_pass, Biquad::high_pass_1),
            BandKind::LowPass => return pass(out, Biquad::low_pass, Biquad::low_pass_1),
            _ if self.gain_db == 0.0 => Biquad::identity(),
            BandKind::LowShelf => Biquad::low_shelf(rate, freq, q, self.gain_db),
            BandKind::Peak => Biquad::peaking(rate, freq, q, self.gain_db),
            BandKind::HighShelf => Biquad::high_shelf(rate, freq, q, self.gain_db),
        };
        out[0].retune(&design);
        1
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
        let mut filters = [Biquad::identity(); MAX_SECTIONS];
        let mut longest = 0;
        for band in self.bands.iter().filter(|b| b.enabled) {
            let used = band.tune(rate, &mut filters);
            longest = filters[..used].iter().map(|f| settle(f.radius())).fold(longest, u64::max);
        }
        longest
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let fade = self.fade;
        let mut steady = [0; SECTIONS];
        let mut count = 0;
        for (_, lane) in self.bands.iter().zip(&self.lanes).filter(|(b, l)| b.enabled && l.level == fade) {
            for i in lane.at..lane.at + lane.used {
                steady[count] = i;
                count += 1;
            }
        }
        let steady = &steady[..count];
        for (c, chain) in self.chains.iter_mut().enumerate().take(block.channels()) {
            for v in block.channel_mut(c) {
                *v = steady.iter().fold(*v, |x, &i| chain[i].process(x));
            }
        }
        for (band, lane) in self.bands.iter().zip(&mut self.lanes) {
            let target = if band.enabled { fade } else { 0 };
            if lane.level == target {
                continue;
            }
            let sections = lane.at..lane.at + lane.used;
            let mut level = lane.level;
            for (c, chain) in self.chains.iter_mut().enumerate().take(block.channels()) {
                let chain = &mut chain[sections.clone()];
                level = lane.level;
                for v in block.channel_mut(c) {
                    level = if level < target { level + 1 } else { level.saturating_sub(1).max(target) };
                    let y = chain.iter_mut().fold(*v, |x, f| f.process(x));
                    *v = match level {
                        0 => *v,
                        l if l == fade => y,
                        l => *v + (y - *v) * (l as f32 / fade as f32),
                    };
                }
            }
            lane.level = level;
            if level == 0 {
                self.chains.iter_mut().flat_map(|c| &mut c[sections.clone()]).for_each(Biquad::reset);
            }
        }
        let gain = db_to_gain(self.gain_db);
        if gain != 1.0 {
            for c in 0..block.channels() {
                block.channel_mut(c).iter_mut().for_each(|v| *v *= gain);
            }
        }
    }
}

impl Live for Eq {
    fn prepare_live(&mut self, rate: u32, channels: usize, _max_block: usize) {
        let mut at = 0;
        for (band, lane) in self.bands.iter().zip(&mut self.lanes) {
            *lane = Lane { at, used: 0, level: 0 };
            at += band.sections();
        }
        self.chains = vec![vec![Biquad::identity(); at]; channels];
        self.fade = (rate / 100).max(1) as usize;
        self.tune(rate);
        self.settle();
    }

    fn retune(&mut self, settings: &EffectSettings, rate: u32) {
        let eq = settings.eq();
        (self.bands, self.gain_db) = (eq.bands, eq.gain_db);
        self.tune(rate);
    }

    fn clear(&mut self) {
        self.chains.iter_mut().flatten().for_each(Biquad::reset);
        self.settle();
    }
}

impl Eq {
    pub fn response_db(&self, rate: u32, freqs: &[f32]) -> Vec<f32> {
        let mut db = vec![self.gain_db; freqs.len()];
        let mut filters = [Biquad::identity(); MAX_SECTIONS];
        for band in self.bands.iter().filter(|b| b.enabled) {
            let used = band.tune(rate, &mut filters);
            for (d, freq) in db.iter_mut().zip(freqs) {
                let gain: f64 = filters[..used].iter().map(|f| f.gain_at(rate, *freq)).product();
                *d += (20.0 * gain.max(1e-12).log10()) as f32;
            }
        }
        db
    }

    fn settle(&mut self) {
        let fade = self.fade;
        for (band, lane) in self.bands.iter().zip(&mut self.lanes) {
            lane.level = if band.enabled { fade } else { 0 };
        }
    }

    fn tune(&mut self, rate: u32) {
        for (band, lane) in self.bands.iter().zip(&mut self.lanes).filter(|(b, _)| b.enabled) {
            let sections = lane.at..lane.at + band.sections();
            let mut used = lane.used;
            for chain in &mut self.chains {
                let chain = &mut chain[sections.clone()];
                used = band.tune(rate, chain);
                let fresh = if lane.level == 0 { 0 } else { lane.used };
                chain[fresh.min(used)..used].iter_mut().for_each(Biquad::reset);
            }
            lane.used = used;
        }
    }
}

#[cfg(test)]
#[path = "eq_tests.rs"]
mod tests;
