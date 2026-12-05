use crate::db_to_gain;

pub const MAX_ENVELOPE_DB: f32 = 15.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub pos: u64,
    pub value: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Envelope {
    pub points: Vec<Point>,
}

impl Envelope {
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn value_at(&self, pos: u64, default: f32) -> f32 {
        let points = &self.points;
        let Some(first) = points.first() else { return default };
        let i = points.partition_point(|p| p.pos <= pos);
        match (i.checked_sub(1).map(|j| points[j]), points.get(i).copied()) {
            (None, _) => first.value,
            (Some(a), None) => a.value,
            (Some(a), Some(b)) => lerp(a, b, pos),
        }
    }

    pub fn fill(&self, from: u64, out: &mut [f32], default: f32) {
        let points = &self.points;
        if points.is_empty() {
            out.fill(default);
            return;
        }
        let mut next = points.partition_point(|p| p.pos <= from);
        for (k, v) in out.iter_mut().enumerate() {
            let pos = from + k as u64;
            while points.get(next).is_some_and(|p| p.pos <= pos) {
                next += 1;
            }
            *v = match (next.checked_sub(1).map(|j| points[j]), points.get(next).copied()) {
                (None, Some(b)) => b.value,
                (Some(a), None) => a.value,
                (Some(a), Some(b)) => lerp(a, b, pos),
                (None, None) => default,
            };
        }
    }

    pub fn insert(&mut self, pos: u64, value: f32) -> usize {
        let i = self.points.partition_point(|p| p.pos < pos);
        match self.points.get_mut(i) {
            Some(p) if p.pos == pos => p.value = value,
            _ => self.points.insert(i, Point { pos, value }),
        }
        i
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.points.len() {
            self.points.remove(i);
        }
    }

    pub fn move_point(&mut self, i: usize, pos: u64, value: f32) -> usize {
        if i >= self.points.len() {
            return i;
        }
        let lo = i.checked_sub(1).map_or(0, |j| self.points[j].pos + 1);
        let hi = self.points.get(i + 1).map_or(u64::MAX, |p| p.pos.saturating_sub(1));
        self.points[i] = Point { pos: pos.clamp(lo, hi.max(lo)), value };
        i
    }
}

fn lerp(a: Point, b: Point, pos: u64) -> f32 {
    let t = (pos - a.pos) as f64 / (b.pos - a.pos) as f64;
    (f64::from(a.value) + (f64::from(b.value) - f64::from(a.value)) * t) as f32
}

pub fn max_envelope_gain() -> f32 {
    db_to_gain(MAX_ENVELOPE_DB)
}

#[cfg(test)]
#[path = "envelope_tests.rs"]
mod tests;
