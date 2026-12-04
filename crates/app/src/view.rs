use crate::app::{Doc, State};
use crate::editor::timecode;
use crate::theme;
use crate::wave::{self, WaveView};
use rune::{Cx, El, FileDialogOptions, LineCap, Phase, Shape, Tx, WheelEvent, canvas, canvas_with, col, el, memo, row, text};
use std::sync::Arc;

const TICK_STEPS: [f64; 22] = [
    0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0,
    600.0, 900.0, 1800.0, 3600.0,
];
const MIN_TICK_GAP: f64 = 90.0;

pub fn view(s: &State, _: &mut Cx<State>) -> El {
    s.sync_live();
    col()
        .w_full()
        .h_full()
        .fill(theme::GROUND)
        .child(toolbar(s))
        .child(hairline())
        .child(ruler(s))
        .child(body(s))
        .child(hairline())
        .child(status(s))
}

pub fn open_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Open audio".into(),
        filters: vec![(
            "Audio".into(),
            ["wav", "mp3", "flac", "ogg", "m4a", "aac", "aif", "aiff"].map(String::from).to_vec(),
        )],
        ..FileDialogOptions::default()
    };
    tx.open_files(options, |s: &mut State, picked, _| match picked {
        Ok(Some(paths)) => {
            if let Some(p) = paths.into_iter().next() {
                s.open(p);
            }
        }
        Ok(None) => {}
        Err(e) => s.error = Some(format!("The file dialog failed: {e}")),
    });
}

fn hairline() -> El {
    el().w_full().h(1.0).fill(theme::HAIRLINE)
}

fn button(key: &str, label: &str, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(28.0)
        .px(12.0)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL)
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(on)
        .child(text(label).font(theme::LABEL).color(theme::INK))
}

fn toolbar(s: &State) -> El {
    let playing = s.playhead.is_some();
    let mut bar = row()
        .w_full()
        .h(theme::BAR_H)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .child(button("open", "Open", |_, tx| open_dialog(tx)));
    if s.doc.is_some() {
        bar = bar
            .child(button("play", if playing { "Stop" } else { "Play" }, |s, _| s.toggle_play()))
            .child(el().w(12.0))
            .child(text(timecode(s.marker(), s.doc.as_ref().map_or(1, Doc::rate))).live_text(&s.live_time).min_w(150.0).font(theme::TIME).color(if playing { theme::PLAYHEAD } else { theme::INK }))
            .child(el().grow(1.0))
            .child(button("zoom-out", "−", |s, _| s.zoom(2.0)))
            .child(button("zoom-in", "+", |s, _| s.zoom(0.5)))
            .child(button("zoom-fit", "Fit", |s, _| {
                let frames = s.frames();
                s.viewport.fit(frames);
            }));
    }
    bar
}

fn ruler(s: &State) -> El {
    let mut r = el().w_full().h(theme::RULER_H).clip_soft(0.0);
    let Some(doc) = &s.doc else { return r };
    let rate = f64::from(doc.rate());
    let v = &s.viewport;
    let step = TICK_STEPS
        .iter()
        .copied()
        .find(|t| t * rate / v.frames_per_point >= MIN_TICK_GAP)
        .unwrap_or(3600.0);
    let step_frames = step * rate;
    let first = (v.start / step_frames).floor() as u64;
    let last = ((v.start + v.visible()) / step_frames).ceil() as u64;
    let mut ticks = Shape::new();
    for i in first..=last {
        let frame = i as f64 * step_frames;
        let x = v.x_of(frame);
        ticks = ticks.line([x, 14.0], [x, theme::RULER_H], 1.0, LineCap::Butt, theme::HAIRLINE);
        r = r.child(
            text(ruler_label(frame / rate, step))
                .font(theme::SMALL)
                .color(theme::INK_DIM)
                .absolute(x + 4.0, 4.0),
        );
    }
    r.child(canvas(ticks.view_box(v.width, theme::RULER_H)).absolute(0.0, 0.0).w_full().h(theme::RULER_H))
}

fn ruler_label(seconds: f64, step: f64) -> String {
    let m = (seconds / 60.0).floor();
    let sec = seconds - m * 60.0;
    let decimals = if step >= 1.0 { 0 } else if step >= 0.1 { 1 } else if step >= 0.01 { 2 } else { 3 };
    if decimals == 0 { format!("{m}:{:02}", sec.round()) } else { format!("{m}:{sec:0w$.d$}", w = decimals + 3, d = decimals) }
}

fn body(s: &State) -> El {
    let area = el()
        .key("wave")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(theme::LANE)
        .on_layout(|s: &mut State, rect: [f32; 4]| {
            let first = s.viewport.width <= 1.0;
            s.viewport.width = rect[2];
            if first {
                let frames = s.frames();
                s.viewport.fit(frames);
            }
        })
        .on_drop_files(|s: &mut State, paths: &[std::path::PathBuf], _| {
            if let Some(p) = paths.first() {
                s.open(p.clone());
            }
        });
    match (&s.doc, &s.opening, &s.error) {
        (_, Some(name), _) => area.center().child(text(format!("Opening {name}…")).font(theme::BODY).color(theme::INK_DIM)),
        (None, None, Some(e)) => area.center().child(text(e.clone()).font(theme::BODY).color(theme::DANGER)),
        (None, None, None) => area
            .center()
            .child(text("Drop an audio file here, or press Ctrl+O").font(theme::BODY).color(theme::INK_DIM)),
        (Some(doc), None, _) => area.child(waveform(s, doc)),
    }
}

fn waveform(s: &State, doc: &Doc) -> El {
    let v = &s.viewport;
    let version = (
        Arc::as_ptr(&doc.peaks) as usize,
        v.start.to_bits(),
        v.frames_per_point.to_bits(),
        v.width.to_bits(),
        s.selection.map(|x| (x.start, x.end)),
    );
    let wave = WaveView { peaks: doc.peaks.clone(), viewport: v.clone(), selection: s.selection };
    let lanes = memo("wave-lanes", version, move || {
        canvas_with(move |size, scale| wave::shape(&wave, size, scale)).w_full().h_full()
    });
    let marker = el().key("marker").w(1.0).h_full().fill(theme::PLAYHEAD).absolute(0.0, 0.0).live_offset(&s.live_marker);
    el().key("wave-canvas")
        .w_full()
        .h_full()
        .child(lanes)
        .child(marker)
        .on_drag(|s: &mut State, d: &mut rune::Drag, _| match d.phase {
            Phase::Down => s.press_at(d.x),
            Phase::Move => s.drag_to(d.x),
            Phase::Up => {
                s.drag_to(d.x);
                s.drag_anchor = None;
            }
        })
        .on_wheel(|s: &mut State, e: WheelEvent, _| {
            let frames = s.frames();
            if e.mods.shift || e.dx.abs() > e.dy.abs() {
                let d = if e.dx != 0.0 { e.dx } else { e.dy };
                s.viewport.scroll_by(-d, frames);
            } else if e.precise && !e.mods.cmd {
                s.viewport.scroll_by(-e.dy, frames);
            } else {
                let factor = if e.dy > 0.0 { 0.8 } else { 1.25 };
                s.viewport.zoom_at(e.x, factor, frames);
            }
            true
        })
}

fn status(s: &State) -> El {
    let mut bar = row().w_full().h(theme::STATUS_H).px(12.0).gap(20.0).items_center();
    let Some(doc) = &s.doc else { return bar };
    let rate = doc.rate();
    let data = doc.peaks.data();
    let fact = |label: &str, value: String| {
        row().gap(6.0).child(text(label.to_string()).font(theme::NUM).color(theme::INK_DIM)).child(text(value).font(theme::NUM).color(theme::INK))
    };
    bar = bar.child(text(doc.name.clone()).font(theme::NUM).color(theme::INK).truncate());
    if let Some(sel) = s.selection {
        bar = bar
            .child(fact("Start", timecode(sel.start, rate)))
            .child(fact("End", timecode(sel.end, rate)))
            .child(fact("Duration", timecode(sel.len(), rate)));
    }
    bar = bar.child(el().grow(1.0));
    let channels = match data.channels.len() {
        1 => "Mono".to_string(),
        2 => "Stereo".to_string(),
        n => format!("{n} ch"),
    };
    bar = bar
        .child(text(format!("{} Hz", rate)).font(theme::NUM).color(theme::INK_DIM))
        .child(text(channels).font(theme::NUM).color(theme::INK_DIM))
        .child(text(timecode(doc.frames(), rate)).font(theme::NUM).color(theme::INK_DIM));
    if let Some(p) = &s.player {
        bar = bar.child(text(p.device.clone()).font(theme::NUM).color(theme::INK_DIM).truncate());
    }
    if let Some(e) = &s.error {
        bar = bar.child(text(e.clone()).font(theme::NUM).color(theme::DANGER).truncate());
    }
    bar
}
