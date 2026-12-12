use crate::{Clip, Edge, Fade, Span, Track};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crossfade {
    pub out: usize,
    pub into: usize,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Heard {
    pub clip: usize,
    pub fade_in: Fade,
    pub fade_out: Fade,
    pub from: u64,
    pub to: u64,
}

impl Track {
    pub fn crossfades(&self) -> Vec<Crossfade> {
        let clips = &self.clips;
        (0..clips.len())
            .filter_map(|out| {
                let into = partner(clips, out, Edge::End)?;
                Some(Crossfade { out, into, span: Span { start: clips[into].at, end: clips[out].end() } })
            })
            .collect()
    }

    pub fn partner(&self, clip: usize, edge: Edge) -> Option<usize> {
        (clip < self.clips.len()).then(|| partner(&self.clips, clip, edge)).flatten()
    }

    pub fn fades(&self, clip: usize) -> Option<(Fade, Fade)> {
        (clip < self.clips.len()).then(|| fades(&self.clips, clip))
    }

    pub fn front_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.clips.len()).collect();
        order.sort_by_key(|&i| (self.clips[i].z, i));
        order
    }
}

fn in_front(clips: &[Clip], a: usize, b: usize) -> bool {
    (clips[a].z, a) > (clips[b].z, b)
}

fn near(clips: &[Clip], from: u64, to: u64) -> impl Iterator<Item = usize> + '_ {
    let upper = clips.partition_point(|c| c.at < to);
    (0..upper).filter(move |&i| clips[i].end() > from)
}

fn crosses(clips: &[Clip], out: usize, into: usize) -> bool {
    let (a, b) = (&clips[out], &clips[into]);
    let front = if in_front(clips, out, into) { a } else { b };
    a.at < b.at && b.at < a.end() && a.end() < b.end() && front.crossfade
}

fn best(clips: &[Clip], clip: usize, edge: Edge) -> Option<usize> {
    let c = &clips[clip];
    near(clips, c.at, c.end())
        .filter(|&other| match edge {
            Edge::Start => crosses(clips, other, clip),
            Edge::End => crosses(clips, clip, other),
        })
        .max_by_key(|&other| (clips[other].z, other))
}

fn partner(clips: &[Clip], clip: usize, edge: Edge) -> Option<usize> {
    best(clips, clip, edge).filter(|&other| best(clips, other, edge.facing()) == Some(clip))
}

fn fades(clips: &[Clip], clip: usize) -> (Fade, Fade) {
    let c = &clips[clip];
    let fade_in =
        partner(clips, clip, Edge::Start).map_or(c.fade_in, |p| Fade { len: clips[p].end() - c.at, shape: c.fade_in.shape, skip: 0 });
    let fade_out =
        partner(clips, clip, Edge::End).map_or(c.fade_out, |q| Fade { len: c.end() - clips[q].at, shape: c.fade_out.shape, skip: 0 });
    (fade_in, fade_out)
}

struct Near {
    clip: usize,
    fades: (Fade, Fade),
    partners: [Option<usize>; 2],
}

pub(crate) fn heard(clips: &[Clip], start: u64, end: u64) -> Vec<Heard> {
    let near: Vec<Near> = near(clips, start, end)
        .map(|clip| Near {
            clip,
            fades: fades(clips, clip),
            partners: [partner(clips, clip, Edge::Start), partner(clips, clip, Edge::End)],
        })
        .collect();
    let mut cuts: Vec<u64> =
        near.iter().flat_map(|n| [clips[n.clip].at, clips[n.clip].end()]).filter(|&x| x > start && x < end).chain([start, end]).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut heard: Vec<Heard> = Vec::new();
    for w in cuts.windows(2) {
        let (from, to) = (w[0], w[1]);
        let mut covering = near.iter().filter(|n| clips[n.clip].at <= from && clips[n.clip].end() >= to);
        let Some(first) = covering.next() else { continue };
        let (mut top, mut below): (&Near, Option<&Near>) = (first, None);
        for n in covering {
            if in_front(clips, n.clip, top.clip) {
                below = Some(top);
                top = n;
            } else if below.is_none_or(|b| in_front(clips, n.clip, b.clip)) {
                below = Some(n);
            }
        }
        let paired = below.filter(|b| top.partners.contains(&Some(b.clip)));
        for n in [Some(top), paired].into_iter().flatten() {
            match heard.iter_mut().find(|h| h.clip == n.clip && h.to == from) {
                Some(h) => h.to = to,
                None => heard.push(Heard { clip: n.clip, fade_in: n.fades.0, fade_out: n.fades.1, from, to }),
            }
        }
    }
    heard
}

#[cfg(test)]
#[path = "overlap_tests.rs"]
mod tests;
