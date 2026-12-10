use crate::app::State;
use crate::dialog::{Configure, Dialog, format_number};
use crate::dialog_view::{changed, dialog_param};
use crate::effect_window::{self, segmented};
use crate::eq_graph::{self, Axes, Grab, Handle};
use crate::param_control::{Access, DIALOG, SLIDER_H, nudge, slider, value_control};
use crate::sheet_view::checkbox;
use crate::theme;
use fm_studio_engine::{BandKind, Mastering, MasteringBand};
use rune::{Drag, El, LineCap, Phase, Shape, Tx, WheelEvent, canvas, col, el, row, text};

pub const WIDTH: f32 = 900.0;
const INNER_W: f32 = WIDTH - 2.0 * theme::SPACE_XL;
const GRAPH_W: f32 = INNER_W - DB_LABEL_W;
const GRAPH_H: f32 = 260.0;
const MIN_GRAPH_W: f32 = 320.0;
const MIN_LABEL_STEP: f32 = 14.0;
const MIN_GRAPH_H: f32 = (TOP_DB - BOTTOM_DB) / LABEL_DB as f32 * MIN_LABEL_STEP;
const TOP_HZ: f32 = 20_000.0;
const TOP_DB: f32 = 15.0;
const BOTTOM_DB: f32 = -30.0;
const MID_DB: f32 = (TOP_DB + BOTTOM_DB) / 2.0;
const GRID_DB: usize = 5;
const LABEL_DB: i32 = 5;
const DB_LABEL_W: f32 = 28.0;
const FREQ_LABEL_H: f32 = 16.0;
const CURVE_POINTS: usize = 200;
const HANDLE: f32 = 8.0;
const ENABLE_W: f32 = 128.0;
const FIELD_W: f32 = 86.0;
const ROW_H: f32 = 28.0;
const TABLE_GAP: f32 = 4.0;
const HEAD_GAP: f32 = 2.0;
const CELL_H: f32 = theme::FIELD_H + HEAD_GAP + SLIDER_H;
const STRIP_GAP: f32 = 24.0;
const CELL_GAP: f32 = 16.0;
const SECTION_GAP: f32 = 20.0;
const LEFT_W: f32 = 200.0;
const VALUE_SCRUB_W: f32 = 200.0;
const AMOUNT_W: f32 = 52.0;
const RIGHT_W: f32 = INNER_W - ENABLE_W - 3.0 * FIELD_W - 2.0 * STRIP_GAP - LEFT_W;
const DEFAULT_RATE: u32 = 48_000;
const BANDS: [(&str, &str, BandKind); 3] = [
    ("Low Shelf Enable", "L", BandKind::LowShelf),
    ("Peaking Enable", "P", BandKind::Peak),
    ("High Shelf Enable", "H", BandKind::HighShelf),
];
const LEFT: [(&str, usize); 2] = [("Reverb", 9), ("Exciter", EXCITER)];
const RIGHT: [(&str, usize); 3] = [("Widener", 11), ("Loudness Maximizer", 12), ("Output Gain", 13)];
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

fn axes(w: f32, h: f32) -> Axes {
    Axes { w, h, nyquist: TOP_HZ, range_db: TOP_DB - BOTTOM_DB }
}

pub fn content_w(window_w: f32) -> f32 {
    effect_window::fit(WIDTH, window_w).max(MIN_GRAPH_W + DB_LABEL_W + 2.0 * theme::SPACE_XL)
}

fn graph_w(window_w: f32) -> f32 {
    (content_w(window_w) - 2.0 * theme::SPACE_XL - DB_LABEL_W).clamp(MIN_GRAPH_W, GRAPH_W)
}

fn graph_h(window_w: f32, window_h: f32) -> f32 {
    let column = RIGHT.len() as f32 * CELL_H + (RIGHT.len() - 1) as f32 * CELL_GAP;
    let strip = match wide(window_w) {
        true => column,
        false => equalizer_h() + SECTION_GAP + column,
    };
    (effect_window::body_room(window_h) - strip - SECTION_GAP - FREQ_LABEL_H).clamp(MIN_GRAPH_H, GRAPH_H)
}

fn equalizer_h() -> f32 {
    theme::FIELD_H + theme::SPACE_S + BANDS.len() as f32 * ROW_H + (BANDS.len() - 1) as f32 * TABLE_GAP
}

fn wide(window_w: f32) -> bool {
    content_w(window_w) - 2.0 * theme::SPACE_XL >= INNER_W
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
    let m = d.values().mastering();
    let inner = content_w(s.window_w) - 2.0 * theme::SPACE_XL;
    let equalizer = titled("Equalizer").child(table(d));
    let strip = match wide(s.window_w) {
        true => row().gap(STRIP_GAP).items_start().child(equalizer).child(column(d, &LEFT, LEFT_W)).child(column(d, &RIGHT, RIGHT_W)),
        false => {
            let w = ((inner - STRIP_GAP) / 2.0).floor();
            let sections = row().gap(STRIP_GAP).items_start().child(column(d, &LEFT, w)).child(column(d, &RIGHT, w));
            col().gap(SECTION_GAP).child(equalizer).child(sections)
        }
    };
    col().gap(SECTION_GAP).child(graph(&m, rate(s, d), d, axes(graph_w(s.window_w), graph_h(s.window_w, s.window_h)))).child(strip)
}

fn titled(title: &'static str) -> El {
    col()
        .role("group")
        .label(title)
        .gap(theme::SPACE_S)
        .child(el().h(theme::FIELD_H).items_center().child(text(title).font(theme::LABEL).color(theme::INK)))
}

fn graph(m: &Mastering, rate: u32, d: &Dialog, axes: Axes) -> El {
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
        .fill(theme::LANE)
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
        let label = if *db == TOP_DB as i32 { "dB".to_string() } else { format_number(*db as f32, 0) };
        db_labels = db_labels.child(label_at(6.0, y_of(&axes, *db as f32) - 6.5, DB_LABEL_W - 6.0, label));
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
    let name = el()
        .absolute(x - 12.0, (y - HANDLE / 2.0 - 15.0).max(0.0))
        .w(24.0)
        .h(13.0)
        .center()
        .child(text(short).font(theme::SMALL).color(color));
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
    let field = |i: usize| {
        let cell = row().w(FIELD_W).gap(4.0).items_center();
        match d.params.get(i) {
            Some(p) => {
                cell.child(value_control(DIALOG, i, p, d.typing == Some(i))).child(text(p.unit).font(theme::NUM).color(theme::INK_DIM))
            }
            None => cell,
        }
    };
    BANDS.iter().enumerate().fold(col().gap(TABLE_GAP), |c, (b, (name, _, _))| {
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

fn column(d: &Dialog, cells: &[(&'static str, usize)], w: f32) -> El {
    cells.iter().fold(col().w(w).gap(CELL_GAP), |c, (title, i)| c.child(cell(d, title, *i, w)))
}

fn cell(d: &Dialog, title: &'static str, i: usize, w: f32) -> El {
    let a = Access { slider_w: w - AMOUNT_W - theme::SPACE_M, ..DIALOG };
    let field = Access { slider_w: VALUE_SCRUB_W, ..DIALOG };
    let group = col().role("group").label(title).w(w).gap(HEAD_GAP);
    let Some(p) = d.params.get(i) else { return group };
    let head = row()
        .gap(6.0)
        .items_center()
        .child(el().grow(1.0).min_w(0.0).child(text(title).font(theme::LABEL).color(theme::INK).truncate()))
        .child(value_control(field, i, p, d.typing == Some(i)))
        .child(text(p.unit).font(theme::NUM).color(theme::INK_DIM));
    let mode =
        d.choice.as_ref().filter(|_| i == EXCITER).map(|c| row().my(theme::SPACE_S).child(segmented(c.options, c.index).label(c.label)));
    let amount = row()
        .key(format!("row-{i}"))
        .gap(theme::SPACE_M)
        .items_end()
        .child(el().w(AMOUNT_W).h(theme::FIELD_H).items_center().child(text(p.label).font(theme::LABEL).color(theme::INK_DIM)))
        .child(slider(a, i, p));
    group.child(head).children(mode).child(amount)
}

#[cfg(test)]
#[path = "mastering_window_tests.rs"]
mod tests;
