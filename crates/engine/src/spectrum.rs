use crate::Session;
use crate::mix::Mixdown;
use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use std::collections::{BTreeSet, HashMap};
use std::f32::consts::TAU;
use std::num::NonZero;
use std::sync::{Arc, Mutex, Weak};

pub const SPECTRUM_ROWS: usize = 512;
pub const FFT_SIZE: usize = 4096;
pub const MIN_HZ: f64 = 20.0;

const BINS: usize = FFT_SIZE / 2 + 1;
const MIN_LEVEL: u32 = 5;
const MAX_LEVEL: u32 = 40;
const TILE: u64 = 256;
const CHUNK: usize = 16;
const MAX_PICKS: u64 = 8;
const MAX_WINDOWS: u64 = 16;
const SILENCE_POWER: f32 = 1e-20;

fn log_span(rate: u32) -> f64 {
    (f64::from(rate) / 2.0 / MIN_HZ).ln()
}

pub fn row_of_hz(hz: f64, rate: u32) -> f64 {
    (hz / MIN_HZ).ln() / log_span(rate) * (SPECTRUM_ROWS - 1) as f64
}

pub fn hz_of_row(row: f64, rate: u32) -> f64 {
    MIN_HZ * (row / (SPECTRUM_ROWS - 1) as f64 * log_span(rate)).exp()
}

pub fn level_byte(db: f32) -> u8 {
    (2.0 * db + 255.0).round().clamp(0.0, 255.0) as u8
}

pub fn byte_db(byte: u8) -> f32 {
    f32::from(byte) / 2.0 - 127.5
}

pub struct Analyzer {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    power_scale: f32,
    time: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    db: Vec<f32>,
}

impl Analyzer {
    pub fn new() -> Analyzer {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE);
        let window: Vec<f32> = (0..FFT_SIZE).map(|i| 0.5 - 0.5 * (TAU * i as f32 / FFT_SIZE as f32).cos()).collect();
        let gain = 2.0 / window.iter().sum::<f32>();
        Analyzer {
            spectrum: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window,
            power_scale: gain * gain,
            time: vec![0.0; FFT_SIZE],
            db: vec![0.0; BINS],
        }
    }

    pub fn bins_db(&mut self, frame: &[f32]) -> &[f32] {
        for (i, (t, w)) in self.time.iter_mut().zip(&self.window).enumerate() {
            *t = frame.get(i).map_or(0.0, |x| x * w);
        }
        if let Err(e) = self.fft.process_with_scratch(&mut self.time, &mut self.spectrum, &mut self.scratch) {
            log::error!("spectrum fft: {e}");
            self.spectrum.fill(Complex::default());
        }
        for (d, x) in self.db.iter_mut().zip(&self.spectrum) {
            *d = 10.0 * (x.norm_sqr() * self.power_scale + SILENCE_POWER).log10();
        }
        &self.db
    }
}

impl Default for Analyzer {
    fn default() -> Analyzer {
        Analyzer::new()
    }
}

pub struct Columns {
    pub channels: usize,
    pub n: usize,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy)]
enum Band {
    Bins(usize, usize),
    Between(usize, f32),
}

impl Band {
    fn level(self, db: &[f32]) -> f32 {
        match self {
            Band::Bins(lo, hi) => db[lo..hi].iter().copied().fold(f32::NEG_INFINITY, f32::max),
            Band::Between(i, t) => db[i] + (db[i + 1] - db[i]) * t,
        }
    }
}

fn bands(rate: u32) -> Vec<Band> {
    let bin_hz = f64::from(rate) / FFT_SIZE as f64;
    let first_bin = |row: f64| ((hz_of_row(row, rate) / bin_hz).ceil() as usize).min(BINS);
    (0..SPECTRUM_ROWS)
        .map(|r| {
            let r = r as f64;
            let (lo, hi) = (first_bin(r - 0.5), first_bin(r + 0.5));
            if lo < hi {
                return Band::Bins(lo, hi);
            }
            let f = (hz_of_row(r, rate) / bin_hz).min((BINS - 1) as f64);
            let i = (f.floor() as usize).min(BINS - 2);
            Band::Between(i, (f - i as f64) as f32)
        })
        .collect()
}

struct Worker {
    analyzer: Analyzer,
    interleaved: Vec<f32>,
    frame: Vec<f32>,
    peak: Vec<f32>,
}

impl Worker {
    fn new(channels: usize) -> Worker {
        Worker {
            analyzer: Analyzer::new(),
            interleaved: vec![0.0; FFT_SIZE * channels],
            frame: vec![0.0; FFT_SIZE],
            peak: vec![0.0; SPECTRUM_ROWS * channels],
        }
    }

    fn column(&mut self, mix: &Mixdown, bands: &[Band], hop: u64, j: u64, out: &mut [u8]) {
        let channels = mix.channels();
        let centres: Vec<u64> = if hop <= FFT_SIZE as u64 {
            vec![j * hop + hop / 2]
        } else {
            let windows = (2 * hop / FFT_SIZE as u64).min(MAX_WINDOWS);
            (0..windows).map(|m| j * hop + (2 * m + 1) * hop / (2 * windows)).collect()
        };
        self.peak.fill(f32::NEG_INFINITY);
        for centre in centres {
            let start = centre as i64 - (FFT_SIZE / 2) as i64;
            let skip = (start.min(0).unsigned_abs() as usize * channels).min(self.interleaved.len());
            self.interleaved[..skip].fill(0.0);
            mix.render_all(start.max(0) as u64, &mut self.interleaved[skip..], channels);
            for (c, peak) in self.peak.as_chunks_mut::<SPECTRUM_ROWS>().0.iter_mut().enumerate() {
                for (f, v) in self.frame.iter_mut().zip(self.interleaved.iter().skip(c).step_by(channels)) {
                    *f = *v;
                }
                let db = self.analyzer.bins_db(&self.frame);
                for (p, band) in peak.iter_mut().zip(bands) {
                    *p = p.max(band.level(db));
                }
            }
        }
        for (o, p) in out.iter_mut().zip(&self.peak) {
            *o = level_byte(*p);
        }
    }
}

struct Tile {
    data: Vec<u8>,
    used: u64,
}

pub struct Spectrogram {
    budget: usize,
    session: Weak<Session>,
    bands: Vec<Band>,
    tiles: HashMap<(u32, u64), Tile>,
    bytes: usize,
    tick: u64,
}

impl Spectrogram {
    pub fn new(budget_bytes: usize) -> Spectrogram {
        Spectrogram { budget: budget_bytes, session: Weak::new(), bands: Vec::new(), tiles: HashMap::new(), bytes: 0, tick: 0 }
    }

    pub fn cache_bytes(&self) -> usize {
        self.bytes
    }

    pub fn columns(&mut self, session: &Arc<Session>, start: f64, frames_per_col: f64, n: usize) -> Columns {
        let channels = session.channels;
        let mut data = vec![0; channels * n * SPECTRUM_ROWS];
        let frames = session.frames();
        if channels == 0 || frames == 0 {
            return Columns { channels, n, data };
        }
        if !Weak::ptr_eq(&self.session, &Arc::downgrade(session)) {
            self.tiles.clear();
            self.bytes = 0;
            self.session = Arc::downgrade(session);
            self.bands = bands(session.rate);
        }
        let level = (frames_per_col.max(1.0).log2().floor() as u32).clamp(MIN_LEVEL, MAX_LEVEL);
        let hop = 1u64 << level;
        let total = frames.div_ceil(hop);
        let picks: Vec<Vec<u64>> = (0..n)
            .map(|i| {
                let a = start + i as f64 * frames_per_col;
                let b = a + frames_per_col;
                if b <= 0.0 || a >= frames as f64 {
                    return Vec::new();
                }
                let first = a.max(0.0) as u64 / hop;
                let end = ((b.min(frames as f64) / hop as f64).ceil() as u64).clamp(first + 1, total);
                let count = end - first;
                if count <= MAX_PICKS {
                    (first..end).collect()
                } else {
                    (0..MAX_PICKS).map(|m| first + (2 * m + 1) * count / (2 * MAX_PICKS)).collect()
                }
            })
            .collect();
        let needed: BTreeSet<u64> = picks.iter().flatten().map(|j| j / TILE).collect();
        self.tick += 1;
        self.fill(session, level, total, &needed);
        for t in &needed {
            if let Some(tile) = self.tiles.get_mut(&(level, *t)) {
                tile.used = self.tick;
            }
        }
        let stride = channels * SPECTRUM_ROWS;
        for (i, js) in picks.iter().enumerate() {
            for j in js {
                let Some(tile) = self.tiles.get(&(level, j / TILE)) else { continue };
                let col = &tile.data[(j % TILE) as usize * stride..][..stride];
                for (c, src) in col.as_chunks::<SPECTRUM_ROWS>().0.iter().enumerate() {
                    let dst = &mut data[(c * n + i) * SPECTRUM_ROWS..][..SPECTRUM_ROWS];
                    for (d, s) in dst.iter_mut().zip(src) {
                        *d = (*d).max(*s);
                    }
                }
            }
        }
        self.evict();
        Columns { channels, n, data }
    }

    fn fill(&mut self, session: &Session, level: u32, total: u64, needed: &BTreeSet<u64>) {
        let channels = session.channels;
        let stride = channels * SPECTRUM_ROWS;
        let mut missing: Vec<(u64, Vec<u8>)> =
            needed.iter().filter(|t| !self.tiles.contains_key(&(level, **t))).map(|t| (*t, vec![0; TILE as usize * stride])).collect();
        if missing.is_empty() {
            return;
        }
        let mut units: Vec<(u64, &mut [u8])> = Vec::new();
        for (t, data) in &mut missing {
            for (k, chunk) in data.chunks_mut(CHUNK * stride).enumerate() {
                let first = *t * TILE + (k * CHUNK) as u64;
                if first < total {
                    units.push((first, chunk));
                }
            }
        }
        let workers = (std::thread::available_parallelism().map_or(2, NonZero::get) / 2).max(1).min(units.len());
        let units = Mutex::new(units);
        let hop = 1u64 << level;
        let bands = &self.bands;
        let mix = Mixdown::new(session);
        let mix = &mix;
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    let mut worker = Worker::new(channels);
                    while let Some((first, out)) = units.lock().ok().and_then(|mut u| u.pop()) {
                        for (k, col) in out.chunks_exact_mut(stride).enumerate() {
                            let j = first + k as u64;
                            if j >= total {
                                break;
                            }
                            worker.column(mix, bands, hop, j, col);
                        }
                    }
                });
            }
        });
        for (t, data) in missing {
            self.bytes += data.len();
            self.tiles.insert((level, t), Tile { data, used: self.tick });
        }
    }

    fn evict(&mut self) {
        while self.bytes > self.budget {
            let Some(key) = self.tiles.iter().min_by_key(|(_, t)| t.used).map(|(k, _)| *k) else { break };
            if let Some(tile) = self.tiles.remove(&key) {
                self.bytes -= tile.data.len();
            }
        }
    }
}

#[cfg(test)]
#[path = "spectrum_tests.rs"]
mod tests;
