use crate::editor::{Selection, Viewport};
use crate::handles::FadeDrag;
use crate::record::live_column;
use crate::theme;
use fm_studio_engine::{Peak, Session};
use rune::{LineCap, Shape};
use std::sync::Arc;

const CURVE_STEPS: usize = 96;

pub struct WaveView {
    pub session: Arc<Session>,
    pub viewport: Viewport,
    pub zoom: u8,
}

const MARK_GAP: f32 = 14.0;
const EXTRA_MARKS: [f32; 3] = [-12.0, -3.0, -18.0];
pub const MAX_ZOOM: u8 = 6;

pub fn gain(zoom: u8) -> f32 {
    2f32.powi(i32::from(zoom))
}

fn scaled(level: f32, gain: f32) -> f32 {
    (level * gain).clamp(-1.0, 1.0)
}

pub fn shape(v: &WaveView, [w, h]: [f32; 2], scale: f32) -> Shape {
    let channels = v.session.channels.max(1);
    let columns = (w * scale).ceil().max(1.0) as usize;
    let step = 1.0 / scale;
    let frames_per_px = v.viewport.frames_per_point / f64::from(scale);
    let lane_h = h / channels as f32;
    let marks = db_marks(lane_h, v.zoom);
    let gain = gain(v.zoom);
    let mut s = Shape::new();

    for ch in 0..channels {
        let top = ch as f32 * lane_h;
        let mid = top + lane_h / 2.0;
        let amp = lane_h / 2.0 - 2.0;
        for &(y, _) in marks.iter().filter(|(_, label)| *label != "−∞") {
            s = s.line([0.0, top + y], [w, top + y], step, LineCap::Butt, theme::GUIDE);
        }
        s = s.line([0.0, mid], [w, mid], step, LineCap::Butt, theme::CENTER_LINE);
        if frames_per_px < 1.0 {
            let points = sample_points(&v.session, ch, &v.viewport, w, mid, amp, gain);
            if frames_per_px < 0.2 {
                for &[x, y] in &points {
                    s = s.rounded_rect([x - 1.5, y - 1.5, 3.0, 3.0], 1.5, theme::WAVE);
                }
            }
            s = s.stroke(points, 1.5, theme::WAVE);
        } else {
            let cols = v.session.columns(ch, v.viewport.start, frames_per_px, columns);
            for (i, p) in cols.iter().enumerate() {
                let hi = mid - scaled(p.max, gain) * amp;
                let lo = (mid - scaled(p.min, gain) * amp).max(hi + step);
                s = s.rect([i as f32 * step, hi, step, lo - hi], theme::WAVE);
            }
        }
        if ch > 0 {
            s = s.line([0.0, top], [w, top], step, LineCap::Butt, theme::HAIRLINE);
        }
    }

    s
}

// Adapted from Howl (MIT, Copyright (c) 2026 Ryan Vogel): apps/howl/src/wave.rs
fn sample_points(session: &Session, ch: usize, v: &Viewport, w: f32, mid: f32, amp: f32, gain: f32) -> Vec<[f32; 2]> {
    let first = v.start.floor().max(0.0) as u64;
    let last = ((v.start + f64::from(w) * v.frames_per_point).ceil() as u64 + 1).min(session.frames());
    let count = last.saturating_sub(first) as usize;
    session
        .columns(ch, first as f64, 1.0, count)
        .iter()
        .enumerate()
        .map(|(i, p)| [v.x_of((first + i as u64) as f64), mid - scaled(p.max, gain) * amp])
        .collect()
}

pub fn overview(session: &Session, [w, h]: [f32; 2], scale: f32) -> Shape {
    let frames = session.frames();
    let mut s = Shape::new();
    if frames == 0 {
        return s;
    }
    let columns = (w * scale).ceil().max(1.0) as usize;
    let step = 1.0 / scale;
    let frames_per_px = frames as f64 / columns as f64;
    let mid = h / 2.0;
    let amp = h / 2.0 - 2.0;
    let lanes: Vec<Vec<Peak>> = (0..session.channels.max(1)).map(|ch| session.columns(ch, 0.0, frames_per_px, columns)).collect();
    for i in 0..columns {
        let max = lanes.iter().map(|l| l[i].max).fold(f32::NEG_INFINITY, f32::max);
        let min = lanes.iter().map(|l| l[i].min).fold(f32::INFINITY, f32::min);
        let hi = mid - max.clamp(-1.0, 1.0) * amp;
        let lo = (mid - min.clamp(-1.0, 1.0) * amp).max(hi + step);
        s = s.rect([i as f32 * step, hi, step, lo - hi], theme::WAVE_DIM);
    }
    s
}

pub fn db_marks(lane_h: f32, zoom: u8) -> Vec<(f32, String)> {
    let mid = lane_h / 2.0;
    let amp = lane_h / 2.0 - 2.0;
    let gain = gain(zoom);
    let shift = 6.0 * f32::from(zoom);
    let at = |db: f32| 10f32.powf(db / 20.0) * gain * amp;
    let label = |db: f32| format!("−{}", -db);
    let six = -6.0 - shift;
    let mut marks = vec![(mid - at(six), label(six)), (mid, "−∞".to_string()), (mid + at(six), label(six))];
    for db in EXTRA_MARKS.map(|db| db - shift) {
        let pair = [(mid - at(db), label(db)), (mid + at(db), label(db))];
        let fits = |y: f32| y >= MARK_GAP / 2.0 && marks.iter().all(|(m, _)| (m - y).abs() >= MARK_GAP);
        if pair.iter().all(|(y, _)| fits(*y)) {
            marks.extend(pair);
        }
    }
    marks.sort_by(|a, b| a.0.total_cmp(&b.0));
    marks
}

pub fn band(selection: Option<Selection>, v: &Viewport, [w, h]: [f32; 2], step: f32) -> Shape {
    let s = Shape::new();
    let Some(sel) = selection else { return s };
    let a = v.x_of(sel.start as f64).clamp(0.0, w);
    let b = v.x_of(sel.end as f64).clamp(0.0, w);
    s.rect([a, 0.0, (b - a).max(step), h], theme::SELECTION)
}

pub fn live_columns(live: &[Vec<Peak>], at: u64, v: &Viewport, n: usize) -> Vec<Vec<Option<Peak>>> {
    live.iter()
        .map(|base| {
            (0..n)
                .map(|i| {
                    let a = v.frame_at(i as f32);
                    live_column(base, at, a, a + v.frames_per_point)
                })
                .collect()
        })
        .collect()
}

pub fn live_shape(columns: &[Vec<Option<Peak>>], at: u64, v: &Viewport, channels: usize, zoom: u8, [w, h]: [f32; 2]) -> Shape {
    let gain = gain(zoom);
    let channels = channels.max(1);
    let lane_h = h / channels as f32;
    let mut s = Shape::new();
    let start = v.x_of(at as f64).clamp(0.0, w);
    let end = columns.first().and_then(|c| c.iter().rposition(Option::is_some)).map_or(start, |i| i as f32 + 1.0);
    if end > start {
        s = s.rect([start, 0.0, end - start, h], theme::LANE);
    }
    for ch in 0..channels {
        let Some(cols) = columns.get(ch % columns.len().max(1)) else { break };
        let mid = ch as f32 * lane_h + lane_h / 2.0;
        let amp = lane_h / 2.0 - 2.0;
        s = s.line([start, mid], [end.max(start), mid], 1.0, LineCap::Butt, theme::CENTER_LINE);
        for (i, p) in cols.iter().enumerate() {
            let Some(p) = p else { continue };
            let hi = mid - scaled(p.max, gain) * amp;
            let lo = (mid - scaled(p.min, gain) * amp).max(hi + 1.0);
            s = s.rect([i as f32, hi, 1.0, lo - hi], theme::WAVE);
        }
        if ch > 0 {
            s = s.line([start, ch as f32 * lane_h], [end, ch as f32 * lane_h], 1.0, LineCap::Butt, theme::HAIRLINE);
        }
    }
    s
}

pub fn fade_shape(drag: &FadeDrag, frames: u64, v: &Viewport, [w, h]: [f32; 2]) -> Shape {
    let span = drag.span(frames);
    let mut s = Shape::new();
    if drag.len < 2 {
        return s;
    }
    let point = |k: usize| {
        let i = (k as u64 * (drag.len - 1)) / CURVE_STEPS as u64;
        let x = v.x_of((span.start + i) as f64);
        [x, h - drag.gain(i) * h]
    };
    let a = v.x_of(span.start as f64).clamp(0.0, w);
    let b = v.x_of(span.end as f64).clamp(0.0, w);
    s = s.rect([a, 0.0, (b - a).max(1.0), h], theme::FADE_SHADE);
    for k in 0..CURVE_STEPS {
        s = s.line(point(k), point(k + 1), 1.5, LineCap::Round, theme::INK);
    }
    s
}

#[cfg(test)]
#[path = "wave_tests.rs"]
mod tests;
