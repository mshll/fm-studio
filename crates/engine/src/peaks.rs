use crate::AudioData;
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
        let mut levels = vec![base];
        while levels.last().is_some_and(|l| l[0].len() > 1) {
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
        let mut peak = Peak::EMPTY;
        let mut i = a;
        while i < b {
            match self.block_at(i, b) {
                Some(level) => {
                    let size = BASE_BLOCK << level;
                    peak = peak.merge(self.levels[level][channel][i / size]);
                    i += size;
                }
                None => {
                    let next = ((i / BASE_BLOCK + 1) * BASE_BLOCK).min(b);
                    peak = peak.merge(self.raw(channel, i, next));
                    i = next;
                }
            }
        }
        Some(peak)
    }

    fn block_at(&self, i: usize, b: usize) -> Option<usize> {
        (0..self.levels.len()).take_while(|&l| i.is_multiple_of(BASE_BLOCK << l) && i + (BASE_BLOCK << l) <= b).last()
    }

    fn level_for(&self, frames_per_px: f64) -> Option<usize> {
        if frames_per_px < BASE_BLOCK as f64 {
            return None;
        }
        let ratio = frames_per_px / BASE_BLOCK as f64;
        Some((ratio.log2().floor() as usize).min(self.levels.len() - 1))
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

#[cfg(test)]
#[path = "peaks_tests.rs"]
mod tests;
