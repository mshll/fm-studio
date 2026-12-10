use crate::app::State;
use crate::curve_graph::{self, Axes, Grab, Point, SLOTS};
use crate::dialog::{Dialog, Param, format_number};
use crate::dialog_view::changed;
use crate::param_control::{DIALOG, control, value_control};
use crate::sheet_view::checkbox;
use crate::theme;
use fm_studio_engine::{DynamicsProcessingParams, FIRST_POINT, POINT_COUNT};
use rune::{Drag, El, Key, KeyEvent, LineCap, Phase, PointerEvent, Shape, Tx, canvas, col, el, row, text};

pub const WIDTH: f32 = 560.0;
const GRAPH: f32 = 320.0;
const AXES: Axes = Axes { w: GRAPH, h: GRAPH };
const DB_LABEL_W: f32 = 32.0;
const DB_LABEL_H: f32 = 13.0;
const IN_LABEL_H: f32 = 16.0;
const INDENT: f32 = DIALOG.label_w + 12.0;
const TAB_RULE: f32 = 2.0;
const CURVE_SAMPLES: usize = 241;
const HANDLE: f32 = 8.0;
const HANDLE_HIT: f32 = 18.0;
const KEY_STEP_DB: f32 = 1.0;
const FINE_STEP_DB: f32 = 0.1;
const RMS: usize = 10;
const SPLINE: usize = 11;
const MAKE_UP: usize = 13;
const DETECTION: [&str; 2] = ["Peak", "RMS"];
const TABS: [&str; 2] = ["Dynamics", "Settings"];

struct Group {
    title: &'static str,
    sliders: &'static [usize],
    toggle: Option<usize>,
}

struct Section {
    title: &'static str,
    groups: &'static [Group],
}

const SECTIONS: [Section; 2] = [
    Section {
        title: "Attack/Release:",
        groups: &[
            Group { title: "General", sliders: &[4], toggle: Some(12) },
            Group { title: "Level Detector", sliders: &[5, 0, 1], toggle: Some(RMS) },
            Group { title: "Gain Processor", sliders: &[6, 2, 3], toggle: Some(9) },
        ],
    },
    Section { title: "Band Limiting:", groups: &[Group { title: "Frequency Range", sliders: &[7, 8], toggle: None }] },
];

pub fn body(d: &Dialog) -> El {
    let page = if d.tab == 0 { graph_column(d).key("dp-dynamics") } else { settings(d).key("dp-settings") };
    col().gap(theme::SPACE_XL).child(tabs(d.tab)).child(page)
}

fn tabs(picked: usize) -> El {
    TABS.iter().enumerate().fold(row().role("tablist").label("Dynamics Processing").gap(theme::SPACE_XL), |r, (i, label)| {
        let on = i == picked;
        let rule = el().h(TAB_RULE).w_full();
        let rule = if on { rule.fill(theme::INK) } else { rule };
        r.child(
            col()
                .key(format!("dp-tab-{i}"))
                .role("tab")
                .label(*label)
                .checked(on)
                .gap(theme::SPACE_S)
                .focusable(true)
                .child(text(label.to_string()).font(theme::LABEL).color(if on { theme::INK } else { theme::INK_DIM }))
                .child(rule)
                .on_press(move |s: &mut State| {
                    if let Some(d) = &mut s.dialog {
                        d.tab = i;
                    }
                }),
        )
    })
}

fn settings(d: &Dialog) -> El {
    SECTIONS.iter().fold(col().gap(theme::SPACE_XL), |c, section| {
        let head = col().gap(theme::SPACE_XL).child(text(section.title).font(theme::LABEL).color(theme::INK_DIM));
        c.child(section.groups.iter().fold(head, |c, g| c.child(group(d, g))))
    })
}

fn group(d: &Dialog, g: &Group) -> El {
    let head = col().role("group").label(g.title).gap(theme::SPACE_M).child(text(g.title).font(theme::LABEL).color(theme::INK));
    let c = g.sliders.iter().fold(head, |c, &i| match d.params.get(i) {
        Some(p) => c.child(control(DIALOG, i, p, d.typing == Some(i))),
        None => c,
    });
    let toggle = match g.toggle {
        Some(RMS) => Some(detection(on(d, RMS))),
        Some(i) => {
            Some(checkbox(&format!("dp-flag-{i}"), d.params.get(i).map_or("", |p| p.label), on(d, i), move |s: &mut State| flip(s, i)))
        }
        None => None,
    };
    c.children(toggle.map(|t| row().pl(INDENT).child(t)))
}

fn detection(rms: bool) -> El {
    DETECTION.iter().enumerate().fold(
        row()
            .role("radiogroup")
            .label("Peak/RMS")
            .self_start()
            .h(theme::CONTROL_H)
            .padding(theme::SEGMENT_PAD)
            .gap(theme::SEGMENT_PAD)
            .items_center()
            .radius(theme::RADIUS)
            .fill(theme::CONTROL),
        |r, (i, label)| {
            let picked = usize::from(rms) == i;
            let b = el()
                .key(format!("dp-detect-{i}"))
                .role("radio")
                .label(*label)
                .checked(picked)
                .h(theme::SEGMENT_H)
                .px(theme::BUTTON_PX)
                .items_center()
                .radius(theme::RADIUS_SEGMENT)
                .focusable(true)
                .child(text(label.to_string()).font(theme::LABEL).color(if picked { theme::INK } else { theme::INK_DIM }));
            let b = if picked { b.fill(theme::CONTROL_PRESS) } else { b.hover_fill(theme::CONTROL_HOVER) };
            r.child(b.on_press(move |s: &mut State| set_flag(s, RMS, i == 1)))
        },
    )
}

fn on(d: &Dialog, i: usize) -> bool {
    d.params.get(i).is_some_and(|p| p.current() >= 0.5)
}

fn flip(s: &mut State, i: usize) {
    let was = s.dialog.as_ref().is_some_and(|d| on(d, i));
    set_flag(s, i, !was);
}

fn set_flag(s: &mut State, i: usize, value: bool) {
    if let Some(p) = s.dialog.as_mut().and_then(|d| d.params.get_mut(i)) {
        p.set(f32::from(u8::from(value)));
    }
    changed(s);
}

fn curve_of(d: &Dialog) -> Vec<Point> {
    DynamicsProcessingParams::from_values(|i| d.params.get(i).map_or(0.0, Param::current)).curve_points().to_vec()
}

fn snapshot(d: &Dialog) -> [f32; SLOTS] {
    std::array::from_fn(|k| d.params.get(POINT_COUNT + k).map_or(0.0, Param::current))
}

fn restore(s: &mut State, slots: &[f32; SLOTS]) {
    if let Some(d) = &mut s.dialog {
        for (p, v) in d.params.iter_mut().skip(POINT_COUNT).zip(slots) {
            p.set(*v);
        }
    }
    changed(s);
}

fn write(s: &mut State, points: &[Point]) {
    let first = FIRST_POINT - POINT_COUNT;
    let mut slots = [0.0; SLOTS];
    slots[0] = points.len() as f32;
    for (k, (input, output)) in points.iter().enumerate() {
        slots[first + 2 * k] = *input;
        slots[first + 2 * k + 1] = *output;
    }
    if let Some(d) = &mut s.dialog {
        d.curve.hover = None;
    }
    restore(s, &slots);
}

fn set_point(s: &mut State, k: usize, (input, output): Point) {
    if let Some(d) = &mut s.dialog {
        for (i, v) in [(FIRST_POINT + 2 * k, input), (FIRST_POINT + 2 * k + 1, output)] {
            if let Some(p) = d.params.get_mut(i) {
                p.set(v);
            }
        }
    }
    changed(s);
}

fn graph_column(d: &Dialog) -> El {
    let points = curve_of(d);
    let readout = d.curve.shown().and_then(|k| points.get(k)).map(|(input, output)| {
        text(format!("Input {} dB   Output {} dB", format_number(*input, 1), format_number(*output, 1))).font(theme::NUM).color(theme::INK)
    });
    let make_up = d.params.get(MAKE_UP).map(|p| {
        row()
            .key(format!("row-{MAKE_UP}"))
            .gap(6.0)
            .items_center()
            .child(text(p.label).font(theme::LABEL).color(theme::INK_DIM))
            .child(value_control(DIALOG, MAKE_UP, p, d.typing == Some(MAKE_UP)))
            .child(text(p.unit).font(theme::NUM).color(theme::INK_DIM))
    });
    let options = row()
        .w(DB_LABEL_W + GRAPH)
        .h(24.0)
        .items_center()
        .child(el().w(DB_LABEL_W))
        .child(checkbox("dp-spline", "Spline Curves", on(d, SPLINE), |s: &mut State| flip(s, SPLINE)))
        .child(el().grow(1.0))
        .children(make_up);
    let readout = row().h(16.0).items_center().child(el().w(DB_LABEL_W)).children(readout);
    col().gap(12.0).child(row().child(out_labels()).child(col().child(graph(d, &points)).child(in_labels()))).child(options).child(readout)
}

fn graph(d: &Dialog, points: &[Point]) -> El {
    let mut shape = Shape::new();
    for db in curve_graph::grid() {
        let (x, y) = (AXES.x(db), AXES.y(db));
        shape = shape.line([x, 0.0], [x, AXES.h], 1.0, LineCap::Butt, theme::GUIDE).line(
            [0.0, y],
            [AXES.w, y],
            1.0,
            LineCap::Butt,
            theme::GUIDE,
        );
    }
    shape = shape.line([0.0, AXES.h], [AXES.w, 0.0], 1.0, LineCap::Butt, theme::GUIDE.alpha(0.18));
    shape = shape.stroke(curve_graph::curve(points, on(d, SPLINE), &AXES, CURVE_SAMPLES), 1.5, theme::WAVE);
    let lit = d.curve.shown();
    let area = el()
        .key("dp-graph")
        .label("Transfer curve")
        .w(AXES.w)
        .h(AXES.h)
        .fill(theme::LANE)
        .child(canvas(shape.view_box(AXES.w, AXES.h)).absolute(0.0, 0.0).w(AXES.w).h(AXES.h));
    points
        .iter()
        .enumerate()
        .fold(area, |a, (k, p)| a.child(handle(k, *p, lit == Some(k))))
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| graph_drag(s, d, tx, None))
        .on_secondary_press_local(|s: &mut State, p: PointerEvent, _: &mut Tx| {
            let picked = s.dialog.as_ref().and_then(|d| curve_graph::hit(&curve_of(d), &AXES, p.x, p.y));
            if let Some(k) = picked {
                remove_point(s, k);
            }
        })
}

fn handle(k: usize, (input, output): Point, lit: bool) -> El {
    let x = AXES.x(input).clamp(HANDLE / 2.0, AXES.w - HANDLE / 2.0);
    let y = AXES.y(output).clamp(HANDLE / 2.0, AXES.h - HANDLE / 2.0);
    el().key(format!("dp-point-{k}"))
        .role("group")
        .label(format!("Point {}", k + 1))
        .absolute(x - HANDLE_HIT / 2.0, y - HANDLE_HIT / 2.0)
        .w(HANDLE_HIT)
        .h(HANDLE_HIT)
        .center()
        .focusable(true)
        .keyboard_focus_only()
        .child(el().w(HANDLE).h(HANDLE).radius(1.0).fill(if lit { theme::WAVE } else { theme::INK }))
        .on_key(move |s: &mut State, e: &KeyEvent, _| handle_key(s, k, e))
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| graph_drag(s, d, tx, Some(k)))
        .on_secondary_press_local(move |s: &mut State, _: PointerEvent, _: &mut Tx| remove_point(s, k))
        .on_hover_change(move |s: &mut State, inside, _: &mut Tx| hover(s, k, inside))
}

fn out_labels() -> El {
    curve_graph::grid().fold(el().w(DB_LABEL_W).h(AXES.h), |c, db| {
        c.child(
            el().absolute(0.0, (AXES.y(db) - DB_LABEL_H / 2.0).min(AXES.h - DB_LABEL_H))
                .w(DB_LABEL_W - 6.0)
                .h(DB_LABEL_H)
                .items_center()
                .justify_end()
                .child(text(format_number(db, 0)).font(theme::SMALL).color(theme::INK_DIM)),
        )
    })
}

fn in_labels() -> El {
    curve_graph::grid().fold(el().w(AXES.w).h(IN_LABEL_H), |c, db| {
        c.child(
            el().absolute(AXES.x(db) - 20.0, 2.0)
                .w(40.0)
                .h(DB_LABEL_H)
                .center()
                .child(text(format_number(db, 0)).font(theme::SMALL).color(theme::INK_DIM)),
        )
    })
}

fn hover(s: &mut State, k: usize, inside: bool) {
    let Some(d) = &mut s.dialog else { return };
    if inside {
        d.curve.hover = Some(k);
    } else if d.curve.hover == Some(k) {
        d.curve.hover = None;
    }
}

fn remove_point(s: &mut State, k: usize) {
    let next = s.dialog.as_ref().and_then(|d| curve_graph::remove(&curve_of(d), k));
    if let Some(next) = next {
        write(s, &next);
    }
}

fn handle_key(s: &mut State, k: usize, e: &KeyEvent) -> bool {
    if e.mods.cmd || e.mods.ctrl || e.mods.alt {
        return false;
    }
    let by = if e.mods.shift { FINE_STEP_DB } else { KEY_STEP_DB };
    let (dx, dy) = match e.key {
        Key::Left => (-by, 0.0),
        Key::Right => (by, 0.0),
        Key::Down => (0.0, -by),
        Key::Up => (0.0, by),
        _ => return false,
    };
    let Some(points) = s.dialog.as_ref().map(curve_of) else { return false };
    let Some(&(input, output)) = points.get(k) else { return false };
    set_point(s, k, curve_graph::place(&points, k, (input + dx, output + dy)));
    true
}

fn graph_drag(s: &mut State, d: &Drag, tx: &Tx, target: Option<usize>) {
    let Some(dialog) = &s.dialog else { return };
    let points = curve_of(dialog);
    match d.phase {
        Phase::Down => {
            let before = snapshot(dialog);
            let picked = target.or_else(|| curve_graph::hit(&points, &AXES, d.x, d.y));
            let index = match picked {
                Some(k) if d.clicks >= 2 => {
                    remove_point(s, k);
                    return;
                }
                Some(k) => Some(k),
                None => curve_graph::insert(&points, (AXES.in_db(d.x), AXES.out_db(d.y))).map(|(next, k)| {
                    write(s, &next);
                    k
                }),
            };
            let Some(k) = index else { return };
            let Some(dialog) = &mut s.dialog else { return };
            let Some(&(input, output)) = curve_of(dialog).get(k) else { return };
            dialog.curve.grab = Some(Grab { index: k, x: AXES.x(input), y: AXES.y(output), before });
        }
        Phase::Move => {
            let Some(grab) = dialog.curve.grab else { return };
            let at = curve_graph::dragged(&grab, &AXES, (d.dx, d.dy), tx.mods().shift);
            set_point(s, grab.index, curve_graph::place(&points, grab.index, at));
        }
        Phase::Up => {
            let Some(grab) = s.dialog.as_mut().and_then(|d| d.curve.grab.take()) else { return };
            if d.cancelled() {
                restore(s, &grab.before);
            }
        }
    }
}

#[cfg(test)]
#[path = "dynamics_processing_window_tests.rs"]
mod tests;
