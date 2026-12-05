use crate::edit::pieces;
use crate::{Clip, Fade, Session, Track};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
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

    pub fn clip_at(&self, track: usize, frame: u64) -> Option<usize> {
        let clips = &self.tracks.get(track)?.clips;
        let i = clips.partition_point(|c| c.end() <= frame);
        clips.get(i).is_some_and(|c| c.at <= frame).then_some(i)
    }

    pub fn move_clip(&mut self, track: usize, clip: usize, to_track: usize, at: u64) -> usize {
        if to_track >= self.tracks.len() || self.tracks.get(track).is_none_or(|t| clip >= t.clips.len()) {
            return clip;
        }
        let lifted = self.tracks[track].clips.remove(clip);
        self.place(to_track, Clip { at, ..lifted });
        self.tracks[to_track].clips.partition_point(|c| c.at < at)
    }

    pub fn trim_clip(&mut self, track: usize, clip: usize, edge: Edge, frame: u64) {
        let Some(t) = self.tracks.get_mut(track) else { return };
        if clip >= t.clips.len() {
            return;
        }
        let prev_end = clip.checked_sub(1).map_or(0, |i| t.clips[i].end());
        let next_at = t.clips.get(clip + 1).map_or(u64::MAX, |c| c.at);
        let c = &mut t.clips[clip];
        let source_frames = c.source.as_ref().map(|s| s.data().frames() as u64);
        match edge {
            Edge::Start => {
                let lo = source_frames.map_or(prev_end, |_| prev_end.max(c.at.saturating_sub(c.offset)));
                let start = frame.clamp(lo, c.end() - 1);
                if start == c.at {
                    return;
                }
                let end = c.end();
                c.offset = (c.offset + start).saturating_sub(c.at);
                c.len = end - start;
                c.at = start;
                c.fade_in = Fade::NONE;
                c.fade_out.len = c.fade_out.len.min(c.len);
            }
            Edge::End => {
                let hi = source_frames.map_or(next_at, |n| next_at.min(c.at + n - c.offset));
                let end = frame.clamp(c.at + 1, hi);
                if end == c.end() {
                    return;
                }
                c.len = end - c.at;
                c.fade_out = Fade::NONE;
                c.fade_in.len = c.fade_in.len.min(c.len);
            }
        }
    }

    pub fn split_at(&mut self, frame: u64, only: Option<(usize, usize)>) {
        let targets: Vec<(usize, usize)> = match only {
            Some(target) => vec![target],
            None => (0..self.tracks.len()).filter_map(|t| Some((t, self.clip_at(t, frame)?))).collect(),
        };
        for (track, clip) in targets {
            let Some(c) = self.tracks.get(track).and_then(|t| t.clips.get(clip)) else { continue };
            if frame <= c.at || frame >= c.end() {
                continue;
            }
            let whole = std::slice::from_ref(c);
            let split: Vec<Clip> = pieces(whole, 0, frame).chain(pieces(whole, frame, u64::MAX)).map(fit_fades).collect();
            self.tracks[track].clips.splice(clip..=clip, split);
        }
    }

    pub fn set_fade(&mut self, track: usize, clip: usize, edge: Edge, fade: Fade) {
        let Some(c) = self.tracks.get_mut(track).and_then(|t| t.clips.get_mut(clip)) else { return };
        let fade = Fade { len: fade.len.min(c.len), ..fade };
        match edge {
            Edge::Start => c.fade_in = fade,
            Edge::End => c.fade_out = fade,
        }
    }
}

fn fit_fades(c: Clip) -> Clip {
    let fade_in = Fade { len: c.fade_in.len.min(c.len), ..c.fade_in };
    let fade_out = Fade { len: c.fade_out.len.min(c.len), ..c.fade_out };
    Clip { fade_in, fade_out, ..c }
}

#[cfg(test)]
#[path = "arrange_tests.rs"]
mod tests;
