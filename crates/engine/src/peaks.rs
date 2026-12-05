use crate::AudioData;
use std::ops::Range;
use std::sync::Arc;

const BASE_BLOCK: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Peak {
    pub min: f32,
    pub max: f32,
}

impl Peak {
    pub(crate) const EMPTY: Peak = Peak { min: f32::INFINITY, max: f32::NEG_INFINITY };

    pub(crate) fn merge(self, other: Peak) -> Peak {
        Peak { min: self.min.min(other.min), max: self.max.max(other.max) }
    }

    pub(crate) fn of(v: f32) -> Peak {
        Peak { min: v, max: v }
    }

    pub(crate) fn or_silence(self) -> Peak {
        if self.min > self.max { Peak { min: 0.0, max: 0.0 } } else { self }
    }
}

pub struct Peaks {
    data: Arc<AudioData>,
    levels: Vec<Vec<Vec<Peak>>>,
}

impl Peaks {
    pub fn build(data: Arc<AudioData>) -> Peaks {
        let base: Vec<Vec<Peak>> = data
            .channels
            .iter()
            .map(|ch| {
                ch.chunks(BASE_BLOCK)
                    .map(|c| c.iter().fold(Peak::EMPTY, |p, &v| p.merge(Peak::of(v))))
                    .collect()
            })
            .collect();
        Peaks::from_base(data, base)
    }

    fn from_base(data: Arc<AudioData>, base: Vec<Vec<Peak>>) -> Peaks {
        let mut levels = vec![base];
        while levels.last().is_some_and(|l| l.first().is_some_and(|c| c.len() > 1)) {
            let prev = levels.last().map_or(&[][..], |l| &l[..]);
            let next = prev
                .iter()
                .map(|ch| ch.chunks(2).map(|c| c.iter().fold(Peak::EMPTY, |p, &q| p.merge(q))).collect())
                .collect();
            levels.push(next);
        }
        Peaks { data, levels }
    }

    pub fn data(&self) -> &Arc<AudioData> {
        &self.data
    }

    pub fn columns(&self, channel: usize, start: f64, frames_per_px: f64, n: usize) -> Vec<Peak> {
        let frames = self.data.frames();
        let level = self.level_for(frames_per_px);
        (0..n)
            .map(|i| {
                let a = start + i as f64 * frames_per_px;
                let b = a + frames_per_px;
                if b <= 0.0 || a >= frames as f64 {
                    return Peak { min: 0.0, max: 0.0 };
                }
                let a = a.max(0.0) as usize;
                let b = (b.ceil() as usize).min(frames).max(a + 1);
                match level {
                    None => self.raw(channel, a, b),
                    Some(l) => self.level_peak(channel, l, a, b),
                }
                .or_silence()
            })
            .collect()
    }

    pub fn range(&self, channel: usize, a: usize, b: usize) -> Option<Peak> {
        let b = b.min(self.data.frames());
        if a >= b {
            return None;
        }
        let lo = a.div_ceil(BASE_BLOCK);
        let hi = b / BASE_BLOCK;
        if lo >= hi {
            return Some(self.raw(channel, a, b));
        }
        let edges = self.raw(channel, a, lo * BASE_BLOCK).merge(self.raw(channel, hi * BASE_BLOCK, b));
        Some(self.walk(channel, 0, lo, hi, edges))
    }

    pub(crate) fn rounded(&self, channel: usize, span: Range<usize>, within: Range<usize>, level: Option<usize>) -> Option<Peak> {
        let Some(level) = level.map(|l| l.min(self.levels.len() - 1)) else {
            return self.range(channel, span.start.max(within.start), span.end.min(within.end));
        };
        let shift = BASE_BLOCK.trailing_zeros() as usize + level;
        let a = (span.start >> shift << shift).max(within.start);
        let b = ((span.end + (1 << shift) - 1) >> shift << shift).min(within.end).min(self.data.frames());
        let lo = (a + (1 << shift) - 1) >> shift;
        let hi = b >> shift;
        if lo >= hi {
            return self.range(channel, a, b);
        }
        let mut peak = Peak::EMPTY;
        if a < lo << shift {
            peak = peak.merge(self.range(channel, a, lo << shift).unwrap_or(Peak::EMPTY));
        }
        if hi << shift < b {
            peak = peak.merge(self.range(channel, hi << shift, b).unwrap_or(Peak::EMPTY));
        }
        Some(self.walk(channel, level, lo, hi, peak))
    }

    pub(crate) fn zoom_level(frames_per_px: f64) -> Option<usize> {
        (frames_per_px >= BASE_BLOCK as f64).then(|| (frames_per_px / BASE_BLOCK as f64).log2().floor() as usize)
    }

    fn walk(&self, channel: usize, level: usize, mut lo: usize, mut hi: usize, mut peak: Peak) -> Peak {
        for level in &self.levels[level..] {
            if lo >= hi {
                break;
            }
            let blocks = &level[channel];
            if lo % 2 == 1 {
                peak = peak.merge(blocks[lo]);
                lo += 1;
            }
            if hi % 2 == 1 {
                hi -= 1;
                peak = peak.merge(blocks[hi]);
            }
            lo /= 2;
            hi /= 2;
        }
        peak
    }

    fn level_for(&self, frames_per_px: f64) -> Option<usize> {
        Peaks::zoom_level(frames_per_px).map(|l| l.min(self.levels.len() - 1))
    }

    fn raw(&self, channel: usize, a: usize, b: usize) -> Peak {
        self.data.channels[channel][a..b].iter().fold(Peak::EMPTY, |p, &v| p.merge(Peak::of(v)))
    }

    fn level_peak(&self, channel: usize, level: usize, a: usize, b: usize) -> Peak {
        let block = BASE_BLOCK << level;
        let blocks = &self.levels[level][channel];
        let first = a / block;
        let last = b.div_ceil(block).min(blocks.len());
        blocks[first..last.max(first + 1).min(blocks.len())].iter().fold(Peak::EMPTY, |p, &q| p.merge(q))
    }
}

pub struct PeakBuilder {
    base: Vec<Vec<Peak>>,
    frames: Vec<usize>,
}

impl PeakBuilder {
    pub fn new(channels: usize) -> PeakBuilder {
        PeakBuilder { base: vec![Vec::new(); channels], frames: vec![0; channels] }
    }

    pub fn push_interleaved(&mut self, samples: &[f32]) {
        let n = self.base.len();
        for (c, (base, frames)) in self.base.iter_mut().zip(&mut self.frames).enumerate() {
            push(base, frames, samples.iter().skip(c).step_by(n).copied());
        }
    }

    pub fn push_planar(&mut self, channels: &[&[f32]]) {
        for ((base, frames), samples) in self.base.iter_mut().zip(&mut self.frames).zip(channels) {
            push(base, frames, samples.iter().copied());
        }
    }

    pub fn base(&self) -> &[Vec<Peak>] {
        &self.base
    }

    pub fn finish(self, data: Arc<AudioData>) -> Peaks {
        Peaks::from_base(data, self.base)
    }
}

fn push(base: &mut Vec<Peak>, frames: &mut usize, samples: impl Iterator<Item = f32>) {
    for v in samples {
        match base.last_mut() {
            Some(last) if !frames.is_multiple_of(BASE_BLOCK) => *last = last.merge(Peak::of(v)),
            _ => base.push(Peak::of(v)),
        }
        *frames += 1;
    }
}

#[cfg(test)]
#[path = "peaks_tests.rs"]
mod tests;
