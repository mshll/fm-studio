use crate::editor::{Selection, Viewport};
use crate::theme;
use rune::{LineCap, Shape};
use std::sync::Arc;
use fm_studio_engine::Session;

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
    let mut s = Shape::new();

    if let Some(sel) = v.selection {
        let a = v.viewport.x_of(sel.start as f64).clamp(0.0, w);
        let b = v.viewport.x_of(sel.end as f64).clamp(0.0, w);
        s = s.rect([a, 0.0, (b - a).max(step), h], theme::SELECTION);
    }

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
