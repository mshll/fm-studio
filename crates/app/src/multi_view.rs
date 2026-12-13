use crate::app::{Mode, State, file_name};
use crate::editor::Viewport;
use crate::icons::{self, Glyph};
use crate::multi::envelope_edit::{self, Line};
use crate::multi::track_height::{self, Row};
use crate::multi::{self, Gesture, MAX_DB, MIN_DB, Param, Part, Toggle};
use crate::view::{Shown, segment_button, shortcut_tip, strip, tip};
use crate::{marker_view, ruler, sheet, theme};
use fm_studio_engine::{
    Bus, Clip, Edge, Envelope, Fade, FadeShape, Overlaps, Peaks, RackTarget, Route, Session, Span, Track, crossfade_gain, fade_in_gain,
    fade_out_gain,
};
use rune::{
    Color, Cursor, Drag, El, LineCap, Phase, PopupItem, PopupMenu, ScrollSpec, Shape, Tx, WheelEvent, canvas, canvas_with, col, el, memo,
    row, text, text_input,
};
use std::path::PathBuf;
use std::sync::Arc;

pub const HEADER_W: f32 = 216.0;
pub const LANE_H: f32 = track_height::TRACK_H;
const CONTROLS_MIN_H: f32 = 56.0;
const ROUTING_MIN_H: f32 = 74.0;
const METER_SCALE_MIN_H: f32 = 48.0;
const PAD: f32 = 2.0;
const NAME_H: f32 = 16.0;
pub const HANDLE: f32 = 8.0;
const HANDLE_SLOP: f32 = 3.0;
pub const EDGE: f32 = 5.0;
const FADE_STEPS: u64 = 32;
const PRECISE_NOTCH: f32 = 40.0;
const TOGGLE_W: f32 = 22.0;
const VALUE_BAR_H: f32 = 2.0;
const VOLUME_W: f32 = 84.0;
const PAN_W: f32 = 56.0;
const FX_W: f32 = 44.0;
const POINT: f32 = 6.0;
const POINT_HOVER: f32 = 8.0;
const METER_TICKS: [f32; 6] = [-48.0, -36.0, -24.0, -12.0, -6.0, 0.0];
const METER_CHAR_W: f32 = 7.0;
const METER_LABEL_GAP: f32 = 6.0;

pub fn hit(track: &Track, v: &Viewport, x: f32, y: f32, lane_h: f32) -> Option<(usize, Part)> {
    if y < PAD || y > lane_h - PAD {
        return None;
    }
    let order: Vec<usize> = track.front_order().into_iter().rev().filter(|&i| track.clips[i].source.is_some()).collect();
    let span = |i: usize| (v.x_of(track.clips[i].at as f64), v.x_of(track.clips[i].end() as f64));
    let within = |i: usize| {
        let (x0, x1) = span(i);
        x >= x0 && x <= x1
    };
    if !track_height::is_strip(lane_h) && y <= PAD + HANDLE + HANDLE_SLOP {
        let near = |h: f32| (x - h).abs() <= HANDLE / 2.0 + HANDLE_SLOP;
        let reachable: Vec<LaneHandle> =
            lane_handles(track, &track.overlaps(), v).into_iter().filter(|h| within(h.drawer) && near(h.x)).collect();
        let drawer = reachable.first().map(|h| h.drawer);
        let side = |h: &LaneHandle| (h.edge == Edge::Start) != (x < h.x);
        let found = reachable
            .iter()
            .filter(|h| Some(h.drawer) == drawer)
            .min_by(|a, b| (x - a.x).abs().total_cmp(&(x - b.x).abs()).then(side(a).cmp(&side(b))));
        if let Some(h) = found {
            return Some((h.clip, if h.edge == Edge::Start { Part::FadeIn } else { Part::FadeOut }));
        }
    }
    let i = order.into_iter().find(|&i| within(i))?;
    let (x0, x1) = span(i);
    let part = if x1 - x0 < EDGE * 3.0 {
        Part::Body
    } else if x - x0 <= EDGE {
        Part::Start
    } else if x1 - x <= EDGE {
        Part::End
    } else {
        Part::Body
    };
    Some((i, part))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Envelope(envelope_edit::Hit),
    Clip(Option<(usize, Part)>),
}

pub fn target(track: &Track, v: &Viewport, x: f32, y: f32, lane_h: f32, stereo: bool) -> Target {
    if track_height::is_strip(lane_h) {
        return Target::Clip(hit(track, v, x, y, lane_h));
    }
    let line = envelope_edit::hit(track, v, x, y, lane_h, stereo);
    let clip = hit(track, v, x, y, lane_h);
    match (line, clip) {
        (Some(h), _) if h.point.is_some() => Target::Envelope(h),
        (_, Some((_, part))) if part != Part::Body => Target::Clip(clip),
        (Some(h), _) => Target::Envelope(h),
        (None, _) => Target::Clip(clip),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaneHandle {
    pub clip: usize,
    pub edge: Edge,
    pub x: f32,
    pub drawer: usize,
}

struct Wanted {
    clip: usize,
    edge: Edge,
    candidates: Vec<(usize, f32)>,
}

pub fn lane_handles(track: &Track, overlaps: &Overlaps, v: &Viewport) -> Vec<LaneHandle> {
    let order: Vec<usize> = track.front_order().into_iter().rev().filter(|&i| track.clips[i].source.is_some()).collect();
    let mut rank = vec![usize::MAX; track.clips.len()];
    for (r, &i) in order.iter().enumerate() {
        rank[i] = r;
    }
    let span = |i: usize| (v.x_of(track.clips[i].at as f64), v.x_of(track.clips[i].end() as f64));
    let mut over: Vec<Vec<usize>> = vec![Vec::new(); track.clips.len()];
    let mut by_at: Vec<usize> = order.clone();
    by_at.sort_unstable_by_key(|&i| track.clips[i].at);
    let mut active: Vec<usize> = Vec::new();
    for &i in &by_at {
        let at = track.clips[i].at;
        active.retain(|&j| track.clips[j].end() > at);
        for &j in &active {
            over[i].push(j);
            over[j].push(i);
        }
        active.push(i);
    }
    let mut edges: Vec<[Vec<(usize, u64)>; 2]> = vec![[Vec::new(), Vec::new()]; track.clips.len()];
    for x in overlaps.crossfades() {
        edges[x.into][0].push((x.front, x.span.end));
        edges[x.out][1].push((x.front, x.span.start));
    }
    let place = |clip: usize, edge: Edge, drawer: usize, natural: f32, taken: &[LaneHandle]| {
        let below = rank.get(drawer).copied().filter(|&r| r != usize::MAX)?;
        let (x0, x1) = span(clip);
        let start = edge == Edge::Start;
        let mut x = natural;
        loop {
            if (start && x <= x0) || (!start && x >= x1) {
                return None;
            }
            let at = x;
            let hides = |(j0, j1): (f32, f32)| if start { at > j0 && at <= j1 } else { at >= j0 && at < j1 };
            if let Some((j0, j1)) = over[clip].iter().chain([&clip]).filter(|&&j| rank[j] < below).map(|&j| span(j)).find(|&j| hides(j)) {
                x = if start { j0 } else { j1 };
            } else if taken.iter().any(|t| t.drawer == drawer && t.edge == edge && (t.x - at).abs() < HANDLE) {
                x += if start { -(HANDLE + 2.0 * HANDLE_SLOP) } else { HANDLE + 2.0 * HANDLE_SLOP };
            } else {
                return Some(LaneHandle { clip, edge, x, drawer });
            }
        }
    };
    let mut wanted: Vec<Wanted> = Vec::new();
    for &clip in &order {
        let [a, b] = handles(overlaps, track, clip, v);
        let (x0, x1) = span(clip);
        let half = HANDLE / 2.0;
        let clamp = |x: f32| if x1 - x0 < HANDLE { (x0 + x1) / 2.0 } else { x.clamp(x0 + half, x1 - half) };
        for (edge, own) in [(Edge::Start, a), (Edge::End, b)] {
            let mut candidates: Vec<(usize, f32)> =
                edges[clip][usize::from(edge == Edge::End)].iter().map(|&(front, frame)| (front, clamp(v.x_of(frame as f64)))).collect();
            candidates.sort_by_key(|&(drawer, _)| rank[drawer]);
            if candidates.is_empty() {
                candidates.push((clip, own));
            }
            wanted.push(Wanted { clip, edge, candidates });
        }
    }
    let settled = |w: &Wanted| {
        w.candidates.first().is_some_and(|&(drawer, natural)| place(w.clip, w.edge, drawer, natural, &[]).is_some_and(|h| h.x == natural))
    };
    wanted.sort_by_key(|w| !settled(w));
    let mut found: Vec<LaneHandle> = Vec::new();
    let mut by_drawer: Vec<Vec<LaneHandle>> = vec![Vec::new(); track.clips.len()];
    for Wanted { clip, edge, candidates } in wanted {
        if let Some(h) = candidates.into_iter().find_map(|(drawer, natural)| place(clip, edge, drawer, natural, &by_drawer[drawer])) {
            by_drawer[h.drawer].push(h);
            found.push(h);
        }
    }
    found.sort_by_key(|h| rank[h.drawer]);
    found
}

pub fn handles(overlaps: &Overlaps, track: &Track, clip: usize, v: &Viewport) -> [f32; 2] {
    let c = &track.clips[clip];
    handle_xs(c.at, c.len, overlaps.fades(clip).unwrap_or((c.fade_in, c.fade_out)), v)
}

fn handle_xs(at: u64, len: u64, (fade_in, fade_out): (Fade, Fade), v: &Viewport) -> [f32; 2] {
    let x0 = v.x_of(at as f64);
    let x1 = v.x_of((at + len) as f64);
    let half = HANDLE / 2.0;
    let px = |frames: u64| (frames as f64 / v.frames_per_point) as f32;
    let clamp = |x: f32| if x1 - x0 < HANDLE { (x0 + x1) / 2.0 } else { x.clamp(x0 + half, x1 - half) };
    [clamp(x0 + px(visible(fade_in, len))), clamp(x1 - px(visible(fade_out, len)))]
}

pub fn visible(fade: Fade, clip_len: u64) -> u64 {
    fade.len.saturating_sub(fade.skip).min(clip_len)
}

pub fn fade_in_curve(fade: Fade, clip_len: u64, steps: u64) -> Vec<[f64; 2]> {
    let shown = visible(fade, clip_len) as f64;
    (0..=steps)
        .map(|k| {
            let i = shown * k as f64 / steps as f64;
            let j = ((i + fade.skip as f64).round() as u64).min(fade.len.saturating_sub(1));
            [i, f64::from(fade_in_gain(fade.shape, j, fade.len))]
        })
        .collect()
}

pub fn fade_out_curve(fade: Fade, clip_len: u64, steps: u64) -> Vec<[f64; 2]> {
    let tail = fade.len.saturating_sub(fade.skip);
    let shown = visible(fade, clip_len) as f64;
    let first = (tail as f64 - shown).max(0.0);
    let start = clip_len as f64 - shown;
    (0..=steps)
        .map(|k| {
            let d = shown * k as f64 / steps as f64;
            let m = ((first + d).round() as u64).min(fade.len.saturating_sub(1));
            [start + d, f64::from(fade_out_gain(fade.shape, m, fade.len))]
        })
        .collect()
}

pub fn volume_frac(db: f32) -> f32 {
    ((db - MIN_DB) / (MAX_DB - MIN_DB)).clamp(0.0, 1.0)
}

pub fn pan_span(pan: f32) -> [f32; 2] {
    let p = 0.5 + pan.clamp(-100.0, 100.0) / 200.0;
    [p.min(0.5), p.max(0.5)]
}

pub fn toolbar(s: &State, shown: Shown) -> El {
    let m = &s.multi;
    let session = m.session();
    let has = session.is_some();
    let frames = session.map_or(0, |x| x.frames());
    let can_save = has && !s.saving && (m.is_dirty() || m.path().is_none());
    let mut items = vec![
        segment_button("add-files", "Add files", !s.rec.is_recording(), |_, tx| multi::add_dialog(tx)),
        segment_button("add-track", "Add track", has, |s, _| multi::add_track(s)),
        shortcut_tip(segment_button("split", "Split", frames > 0, |s, _| multi::split(s)), "mod+k"),
    ];
    if shown.mixdown {
        let mixdown = segment_button("mixdown", "Mixdown", sheet::can_export(s), |s, _| sheet::open_export(s));
        items.push(tip(mixdown, "Export a mixdown", None));
    }
    if shown.save_session {
        items.push(shortcut_tip(segment_button("save-session", "Save session", can_save, multi::save), "mod+s"));
    }
    strip(items)
}

pub fn body(s: &State) -> El {
    let area = col()
        .key("multitrack")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(theme::LANE)
        .on_drop_files(|s: &mut State, paths: &[PathBuf], _: &mut Tx| multi::add_files(s, paths.to_vec()));
    let m = &s.multi;
    if let Some(path) = &m.opening {
        return area.center().child(text(format!("Opening {}…", file_name(path))).font(theme::BODY).color(theme::INK_DIM));
    }
    let Some(session) = m.shown() else {
        return area.center().child(text("Drop audio files here to start a session").font(theme::BODY).color(theme::INK_DIM));
    };
    let main = col()
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .child(ruler(s, session))
        .child(hairline())
        .child(tracks(s, session))
        .child(hairline())
        .child(master(s, session));
    let content = match s.multi.rack {
        Some(target) => row().w_full().grow(1.0).min_h(0.0).child(main).child(vline()).child(rack_view::panel(s, session, target)),
        None => row().w_full().grow(1.0).min_h(0.0).child(main),
    };
    let area = area.child(content);
    match &s.multi.duck {
        Some(form) => area.child(duck_view::form(session, form)),
        None => area,
    }
}

fn hairline() -> El {
    el().w_full().h(1.0).fill(theme::HAIRLINE)
}

fn vline() -> El {
    el().w(1.0).h_full().fill(theme::HAIRLINE)
}

fn ruler(s: &State, session: &Session) -> El {
    let v = &s.multi.viewport;
    let rate = f64::from(session.rate);
    let lane = el()
        .key("multi-ruler")
        .grow(1.0)
        .h_full()
        .clip_soft(0.0)
        .on_layout(|s: &mut State, rect: [f32; 4]| {
            let first = s.multi.viewport.width <= 1.0;
            s.multi.viewport.width = rect[2];
            if first {
                s.multi.fit();
            }
        })
        .on_drag(|s: &mut State, d: &mut Drag, _| {
            let frame = s.multi.frame_at(d.x);
            s.multi.cursor = frame;
            s.multi.selection = None;
        })
        .on_wheel(|s: &mut State, e: WheelEvent, _: &mut Tx| ruler_wheel(s, e))
        .child(ruler::scale(v, rate, &marker_view::flag_spans(s, Mode::Multitrack)))
        .child(marker_view::ruler_marks(s, Mode::Multitrack))
        .child(marker(s));
    row().w_full().h(theme::RULER_H).fill(theme::GROUND).child(el().w(HEADER_W).h_full()).child(vline()).child(lane)
}

fn marker(s: &State) -> El {
    el().key("marker").w(1.0).h_full().fill(theme::PLAYHEAD).absolute(0.0, 0.0).live_offset(&s.live_marker)
}

fn tracks(s: &State, session: &Arc<Session>) -> El {
    let list = col()
        .key("tracks")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .on_layout(|s: &mut State, rect: [f32; 4]| s.multi.tracks_h = rect[3])
        .on_drag(|s: &mut State, d: &mut Drag, _| {
            let x = d.x - HEADER_W - 1.0;
            multi::ground_drag(s, d, x);
        });
    if session.tracks.is_empty() {
        return list.center().child(text("Drop audio files here, or add a track").font(theme::BODY).color(theme::INK_DIM));
    }
    let stereo = session.channels >= 2;
    let list = session.tracks.iter().enumerate().fold(list, |list, (t, track)| {
        let size = Lane { h: s.multi.row_h(session, Row::Track(t)), collapsed: s.multi.height(session, Row::Track(t)).collapsed };
        list.child(
            row()
                .key(format!("track-{t}"))
                .w_full()
                .h(size.h)
                .child(header(s, session, t, track, size))
                .child(vline())
                .child(lane(s, t, track, stereo, size)),
        )
        .child(hairline())
    });
    let list = session.buses.iter().enumerate().fold(list, |list, (b, bus)| list.child(bus_row(s, session, b, bus)).child(hairline()));
    let marks = el()
        .absolute(HEADER_W + 1.0, 0.0)
        .w(s.multi.viewport.width.max(1.0))
        .h_full()
        .clip_soft(0.0)
        .child(marker_view::lane_marks(s, Mode::Multitrack));
    let ground = row().absolute(0.0, 0.0).h_full().child(el().w(HEADER_W).h_full().fill(theme::GROUND)).child(vline());
    el().w_full().grow(1.0).min_h(0.0).child(ground).child(list.h_full()).child(marks)
}

fn header(s: &State, session: &Session, t: usize, track: &Track, lane: Lane) -> El {
    let tracks = session.tracks.len();
    let toggles = row()
        .ml(4.0)
        .gap(2.0)
        .child(toggle(format!("mute-{t}"), "M", "Mute", track.mute, theme::INK, track_toggle(t, Toggle::Mute)))
        .child(toggle(format!("solo-{t}"), "S", "Solo", track.solo, theme::METER_WARN, track_toggle(t, Toggle::Solo)))
        .child(toggle(format!("arm-{t}"), "R", "Arm for recording", track.armed, theme::RECORD, track_toggle(t, Toggle::Arm)));
    let db = multi::gain_db(track.gain);
    let pan = (track.pan * 100.0).round();
    let head = col()
        .w(HEADER_W)
        .h_full()
        .px(theme::SPACE_M)
        .py(5.0)
        .gap(4.0)
        .fill(theme::GROUND)
        .on_secondary_press(move |_: &mut State, p, tx: &mut Tx| {
            let menu = PopupMenu::new().item(PopupItem::new("auto-duck", "Auto-Duck…").enabled(tracks > 1));
            tx.popup_menu(menu, p, move |s: &mut State, picked, _| {
                if picked == Some("auto-duck") {
                    multi::open_duck(s, t);
                }
            });
        })
        .child(
            row()
                .w_full()
                .gap(4.0)
                .items_center()
                .child(collapse(format!("collapse-{t}"), Row::Track(t), lane.collapsed))
                .child(text(track.name.clone()).font(theme::LABEL).color(theme::INK).truncate().grow(1.0))
                .child(toggles),
        );
    let head = if lane.h >= CONTROLS_MIN_H {
        head.child(
            row()
                .gap(theme::SPACE_M)
                .items_center()
                .child(value(s, Param::Volume(t), VOLUME_W, multi::db_label(db), [0.0, volume_frac(db)]))
                .child(value(s, Param::Pan(t), PAN_W, multi::pan_label(pan), pan_span(pan)))
                .child(fx_button(s, RackTarget::Track(t), track.rack.slots.len())),
        )
    } else {
        head
    };
    let head = match routing(session, track).filter(|_| lane.h >= ROUTING_MIN_H) {
        Some(line) => head.child(text(line).font(theme::SMALL).color(theme::INK_DIM).truncate()),
        None => head,
    };
    head.child(resize_handle(format!("resize-{t}"), Row::Track(t)))
}

fn collapse(key: String, row: Row, collapsed: bool) -> El {
    let label = if collapsed { "Expand" } else { "Minimize" };
    let glyph = canvas(icons::glyph(Glyph::Chevron, theme::INK_DIM)).w(icons::SIZE).h(icons::SIZE).rotate(if collapsed {
        -std::f32::consts::FRAC_PI_2
    } else {
        0.0
    });
    el().key(key)
        .role("button")
        .label(label)
        .help(label)
        .w(theme::COMPACT_H)
        .h(theme::COMPACT_H)
        .center()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            s.multi.toggle_collapsed(row);
            s.sync_title(tx);
        })
        .child(glyph)
}

fn resize_handle(key: String, row: Row) -> El {
    let top = row == Row::Master;
    let grow = move |d: &Drag| if top { -d.dy } else { d.dy };
    let handle = el().key(key).h(EDGE).cursor(Cursor::ResizeNs).hover_fill(theme::CONTROL_HOVER).on_drag(
        move |s: &mut State, d: &mut Drag, tx: &mut Tx| match d.phase {
            Phase::Down => s.multi.begin_resize(row),
            Phase::Move => s.multi.resize_by(grow(d)),
            Phase::Up => {
                s.multi.resize_by(grow(d));
                s.multi.end_resize(d.cancelled());
                s.sync_title(tx);
            }
        },
    );
    if top { handle.pin(Some(0.0), Some(0.0), Some(0.0), None) } else { handle.pin(Some(0.0), None, Some(0.0), Some(0.0)) }
}

fn routing(session: &Session, track: &Track) -> Option<String> {
    let bus = |b: usize| session.buses.get(b).map_or("missing bus", |b| b.name.as_str());
    let output = match track.output {
        Route::Bus(b) => Some(format!("Out {}", bus(b))),
        Route::Master => None,
    };
    let sends = track.sends.iter().map(|s| {
        let pre = if s.pre_fader { " pre" } else { "" };
        format!("Send {} {}{pre}", bus(s.bus), multi::db_label(multi::gain_db(s.level)))
    });
    let parts: Vec<String> = output.into_iter().chain(sends).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn bus_row(s: &State, session: &Session, b: usize, bus: &Bus) -> El {
    let row_h = s.multi.row_h(session, Row::Bus(b));
    let collapsed = s.multi.height(session, Row::Bus(b)).collapsed;
    let db = multi::gain_db(bus.gain);
    let pan = (bus.pan * 100.0).round();
    let mute = toggle(format!("bus-mute-{b}"), "M", "Mute", bus.mute, theme::INK, move |s: &mut State, tx: &mut Tx| {
        multi::toggle_bus_mute(s, b);
        s.sync_title(tx);
    });
    let head = col().w(HEADER_W).h_full().px(theme::SPACE_M).py(5.0).gap(4.0).fill(theme::GROUND).child(
        row()
            .w_full()
            .gap(4.0)
            .items_center()
            .child(collapse(format!("collapse-bus-{b}"), Row::Bus(b), collapsed))
            .child(text(bus.name.clone()).font(theme::LABEL).color(theme::INK).truncate().grow(1.0))
            .child(mute.ml(4.0)),
    );
    let head = if row_h >= CONTROLS_MIN_H {
        head.child(
            row()
                .gap(theme::SPACE_M)
                .items_center()
                .child(value(s, Param::BusVolume(b), VOLUME_W, multi::db_label(db), [0.0, volume_frac(db)]))
                .child(value(s, Param::BusPan(b), PAN_W, multi::pan_label(pan), pan_span(pan)))
                .child(fx_button(s, RackTarget::Bus(b), bus.rack.slots.len())),
        )
    } else {
        head
    };
    let head = head.child(resize_handle(format!("resize-bus-{b}"), Row::Bus(b)));
    row().key(format!("bus-{b}")).w_full().h(row_h).child(head).child(vline())
}

fn track_toggle(t: usize, which: Toggle) -> impl Fn(&mut State, &mut Tx) + 'static {
    move |s, tx| {
        multi::toggle(s, t, which);
        s.sync_title(tx);
    }
}

fn fx_button(s: &State, target: RackTarget, count: usize) -> El {
    let key = match target {
        RackTarget::Track(t) => format!("fx-{t}"),
        RackTarget::Bus(b) => format!("fx-bus-{b}"),
        RackTarget::Master => "fx-master".to_string(),
    };
    let open = s.multi.rack == Some(target);
    let label = if count == 0 { "fx".to_string() } else { format!("fx {count}") };
    el().key(key)
        .role("button")
        .label("Effects Rack")
        .help("Effects rack")
        .checked(open)
        .w(FX_W)
        .h(theme::COMPACT_H)
        .center()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .keyboard_focus_only()
        .fill(if open { theme::CONTROL_PRESS } else { theme::CONTROL })
        .hover_fill(if open { theme::CONTROL_PRESS } else { theme::CONTROL_HOVER })
        .on_press(move |s: &mut State| multi::toggle_rack(s, target))
        .child(text(label).font(theme::NUM).color(if count > 0 || open { theme::INK } else { theme::INK_DIM }))
}

fn toggle(key: String, glyph: &str, label: &str, on: bool, color: Color, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let b = el()
        .key(key)
        .role("button")
        .label(label)
        .help(label)
        .w(TOGGLE_W)
        .h(theme::COMPACT_H)
        .center()
        .radius(theme::RADIUS_XS)
        .focusable(true)
        .keyboard_focus_only()
        .on_press_tx(press);
    if on {
        b.fill(color).child(text(glyph).font(theme::LABEL).color(theme::GROUND))
    } else {
        b.fill(theme::CONTROL)
            .hover_fill(theme::CONTROL_HOVER)
            .press_fill(theme::CONTROL_PRESS)
            .child(text(glyph).font(theme::LABEL).color(theme::INK_DIM))
    }
}

fn param_key(param: Param) -> String {
    match param {
        Param::Volume(t) => format!("volume-{t}"),
        Param::Pan(t) => format!("pan-{t}"),
        Param::BusVolume(b) => format!("bus-volume-{b}"),
        Param::BusPan(b) => format!("bus-pan-{b}"),
        Param::Master => "master-volume".to_string(),
        Param::RackOutput(_) => "rack-output".to_string(),
    }
}

pub(crate) fn value(s: &State, param: Param, w: f32, label: String, span: [f32; 2]) -> El {
    let key = param_key(param);
    let shell = el().key(key).w(w).h(theme::COMPACT_H).radius(theme::RADIUS_SM).fill(theme::CONTROL).clip_rounded(theme::RADIUS_SM);
    if s.multi.editing == Some(param) {
        return shell.px(6.0).items_center().child(
            text_input(&s.multi.edit, theme::NUM)
                .key("value-edit")
                .single_line()
                .w_full()
                .on_edit(|s: &mut State| &mut s.multi.edit)
                .on_submit(|s: &mut State, tx: &mut Tx| {
                    multi::submit_edit(s);
                    s.sync_title(tx);
                })
                .on_focus_change(|s: &mut State, focused, _| {
                    if !focused {
                        s.multi.cancel_edit();
                    }
                }),
        );
    }
    let a11y = match param {
        Param::Volume(_) | Param::BusVolume(_) | Param::Master => "Volume",
        Param::Pan(_) | Param::BusPan(_) => "Pan",
        Param::RackOutput(_) => "Rack output",
    };
    shell
        .role("slider")
        .label(a11y)
        .cursor(Cursor::ResizeEw)
        .center()
        .hover_fill(theme::CONTROL_HOVER)
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            multi::param_drag(s, param, d);
            if d.phase == Phase::Up {
                s.sync_title(tx);
            }
        })
        .child(
            el().absolute(span[0] * w, theme::COMPACT_H - VALUE_BAR_H)
                .w(((span[1] - span[0]) * w).max(0.0))
                .h(VALUE_BAR_H)
                .fill(theme::INK_DIM),
        )
        .child(text(label).font(theme::NUM).color(theme::INK))
}

fn lane_h(s: &State, t: usize) -> f32 {
    s.multi.shown().map_or(LANE_H, |session| s.multi.row_h(session, Row::Track(t)))
}

fn lane_target(s: &State, t: usize, x: f32, y: f32) -> Target {
    let Some(session) = s.multi.shown() else { return Target::Clip(None) };
    let Some(track) = session.tracks.get(t) else { return Target::Clip(None) };
    target(track, &s.multi.viewport, x, y, lane_h(s, t), session.channels >= 2)
}

fn lane(s: &State, t: usize, track: &Track, stereo: bool, size: Lane) -> El {
    let m = &s.multi;
    let v = &m.viewport;
    let mut lane = el()
        .key(format!("lane-{t}"))
        .grow(1.0)
        .h_full()
        .clip_soft(0.0)
        .cursor(match (m.hover_line, m.hover) {
            (Some((h, _)), _) if h == t => Cursor::Pointer,
            (_, Some((h, Part::Start | Part::End))) if h == t => Cursor::ResizeEw,
            (_, Some((h, Part::FadeIn | Part::FadeOut))) if h == t => Cursor::Pointer,
            _ => Cursor::Default,
        })
        .on_pointer_move_local(move |s: &mut State, p, tx| {
            let (line, part) = match lane_target(s, t, p.x, p.y) {
                Target::Envelope(h) => (Some((t, h)), None),
                Target::Clip(part) => (None, part),
            };
            let hover = part.map(|(_, p)| (t, p));
            if hover == s.multi.hover && line == s.multi.hover_line {
                tx.live_only();
            } else {
                s.multi.hover = hover;
                s.multi.hover_line = line;
            }
        })
        .on_secondary_press_local(move |s: &mut State, p, tx: &mut Tx| {
            if !multi::editable(s) || s.multi.duck.is_some() || s.multi.gesture.is_some() {
                return;
            }
            let Target::Clip(Some((clip, _))) = lane_target(s, t, p.x, p.y) else { return };
            s.multi.selected = Some((t, clip));
            s.multi.selection = None;
            s.multi.point = None;
            tx.popup_menu(multi::clip_menu(s), p.window(), |s: &mut State, picked, tx| {
                if let Some(id) = picked {
                    multi::clip_command(s, id);
                    s.sync_title(tx);
                }
            });
        })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let pressed = match d.phase {
                Phase::Down => lane_target(s, t, d.x, d.y),
                Phase::Move | Phase::Up => match s.multi.gesture {
                    Some(Gesture::Point { at, .. }) => Target::Envelope(envelope_edit::Hit { clip: at.clip, line: at.line, point: None }),
                    _ => Target::Clip(None),
                },
            };
            match pressed {
                Target::Envelope(h) => {
                    let lane_h = lane_h(s, t);
                    multi::envelope_drag(s, t, h, d, lane_h);
                }
                Target::Clip(found) => multi::lane_drag(s, t, found, d),
            }
            if d.phase == Phase::Up {
                s.sync_title(tx);
            }
        })
        .on_wheel(wheel)
        .on_drop_files(move |s: &mut State, paths: &[PathBuf], _: &mut Tx| multi::add_files_to(s, paths.to_vec(), Some(t)));
    let order = track.front_order();
    let overlaps = track.overlaps();
    let handles = lane_handles(track, &overlaps, v);
    let layers = Layers { order: &order, overlaps, handles, highlighted: m.highlighted() };
    for &c in &order {
        let marks = Marks {
            stereo,
            selected: m.point.filter(|p| p.track == t && p.clip == c).map(|p| (p.line, p.index)),
            hover: m.hover_line.filter(|(h, x)| *h == t && x.clip == c).map(|(_, x)| (x.line, x.point)),
        };
        if let Some(view) = clip_el((t, c), track, v, &layers, marks, size) {
            lane = lane.child(view);
        }
    }
    if let Some(sel) = m.selection.filter(|x| !x.is_empty()) {
        let a = v.x_of(sel.start as f64).clamp(0.0, v.width);
        let b = v.x_of(sel.end as f64).clamp(0.0, v.width);
        lane = lane.child(el().absolute(a, 0.0).w((b - a).max(1.0)).h(size.h).fill(theme::SELECTION));
    }
    lane.child(marker(s))
}

fn wheel(s: &mut State, e: WheelEvent, _: &mut Tx) -> bool {
    if e.mods.shift || e.dx.abs() > e.dy.abs() || e.mods.cmd {
        return ruler_wheel(s, e);
    }
    if !e.mods.alt {
        return false;
    }
    if e.dy != 0.0 {
        s.multi.zoom_tracks(track_height::ZOOM_STEP.powf(notches(&e)));
    }
    true
}

fn ruler_wheel(s: &mut State, e: WheelEvent) -> bool {
    let frames = s.multi.extent();
    if e.mods.shift || e.dx.abs() > e.dy.abs() {
        let d = if e.dx != 0.0 { e.dx } else { e.dy };
        s.multi.viewport.scroll_by(-d, frames);
    } else if e.dy != 0.0 {
        s.multi.viewport.zoom_at(e.x, 0.8f64.powf(f64::from(notches(&e))), frames);
    }
    true
}

fn notches(e: &WheelEvent) -> f32 {
    if e.precise { e.dy / PRECISE_NOTCH } else { e.dy.signum() }
}

#[derive(Clone, Copy)]
struct Lane {
    h: f32,
    collapsed: bool,
}

#[derive(Clone, Copy, PartialEq, Hash)]
struct Marks {
    stereo: bool,
    selected: Option<(Line, usize)>,
    hover: Option<(Line, Option<usize>)>,
}

struct Layers<'a> {
    order: &'a [usize],
    overlaps: Overlaps,
    handles: Vec<LaneHandle>,
    highlighted: Option<(usize, usize)>,
}

impl Layers<'_> {
    fn rank(&self, clip: usize) -> usize {
        self.order.iter().position(|&i| i == clip).unwrap_or(0)
    }
}

struct Under {
    source: Arc<Peaks>,
    offset: u64,
    at: u64,
    gain: f32,
    from: u64,
    to: u64,
}

#[derive(Clone, Copy)]
struct Partner {
    span: Span,
    shape: FadeShape,
    front_rising: bool,
    complement: bool,
}

impl Partner {
    fn gain(&self, i: u64) -> f64 {
        let n = self.span.len();
        if self.complement {
            1.0 - crossfade_gain(self.shape, i, n, self.front_rising)
        } else {
            crossfade_gain(self.shape, i, n, !self.front_rising)
        }
    }

    fn key(&self) -> (u64, u64, u8, bool, bool) {
        let s = self.span;
        (s.start, s.end, self.shape as u8, self.front_rising, self.complement)
    }
}

fn under(track: &Track, clip: usize, layers: &Layers) -> Vec<Under> {
    let c = &track.clips[clip];
    let rank = layers.rank(clip);
    layers.order[..rank]
        .iter()
        .filter_map(|&j| {
            let b = &track.clips[j];
            let (from, to) = (b.at.max(c.at), b.end().min(c.end()));
            let source = b.source.clone().filter(|_| from < to)?;
            Some(Under { source, offset: b.offset, at: b.at, gain: b.gain, from, to })
        })
        .collect()
}

fn partners(track: &Track, clip: usize, layers: &Layers) -> Vec<Partner> {
    layers
        .overlaps
        .crossfades()
        .iter()
        .filter(|x| x.front == clip)
        .map(|x| {
            let back = x.other(clip);
            let edge = x.front_edge();
            let complement = !x.asymmetric;
            let shape = if complement { track.clips[clip].fade(edge).shape } else { track.clips[back].fade(edge.facing()).shape };
            Partner { span: x.span, shape, front_rising: edge == Edge::Start, complement }
        })
        .collect()
}

struct ClipView {
    under: Vec<Under>,
    partners: Vec<Partner>,
    handles: Vec<(f32, bool)>,
    volume: Envelope,
    pan: Envelope,
    marks: Marks,
    source: Arc<Peaks>,
    offset: u64,
    len: u64,
    at: u64,
    fade_in: Fade,
    fade_out: Fade,
    gain: f32,
    selected: bool,
    viewport: Viewport,
    left: f32,
    lane: Lane,
}

fn clip_name(clip: &Clip, track: &Track) -> String {
    clip.source
        .as_ref()
        .and_then(|p| p.data().origin.path().and_then(|o| o.file_stem().map(|n| n.to_string_lossy().into_owned())))
        .unwrap_or_else(|| track.name.clone())
}

fn envelope_key(env: &Envelope) -> Vec<(u64, u32)> {
    env.points.iter().map(|p| (p.pos, p.value.to_bits())).collect()
}

fn fade_key(f: Fade) -> (u64, u64, u8) {
    (f.len, f.skip, f.shape as u8)
}

fn clip_el((t, c): (usize, usize), track: &Track, v: &Viewport, layers: &Layers, marks: Marks, lane: Lane) -> Option<El> {
    let clip = &track.clips[c];
    let source = clip.source.clone()?;
    let x0 = v.x_of(clip.at as f64);
    let x1 = v.x_of(clip.end() as f64);
    if x1 < 0.0 || x0 > v.width {
        return None;
    }
    let selected = layers.highlighted == Some((t, c));
    let (fade_in, fade_out) = layers.overlaps.fades(c).unwrap_or((clip.fade_in, clip.fade_out));
    let under = under(track, c, layers);
    let partners = partners(track, c, layers);
    let drawn: Vec<(f32, bool)> =
        layers.handles.iter().filter(|h| h.drawer == c).map(|h| (h.x, layers.highlighted == Some((t, h.clip)))).collect();
    let left = x0.max(-theme::RADIUS_SM);
    let right = x1.min(v.width + theme::RADIUS_SM);
    let w = (right - left).max(1.0);
    let h = lane.h - PAD * 2.0;
    let strip = lane.collapsed || track_height::is_strip(lane.h);
    let version = (
        Arc::as_ptr(&source) as usize,
        clip.offset,
        clip.len,
        clip.at,
        (fade_key(fade_in), fade_key(fade_out)),
        clip.gain.to_bits(),
        selected,
        (v.start.to_bits(), v.frames_per_point.to_bits(), v.width.to_bits()),
        (envelope_key(&clip.volume), envelope_key(&clip.pan), marks),
        (lane.h.to_bits(), lane.collapsed),
        under.iter().map(|u| (Arc::as_ptr(&u.source) as usize, u.offset, u.at, u.gain.to_bits(), u.from, u.to)).collect::<Vec<_>>(),
        (partners.iter().map(Partner::key).collect::<Vec<_>>(), drawn.iter().map(|&(x, on)| (x.to_bits(), on)).collect::<Vec<_>>()),
    );
    let name = clip_name(clip, track);
    let view = ClipView {
        under,
        partners,
        handles: drawn,
        volume: clip.volume.clone(),
        pan: clip.pan.clone(),
        marks,
        source,
        offset: clip.offset,
        len: clip.len,
        at: clip.at,
        fade_in,
        fade_out,
        gain: clip.gain,
        selected,
        viewport: v.clone(),
        left,
        lane,
    };
    let [fade_in, fade_out] = if strip { [x0, x1] } else { handles(&layers.overlaps, track, c, v) };
    let inset = if strip { 6.0 } else { HANDLE / 2.0 + 6.0 };
    let name_x = x0.max(0.0).max(fade_in) - left + inset;
    let name_w = x1.min(v.width).min(fade_out) - left - name_x - inset;
    let name_y = if lane.collapsed { ((h - NAME_H) / 2.0).max(0.0) } else { 1.0 };
    Some(memo(format!("clip-{t}-{c}"), version, move || {
        let mut e = el()
            .key(format!("clip-{t}-{c}"))
            .absolute(left, PAD)
            .w(w)
            .h(h)
            .child(canvas_with(move |size, scale| clip_shape(&view, size, scale)).absolute(0.0, 0.0).w(w).h(h));
        if name_w > 16.0 {
            e = e.child(
                text(name)
                    .font(theme::SMALL)
                    .color(if selected { theme::INK } else { theme::INK_DIM })
                    .truncate()
                    .max_w(name_w)
                    .absolute(name_x, name_y),
            );
        }
        e
    }))
}

fn clip_shape(c: &ClipView, [w, h]: [f32; 2], scale: f32) -> Shape {
    let v = &c.viewport;
    let x0 = v.x_of(c.at as f64) - c.left;
    let x1 = v.x_of((c.at + c.len) as f64) - c.left;
    let step = 1.0 / scale;
    let mut s =
        Shape::new().rounded_rect([x0, 0.0, x1 - x0, h], theme::RADIUS_SM, if c.selected { theme::CLIP_SELECTED } else { theme::CLIP });
    if c.lane.collapsed {
        return s;
    }

    let data = c.source.data();
    let channels = data.channels.len().clamp(1, 2);
    let top = NAME_H;
    let lane_h = ((h - top - PAD) / channels as f32).max(1.0);
    let from = x0.max(0.0);
    let to = x1.min(w);
    let columns = ((to - from) * scale).ceil().max(0.0) as usize;
    let frames_per_px = v.frames_per_point / f64::from(scale);
    let start = c.offset as f64 + (v.frame_at(from + c.left) - c.at as f64);
    for ch in 0..channels {
        let mid = top + lane_h * (ch as f32 + 0.5);
        let amp = lane_h / 2.0 - 1.0;
        s = s.line([from, mid], [to, mid], step, LineCap::Butt, theme::CENTER_LINE);
        for u in &c.under {
            let from = (v.x_of(u.from as f64) - c.left).max(from);
            let to = (v.x_of(u.to as f64) - c.left).min(to);
            let columns = ((to - from) * scale).ceil().max(0.0) as usize;
            let start = u.offset as f64 + (v.frame_at(from + c.left) - u.at as f64);
            let ch = ch.min(u.source.data().channels.len().saturating_sub(1));
            for (i, p) in u.source.columns(ch, start, frames_per_px, columns).iter().enumerate() {
                let hi = mid - (p.max * u.gain).clamp(-1.0, 1.0) * amp;
                let lo = (mid - (p.min * u.gain).clamp(-1.0, 1.0) * amp).max(hi + step);
                s = s.rect([from + i as f32 * step, hi, step, lo - hi], theme::WAVE_DIM);
            }
        }
        for (i, p) in c.source.columns(ch, start, frames_per_px, columns).iter().enumerate() {
            let hi = mid - (p.max * c.gain).clamp(-1.0, 1.0) * amp;
            let lo = (mid - (p.min * c.gain).clamp(-1.0, 1.0) * amp).max(hi + step);
            s = s.rect([from + i as f32 * step, hi, step, lo - hi], theme::WAVE);
        }
    }
    if track_height::is_strip(c.lane.h) {
        return s;
    }

    let line = theme::INK.alpha(0.7);
    let point = |[i, g]: [f64; 2]| [x0 + (i / v.frames_per_point) as f32, h - g as f32 * h];
    if visible(c.fade_in, c.len) > 0 {
        let curve: Vec<[f32; 2]> = fade_in_curve(c.fade_in, c.len, FADE_STEPS).into_iter().map(point).collect();
        let end = curve.last().map_or(x0, |p| p[0]);
        let mut shade = vec![[x0, 0.0], [end, 0.0]];
        shade.extend(curve.iter().rev().copied());
        s = s.fill(corners(shade), theme::FADE_SHADE).stroke(curve, step, line);
    }
    if visible(c.fade_out, c.len) > 0 {
        let curve: Vec<[f32; 2]> = fade_out_curve(c.fade_out, c.len, FADE_STEPS).into_iter().map(point).collect();
        let start = curve.first().map_or(x1, |p| p[0]);
        let mut shade = curve.clone();
        shade.push([x1, 0.0]);
        shade.push([start, 0.0]);
        s = s.fill(corners(shade), theme::FADE_SHADE).stroke(curve, step, line);
    }
    for p in &c.partners {
        let n = p.span.len();
        let curve: Vec<[f32; 2]> = (0..=FADE_STEPS)
            .map(|k| {
                let i = (k * n.saturating_sub(1)) / FADE_STEPS;
                let x = v.x_of((p.span.start + k * n / FADE_STEPS) as f64) - c.left;
                [x, h - p.gain(i) as f32 * h]
            })
            .collect();
        s = s.stroke(curve, step, line);
    }

    let clip = Clip {
        source: None,
        offset: c.offset,
        len: c.len,
        at: c.at,
        fade_in: c.fade_in,
        fade_out: c.fade_out,
        volume: c.volume.clone(),
        pan: c.pan.clone(),
        ..Clip::silence(0, 0)
    };
    for &(x, selected) in &c.handles {
        let x = x - c.left;
        s = s.rect([x - HANDLE / 2.0, 0.0, HANDLE, HANDLE], if selected { theme::INK } else { theme::INK_DIM });
    }
    envelope_edit::lines(c.marks.stereo).iter().rev().fold(s, |s, &line| envelope_shape(s, &clip, line, c, scale))
}

fn corners(points: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    let n = points.len();
    (0..n)
        .filter(|&i| {
            let ([ax, ay], [bx, by], [cx, cy]) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
            ((bx - ax) * (cy - by) - (by - ay) * (cx - bx)).abs() > 1e-3
        })
        .map(|i| points[i])
        .collect()
}

fn envelope_shape(mut s: Shape, clip: &Clip, line: Line, c: &ClipView, scale: f32) -> Shape {
    let v = &c.viewport;
    let color = match line {
        Line::Volume => theme::VOLUME_LINE,
        Line::Pan => theme::PAN_LINE,
    };
    let local = |[x, y]: [f32; 2]| [x - c.left, y - PAD];
    let hovered = c.marks.hover.filter(|(l, _)| *l == line);
    let width: f32 = if hovered.is_some_and(|(_, p)| p.is_none()) { 2.0 } else { 1.25 };
    let path: Vec<[f32; 2]> = envelope_edit::polyline(line, clip, v, c.lane.h).into_iter().map(local).collect();
    s = s.stroke(path, width.max(1.0 / scale), color);
    for (i, p) in envelope_edit::points(line, clip, v, c.lane.h) {
        let [x, y] = local(p);
        let size = if hovered.is_some_and(|(_, h)| h == Some(i)) { POINT_HOVER } else { POINT };
        let fill = if c.marks.selected == Some((line, i)) { theme::INK } else { color };
        s = s.rect([x - size / 2.0, y - size / 2.0, size, size], fill);
    }
    s
}

fn master(s: &State, session: &Session) -> El {
    let db = multi::get_param(session, Param::Master).unwrap_or(0.0);
    let h = s.multi.row_h(session, Row::Master);
    let collapsed = s.multi.height(session, Row::Master).collapsed;
    let name = row()
        .grow(1.0)
        .gap(4.0)
        .items_center()
        .child(collapse("collapse-master".to_string(), Row::Master, collapsed))
        .child(text("Master").font(theme::LABEL).color(theme::INK));
    let head = row()
        .w(HEADER_W)
        .h_full()
        .px(theme::SPACE_M)
        .pt(((h.min(Row::Master.default_h()) - theme::COMPACT_H) / 2.0).max(0.0))
        .gap(theme::SPACE_S)
        .items_start()
        .fill(theme::GROUND)
        .child(name)
        .child(fx_button(s, RackTarget::Master, session.master_rack.slots.len()))
        .child(value(s, Param::Master, VOLUME_W, multi::db_label(db), [0.0, volume_frac(db)]))
        .child(resize_handle("resize-master".to_string(), Row::Master));
    row().w_full().h(h).fill(theme::GROUND).child(head).child(vline()).child(meter(s, h))
}

fn meter(s: &State, h: f32) -> El {
    let width = (s.multi.viewport.width - 24.0).max(0.0);
    let bar = |c: usize| crate::view::level_bar([width, 5.0], multi::meter_frac, &s.multi.meter_cover[c], theme::CONTROL);
    let scale = meter_labels(width)
        .into_iter()
        .fold(el().w_full().h(12.0), |row, (x, label)| row.child(text(label).font(theme::SMALL).color(theme::INK_DIM).absolute(x, 0.0)));
    let meter = col().key("meter").grow(1.0).h_full().px(12.0).py(8.0).gap(3.0).child(bar(0)).child(bar(1));
    if h >= METER_SCALE_MIN_H { meter.child(scale) } else { meter }
}

fn meter_label_w(label: &str) -> f32 {
    label.len() as f32 * METER_CHAR_W
}

fn meter_labels(width: f32) -> Vec<(f32, String)> {
    let collides = |kept: &[(f32, String)], x: f32| kept.last().is_some_and(|(at, l)| at + meter_label_w(l) + METER_LABEL_GAP > x);
    METER_TICKS.iter().fold(Vec::new(), |mut kept, &db| {
        let at = (db - multi::METER_FLOOR_DB) / -multi::METER_FLOOR_DB * width;
        let label = if db == 0.0 { "0".to_string() } else { format!("{db}") };
        let x = (if db == 0.0 { at - 8.0 } else { at - 6.0 }).max(0.0);
        if db == 0.0 {
            while collides(&kept, x) {
                kept.pop();
            }
        } else if collides(&kept, x) {
            return kept;
        }
        kept.push((x, label));
        kept
    })
}

#[path = "duck_view.rs"]
mod duck_view;
#[path = "rack_view.rs"]
mod rack_view;

#[cfg(test)]
#[path = "multi_view_tests.rs"]
mod tests;
