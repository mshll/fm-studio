use crate::{Edge, Envelope, FadeShape, Peak, Peaks, Rack, fade_in_gain, fade_out_gain};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fade {
    pub len: u64,
    pub shape: FadeShape,
    pub skip: u64,
}

impl Fade {
    pub const NONE: Fade = Fade { len: 0, shape: FadeShape::Linear, skip: 0 };
    pub const CLIP: Fade = Fade { len: 0, shape: FadeShape::SCurve, skip: 0 };

    pub fn emptied(self) -> Fade {
        Fade { len: 0, skip: 0, ..self }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Join {
    pub crossfade: bool,
    pub asymmetric: bool,
}

impl Join {
    pub const DEFAULT: Join = Join { crossfade: true, asymmetric: true };
}

#[derive(Clone)]
pub struct Clip {
    pub source: Option<Arc<Peaks>>,
    pub offset: u64,
    pub len: u64,
    pub at: u64,
    pub fade_in: Fade,
    pub fade_out: Fade,
    pub gain: f32,
    pub volume: Envelope,
    pub pan: Envelope,
    pub z: u64,
    pub head: Join,
    pub tail: Join,
}

impl Clip {
    pub fn whole(source: Arc<Peaks>, at: u64) -> Clip {
        let len = source.data().frames() as u64;
        Clip { source: Some(source), ..Clip::silence(len, at) }
    }

    pub fn silence(len: u64, at: u64) -> Clip {
        Clip {
            source: None,
            offset: 0,
            len,
            at,
            fade_in: Fade::CLIP,
            fade_out: Fade::CLIP,
            gain: 1.0,
            volume: Envelope::default(),
            pan: Envelope::default(),
            z: 0,
            head: Join::DEFAULT,
            tail: Join::DEFAULT,
        }
    }

    pub fn end(&self) -> u64 {
        self.at + self.len
    }

    pub fn fade(&self, edge: Edge) -> Fade {
        match edge {
            Edge::Start => self.fade_in,
            Edge::End => self.fade_out,
        }
    }

    pub fn fade_mut(&mut self, edge: Edge) -> &mut Fade {
        match edge {
            Edge::Start => &mut self.fade_in,
            Edge::End => &mut self.fade_out,
        }
    }

    pub fn join(&self, edge: Edge) -> Join {
        match edge {
            Edge::Start => self.head,
            Edge::End => self.tail,
        }
    }

    pub fn join_mut(&mut self, edge: Edge) -> &mut Join {
        match edge {
            Edge::Start => &mut self.head,
            Edge::End => &mut self.tail,
        }
    }

    pub fn set_crossfade(&mut self, crossfade: bool) {
        self.head.crossfade = crossfade;
        self.tail.crossfade = crossfade;
    }
}

pub(crate) fn fade_gain(fade_in: Fade, fade_out: Fade, len: u64, i: u64) -> f32 {
    let mut gain = 1.0;
    let j = i + fade_in.skip;
    if j < fade_in.len {
        gain *= fade_in_gain(fade_in.shape, j, fade_in.len);
    }
    let visible = fade_out.len.saturating_sub(fade_out.skip);
    if visible > 0 && i + visible >= len {
        gain *= fade_out_gain(fade_out.shape, i + visible - len, fade_out.len);
    }
    gain
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Route {
    #[default]
    Master,
    Bus(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BusSend {
    pub bus: usize,
    pub level: f32,
    pub pan: f32,
    pub pre_fader: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Height {
    pub px: Option<f32>,
    pub collapsed: bool,
}

#[derive(Clone)]
pub struct Track {
    pub name: String,
    pub clips: Vec<Clip>,
    pub gain: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub armed: bool,
    pub rack: Rack,
    pub output: Route,
    pub sends: Vec<BusSend>,
    pub height: Height,
}

#[derive(Clone)]
pub struct Bus {
    pub name: String,
    pub gain: f32,
    pub pan: f32,
    pub mute: bool,
    pub rack: Rack,
    pub height: Height,
}

impl Bus {
    pub fn new(name: impl Into<String>) -> Bus {
        Bus { name: name.into(), gain: 1.0, pan: 0.0, mute: false, rack: Rack::default(), height: Height::default() }
    }
}

impl Track {
    pub fn new(name: impl Into<String>) -> Track {
        Track {
            name: name.into(),
            clips: Vec::new(),
            gain: 1.0,
            pan: 0.0,
            mute: false,
            solo: false,
            armed: false,
            rack: Rack::default(),
            output: Route::Master,
            sends: Vec::new(),
            height: Height::default(),
        }
    }

    fn peak(&self, channel: usize, first: usize, a: u64, b: u64, level: Option<usize>) -> Peak {
        self.clips[first..].iter().take_while(|c| c.at < b).fold(Peak::EMPTY, |p, c| {
            let Some(source) = &c.source else { return p.merge(Peak::of(0.0)) };
            let from = (c.offset + c.at.max(a) - c.at) as usize;
            let to = (c.offset + c.end().min(b) - c.at) as usize;
            let within = c.offset as usize..(c.offset + c.len) as usize;
            let ch = channel % source.data().channels.len();
            source.rounded(ch, from..to, within, level).map_or(p, |q| p.merge(Peak { min: q.min * c.gain, max: q.max * c.gain }))
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub id: u64,
    pub name: String,
    pub at: u64,
    pub len: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanLaw {
    Balance,
    ConstantPower,
}

#[derive(Clone)]
pub struct Session {
    pub rate: u32,
    pub channels: usize,
    pub bit_depth: u16,
    pub min_length: u64,
    pub pan_law: PanLaw,
    pub tracks: Vec<Track>,
    pub buses: Vec<Bus>,
    pub master: f32,
    pub master_rack: Rack,
    pub master_height: Height,
    pub markers: Vec<Marker>,
    pub last_slot_id: u64,
}

impl Session {
    pub fn single(source: Arc<Peaks>, name: impl Into<String>) -> Session {
        let rate = source.data().rate;
        let channels = source.data().channels.len();
        let mut track = Track::new(name);
        track.clips.push(Clip::whole(source, 0));
        Session { tracks: vec![track], ..Session::empty(rate, channels) }
    }

    pub fn multitrack(rate: u32, channels: usize) -> Session {
        Session { pan_law: PanLaw::ConstantPower, ..Session::empty(rate, channels) }
    }

    pub fn empty(rate: u32, channels: usize) -> Session {
        Session {
            rate,
            channels,
            bit_depth: 32,
            min_length: 0,
            pan_law: PanLaw::Balance,
            tracks: Vec::new(),
            buses: Vec::new(),
            master: 1.0,
            master_rack: Rack::default(),
            master_height: Height::default(),
            markers: Vec::new(),
            last_slot_id: 0,
        }
    }

    pub fn audible(&self, track: usize) -> bool {
        let soloing = self.tracks.iter().any(|t| t.solo);
        self.tracks.get(track).is_some_and(|t| !t.mute && (!soloing || t.solo))
    }

    pub fn frames(&self) -> u64 {
        self.tracks.iter().flat_map(|t| t.clips.iter().map(Clip::end)).max().unwrap_or(0)
    }

    pub fn length(&self) -> u64 {
        self.frames().max(self.min_length)
    }

    pub fn columns(&self, channel: usize, start: f64, frames_per_px: f64, n: usize) -> Vec<Peak> {
        let frames = self.frames();
        let level = Peaks::zoom_level(frames_per_px);
        let bounds: Vec<Option<(u64, u64)>> = (0..n)
            .map(|i| {
                let a = start + i as f64 * frames_per_px;
                let b = a + frames_per_px;
                if b <= 0.0 || a >= frames as f64 {
                    return None;
                }
                let a = a.max(0.0) as u64;
                Some((a, (b.ceil() as u64).min(frames).max(a + 1)))
            })
            .collect();
        let mut peaks = vec![Peak::EMPTY; n];
        for track in self.tracks.iter().filter(|t| !t.mute) {
            let mut first = 0;
            for (peak, &(a, b)) in peaks.iter_mut().zip(&bounds).filter_map(|(p, b)| Some((p, b.as_ref()?))) {
                while track.clips.get(first).is_some_and(|c| c.end() <= a) {
                    first += 1;
                }
                *peak = peak.merge(track.peak(channel, first, a, b, level));
            }
        }
        peaks.into_iter().map(Peak::or_silence).collect()
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
