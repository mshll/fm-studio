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
    pub selection: Option<Selection>,
}

pub fn shape(v: &WaveView, [w, h]: [f32; 2], scale: f32) -> Shape {
    let channels = v.session.channels.max(1);
    let columns = (w * scale).ceil().max(1.0) as usize;
    let step = 1.0 / scale;
    let frames_per_px = v.viewport.frames_per_point / f64::from(scale);
    let lane_h = h / channels as f32;
    let mut s = band(v.selection, &v.viewport, [w, h], step);

    for ch in 0..channels {
        let top = ch as f32 * lane_h;
        let mid = top + lane_h / 2.0;
        let amp = lane_h / 2.0 - 2.0;
        let cols = v.session.columns(ch, v.viewport.start, frames_per_px, columns);
        s = s.line([0.0, mid], [w, mid], step, LineCap::Butt, theme::CENTER_LINE);
        for (i, p) in cols.iter().enumerate() {
            let hi = mid - p.max.clamp(-1.0, 1.0) * amp;
            let lo = (mid - p.min.clamp(-1.0, 1.0) * amp).max(hi + step);
            s = s.rect([i as f32 * step, hi, step, lo - hi], theme::WAVE);
        }
        if ch > 0 {
            s = s.line([0.0, top], [w, top], step, LineCap::Butt, theme::HAIRLINE);
        }
    }

    s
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

pub fn live_shape(columns: &[Vec<Option<Peak>>], at: u64, v: &Viewport, channels: usize, [w, h]: [f32; 2]) -> Shape {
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
            let hi = mid - p.max.clamp(-1.0, 1.0) * amp;
            let lo = (mid - p.min.clamp(-1.0, 1.0) * amp).max(hi + 1.0);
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
