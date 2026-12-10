use crate::app::State;
use crate::dialog::{Configure, Dialog, EQ_BANDS, Param, Values, format_number, ticks};
use crate::dialog_view::{changed, dialog_param};
use crate::eq_graph::{self, Axes, Grab, RANGES, freq, gain, q};
use crate::param_control::{DIALOG, fine_key, nudge, to_limit, value_control, value_control_in};
use crate::theme;
use fm_studio_engine::{BandKind, Eq, FIRST_ORDER, SECOND_ORDER};
use rune::{Color, Drag, El, Key, KeyEvent, LineCap, Phase, PopupMenu, Shape, Tx, WheelEvent, canvas, col, el, row, text};

pub const WIDTH: f32 = 840.0;
const LABEL_W: f32 = 84.0;
const GRAPH_W: f32 = 648.0;
const GRAPH_H: f32 = 232.0;
const DB_LABEL_W: f32 = 28.0;
const FREQ_LABEL_H: f32 = 16.0;
const COLUMN_W: f32 = GRAPH_W / EQ_BANDS as f32;
const ROW_H: f32 = 28.0;
const CURVE_POINTS: usize = 240;
const HANDLE: f32 = 8.0;
const MASTER_W: f32 = 36.0;
const MASTER_INSET: f32 = 8.0;
const MASTER_THUMB: f32 = 12.0;
const SLOPES: [u32; 7] = [6, 12, 18, 24, 30, 36, 48];
const ORDER_PX: f32 = 4.0;
const DEFAULT_RATE: u32 = 48_000;

fn master() -> usize {
    EQ_BANDS * 3
}

fn kinds() -> [BandKind; EQ_BANDS] {
    Eq::default().bands.map(|b| b.kind)
}

pub fn band_names(b: usize) -> (String, String) {
    let peak = b.saturating_sub(1);
    let (short, long) = match kinds()[b] {
        BandKind::HighPass => ("HP", "High-pass"),
        BandKind::LowShelf => ("L", "Low shelf"),
        BandKind::Peak => return (peak.to_string(), format!("Band {peak}")),
        BandKind::HighShelf => ("H", "High shelf"),
        BandKind::LowPass => ("LP", "Low-pass"),
    };
    (short.into(), long.into())
}

fn rate(s: &State, d: &Dialog) -> u32 {
    let rack = matches!(d.configure, Some(Configure::Insert { .. } | Configure::Slot { .. }));
    let session = if rack { s.multi.session().map(|x| x.rate) } else { None };
    session.or_else(|| s.doc.as_ref().map(|doc| doc.rate())).unwrap_or(DEFAULT_RATE)
}

fn axes(rate: u32, d: &Dialog) -> Axes {
    Axes { w: GRAPH_W, h: GRAPH_H, nyquist: rate as f32 / 2.0, range_db: d.graph.range_db() }
}

pub fn body(s: &State, d: &Dialog) -> El {
    let rate = rate(s, d);
    let axes = axes(rate, d);
    let values = d.values();
    col().gap(16.0).child(row().gap(0.0).child(master_column(d)).child(graph(&values, rate, axes, d))).child(columns(d)).child(range(d))
}

fn master_column(d: &Dialog) -> El {
    let mut c = col().w(LABEL_W).h(GRAPH_H + FREQ_LABEL_H).gap(6.0).items_center();
    c = c.child(text("Master Gain").font(theme::LABEL).color(theme::INK_DIM));
    if let Some(p) = d.params.get(master()) {
        c = c
            .child(master_slider(p))
            .child(row().gap(4.0).items_center().child(value_control(DIALOG, master(), p, d.typing == Some(master()))).child(unit("dB")));
    }
    c
}

fn master_slider(p: &Param) -> El {
    let i = master();
    let h = GRAPH_H - 68.0;
    let track = h - 2.0 * MASTER_INSET;
    let y_of = |v: f32| MASTER_INSET + (1.0 - p.frac_of(v)) * track;
    let t = ticks(p.min, p.max, 8, p.step);
    let mut s = el()
        .key(format!("slider-{i}"))
        .role("slider")
        .label(p.label)
        .range_value(f64::from(p.value), f64::from(p.min), f64::from(p.max))
        .range_step(f64::from(p.step))
        .w(LABEL_W)
        .h(h);
    for v in &t.major {
        let y = y_of(*v);
        s = s.child(el().absolute(MASTER_W - 6.0, y - 0.5).w(6.0).h(1.0).fill(theme::INK_DIM.alpha(0.7))).child(
            el().absolute(0.0, y - 6.5)
                .w(MASTER_W - 10.0)
                .h(13.0)
                .items_center()
                .justify_end()
                .child(text(format_number(*v, t.decimals)).font(theme::SMALL).color(theme::INK_DIM)),
        );
    }
    let at = y_of(p.value);
    s.child(el().absolute(MASTER_W, MASTER_INSET).w(2.0).h(track).radius(1.0).fill(theme::CONTROL_PRESS))
        .child(
            el().absolute(MASTER_W + 1.0 - MASTER_THUMB / 2.0, at - MASTER_THUMB / 2.0)
                .w(MASTER_THUMB)
                .h(MASTER_THUMB)
                .radius(MASTER_THUMB / 2.0)
                .fill(theme::INK),
        )
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| master_drag(s, d, tx, track))
        .on_step(move |s: &mut State, steps, _| nudge(DIALOG, s, i, steps, false))
        .on_step_limit(move |s: &mut State, max, _| to_limit(DIALOG, s, i, max))
        .on_key(move |s: &mut State, e: &KeyEvent, _| fine_key(DIALOG, s, i, e))
}

fn master_drag(s: &mut State, d: &Drag, tx: &Tx, track: f32) {
    let i = master();
    if d.phase == Phase::Up {
        return;
    }
    if d.clicks >= 2 {
        if d.phase == Phase::Down
            && let Some(dialog) = &mut s.dialog
        {
            dialog.reset(i);
            changed(s);
        }
        return;
    }
    if let Some(p) = dialog_param(s, i) {
        p.slide(1.0 - (d.y - MASTER_INSET) / track, tx.mods().shift);
        changed(s);
    }
}

fn graph(values: &Values, rate: u32, axes: Axes, d: &Dialog) -> El {
    let grid = eq_graph::freq_grid(axes.nyquist);
    let mut shape = Shape::new();
    for (hz, major) in &grid {
        let x = axes.x(*hz);
        shape = shape.line([x, 0.0], [x, axes.h], 1.0, LineCap::Butt, if *major { theme::GUIDE.alpha(0.14) } else { theme::GUIDE });
    }
    for db in eq_graph::db_grid(axes.range_db) {
        let y = axes.y(db);
        shape = shape.line([0.0, y], [axes.w, y], 1.0, LineCap::Butt, if db == 0.0 { theme::GUIDE.alpha(0.18) } else { theme::GUIDE });
    }
    shape = shape.stroke(eq_graph::curve(&values.eq(), rate, &axes, CURVE_POINTS), 1.5, theme::WAVE);
    let grabbed = d.graph.grab.map(|g| g.band);
    let mut area = el()
        .key("eq-graph")
        .label("Response")
        .w(axes.w)
        .h(axes.h)
        .fill(theme::LANE)
        .child(canvas(shape.view_box(axes.w, axes.h)).absolute(0.0, 0.0).w(axes.w).h(axes.h));
    for h in eq_graph::handles(values, rate, &axes) {
        area = handle(area, h, grabbed == Some(h.band), rate, axes);
    }
    let area = area
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| graph_drag(s, d, tx, rate, axes, (0.0, 0.0)))
        .on_wheel(move |s: &mut State, e: WheelEvent, _| graph_wheel(s, &e, rate, axes, (0.0, 0.0)));
    let mut freqs = el().w(axes.w).h(FREQ_LABEL_H);
    for (hz, _) in grid.iter().filter(|(hz, _)| matches!(*hz as u32, 50 | 100 | 200 | 500 | 1_000 | 2_000 | 5_000 | 10_000 | 20_000)) {
        freqs = freqs.child(label_at(axes.x(*hz) - 20.0, 2.0, 40.0, eq_graph::hz_label(*hz)).center());
    }
    let mut dbs = el().w(DB_LABEL_W).h(axes.h);
    for db in eq_graph::db_grid(axes.range_db) {
        dbs = dbs.child(label_at(6.0, axes.y(db) - 6.5, DB_LABEL_W - 6.0, format_number(db, 0)));
    }
    row().child(col().child(area).child(freqs)).child(dbs)
}

fn label_at(x: f32, y: f32, w: f32, label: String) -> El {
    el().absolute(x, y).w(w).h(13.0).items_center().child(text(label).font(theme::SMALL).color(theme::INK_DIM))
}

fn handle(area: El, h: eq_graph::Handle, grabbed: bool, rate: u32, axes: Axes) -> El {
    let (short, long) = band_names(h.band);
    let color = if grabbed { theme::WAVE } else { theme::INK };
    let band = h.band;
    let x = h.x.clamp(HANDLE / 2.0, axes.w - HANDLE / 2.0);
    let y = h.y.clamp(HANDLE / 2.0, axes.h - HANDLE / 2.0);
    let square = el()
        .key(format!("eq-handle-{band}"))
        .role("group")
        .label(long)
        .absolute(x - HANDLE / 2.0, y - HANDLE / 2.0)
        .w(HANDLE)
        .h(HANDLE)
        .radius(1.0)
        .fill(color)
        .focusable(true)
        .keyboard_focus_only()
        .on_key(move |s: &mut State, e: &KeyEvent, _| handle_key(s, band, e))
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| graph_drag(s, d, tx, rate, axes, (x - HANDLE / 2.0, y - HANDLE / 2.0)))
        .on_wheel(move |s: &mut State, e: WheelEvent, _| graph_wheel(s, &e, rate, axes, (x - HANDLE / 2.0, y - HANDLE / 2.0)));
    let name = el()
        .absolute(x - 12.0, (y - HANDLE / 2.0 - 15.0).max(0.0))
        .w(24.0)
        .h(13.0)
        .center()
        .child(text(short).font(theme::SMALL).color(color));
    area.child(name).child(square)
}

fn handle_key(s: &mut State, band: usize, e: &KeyEvent) -> bool {
    if e.mods.cmd || e.mods.ctrl {
        return false;
    }
    let pass = kinds()[band].is_pass();
    let peak = kinds()[band] == BandKind::Peak;
    let (param, steps) = match (&e.key, e.mods.alt) {
        (Key::Left, false) => (freq(band), -1),
        (Key::Right, false) => (freq(band), 1),
        (Key::Down, false) => (gain(band), -1),
        (Key::Up, false) => (gain(band), 1),
        (Key::Down, true) if peak => (q(band), -1),
        (Key::Up, true) if peak => (q(band), 1),
        _ => return false,
    };
    nudge(DIALOG, s, param, steps, e.mods.shift && !pass);
    true
}

fn set(s: &mut State, i: usize, value: f32) {
    if let Some(p) = dialog_param(s, i) {
        p.slide(p.frac_of(value), true);
    }
}

fn graph_drag(s: &mut State, d: &mut Drag, tx: &Tx, rate: u32, axes: Axes, (ox, oy): (f32, f32)) {
    let Some(dialog) = &mut s.dialog else { return };
    match d.phase {
        Phase::Down => {
            let values = dialog.values();
            let handles = eq_graph::handles(&values, rate, &axes);
            let picked = eq_graph::hit(&handles, ox + d.x, oy + d.y).and_then(|band| handles.into_iter().find(|h| h.band == band));
            dialog.graph.grab = picked.map(|h| {
                let b = h.band;
                Grab { band: b, x: h.x, y: h.y, freq: values.value(freq(b)), gain_db: values.value(gain(b)), q: values.value(q(b)) }
            });
        }
        Phase::Move => {
            let Some(grab) = dialog.graph.grab else { return };
            let mods = tx.mods();
            let moved = eq_graph::drag(&grab, kinds()[grab.band], &axes, (d.dx, d.dy), mods.shift, mods.alt);
            set(s, freq(grab.band), moved.freq);
            if let Some(g) = moved.gain_db {
                set(s, gain(grab.band), g);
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
                if !kinds()[grab.band].is_pass() {
                    set(s, gain(grab.band), grab.gain_db);
                    set(s, q(grab.band), grab.q);
                }
            }
            changed(s);
        }
    }
}

fn graph_wheel(s: &mut State, e: &WheelEvent, rate: u32, axes: Axes, (ox, oy): (f32, f32)) -> bool {
    let Some(dialog) = &s.dialog else { return false };
    let values = dialog.values();
    let Some(band) = eq_graph::hit(&eq_graph::handles(&values, rate, &axes), ox + e.x, oy + e.y) else { return false };
    let notches = -e.dy.signum();
    if notches == 0.0 {
        return true;
    }
    match kinds()[band] {
        BandKind::Peak => {
            set(s, q(band), eq_graph::wheel_q(values.value(q(band)), notches));
            changed(s);
        }
        kind if kind.is_pass() => nudge(DIALOG, s, gain(band), notches as i32, false),
        _ => {}
    }
    true
}

fn unit(label: &'static str) -> El {
    text(label).font(theme::NUM).color(theme::INK_DIM)
}

fn row_label(label: &'static str, unit_label: &'static str) -> El {
    row().w(LABEL_W).h(ROW_H).gap(4.0).items_center().child(text(label).font(theme::LABEL).color(theme::INK_DIM)).child(unit(unit_label))
}

fn cell(content: Option<El>) -> El {
    let c = el().w(COLUMN_W).h(ROW_H).center();
    match content {
        Some(content) => c.child(content),
        None => c,
    }
}

fn ink(on: bool) -> Color {
    if on { theme::INK } else { theme::INK_DISABLED }
}

fn columns(d: &Dialog) -> El {
    let kinds = kinds();
    let value = |b: usize, i: usize| d.params.get(i).map(|p| value_control_in(DIALOG, i, p, d.typing == Some(i), ink(d.bands_on[b])));
    let line = |label, unit_label, f: &dyn Fn(usize) -> Option<El>| {
        (0..EQ_BANDS).fold(row().child(row_label(label, unit_label)), |r, b| r.child(cell(f(b))))
    };
    let shape = |b: usize| match kinds[b] {
        BandKind::Peak => value(b, q(b)),
        kind if kind.is_shelf() => d.params.get(q(b)).map(|p| order(b, p, d.bands_on[b])),
        _ => None,
    };
    col()
        .gap(4.0)
        .child(line("Frequency", "Hz", &|b| value(b, freq(b))))
        .child(line("Gain", "dB", &|b| {
            if kinds[b].is_pass() { d.params.get(gain(b)).map(|p| slope(b, p, d.bands_on[b])) } else { value(b, gain(b)) }
        }))
        .child(line("Q", "", &shape))
        .child(line("Band", "", &|b| Some(band_toggle(b, d.bands_on[b]))))
}

fn order(b: usize, p: &Param, on: bool) -> El {
    let second = p.current() > (FIRST_ORDER + SECOND_ORDER) / 2.0;
    let options = [("1st", FIRST_ORDER, !second), ("2nd", SECOND_ORDER, second)];
    let group = row()
        .key(format!("eq-order-{b}"))
        .role("radiogroup")
        .label(format!("{} order", band_names(b).1))
        .h(theme::FIELD_H)
        .padding(theme::SEGMENT_PAD)
        .gap(theme::SEGMENT_PAD)
        .items_center()
        .radius(theme::RADIUS_SM)
        .fill(theme::CONTROL);
    options.into_iter().fold(group, |r, (label, value, picked)| {
        let option = el()
            .key(format!("eq-order-{b}-{value}"))
            .role("radio")
            .label(label)
            .checked(picked)
            .h_full()
            .px(ORDER_PX)
            .items_center()
            .radius(theme::RADIUS_SM - theme::SEGMENT_PAD)
            .focusable(true)
            .child(text(label).font(theme::LABEL).color(if picked { ink(on) } else { theme::INK_DIM }));
        let option = if picked { option.fill(theme::CONTROL_PRESS) } else { option.hover_fill(theme::CONTROL_HOVER) };
        r.child(option.on_press(move |s: &mut State| {
            set(s, q(b), value);
            changed(s);
        }))
    })
}

fn slope(b: usize, p: &Param, on: bool) -> El {
    let i = gain(b);
    let label = format!("{} dB/oct", format_number(p.current(), 0));
    el().key(format!("eq-slope-{b}"))
        .role("button")
        .label(format!("{} slope", band_names(b).1))
        .range_value(f64::from(p.value), f64::from(p.min), f64::from(p.max))
        .h(theme::FIELD_H)
        .px(8.0)
        .items_center()
        .radius(theme::RADIUS_SM)
        .fill(theme::CONTROL)
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .focusable(true)
        .on_press_tx(move |_: &mut State, tx: &mut Tx| slope_menu(b, tx))
        .on_step(move |s: &mut State, steps, _| nudge(DIALOG, s, i, steps, false))
        .child(text(label).font(theme::NUM).color(ink(on)))
}

fn slope_menu(b: usize, tx: &mut Tx) {
    let options: Vec<(String, String)> = SLOPES.iter().map(|n| (n.to_string(), format!("{n} dB/oct"))).collect();
    tx.popup_menu(PopupMenu::picker(options, ""), format!("eq-slope-{b}"), move |s: &mut State, picked, _| {
        if let Some(v) = picked.and_then(|p| p.parse::<f32>().ok()) {
            set(s, gain(b), v);
            changed(s);
        }
    });
}

fn band_toggle(b: usize, on: bool) -> El {
    let (short, long) = band_names(b);
    let b_el = el()
        .key(format!("band-{b}"))
        .role("checkbox")
        .label(long)
        .checked(on)
        .w(36.0)
        .h(theme::FIELD_H)
        .center()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .hover_fill(theme::CONTROL_HOVER)
        .on_press(move |s: &mut State| {
            if let Some(d) = &mut s.dialog {
                d.bands_on[b] = !d.bands_on[b];
            }
            changed(s);
        })
        .child(text(short).font(theme::LABEL).color(if on { theme::INK } else { theme::INK_DIM }));
    if on { b_el.fill(theme::CONTROL_PRESS) } else { b_el.fill(theme::CONTROL) }
}

fn range(d: &Dialog) -> El {
    let options = RANGES.iter().enumerate().fold(
        row()
            .role("radiogroup")
            .label("Range")
            .h(theme::CONTROL_H)
            .padding(theme::SEGMENT_PAD)
            .gap(theme::SEGMENT_PAD)
            .items_center()
            .radius(theme::RADIUS)
            .fill(theme::CONTROL),
        |r, (i, db)| {
            let on = d.graph.range == i;
            let b = el()
                .key(format!("eq-range-{i}"))
                .role("radio")
                .label(format!("{db} dB"))
                .checked(on)
                .h(theme::SEGMENT_H)
                .px(theme::BUTTON_PX)
                .items_center()
                .radius(theme::RADIUS_SEGMENT)
                .focusable(true)
                .child(text(format!("{db} dB")).font(theme::LABEL).color(if on { theme::INK } else { theme::INK_DIM }));
            let b = if on { b.fill(theme::CONTROL_PRESS) } else { b.hover_fill(theme::CONTROL_HOVER) };
            r.child(b.on_press(move |s: &mut State| {
                if let Some(d) = &mut s.dialog {
                    d.graph.range = i;
                }
            }))
        },
    );
    row().gap(12.0).items_center().child(el().w(LABEL_W).child(text("Range").font(theme::LABEL).color(theme::INK_DIM))).child(options)
}

#[cfg(test)]
#[path = "eq_window_tests.rs"]
mod tests;
