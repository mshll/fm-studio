use crate::{Clip, Edge, Fade, FadeShape, Span, Track, crossfade_gain};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crossfade {
    pub out: usize,
    pub into: usize,
    pub front: usize,
    pub span: Span,
    pub asymmetric: bool,
}

impl Crossfade {
    pub fn other(&self, clip: usize) -> usize {
        if clip == self.out { self.into } else { self.out }
    }

    pub fn front_edge(&self) -> Edge {
        if self.front == self.into { Edge::Start } else { Edge::End }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Overlaps {
    crossfades: Vec<Crossfade>,
    edges: Vec<[Option<Crossfade>; 2]>,
    fades: Vec<(Fade, Fade)>,
}

impl Overlaps {
    pub fn crossfades(&self) -> &[Crossfade] {
        &self.crossfades
    }

    pub fn crossfade(&self, clip: usize, edge: Edge) -> Option<Crossfade> {
        self.edges.get(clip)?[edge.index()]
    }

    pub fn fades(&self, clip: usize) -> Option<(Fade, Fade)> {
        self.fades.get(clip).copied()
    }
}

impl Track {
    pub fn overlaps(&self) -> Overlaps {
        Layout::of(&self.clips).overlaps(&self.clips)
    }

    pub fn crossfades(&self) -> Vec<Crossfade> {
        self.overlaps().crossfades
    }

    pub fn crossfade(&self, clip: usize, edge: Edge) -> Option<Crossfade> {
        self.overlaps().crossfade(clip, edge)
    }

    pub fn partner(&self, clip: usize, edge: Edge) -> Option<usize> {
        self.crossfade(clip, edge).map(|x| x.other(clip))
    }

    pub fn fades(&self, clip: usize) -> Option<(Fade, Fade)> {
        self.overlaps().fades(clip)
    }

    pub fn front_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.clips.len()).collect();
        order.sort_by_key(|&i| (self.clips[i].z, i));
        order
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Ramp {
    from: u64,
    len: u64,
    shape: FadeShape,
    rising: bool,
}

impl Ramp {
    fn end(&self) -> u64 {
        self.from + self.len
    }

    fn gain(&self, t: u64) -> f64 {
        crossfade_gain(self.shape, t - self.from, self.len, self.rising)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Side {
    ramp: Ramp,
    reveal: Option<Ramp>,
    partner: usize,
}

impl Side {
    fn opacity(&self, t: u64) -> f64 {
        self.reveal.map_or_else(|| self.ramp.gain(t), |r| 1.0 - r.gain(t))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Heard {
    pub clip: usize,
    pub fade_in: Fade,
    pub fade_out: Fade,
    pub from: u64,
    pub to: u64,
    pub weight: Vec<f32>,
}

struct Run {
    pieces: Vec<usize>,
    at: u64,
    end: u64,
    rank: (u64, usize),
}

impl Run {
    fn first(&self) -> usize {
        self.pieces[0]
    }

    fn last(&self) -> usize {
        self.pieces[self.pieces.len() - 1]
    }

    fn edge(&self, edge: Edge) -> usize {
        match edge {
            Edge::Start => self.first(),
            Edge::End => self.last(),
        }
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) struct Layout {
    runs: Vec<Run>,
    run_of: Vec<Option<usize>>,
    sides: Vec<[Option<Side>; 2]>,
    backs: Vec<[Option<usize>; 2]>,
    own: Vec<(Fade, Fade)>,
    reach: Vec<u64>,
}

impl Layout {
    pub(crate) fn of(clips: &[Clip]) -> Layout {
        #[cfg(test)]
        BUILT.with(|b| b.set(b.get() + 1));
        let mut runs: Vec<Run> = Vec::new();
        let mut run_of = vec![None; clips.len()];
        let mut open: HashMap<(usize, u64, u64, u64), usize> = HashMap::new();
        for (i, c) in clips.iter().enumerate() {
            let Some(source) = &c.source else { continue };
            let ptr = Arc::as_ptr(source) as usize;
            let r = match open.remove(&(ptr, c.at, c.offset, c.z)) {
                Some(r) => {
                    runs[r].pieces.push(i);
                    runs[r].end = c.end();
                    r
                }
                None => {
                    runs.push(Run { pieces: vec![i], at: c.at, end: c.end(), rank: (c.z, i) });
                    runs.len() - 1
                }
            };
            run_of[i] = Some(r);
            open.insert((ptr, c.end(), c.offset + c.len, c.z), r);
        }
        let reach = clips.iter().scan(0, |max, c| {
            *max = (*max).max(c.end());
            Some(*max)
        });
        let mut layout = Layout {
            sides: vec![[None; 2]; runs.len()],
            backs: vec![[None; 2]; runs.len()],
            own: Vec::new(),
            reach: reach.collect(),
            runs,
            run_of,
        };
        for (f, edge, partner) in layout.partners(clips) {
            layout.side(clips, f, edge, partner);
        }
        layout.own = (0..clips.len()).map(|i| layout.own_fades(clips, i)).collect();
        layout
    }

    fn partners(&self, clips: &[Clip]) -> Vec<(usize, Edge, usize)> {
        let mut queries: Vec<(u64, usize, Edge)> = Vec::new();
        for (f, run) in self.runs.iter().enumerate() {
            for edge in Edge::BOTH {
                if clips[run.edge(edge)].join(edge).crossfade {
                    queries.push((if edge == Edge::Start { run.at } else { run.end }, f, edge));
                }
            }
        }
        queries.sort_unstable_by_key(|&(x, f, edge)| (x, f, edge.index()));
        let mut order: Vec<usize> = (0..self.runs.len()).collect();
        order.sort_unstable_by_key(|&r| self.runs[r].at);
        let (mut next, mut active) = (0, Vec::new());
        let mut found = Vec::new();
        for (x, f, edge) in queries {
            while next < order.len() && self.runs[order[next]].at < x {
                active.push(order[next]);
                next += 1;
            }
            active.retain(|&b| self.runs[b].end > x);
            let front = &self.runs[f];
            let behind = active.iter().copied().filter(|&b| {
                let run = &self.runs[b];
                let partial = match edge {
                    Edge::Start => run.end < front.end,
                    Edge::End => front.at < run.at,
                };
                partial && run.rank < front.rank
            });
            let partner = match edge {
                Edge::Start => behind.max_by_key(|&b| (self.runs[b].end, self.runs[b].rank)),
                Edge::End => behind.min_by_key(|&b| (self.runs[b].at, Reverse(self.runs[b].rank))),
            };
            if let Some(partner) = partner {
                found.push((f, edge, partner));
            }
        }
        found
    }

    fn side(&mut self, clips: &[Clip], f: usize, edge: Edge, partner: usize) {
        let piece = &clips[self.runs[f].edge(edge)];
        let join = piece.join(edge);
        let (front, back) = (&self.runs[f], &self.runs[partner]);
        let (from, to) = match edge {
            Edge::Start => (front.at, back.end),
            Edge::End => (back.at, front.end),
        };
        let rising = edge == Edge::Start;
        let ramp = Ramp { from, len: to - from, shape: piece.fade(edge).shape, rising };
        let facing = clips[back.edge(edge.facing())].fade(edge.facing()).shape;
        let reveal = join.asymmetric.then_some(Ramp { shape: facing, rising: !rising, ..ramp });
        self.sides[f][edge.index()] = Some(Side { ramp, reveal, partner });
        let rank = |g: usize| (to - from, self.runs[g].rank);
        let current = self.backs[partner][edge.facing().index()];
        if current.is_none_or(|g| {
            let side = self.sides[g][edge.index()].expect("a crossfading front edge");
            (side.ramp.len, self.runs[g].rank) < rank(f)
        }) {
            self.backs[partner][edge.facing().index()] = Some(f);
        }
    }

    fn crossed(&self, r: usize, edge: Edge) -> bool {
        self.sides[r][edge.index()].is_some() || self.backs[r][edge.index()].is_some()
    }

    fn own_fades(&self, clips: &[Clip], i: usize) -> (Fade, Fade) {
        let c = &clips[i];
        let Some(r) = self.run_of[i] else { return (c.fade_in, c.fade_out) };
        let run = &self.runs[r];
        let reaches = |edge: Edge| match edge {
            Edge::Start => c.at.saturating_sub(c.fade_in.skip) <= run.at,
            Edge::End => c.end().saturating_add(c.fade_out.skip) >= run.end,
        };
        let pick = |edge: Edge| if self.crossed(r, edge) && reaches(edge) { c.fade(edge).emptied() } else { c.fade(edge) };
        (pick(Edge::Start), pick(Edge::End))
    }

    fn crossfade(&self, f: usize, edge: Edge, back: usize) -> Crossfade {
        let side = self.sides[f][edge.index()].expect("a crossfading front edge");
        let (front, behind) = (self.runs[f].edge(edge), self.runs[back].edge(edge.facing()));
        let (out, into) = if edge == Edge::Start { (behind, front) } else { (front, behind) };
        Crossfade { out, into, front, span: Span { start: side.ramp.from, end: side.ramp.end() }, asymmetric: side.reveal.is_some() }
    }

    fn overlaps(&self, clips: &[Clip]) -> Overlaps {
        let mut edges = vec![[None; 2]; clips.len()];
        let mut crossfades = Vec::new();
        for (r, run) in self.runs.iter().enumerate() {
            for edge in Edge::BOTH {
                let found = match (self.sides[r][edge.index()], self.backs[r][edge.index()]) {
                    (Some(side), _) => {
                        let x = self.crossfade(r, edge, side.partner);
                        crossfades.push(x);
                        Some(x)
                    }
                    (None, Some(f)) => Some(self.crossfade(f, edge.facing(), r)),
                    (None, None) => None,
                };
                edges[run.edge(edge)][edge.index()] = found;
            }
        }
        crossfades.sort_by_key(|x| (x.span.start, x.front));
        let fades = (0..clips.len()).map(|i| self.shown(clips, i)).collect();
        Overlaps { crossfades, edges, fades }
    }

    fn shown(&self, clips: &[Clip], i: usize) -> (Fade, Fade) {
        let c = &clips[i];
        let (fade_in, fade_out) = self.own[i];
        let Some(r) = self.run_of[i] else { return (fade_in, fade_out) };
        let run = &self.runs[r];
        let shown = |edge: Edge, own: Fade| {
            if run.edge(edge) != i {
                return own;
            }
            let (len, shape) = match (self.sides[r][edge.index()], self.backs[r][edge.index()]) {
                (Some(side), _) => (side.ramp.len, own.shape),
                (None, Some(f)) => match self.sides[f][edge.facing().index()] {
                    Some(side) => (side.ramp.len, if side.reveal.is_some() { own.shape } else { side.ramp.shape }),
                    None => return own,
                },
                (None, None) => return own,
            };
            Fade { len: len.min(c.len), shape, ..own }
        };
        (shown(Edge::Start, fade_in), shown(Edge::End, fade_out))
    }

    pub(crate) fn heard(&self, clips: &[Clip], start: u64, end: u64) -> Vec<Heard> {
        let lower = self.reach.partition_point(|&r| r <= start);
        let upper = clips.partition_point(|c| c.at < end);
        let near: Vec<usize> = (lower..upper.max(lower)).filter(|&i| clips[i].end() > start && self.run_of[i].is_some()).collect();
        let mut cuts: Vec<u64> =
            near.iter().flat_map(|&i| [clips[i].at, clips[i].end()]).filter(|&x| x > start && x < end).chain([start, end]).collect();
        cuts.sort_unstable();
        cuts.dedup();
        let mut heard = Vec::new();
        for w in cuts.windows(2) {
            let (from, to) = (w[0], w[1]);
            let mut covering: Vec<(usize, usize)> =
                near.iter().filter(|&&i| clips[i].at <= from && clips[i].end() >= to).filter_map(|&i| Some((i, self.run_of[i]?))).collect();
            covering.sort_by_key(|&(_, r)| Reverse(self.runs[r].rank));
            let mut layers: Vec<(usize, [Option<Side>; 2])> = Vec::new();
            for (i, r) in covering {
                let sides = self.sides[r].map(|s| s.filter(|s| s.ramp.from <= from && to <= s.ramp.end()));
                layers.push((i, sides));
                if sides.iter().all(Option::is_none) {
                    break;
                }
            }
            let mut weights = vec![Vec::new(); layers.len()];
            if layers.len() > 1 || layers.iter().any(|(_, sides)| sides.iter().any(Option::is_some)) {
                for w in &mut weights {
                    w.reserve_exact((to - from) as usize);
                }
                for t in from..to {
                    let mut shown = 1.0f64;
                    for ((_, sides), w) in layers.iter().zip(&mut weights) {
                        let gain = sides.iter().flatten().fold(1.0, |g, s| g * s.ramp.gain(t));
                        w.push((gain * shown) as f32);
                        shown *= 1.0 - sides.iter().flatten().fold(1.0, |a, s| a * s.opacity(t));
                    }
                }
            }
            for ((i, _), weight) in layers.into_iter().zip(weights) {
                let (fade_in, fade_out) = self.own[i];
                heard.push(Heard { clip: i, fade_in, fade_out, from, to, weight });
            }
        }
        heard
    }
}

#[cfg(test)]
#[path = "overlap_tests.rs"]
mod tests;
