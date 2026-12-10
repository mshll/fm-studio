use fm_studio_engine::{BandKind, EffectSettings, Eq};

pub const MIN_HZ: f32 = 20.0;
pub const RANGES: [f32; 2] = [30.0, 96.0];
pub const HIT_RADIUS: f32 = 9.0;
const Q_PER_POINT: f32 = 1.0 / 40.0;
const Q_PER_NOTCH: f32 = 0.25;
const FINE: f32 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axes {
    pub w: f32,
    pub h: f32,
    pub nyquist: f32,
    pub range_db: f32,
}

impl Axes {
    pub fn x(&self, hz: f32) -> f32 {
        let frac = (hz.max(MIN_HZ) / MIN_HZ).ln() / (self.nyquist / MIN_HZ).ln();
        frac.clamp(0.0, 1.0) * self.w
    }

    pub fn hz(&self, x: f32) -> f32 {
        MIN_HZ * (self.nyquist / MIN_HZ).powf((x / self.w).clamp(0.0, 1.0))
    }

    pub fn y(&self, db: f32) -> f32 {
        (0.5 - db / self.range_db).clamp(0.0, 1.0) * self.h
    }

    pub fn db(&self, y: f32) -> f32 {
        (0.5 - y / self.h) * self.range_db
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Handle {
    pub band: usize,
    pub x: f32,
    pub y: f32,
}

pub fn freq(b: usize) -> usize {
    b * 3
}

pub fn gain(b: usize) -> usize {
    b * 3 + 1
}

pub fn q(b: usize) -> usize {
    b * 3 + 2
}

pub fn handles(values: &EffectSettings, rate: u32, axes: &Axes) -> Vec<Handle> {
    let eq = values.eq();
    let shown: Vec<usize> = (0..eq.bands.len()).filter(|b| eq.bands[*b].enabled).collect();
    let freqs: Vec<f32> = shown.iter().map(|b| values.value(freq(*b))).collect();
    let response = eq.response_db(rate, &freqs);
    shown
        .iter()
        .zip(&freqs)
        .zip(response)
        .map(|((&band, hz), drawn)| {
            let db = if eq.bands[band].kind.is_pass() { drawn } else { values.value(gain(band)) };
            Handle { band, x: axes.x(*hz), y: axes.y(db) }
        })
        .collect()
}

pub fn hit(handles: &[Handle], x: f32, y: f32) -> Option<usize> {
    handles
        .iter()
        .map(|h| (h.band, (h.x - x).hypot(h.y - y)))
        .filter(|(_, d)| *d <= HIT_RADIUS)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(band, _)| band)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grab {
    pub band: usize,
    pub x: f32,
    pub y: f32,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moved {
    pub freq: f32,
    pub gain_db: Option<f32>,
    pub q: Option<f32>,
}

pub fn drag(grab: &Grab, kind: BandKind, axes: &Axes, (dx, dy): (f32, f32), fine: bool, q_mode: bool) -> Moved {
    let k = if fine { FINE } else { 1.0 };
    if q_mode {
        let q = grab.q * 2f32.powf(-dy * k * Q_PER_POINT);
        return Moved { freq: grab.freq, gain_db: None, q: (kind == BandKind::Peak).then_some(q) };
    }
    let freq = axes.hz(grab.x + dx * k);
    let gain_db = (!kind.is_pass()).then(|| axes.db(grab.y + dy * k));
    Moved { freq, gain_db, q: None }
}

pub fn wheel_q(q: f32, notches: f32) -> f32 {
    q * 2f32.powf(notches * Q_PER_NOTCH)
}

pub fn curve(eq: &Eq, rate: u32, axes: &Axes, points: usize) -> Vec<[f32; 2]> {
    let xs: Vec<f32> = (0..points).map(|i| i as f32 / (points.max(2) - 1) as f32 * axes.w).collect();
    let freqs: Vec<f32> = xs.iter().map(|x| axes.hz(*x)).collect();
    xs.iter().zip(eq.response_db(rate, &freqs)).map(|(x, db)| [*x, axes.y(db)]).collect()
}

pub fn freq_grid(nyquist: f32) -> Vec<(f32, bool)> {
    (1..=5)
        .flat_map(|e| (1..10).map(move |m| (m as f32 * 10f32.powi(e), m == 1)))
        .filter(|(hz, _)| *hz >= MIN_HZ && *hz <= nyquist)
        .collect()
}

pub fn hz_label(hz: f32) -> String {
    if hz >= 1_000.0 { format!("{}k", hz / 1_000.0) } else { format!("{hz}") }
}

pub fn db_grid(range_db: f32) -> Vec<f32> {
    let every = if range_db <= 30.0 { 5.0 } else { 12.0 };
    let half = (range_db / 2.0 / every).floor() as i32;
    (-half..=half).map(|k| k as f32 * every).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Graph {
    pub range: usize,
    pub grab: Option<Grab>,
}

impl Graph {
    pub fn range_db(&self) -> f32 {
        RANGES[self.range.min(RANGES.len() - 1)]
    }
}

#[cfg(test)]
#[path = "eq_graph_tests.rs"]
mod tests;
