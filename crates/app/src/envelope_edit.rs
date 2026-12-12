use crate::editor::Viewport;
use fm_studio_engine::{Clip, Envelope, MAX_ENVELOPE_DB, Track, db_to_gain, gain_to_db, max_envelope_gain};

pub const FLOOR_DB: f32 = -48.0;
pub const TOP: f32 = 18.0;
pub const BOTTOM_INSET: f32 = 4.0;
pub const LINE_SLOP: f32 = 4.0;
pub const POINT_SLOP: f32 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Line {
    Volume,
    Pan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub clip: usize,
    pub line: Line,
    pub point: Option<usize>,
}

impl Line {
    pub fn envelope(self, clip: &Clip) -> &Envelope {
        match self {
            Line::Volume => &clip.volume,
            Line::Pan => &clip.pan,
        }
    }

    pub fn envelope_mut(self, clip: &mut Clip) -> &mut Envelope {
        match self {
            Line::Volume => &mut clip.volume,
            Line::Pan => &mut clip.pan,
        }
    }

    pub fn default_value(self) -> f32 {
        match self {
            Line::Volume => 1.0,
            Line::Pan => 0.0,
        }
    }

    pub fn frac(self, value: f32) -> f32 {
        match self {
            Line::Volume if value <= 0.0 => 1.0,
            Line::Volume => ((MAX_ENVELOPE_DB - gain_to_db(value)) / (MAX_ENVELOPE_DB - FLOOR_DB)).clamp(0.0, 1.0),
            Line::Pan => ((value + 1.0) / 2.0).clamp(0.0, 1.0),
        }
    }

    pub fn value(self, frac: f32) -> f32 {
        let frac = frac.clamp(0.0, 1.0);
        match self {
            Line::Volume if frac >= 1.0 => 0.0,
            Line::Volume => db_to_gain(MAX_ENVELOPE_DB - frac * (MAX_ENVELOPE_DB - FLOOR_DB)).min(max_envelope_gain()),
            Line::Pan => frac * 2.0 - 1.0,
        }
    }
}

pub fn height(lane_h: f32) -> f32 {
    (lane_h - TOP - BOTTOM_INSET).max(1.0)
}

pub fn y_of(line: Line, value: f32, lane_h: f32) -> f32 {
    TOP + line.frac(value) * height(lane_h)
}

pub fn value_at_y(line: Line, y: f32, lane_h: f32) -> f32 {
    line.value((y - TOP) / height(lane_h))
}

pub fn pos_at(clip: &Clip, frame: i64) -> u64 {
    let into = (frame - clip.at as i64).clamp(0, clip.len as i64) as u64;
    clip.offset + into
}

pub fn frame_of(clip: &Clip, pos: u64) -> Option<u64> {
    (pos >= clip.offset && pos <= clip.offset + clip.len).then(|| clip.at + (pos - clip.offset))
}

pub fn polyline(line: Line, clip: &Clip, v: &Viewport, lane_h: f32) -> Vec<[f32; 2]> {
    let env = line.envelope(clip);
    let default = line.default_value();
    let point = |frame: u64, value: f32| [v.x_of(frame as f64), y_of(line, value, lane_h)];
    let mut out = vec![point(clip.at, env.value_at(clip.offset, default))];
    out.extend(env.points.iter().filter_map(|p| Some(point(frame_of(clip, p.pos)?, p.value))));
    out.push(point(clip.end(), env.value_at(clip.offset + clip.len, default)));
    out
}

pub fn points(line: Line, clip: &Clip, v: &Viewport, lane_h: f32) -> Vec<(usize, [f32; 2])> {
    line.envelope(clip)
        .points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| Some((i, [v.x_of(frame_of(clip, p.pos)? as f64), y_of(line, p.value, lane_h)])))
        .collect()
}

pub fn lines(stereo: bool) -> &'static [Line] {
    if stereo { &[Line::Volume, Line::Pan] } else { &[Line::Volume] }
}

pub fn hit(track: &Track, v: &Viewport, x: f32, y: f32, lane_h: f32, stereo: bool) -> Option<Hit> {
    let c = track.front_order().into_iter().rev().find(|&i| {
        let c = &track.clips[i];
        c.source.is_some() && x >= v.x_of(c.at as f64) && x <= v.x_of(c.end() as f64)
    })?;
    let clip = &track.clips[c];
    let near = |p: [f32; 2]| (p[0] - x).abs() <= POINT_SLOP && (p[1] - y).abs() <= POINT_SLOP;
    for &line in lines(stereo) {
        if let Some((i, _)) = points(line, clip, v, lane_h).into_iter().find(|(_, p)| near(*p)) {
            return Some(Hit { clip: c, line, point: Some(i) });
        }
    }
    let frame = v.frame_at(x).round() as i64;
    let pos = pos_at(clip, frame);
    lines(stereo)
        .iter()
        .map(|&line| (line, (y_of(line, line.envelope(clip).value_at(pos, line.default_value()), lane_h) - y).abs()))
        .filter(|(_, d)| *d <= LINE_SLOP)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(line, _)| Hit { clip: c, line, point: None })
}

#[cfg(test)]
#[path = "envelope_edit_tests.rs"]
mod tests;
