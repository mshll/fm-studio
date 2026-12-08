use crate::app::State;
use crate::dialog::{Configure, Dialog, format_number};
use crate::dialog_view::{changed, dialog_param};
use crate::effect_window::segmented;
use crate::eq_graph::{self, Axes, Grab, Handle};
use crate::param_control::{Access, DIALOG, control, nudge, value_control};
use crate::sheet_view::checkbox;
use crate::theme;
use fm_studio_engine::{BandKind, Mastering, MasteringBand};
use rune::{Drag, El, LineCap, Phase, Shape, Tx, WheelEvent, canvas, col, el, row, text};

pub const WIDTH: f32 = 860.0;
const GRAPH_W: f32 = 370.0;
const GRAPH_H: f32 = 200.0;
const TOP_HZ: f32 = 20_000.0;
const TOP_DB: f32 = 15.0;
const BOTTOM_DB: f32 = -30.0;
const MID_DB: f32 = (TOP_DB + BOTTOM_DB) / 2.0;
const GRID_DB: usize = 5;
const LABEL_DB: i32 = 15;
const DB_LABEL_W: f32 = 28.0;
const FREQ_LABEL_H: f32 = 16.0;
const CURVE_POINTS: usize = 200;
const HANDLE: f32 = 8.0;
const ENABLE_W: f32 = 140.0;
const FIELD_W: f32 = 86.0;
const ROW_H: f32 = 28.0;
const COLUMN_GAP: f32 = 24.0;
const DEFAULT_RATE: u32 = 48_000;
const BANDS: [(&str, &str, BandKind); 3] =
    [("Low Shelf Enable", "L", BandKind::LowShelf), ("Peaking Enable", "P", BandKind::Peak), ("High Shelf Enable", "H", BandKind::HighShelf)];
const SIDE: Access = Access { label_w: 64.0, slider_w: 200.0, ..DIALOG };
const GROUPS: [(&str, usize); 5] = [("Reverb", 9), ("Exciter", EXCITER), ("Widener", 11), ("Loudness Maximizer", 12), ("Output Gain", 13)];
const EXCITER: usize = 10;

fn freq(b: usize) -> usize {
    b * 3
}

fn gain(b: usize) -> usize {
    b * 3 + 1
}

fn q(b: usize) -> usize {
    b * 3 + 2
}

fn bands(m: &Mastering) -> [MasteringBand; 3] {
    [m.low_shelf, m.peak, m.high_shelf]
}

fn rate(s: &State, d: &Dialog) -> u32 {
    let rack = matches!(d.configure, Some(Configure::Insert { .. } | Configure::Slot { .. }));
    let session = if rack { s.multi.session().map(|x| x.rate) } else { None };
    session.or_else(|| s.doc.as_ref().map(|doc| doc.rate())).unwrap_or(DEFAULT_RATE)
}

fn axes() -> Axes {
    Axes { w: GRAPH_W, h: GRAPH_H, nyquist: TOP_HZ, range_db: TOP_DB - BOTTOM_DB }
}

fn y_of(axes: &Axes, db: f32) -> f32 {
    axes.y(db - MID_DB)
}

fn handles(m: &Mastering, axes: &Axes) -> Vec<Handle> {
    bands(m)
        .iter()
        .enumerate()
        .filter(|(_, b)| b.on)
        .map(|(band, b)| Handle { band, x: axes.x(b.freq), y: y_of(axes, b.gain_db) })
        .collect()
}

fn curve(m: &Mastering, rate: u32, axes: &Axes) -> Vec<[f32; 2]> {
    (0..CURVE_POINTS)
        .map(|i| {
            let x = i as f32 / (CURVE_POINTS - 1) as f32 * axes.w;
            [x, y_of(axes, m.eq_gain_db(rate, axes.hz(x)))]
        })
        .collect()
}

pub fn body(s: &State, d: &Dialog) -> El {
    row().gap(COLUMN_GAP).items_start().child(equalizer(s, d)).child(side(d))
}

fn titled(title: &'static str) -> El {
    col().role("group").label(title).gap(12.0).child(text(title).font(theme::LABEL).color(theme::INK))
}

fn equalizer(s: &State, d: &Dialog) -> El {
    let m = d.values().mastering();
    titled("Equalizer").child(graph(&m, rate(s, d), d)).child(table(d))
}

fn graph(m: &Mastering, rate: u32, d: &Dialog) -> El {
    let axes = axes();
    let grid = eq_graph::freq_grid(axes.nyquist);
    let dbs: Vec<i32> = (BOTTOM_DB as i32..=TOP_DB as i32).step_by(GRID_DB).collect();
    let mut shape = Shape::new();
    for (hz, major) in &grid {
        let x = axes.x(*hz);
        shape = shape.line([x, 0.0], [x, axes.h], 1.0, LineCap::Butt, if *major { theme::GUIDE.alpha(0.14) } else { theme::GUIDE });
    }
    for db in &dbs {
        let y = y_of(&axes, *db as f32);
        shape = shape.line([0.0, y], [axes.w, y], 1.0, LineCap::Butt, if *db == 0 { theme::GUIDE.alpha(0.18) } else { theme::GUIDE });
    }
    shape = shape.stroke(curve(m, rate, &axes), 1.5, theme::WAVE);
    let grabbed = d.graph.grab.map(|g| g.band);
    let mut area = el()
        .key("mastering-graph")
        .label("Response")
        .w(axes.w)
        .h(axes.h)
        .fill(theme::METER_TRACK)
        .child(canvas(shape.view_box(axes.w, axes.h)).absolute(0.0, 0.0).w(axes.w).h(axes.h));
    for h in handles(m, &axes) {
        area = handle(area, h, grabbed == Some(h.band), axes);
    }
    let area = area
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| graph_drag(s, d, tx, axes, (0.0, 0.0)))
        .on_wheel(move |s: &mut State, e: WheelEvent, _| graph_wheel(s, &e, axes, (0.0, 0.0)));
    let mut freqs = el().w(axes.w).h(FREQ_LABEL_H);
    for (hz, _) in grid.iter().filter(|(hz, _)| matches!(*hz as u32, 50 | 100 | 200 | 500 | 1_000 | 2_000 | 5_000 | 10_000 | 20_000)) {
        freqs = freqs.child(label_at(axes.x(*hz) - 20.0, 2.0, 40.0, eq_graph::hz_label(*hz)).center());
    }
    let mut db_labels = el().w(DB_LABEL_W).h(axes.h);
    for db in dbs.iter().filter(|db| *db % LABEL_DB == 0) {
        db_labels = db_labels.child(label_at(6.0, y_of(&axes, *db as f32) - 6.5, DB_LABEL_W - 6.0, format_number(*db as f32, 0)));
    }
    row().child(col().child(area).child(freqs)).child(db_labels)
}

fn label_at(x: f32, y: f32, w: f32, label: String) -> El {
    el().absolute(x, y).w(w).h(13.0).items_center().child(text(label).font(theme::SMALL).color(theme::INK_DIM))
}

fn handle(area: El, h: Handle, grabbed: bool, axes: Axes) -> El {
    let (long, short, _) = BANDS[h.band];
    let color = if grabbed { theme::WAVE } else { theme::INK };
    let x = h.x.clamp(HANDLE / 2.0, axes.w - HANDLE / 2.0);
    let y = h.y.clamp(HANDLE / 2.0, axes.h - HANDLE / 2.0);
    let origin = (x - HANDLE / 2.0, y - HANDLE / 2.0);
    let square = el()
        .key(format!("mastering-handle-{}", h.band))
        .role("group")
        .label(long)
        .absolute(origin.0, origin.1)
        .w(HANDLE)
        .h(HANDLE)
        .radius(1.0)
        .fill(color)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| graph_drag(s, d, tx, axes, origin))
        .on_wheel(move |s: &mut State, e: WheelEvent, _| graph_wheel(s, &e, axes, origin));
    let name = el().absolute(x - 12.0, (y - HANDLE / 2.0 - 15.0).max(0.0)).w(24.0).h(13.0).center().child(text(short).font(theme::SMALL).color(color));
    area.child(name).child(square)
}

fn set(s: &mut State, i: usize, value: f32) {
    if let Some(p) = dialog_param(s, i) {
        p.slide(p.frac_of(value), true);
    }
}

fn graph_drag(s: &mut State, d: &mut Drag, tx: &Tx, axes: Axes, (ox, oy): (f32, f32)) {
    let Some(dialog) = &mut s.dialog else { return };
    match d.phase {
        Phase::Down => {
            let m = dialog.values().mastering();
            let picked = eq_graph::hit(&handles(&m, &axes), ox + d.x, oy + d.y);
            dialog.graph.grab = picked.map(|band| {
                let b = bands(&m)[band];
                Grab { band, x: axes.x(b.freq), y: y_of(&axes, b.gain_db), freq: b.freq, gain_db: b.gain_db, q: b.q }
            });
        }
        Phase::Move => {
            let Some(grab) = dialog.graph.grab else { return };
            let mods = tx.mods();
            let moved = eq_graph::drag(&grab, BANDS[grab.band].2, &axes, (d.dx, d.dy), mods.shift, mods.alt);
            set(s, freq(grab.band), moved.freq);
            if let Some(g) = moved.gain_db {
                set(s, gain(grab.band), g + MID_DB);
            }
            if let Some(v) = moved.q {
                set(s, q(grab.band), v);
            }
            changed(s);
        }
        Phase::Up => {
            let Some(grab) = dialog.graph.grab.take() else { return };
            if d.cancelled() {
                set(s, freq(grab.band), grab.freq);
                set(s, gain(grab.band), grab.gain_db);
                set(s, q(grab.band), grab.q);
            }
            changed(s);
        }
    }
}

fn graph_wheel(s: &mut State, e: &WheelEvent, axes: Axes, (ox, oy): (f32, f32)) -> bool {
    let Some(dialog) = &s.dialog else { return false };
    let m = dialog.values().mastering();
    let Some(band) = eq_graph::hit(&handles(&m, &axes), ox + e.x, oy + e.y) else { return false };
    let notches = -e.dy.signum();
    if notches == 0.0 {
        return true;
    }
    let before = bands(&m)[band].q;
    set(s, q(band), eq_graph::wheel_q(before, notches));
    if dialog_param(s, q(band)).is_some_and(|p| p.current() == before) {
        nudge(DIALOG, s, q(band), notches as i32, false);
    }
    changed(s);
    true
}

fn table(d: &Dialog) -> El {
    let head = |label: &'static str| el().w(FIELD_W).child(text(label).font(theme::LABEL).color(theme::INK_DIM));
    let header = row().child(el().w(ENABLE_W)).child(head("Frequency")).child(head("Gain")).child(head("Q"));
    let field = |i: usize| {
        let cell = row().w(FIELD_W).gap(4.0).items_center();
        match d.params.get(i) {
            Some(p) => cell.child(value_control(DIALOG, i, p, d.typing == Some(i))).child(text(p.unit).font(theme::NUM).color(theme::INK_DIM)),
            None => cell,
        }
    };
    BANDS.iter().enumerate().fold(col().gap(4.0).child(header), |c, (b, (name, _, _))| {
        let enable = el().w(ENABLE_W).child(checkbox(&format!("mastering-band-{b}"), name, d.bands_on[b], move |s| toggle(s, b)));
        c.child(row().h(ROW_H).items_center().child(enable).child(field(freq(b))).child(field(gain(b))).child(field(q(b))))
    })
}

fn toggle(s: &mut State, b: usize) {
    if let Some(d) = &mut s.dialog {
        d.bands_on[b] = !d.bands_on[b];
    }
    changed(s);
}

fn side(d: &Dialog) -> El {
    GROUPS.into_iter().fold(col().gap(20.0), |c, (title, i)| c.child(group(d, title, i)))
}

fn group(d: &Dialog, title: &'static str, i: usize) -> El {
    let mode = d.choice.as_ref().filter(|_| i == EXCITER).map(|c| {
        row().gap(12.0).items_center().child(el().w(SIDE.label_w).child(text(c.label).font(theme::LABEL).color(theme::INK_DIM))).child(segmented(c.options, c.index))
    });
    titled(title).children(mode).children(d.params.get(i).map(|p| control(SIDE, i, p, d.typing == Some(i))))
}

#[cfg(test)]
#[path = "mastering_window_tests.rs"]
mod tests;
