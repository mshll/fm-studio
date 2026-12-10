// Adapted from Howl (MIT, Copyright (c) 2026 Ryan Vogel): apps/howl/src/view.rs
use crate::editor::Viewport;
use crate::theme;
use rune::{El, LineCap, Shape, canvas, el, text};

const TICK_STEPS: [f64; 28] = [
    0.00001, 0.00002, 0.00005, 0.0001, 0.0002, 0.0005, 0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0,
    30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0,
];
const MIN_TICK_GAP: f64 = 90.0;
const LABEL_X: f32 = 4.0;
const LABEL_Y: f32 = 4.0;
const TICK_TOP: f32 = 14.0;

pub struct Label {
    pub x: f32,
    pub text: String,
}

pub fn step(rate: f64, frames_per_point: f64) -> f64 {
    TICK_STEPS.iter().copied().find(|t| t * rate / frames_per_point >= MIN_TICK_GAP).unwrap_or(3600.0)
}

pub fn label(seconds: f64, step: f64) -> String {
    let m = (seconds / 60.0).floor();
    let sec = seconds - m * 60.0;
    let decimals = if step >= 1.0 {
        0
    } else if step >= 0.1 {
        1
    } else if step >= 0.01 {
        2
    } else if step >= 0.001 {
        3
    } else if step >= 0.0001 {
        4
    } else {
        5
    };
    if decimals == 0 { format!("{m}:{:02}", sec.round()) } else { format!("{m}:{sec:0w$.d$}", w = decimals + 3, d = decimals) }
}

fn ticks(v: &Viewport, rate: f64) -> (f64, Vec<f64>) {
    let step = step(rate, v.frames_per_point);
    let step_frames = step * rate;
    let first = (v.start / step_frames).floor() as u64;
    let last = ((v.start + v.visible()) / step_frames).ceil() as u64;
    (step, (first..=last).map(|i| i as f64 * step_frames).collect())
}

pub fn labels(v: &Viewport, rate: f64, covered: &[(f32, f32)]) -> Vec<Label> {
    let (step, frames) = ticks(v, rate);
    frames
        .into_iter()
        .map(|frame| Label { x: v.x_of(frame), text: label(frame / rate, step) })
        .filter(|l| {
            let left = l.x + LABEL_X;
            let right = left + rune::text::measure(&l.text, &[], theme::SMALL, None).0;
            !covered.iter().any(|&(a, b)| left < b && a < right)
        })
        .collect()
}

pub fn scale(v: &Viewport, rate: f64, covered: &[(f32, f32)]) -> El {
    let (_, frames) = ticks(v, rate);
    let lines = frames
        .into_iter()
        .map(|f| v.x_of(f))
        .fold(Shape::new(), |shape, x| shape.line([x, TICK_TOP], [x, theme::RULER_H], 1.0, LineCap::Butt, theme::HAIRLINE));
    let texts = labels(v, rate, covered).into_iter().map(|l| {
        text(l.text.clone())
            .key(format!("ruler-label-{}", l.text))
            .font(theme::SMALL)
            .color(theme::INK_DIM)
            .absolute(l.x + LABEL_X, LABEL_Y)
    });
    el().w_full()
        .h(theme::RULER_H)
        .absolute(0.0, 0.0)
        .child(canvas(lines.view_box(v.width.max(1.0), theme::RULER_H)).absolute(0.0, 0.0).w_full().h(theme::RULER_H))
        .children(texts)
}

#[cfg(test)]
#[path = "ruler_tests.rs"]
mod tests;
