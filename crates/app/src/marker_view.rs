use crate::app::{Mode, State};
use crate::editor::Viewport;
use crate::{markers_ui, theme};
use fm_studio_engine::Marker;
use rune::{Color, Drag, El, LineCap, Phase, Shape, Tx, canvas, canvas_with, el, text, text_input};

const FLAG_H: f32 = 20.0;
const NAME_PAD: f32 = 4.0;
const MIN_FLAG_W: f32 = 8.0;
const RENAME_W: f32 = 140.0;
const BAND: f32 = 0.10;
const BAND_SELECTED: f32 = 0.22;
const RULER_LINE: Color = Color { a: 0.7, ..theme::INK };
const LANE_LINE: Color = Color { a: 0.35, ..theme::INK };

pub fn ruler_marks(s: &State, mode: Mode) -> El {
    let root = el().key("marker-flags").w_full().h(theme::RULER_H).absolute(0.0, 0.0);
    if s.mode != mode {
        return root;
    }
    let v = markers_ui::viewport(s);
    let markers = markers_ui::shown(s);
    let (selected, renaming) = (markers_ui::selected(s), markers_ui::renaming(s));
    let mut lines = Shape::new();
    let mut flags = Vec::new();
    for (i, m) in markers.iter().enumerate() {
        let (a, b) = edges(m, v);
        if b < 0.0 || a > v.width {
            continue;
        }
        let next = markers.get(i + 1).map_or(v.width, |n| v.x_of(n.at as f64));
        let picked = selected == Some(m.id);
        if m.len > 0 {
            let band = Color { a: if picked { BAND_SELECTED } else { BAND }, ..theme::INK };
            lines = lines.rect([a, 0.0, b - a, FLAG_H], band).line([b, 0.0], [b, theme::RULER_H], 1.0, LineCap::Butt, RULER_LINE);
        }
        lines = lines.line([a, 0.0], [a, theme::RULER_H], 1.0, LineCap::Butt, RULER_LINE);
        flags.push(if renaming == Some(m.id) { rename_field(s, a.max(0.0), v.width) } else { flag(m, a, b, next, picked) });
    }
    root.child(canvas(lines.view_box(v.width.max(1.0), theme::RULER_H)).absolute(0.0, 0.0).w_full().h(theme::RULER_H)).children(flags)
}

pub fn lane_marks(s: &State, mode: Mode) -> El {
    let root = el().key("marker-lines").w_full().h_full().absolute(0.0, 0.0).inert();
    if s.mode != mode {
        return root;
    }
    let v = markers_ui::viewport(s);
    let xs: Vec<f32> = markers_ui::shown(s)
        .iter()
        .flat_map(|m| {
            let (a, b) = edges(m, v);
            if m.len > 0 { vec![a, b] } else { vec![a] }
        })
        .filter(|x| (0.0..=v.width).contains(x))
        .collect();
    if xs.is_empty() {
        return root;
    }
    root.child(
        canvas_with(move |[w, h], _| {
            xs.iter().fold(Shape::new(), |shape, x| shape.line([*x, 0.0], [*x, h], 1.0, LineCap::Butt, LANE_LINE)).view_box(w, h)
        })
        .w_full()
        .h_full(),
    )
}

fn edges(m: &Marker, v: &Viewport) -> (f32, f32) {
    (v.x_of(m.at as f64), v.x_of((m.at + m.len) as f64))
}

pub fn flag_spans(s: &State, mode: Mode) -> Vec<(f32, f32)> {
    if s.mode != mode {
        return Vec::new();
    }
    let v = markers_ui::viewport(s);
    let markers = markers_ui::shown(s);
    let renaming = markers_ui::renaming(s);
    markers
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let (a, b) = edges(m, v);
            if b < 0.0 || a > v.width {
                return None;
            }
            if renaming == Some(m.id) {
                let x = rename_x(a.max(0.0), v.width);
                return Some((x, x + RENAME_W));
            }
            let next = markers.get(i + 1).map_or(v.width, |n| v.x_of(n.at as f64));
            let (left, w) = flag_box(m, a, b, next);
            let name = rune::text::measure(&m.name, &[], theme::SMALL, None).0 + 2.0 * NAME_PAD;
            Some((left, left + w.min(name)))
        })
        .collect()
}

fn flag_box(m: &Marker, a: f32, b: f32, next: f32) -> (f32, f32) {
    let range = m.len > 0;
    let left = if range { a.max(0.0) } else { a } + 1.0;
    let right = if range { b.min(next) } else { next };
    (left, (right - left).max(MIN_FLAG_W))
}

fn flag(m: &Marker, a: f32, b: f32, next: f32, picked: bool) -> El {
    let range = m.len > 0;
    let (left, w) = flag_box(m, a, b, next);
    let tint = match (range, picked) {
        (_, true) => BAND_SELECTED,
        (true, false) => BAND,
        (false, false) => 0.0,
    };
    let ink = if picked { theme::INK } else { theme::INK_DIM };
    let name = el().max_w(w).h(FLAG_H).fill(theme::GROUND).clip_soft(0.0).child(
        el().h(FLAG_H)
            .px(NAME_PAD)
            .items_center()
            .fill(Color { a: tint, ..theme::INK })
            .child(text(m.name.clone()).font(theme::SMALL).color(ink)),
    );
    let id = m.id;
    name.key(format!("marker-{id}"))
        .role("button")
        .label(m.name.clone())
        .absolute(left, 0.0)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| match d.phase {
            Phase::Down => markers_ui::press(s, id, d.clicks),
            Phase::Move => markers_ui::drag_by(s, d.dx),
            Phase::Up => {
                markers_ui::drag_by(s, d.dx);
                markers_ui::release(s, d.cancelled());
                s.sync_title(tx);
            }
        })
        .on_secondary_press(move |s: &mut State, at, tx: &mut Tx| {
            markers_ui::select(s, id);
            tx.popup_menu(markers_ui::menu(s, id), at, move |s: &mut State, picked, tx| {
                if let Some(item) = picked {
                    markers_ui::picked(s, id, item);
                    s.sync_title(tx);
                }
            });
        })
}

fn rename_x(x: f32, width: f32) -> f32 {
    x.min(width - RENAME_W).max(0.0)
}

fn rename_field(s: &State, x: f32, width: f32) -> El {
    let field = text_input(&s.markers.edit, theme::SMALL)
        .key("marker-rename-field")
        .single_line()
        .w_full()
        .on_edit(|s: &mut State| &mut s.markers.edit)
        .on_submit(|s: &mut State, tx: &mut Tx| {
            markers_ui::commit_rename(s);
            s.sync_title(tx);
        })
        .on_input_key(|s: &mut State, e: &rune::KeyEvent, _: &mut Tx| {
            let escape = e.key == rune::Key::Escape;
            if escape {
                markers_ui::cancel_rename(s);
            }
            escape
        })
        .on_focus_change(|s: &mut State, focused, tx: &mut Tx| {
            if !focused {
                markers_ui::commit_rename(s);
                s.sync_title(tx);
            }
        });
    el().key("marker-rename")
        .w(RENAME_W)
        .h(FLAG_H)
        .px(NAME_PAD)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL)
        .clip_rounded(theme::RADIUS)
        .absolute(rename_x(x, width), 2.0)
        .child(field)
}

#[cfg(test)]
#[path = "marker_view_tests.rs"]
mod tests;
