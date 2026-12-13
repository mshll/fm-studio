use crate::edit::pieces;
use crate::{Clip, Fade, FadeShape, Session, Track};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

impl Edge {
    pub fn facing(self) -> Edge {
        match self {
            Edge::Start => Edge::End,
            Edge::End => Edge::Start,
        }
    }

    pub const BOTH: [Edge; 2] = [Edge::Start, Edge::End];

    pub(crate) fn index(self) -> usize {
        match self {
            Edge::Start => 0,
            Edge::End => 1,
        }
    }
}

impl Session {
    pub fn add_track(&mut self, name: impl Into<String>) -> usize {
        self.tracks.push(Track::new(name));
        self.tracks.len() - 1
    }

    pub fn remove_track(&mut self, track: usize) {
        if track < self.tracks.len() {
            self.tracks.remove(track);
        }
    }

    pub fn add_clip(&mut self, track: usize, clip: Clip) -> Option<usize> {
        let t = self.tracks.get_mut(track)?;
        if clip.len == 0 {
            return None;
        }
        let z = t.clips.iter().map(|c| c.z + 1).max().unwrap_or(0);
        let i = t.clips.partition_point(|c| c.at <= clip.at);
        t.clips.insert(i, Clip { z, ..clip });
        Some(i)
    }

    pub fn move_clip(&mut self, track: usize, clip: usize, to_track: usize, at: u64, crossfade: bool) -> usize {
        if to_track >= self.tracks.len() || self.tracks.get(track).is_none_or(|t| clip >= t.clips.len()) {
            return clip;
        }
        let lifted = self.tracks[track].clips.remove(clip);
        let mut moved = Clip { at, ..lifted };
        moved.set_crossfade(crossfade);
        self.add_clip(to_track, moved).unwrap_or(clip)
    }

    pub fn nudge_clip(&mut self, track: usize, clip: usize, at: u64) -> usize {
        let Some(t) = self.tracks.get_mut(track) else { return clip };
        if clip >= t.clips.len() {
            return clip;
        }
        let nudged = Clip { at, ..t.clips.remove(clip) };
        let i = t.clips.partition_point(|c| c.at <= nudged.at);
        t.clips.insert(i, nudged);
        i
    }

    pub fn trim_clip(&mut self, track: usize, clip: usize, edge: Edge, frame: u64) -> usize {
        let Some(t) = self.tracks.get_mut(track) else { return clip };
        let Some(c) = t.clips.get_mut(clip) else { return clip };
        let source_frames = c.source.as_ref().map(|s| s.data().frames() as u64);
        match edge {
            Edge::Start => {
                let lo = source_frames.map_or(0, |_| c.at.saturating_sub(c.offset));
                let start = frame.clamp(lo, c.end() - 1);
                if start == c.at {
                    return clip;
                }
                let end = c.end();
                c.offset = (c.offset + start).saturating_sub(c.at);
                c.len = end - start;
                c.at = start;
                c.fade_in = c.fade_in.emptied();
            }
            Edge::End => {
                let hi = source_frames.map_or(u64::MAX, |n| c.at + n - c.offset);
                let end = frame.clamp(c.at + 1, hi);
                if end == c.end() {
                    return clip;
                }
                c.len = end - c.at;
                c.fade_out = c.fade_out.emptied();
            }
        }
        let trimmed = t.clips.remove(clip);
        let i = t.clips.partition_point(|c| c.at <= trimmed.at);
        t.clips.insert(i, trimmed);
        i
    }

    pub fn split_at(&mut self, frame: u64, only: Option<(usize, usize)>) {
        let mut targets: Vec<(usize, usize)> = match only {
            Some(target) => vec![target],
            None => self
                .tracks
                .iter()
                .enumerate()
                .flat_map(|(t, track)| (0..track.clips.len()).filter(move |&c| track.clips[c].at < frame).map(move |c| (t, c)))
                .collect(),
        };
        targets.sort_unstable_by(|a, b| b.cmp(a));
        for (track, clip) in targets {
            let Some(c) = self.tracks.get(track).and_then(|t| t.clips.get(clip)) else { continue };
            if frame <= c.at || frame >= c.end() {
                continue;
            }
            let whole = std::slice::from_ref(c);
            let split: Vec<Clip> = pieces(whole, 0, frame).chain(pieces(whole, frame, u64::MAX)).collect();
            let clips = &mut self.tracks[track].clips;
            clips.remove(clip);
            for piece in split {
                let i = clips.partition_point(|c| c.at <= piece.at);
                clips.insert(i, piece);
            }
        }
    }

    pub fn restack(&mut self, track: usize, clip: usize, to_front: bool) -> bool {
        let Some(t) = self.tracks.get_mut(track) else { return false };
        if clip >= t.clips.len() {
            return false;
        }
        let others = t.clips.iter().enumerate().filter(|&(i, _)| i != clip).map(|(_, c)| c.z);
        let z = t.clips[clip].z;
        if to_front {
            let Some(top) = others.max().filter(|&top| top >= z) else { return false };
            t.clips[clip].z = top + 1;
        } else {
            let Some(bottom) = others.min().filter(|&bottom| bottom <= z) else { return false };
            if bottom == 0 {
                for c in &mut t.clips {
                    c.z += 1;
                }
                t.clips[clip].z = 0;
            } else {
                t.clips[clip].z = bottom - 1;
            }
        }
        true
    }

    pub fn set_fade_shape(&mut self, track: usize, clip: usize, edge: Edge, shape: FadeShape) {
        let Some(t) = self.tracks.get_mut(track) else { return };
        if clip >= t.clips.len() {
            return;
        }
        let linked = t.crossfade(clip, edge).filter(|x| !x.asymmetric);
        t.clips[clip].fade_mut(edge).shape = shape;
        if let Some(x) = linked {
            t.clips[x.other(clip)].fade_mut(edge.facing()).shape = shape;
        }
    }

    pub fn set_asymmetric(&mut self, track: usize, clip: usize, edge: Edge, asymmetric: bool) {
        let Some(t) = self.tracks.get_mut(track) else { return };
        let Some(x) = t.crossfade(clip, edge) else { return };
        let front_edge = x.front_edge();
        t.clips[x.front].join_mut(front_edge).asymmetric = asymmetric;
        if !asymmetric {
            let back = x.other(x.front);
            t.clips[back].fade_mut(front_edge.facing()).shape = t.clips[x.front].fade(front_edge).shape;
        }
    }

    pub fn set_fade(&mut self, track: usize, clip: usize, edge: Edge, fade: Fade) {
        let Some(c) = self.tracks.get_mut(track).and_then(|t| t.clips.get_mut(clip)) else { return };
        let fade = Fade { len: fade.len.min(c.len), shape: fade.shape, skip: 0 };
        match edge {
            Edge::Start => c.fade_in = fade,
            Edge::End => c.fade_out = fade,
        }
    }
}

#[cfg(test)]
#[path = "arrange_tests.rs"]
mod tests;
