use crate::Peaks;
use std::sync::Arc;

#[derive(Clone)]
pub struct Clip {
    pub source: Arc<Peaks>,
    pub offset: u64,
    pub len: u64,
    pub at: u64,
}

impl Clip {
    pub fn whole(source: Arc<Peaks>, at: u64) -> Clip {
        let len = source.data().frames() as u64;
        Clip { source, offset: 0, len, at }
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
}

#[derive(Clone)]
pub struct Session {
    pub rate: u32,
    pub tracks: Vec<Track>,
}

impl Session {
    pub fn single(source: Arc<Peaks>, name: impl Into<String>) -> Session {
        let rate = source.data().rate;
        let mut track = Track::new(name);
        track.clips.push(Clip::whole(source, 0));
        Session { rate, tracks: vec![track] }
    }

    pub fn frames(&self) -> u64 {
        self.tracks.iter().flat_map(|t| t.clips.iter().map(Clip::end)).max().unwrap_or(0)
    }
}
