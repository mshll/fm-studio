use fm_studio_engine::{CURVE_MAX_DB, CURVE_MIN_DB, Curve, DYNAMICS_PROCESSING_VALUES, MAX_POINTS, MIN_POINTS, POINT_COUNT};

pub const HIT_RADIUS: f32 = 9.0;
pub const MIN_GAP_DB: f32 = 0.1;
pub const GRID_DB: f32 = 10.0;
pub const SLOTS: usize = DYNAMICS_PROCESSING_VALUES - POINT_COUNT;
const SPAN_DB: f32 = CURVE_MAX_DB - CURVE_MIN_DB;
const FINE: f32 = 0.1;

pub type Point = (f32, f32);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axes {
    pub w: f32,
    pub h: f32,
}

impl Axes {
    pub fn x(&self, db: f32) -> f32 {
        frac(db) * self.w
    }

    pub fn y(&self, db: f32) -> f32 {
        (1.0 - frac(db)) * self.h
    }

    pub fn in_db(&self, x: f32) -> f32 {
        CURVE_MIN_DB + (x / self.w).clamp(0.0, 1.0) * SPAN_DB
    }

    pub fn out_db(&self, y: f32) -> f32 {
        CURVE_MIN_DB + (1.0 - y / self.h).clamp(0.0, 1.0) * SPAN_DB
    }
}

fn frac(db: f32) -> f32 {
    ((db - CURVE_MIN_DB) / SPAN_DB).clamp(0.0, 1.0)
}

pub fn grid() -> impl Iterator<Item = f32> {
    let lines = (SPAN_DB / GRID_DB).round() as usize;
    (0..=lines).map(|k| CURVE_MIN_DB + k as f32 * GRID_DB)
}

pub fn hit(points: &[Point], axes: &Axes, x: f32, y: f32) -> Option<usize> {
    points
        .iter()
        .enumerate()
        .map(|(i, p)| (i, (axes.x(p.0) - x).hypot(axes.y(p.1) - y)))
        .filter(|(_, d)| *d <= HIT_RADIUS)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

pub fn insert(points: &[Point], at: Point) -> Option<(Vec<Point>, usize)> {
    if points.len() >= MAX_POINTS {
        return None;
    }
    let i = points.iter().position(|p| p.0 > at.0).filter(|i| *i > 0)?;
    let (lo, hi) = (points[i - 1].0 + MIN_GAP_DB, points[i].0 - MIN_GAP_DB);
    if lo > hi {
        return None;
    }
    let mut next = points.to_vec();
    next.insert(i, (at.0.clamp(lo, hi), at.1.clamp(CURVE_MIN_DB, CURVE_MAX_DB)));
    Some((next, i))
}

pub fn remove(points: &[Point], i: usize) -> Option<Vec<Point>> {
    if i == 0 || i + 1 >= points.len() || points.len() <= MIN_POINTS {
        return None;
    }
    let mut next = points.to_vec();
    next.remove(i);
    Some(next)
}

pub fn place(points: &[Point], i: usize, at: Point) -> Point {
    let last = points.len().saturating_sub(1);
    let input = match i {
        0 => CURVE_MIN_DB,
        _ if i >= last => CURVE_MAX_DB,
        _ => {
            let (lo, hi) = (points[i - 1].0 + MIN_GAP_DB, points[i + 1].0 - MIN_GAP_DB);
            if lo > hi { (points[i - 1].0 + points[i + 1].0) / 2.0 } else { at.0.clamp(lo, hi) }
        }
    };
    (input, at.1.clamp(CURVE_MIN_DB, CURVE_MAX_DB))
}

pub fn dragged(grab: &Grab, axes: &Axes, (dx, dy): (f32, f32), fine: bool) -> Point {
    let k = if fine { FINE } else { 1.0 };
    (axes.in_db(grab.x + dx * k), axes.out_db(grab.y + dy * k))
}

pub fn curve(points: &[Point], spline: bool, axes: &Axes, samples: usize) -> Vec<[f32; 2]> {
    let c = Curve::new(points, spline);
    (0..samples)
        .map(|k| {
            let x = k as f32 / (samples.max(2) - 1) as f32 * axes.w;
            [x, axes.y(c.out_db(axes.in_db(x)))]
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grab {
    pub index: usize,
    pub x: f32,
    pub y: f32,
    pub before: [f32; SLOTS],
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CurveEdit {
    pub grab: Option<Grab>,
    pub hover: Option<usize>,
}

impl CurveEdit {
    pub fn shown(&self) -> Option<usize> {
        self.grab.map(|g| g.index).or(self.hover)
    }
}

#[cfg(test)]
#[path = "curve_graph_tests.rs"]
mod tests;
