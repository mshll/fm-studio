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
        self.add_clip(to_track, Clip { at, crossfade, ..lifted }).unwrap_or(clip)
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
                c.fade_in = Fade { len: 0, skip: 0, ..c.fade_in };
            }
            Edge::End => {
                let hi = source_frames.map_or(u64::MAX, |n| c.at + n - c.offset);
                let end = frame.clamp(c.at + 1, hi);
                if end == c.end() {
                    return clip;
                }
                c.len = end - c.at;
                c.fade_out = Fade { len: 0, skip: 0, ..c.fade_out };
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
        let mut order = t.front_order();
        order.retain(|&i| i != clip);
        if to_front {
            order.push(clip);
        } else {
            order.insert(0, clip);
        }
        let before: Vec<u64> = t.clips.iter().map(|c| c.z).collect();
        for (z, i) in order.into_iter().enumerate() {
            t.clips[i].z = z as u64;
        }
        t.clips.iter().map(|c| c.z).ne(before)
    }

    pub fn set_fade_shape(&mut self, track: usize, clip: usize, edge: Edge, shape: FadeShape) {
        let Some(t) = self.tracks.get_mut(track) else { return };
        let Some(c) = t.clips.get(clip) else { return };
        let partner = t.partner(clip, edge);
        let later = match edge {
            Edge::Start => Some(c),
            Edge::End => partner.map(|p| &t.clips[p]),
        };
        let linked = partner.filter(|_| later.is_some_and(|l| !l.asymmetric));
        fade_mut(&mut t.clips[clip], edge).shape = shape;
        if let Some(p) = linked {
            fade_mut(&mut t.clips[p], edge.facing()).shape = shape;
        }
    }

    pub fn set_asymmetric(&mut self, track: usize, clip: usize, edge: Edge, asymmetric: bool) {
        let Some(t) = self.tracks.get_mut(track) else { return };
        let later = match edge {
            Edge::Start => Some(clip),
            Edge::End => t.partner(clip, edge),
        };
        if let Some(c) = later.and_then(|l| t.clips.get_mut(l)) {
            c.asymmetric = asymmetric;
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

fn fade_mut(clip: &mut Clip, edge: Edge) -> &mut Fade {
    match edge {
        Edge::Start => &mut clip.fade_in,
        Edge::End => &mut clip.fade_out,
    }
}

#[cfg(test)]
#[path = "arrange_tests.rs"]
mod tests;
