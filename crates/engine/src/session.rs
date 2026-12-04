use crate::{Peak, Peaks};
use std::sync::Arc;

#[derive(Clone)]
pub struct Clip {
    pub source: Option<Arc<Peaks>>,
    pub offset: u64,
    pub len: u64,
    pub at: u64,
}

impl Clip {
    pub fn whole(source: Arc<Peaks>, at: u64) -> Clip {
        let len = source.data().frames() as u64;
        Clip { source: Some(source), offset: 0, len, at }
    }

    pub fn silence(len: u64, at: u64) -> Clip {
        Clip { source: None, offset: 0, len, at }
    }

    pub fn end(&self) -> u64 {
        self.at + self.len
    }
}

#[derive(Clone)]
pub struct Track {
    pub name: String,
    pub clips: Vec<Clip>,
    pub gain: f32,
    pub mute: bool,
}

impl Track {
    pub fn new(name: impl Into<String>) -> Track {
        Track { name: name.into(), clips: Vec::new(), gain: 1.0, mute: false }
    }

    fn peak(&self, channel: usize, a: u64, b: u64) -> Peak {
        let first = self.clips.partition_point(|c| c.end() <= a);
        self.clips[first..].iter().take_while(|c| c.at < b).fold(Peak::EMPTY, |p, c| {
            let from = c.at.max(a);
            let to = c.end().min(b);
            let Some(source) = &c.source else { return p.merge(Peak::of(0.0)) };
            let src = (c.offset + from - c.at) as usize;
            let ch = channel % source.data().channels.len();
            source.range(ch, src, src + (to - from) as usize).map_or(p, |q| p.merge(q))
        })
    }
}

#[derive(Clone)]
pub struct Session {
    pub rate: u32,
    pub channels: usize,
    pub tracks: Vec<Track>,
}

impl Session {
    pub fn single(source: Arc<Peaks>, name: impl Into<String>) -> Session {
        let rate = source.data().rate;
        let channels = source.data().channels.len();
        let mut track = Track::new(name);
        track.clips.push(Clip::whole(source, 0));
        Session { rate, channels, tracks: vec![track] }
    }

    pub fn frames(&self) -> u64 {
        self.tracks.iter().flat_map(|t| t.clips.iter().map(Clip::end)).max().unwrap_or(0)
    }

    pub fn columns(&self, channel: usize, start: f64, frames_per_px: f64, n: usize) -> Vec<Peak> {
        let frames = self.frames();
        (0..n)
            .map(|i| {
                let a = start + i as f64 * frames_per_px;
                let b = a + frames_per_px;
                if b <= 0.0 || a >= frames as f64 {
                    return Peak { min: 0.0, max: 0.0 };
                }
                let a = a.max(0.0) as u64;
                let b = (b.ceil() as u64).min(frames).max(a + 1);
                self.tracks
                    .iter()
                    .filter(|t| !t.mute)
                    .fold(Peak::EMPTY, |p, t| p.merge(t.peak(channel, a, b)))
                    .or_silence()
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
