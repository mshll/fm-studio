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

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Factor {
    Gain(Ramp),
    Reveal([Option<Side>; 2]),
}

pub(crate) fn weight(factors: &[Factor], t: u64) -> f32 {
    let w = factors.iter().fold(1.0, |w, f| match f {
        Factor::Gain(ramp) => w * ramp.gain(t),
        Factor::Reveal(sides) => w * (1.0 - sides.iter().flatten().fold(1.0, |a, s| a * s.opacity(t))),
    });
    w as f32
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Heard {
    pub clip: usize,
    pub fade_in: Fade,
    pub fade_out: Fade,
    pub from: u64,
    pub to: u64,
    pub weight: Vec<Factor>,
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

struct Layout {
    runs: Vec<Run>,
    run_of: Vec<Option<usize>>,
    sides: Vec<[Option<Side>; 2]>,
    backs: Vec<[Option<usize>; 2]>,
}

impl Layout {
    fn of(clips: &[Clip]) -> Layout {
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
        let mut layout = Layout { sides: vec![[None; 2]; runs.len()], backs: vec![[None; 2]; runs.len()], runs, run_of };
        for f in 0..layout.runs.len() {
            for edge in Edge::BOTH {
                layout.side(clips, f, edge);
            }
        }
        layout
    }

    fn behind(&self, f: usize, edge: Edge) -> impl Iterator<Item = usize> + '_ {
        let front = &self.runs[f];
        self.runs.iter().enumerate().filter_map(move |(b, run)| {
            let partial = match edge {
                Edge::Start => run.at < front.at && front.at < run.end && run.end < front.end,
                Edge::End => front.at < run.at && run.at < front.end && front.end < run.end,
            };
            (partial && run.rank < front.rank).then_some(b)
        })
    }

    fn side(&mut self, clips: &[Clip], f: usize, edge: Edge) {
        let piece = &clips[self.runs[f].edge(edge)];
        let join = piece.join(edge);
        if !join.crossfade {
            return;
        }
        let behind: Vec<usize> = self.behind(f, edge).collect();
        let partner = match edge {
            Edge::Start => behind.iter().copied().max_by_key(|&b| (self.runs[b].end, self.runs[b].rank)),
            Edge::End => behind.iter().copied().min_by_key(|&b| (self.runs[b].at, Reverse(self.runs[b].rank))),
        };
        let Some(partner) = partner else { return };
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
        for b in behind {
            let overlap = |g: usize| match edge {
                Edge::Start => self.runs[b].end - self.runs[g].at,
                Edge::End => self.runs[g].end - self.runs[b].at,
            };
            let current = self.backs[b][edge.facing().index()];
            if current.is_none_or(|g| (overlap(g), self.runs[g].rank) < (overlap(f), self.runs[f].rank)) {
                self.backs[b][edge.facing().index()] = Some(f);
            }
        }
    }

    fn crossed(&self, r: usize, edge: Edge) -> bool {
        self.sides[r][edge.index()].is_some() || self.backs[r][edge.index()].is_some()
    }

    fn own(&self, clips: &[Clip], i: usize) -> (Fade, Fade) {
        let c = &clips[i];
        let Some(r) = self.run_of[i] else { return (c.fade_in, c.fade_out) };
        let pick = |edge: Edge| if self.crossed(r, edge) { c.fade(edge).emptied() } else { c.fade(edge) };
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
        let Some(r) = self.run_of[i] else { return (c.fade_in, c.fade_out) };
        let run = &self.runs[r];
        let (fade_in, fade_out) = self.own(clips, i);
        let shown = |edge: Edge, own: Fade| {
            if run.edge(edge) != i {
                return own;
            }
            let len = match (self.sides[r][edge.index()], self.backs[r][edge.index()]) {
                (Some(side), _) => side.ramp.len,
                (None, Some(f)) => match edge {
                    Edge::Start => self.runs[f].end - run.at,
                    Edge::End => run.end - self.runs[f].at,
                },
                (None, None) => return own,
            };
            Fade { len: len.min(c.len), ..own }
        };
        (shown(Edge::Start, fade_in), shown(Edge::End, fade_out))
    }
}

fn near(clips: &[Clip], from: u64, to: u64) -> impl Iterator<Item = usize> + '_ {
    let upper = clips.partition_point(|c| c.at < to);
    (0..upper).filter(move |&i| clips[i].end() > from)
}

pub(crate) fn heard(clips: &[Clip], start: u64, end: u64) -> Vec<Heard> {
    let layout = Layout::of(clips);
    let near: Vec<usize> = near(clips, start, end).filter(|&i| layout.run_of[i].is_some()).collect();
    let mut cuts: Vec<u64> =
        near.iter().flat_map(|&i| [clips[i].at, clips[i].end()]).filter(|&x| x > start && x < end).chain([start, end]).collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut heard = Vec::new();
    for w in cuts.windows(2) {
        let (from, to) = (w[0], w[1]);
        let mut covering: Vec<(usize, usize)> =
            near.iter().filter(|&&i| clips[i].at <= from && clips[i].end() >= to).filter_map(|&i| Some((i, layout.run_of[i]?))).collect();
        covering.sort_by_key(|&(_, r)| Reverse(layout.runs[r].rank));
        let mut reveals: Vec<Factor> = Vec::new();
        for (i, r) in covering {
            let sides = layout.sides[r].map(|s| s.filter(|s| s.ramp.from <= from && to <= s.ramp.end()));
            let mut weight: Vec<Factor> = sides.iter().flatten().map(|s| Factor::Gain(s.ramp)).collect();
            weight.extend_from_slice(&reveals);
            let (fade_in, fade_out) = layout.own(clips, i);
            heard.push(Heard { clip: i, fade_in, fade_out, from, to, weight });
            if sides.iter().all(Option::is_none) {
                break;
            }
            reveals.push(Factor::Reveal(sides));
        }
    }
    heard
}

#[cfg(test)]
#[path = "overlap_tests.rs"]
mod tests;
