use crate::app::{Doc, Mode, Pending, State, file_name};
use crate::dialog::{self, Kind};
use crate::editor::timecode;
use crate::handles::{self, Edge};
use crate::record::{self, METER_W, Target};
use crate::wave::{self, WaveView};
use crate::{dialog_view, multi, multi_view, sheet, theme};
use rune::{
    Cx, El, FileDialogOptions, KeyPlatform, Keybind, LineCap, Phase, PopupItem, PopupMenu, Shape, Tx, WheelEvent, canvas,
    canvas_with, col, el, memo, row, text,
};
use std::sync::Arc;

const TICK_STEPS: [f64; 22] = [
    0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0,
    600.0, 900.0, 1800.0, 3600.0,
];
const MIN_TICK_GAP: f64 = 90.0;
const TOOLBAR_CLIPBOARD_MIN_W: f32 = 780.0;
const TOOLBAR_DELETE_MIN_W: f32 = 840.0;
const TOOLBAR_TIME_MIN_W: f32 = 1000.0;
const TOOLBAR_ZOOM_MIN_W: f32 = 1120.0;
const TOOLBAR_INPUT_MIN_W: f32 = 1260.0;
const TOOLBAR_MULTI_UNDO_MIN_W: f32 = 720.0;
const TOOLBAR_MULTI_MIXDOWN_MIN_W: f32 = 780.0;
const TOOLBAR_MULTI_SAVE_SESSION_MIN_W: f32 = 880.0;
const TOOLBAR_MULTI_TIME_MIN_W: f32 = 1040.0;
const TOOLBAR_MULTI_ZOOM_MIN_W: f32 = 1160.0;
const TOOLBAR_MULTI_INPUT_MIN_W: f32 = 1300.0;
const STATUS_UPDATE_NOTE_MIN_W: f32 = 760.0;
const STATUS_UPDATE_SELECTION_BUTTON_MIN_W: f32 = 960.0;
const STATUS_UPDATE_SELECTION_NOTE_MIN_W: f32 = 1100.0;

pub fn view(s: &State, _: &mut Cx<State>) -> El {
    s.sync_live();
    let page = col()
        .key("page")
        .w_full()
        .h_full()
        .fill(theme::GROUND)
        .on_layout(|s: &mut State, rect: [f32; 4]| s.window_w = rect[2])
        .child(toolbar(s))
        .child(hairline());
    let page = match s.mode {
        Mode::Waveform => page.child(ruler(s)).child(body(s)),
        Mode::Multitrack => page.child(multi_view::body(s)),
    }
    .child(hairline())
    .child(status(s));
    let page = match sheet::view(s) {
        Some(sheet) => el().w_full().h_full().child(page).child(sheet),
        None => page,
    };
    match &s.dialog {
        Some(d) => el().w_full().h_full().child(page).child(dialog_view::view(s, d)),
        None => page,
    }
}

pub fn open_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Open".into(),
        filters: vec![(
            "Audio and sessions".into(),
            ["wav", "mp3", "flac", "ogg", "m4a", "aac", "aif", "aiff", "fmsession", "sesx"].map(String::from).to_vec(),
        )],
        ..FileDialogOptions::default()
    };
    tx.open_files(options, |s: &mut State, picked, tx| match picked {
        Ok(Some(paths)) => {
            if let Some(p) = paths.into_iter().next() {
                s.request(Pending::Open(p), tx);
            }
        }
        Ok(None) => {}
        Err(e) => s.error = Some(format!("The file dialog failed: {e}")),
    });
}

fn hairline() -> El {
    el().w_full().h(1.0).fill(theme::HAIRLINE)
}

pub(crate) fn button(key: &str, label: &str, enabled: bool, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let b = el()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(10.0)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL);
    if !enabled {
        return b.disabled(true).child(text(label).font(theme::LABEL).color(theme::INK_DIM));
    }
    b.focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            on(s, tx);
            s.sync_title(tx);
        })
        .child(text(label).font(theme::LABEL).color(theme::INK))
}

pub(crate) fn group(children: impl IntoIterator<Item = El>) -> El {
    children.into_iter().fold(row().gap(4.0).items_center(), El::child)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub clipboard: bool,
    pub delete: bool,
    pub undo: bool,
    pub mixdown: bool,
    pub save_session: bool,
    pub time: bool,
    pub zoom: bool,
    pub input: bool,
}

pub fn shown(mode: Mode, width: f32) -> Shown {
    let wave = mode == Mode::Waveform;
    Shown {
        clipboard: wave && width >= TOOLBAR_CLIPBOARD_MIN_W,
        delete: wave && width >= TOOLBAR_DELETE_MIN_W,
        undo: wave || width >= TOOLBAR_MULTI_UNDO_MIN_W,
        mixdown: !wave && width >= TOOLBAR_MULTI_MIXDOWN_MIN_W,
        save_session: !wave && width >= TOOLBAR_MULTI_SAVE_SESSION_MIN_W,
        time: width >= if wave { TOOLBAR_TIME_MIN_W } else { TOOLBAR_MULTI_TIME_MIN_W },
        zoom: width >= if wave { TOOLBAR_ZOOM_MIN_W } else { TOOLBAR_MULTI_ZOOM_MIN_W },
        input: width >= if wave { TOOLBAR_INPUT_MIN_W } else { TOOLBAR_MULTI_INPUT_MIN_W },
    }
}

fn toolbar(s: &State) -> El {
    let shown = shown(s.mode, s.window_w);
    let recording = s.rec.is_recording();
    let mut bar = row().key("toolbar").w_full().h(theme::BAR_H).px(12.0).gap(12.0).items_center();
    let file = file_button();
    bar = match s.mode {
        Mode::Waveform => bar.child(group([file, button("save", "Save", s.can_save(), |s, tx| s.save(tx))]).key("file-group")),
        Mode::Multitrack => bar.child(file),
    };
    bar = bar.child(views(s)).child(transport(s, shown.time));
    if shown.input {
        bar = bar.child(input_meter(s));
    }
    bar = match s.mode {
        Mode::Waveform if s.doc.is_some() => bar.child(edit_groups(s, shown)),
        Mode::Waveform => bar,
        Mode::Multitrack => {
            if shown.undo {
                bar = bar.child(
                    group([
                        button("undo", "Undo", s.multi.can_undo() && !recording, |s, _| multi::undo(s)),
                        button("redo", "Redo", s.multi.can_redo() && !recording, |s, _| multi::redo(s)),
                    ])
                    .key("history"),
                );
            }
            bar.child(multi_view::toolbar(s, shown).key("multi-tools"))
        }
    };
    if !shown.zoom || (s.mode == Mode::Waveform && s.doc.is_none()) {
        return bar;
    }
    bar.child(el().key("spacer").grow(1.0)).child(group([
        button("zoom-out", "−", true, |s, _| zoom(s, 2.0)),
        button("zoom-in", "+", true, |s, _| zoom(s, 0.5)),
        button("zoom-fit", "Fit", true, |s, _| match s.mode {
            Mode::Waveform => {
                let frames = s.frames();
                s.viewport.fit(frames);
            }
            Mode::Multitrack => s.multi.fit(),
        }),
    ])
    .key("zoom"))
}

fn file_button() -> El {
    button("file", "File", true, |s, tx| {
        tx.popup_menu(file_menu(s), "file", |s: &mut State, picked, tx| {
            if let Some(id) = picked {
                file_command(s, id, tx);
                s.sync_title(tx);
            }
        });
    })
}

fn shortcut(item: PopupItem, keys: &str) -> PopupItem {
    match keys.parse() {
        Ok(k) => item.key_equivalent(k),
        Err(_) => item,
    }
}

pub fn file_menu(s: &State) -> PopupMenu {
    let recording = s.rec.is_recording();
    let wave = s.mode == Mode::Waveform;
    let session = s.multi.session().is_some() && !s.saving;
    let (save, save_as) = match s.mode {
        Mode::Waveform => (s.can_save(), s.can_save_as()),
        Mode::Multitrack => (session && (s.multi.is_dirty() || s.multi.path().is_none()), session),
    };
    let new_file = PopupItem::new("new-file", "New File").enabled(!recording);
    let new_session = PopupItem::new("new-session", "New Session").enabled(!recording);
    let (new_file, new_session) =
        if wave { (shortcut(new_file, "mod+shift+n"), new_session) } else { (new_file, shortcut(new_session, "mod+shift+n")) };
    PopupMenu::new()
        .item(new_file)
        .item(new_session)
        .item(shortcut(PopupItem::new("open", "Open…").enabled(!recording), "mod+o"))
        .separator()
        .item(shortcut(PopupItem::new("save", "Save").enabled(save), "mod+s"))
        .item(shortcut(PopupItem::new("save-as", "Save As…").enabled(save_as), "mod+shift+s"))
        .separator()
        .item(PopupItem::new("export", "Export…").enabled(sheet::can_export(s)))
        .item(PopupItem::new("batch", "Batch Process…").enabled(!recording))
        .separator()
        .item(PopupItem::new("preferences", "Preferences…").enabled(!recording))
}

fn file_command(s: &mut State, id: &str, tx: &mut Tx) {
    match (id, s.mode) {
        ("new-file", _) => s.request(Pending::NewFile, tx),
        ("new-session", _) => s.request(Pending::NewSession, tx),
        ("open", _) => open_dialog(tx),
        ("save", Mode::Waveform) if s.can_save() => s.save(tx),
        ("save", Mode::Multitrack) => multi::save(s, tx),
        ("save-as", Mode::Waveform) if s.can_save_as() => s.save_as(tx),
        ("save-as", Mode::Multitrack) => multi::save_as(s, tx),
        ("export", _) => sheet::open_export(s),
        ("batch", _) => sheet::open_batch(s),
        ("preferences", _) => sheet::open_preferences(s),
        _ => {}
    }
}

fn zoom(s: &mut State, factor: f64) {
    match s.mode {
        Mode::Waveform => s.zoom(factor),
        Mode::Multitrack => {
            let marker = s.marker();
            s.multi.zoom(factor, marker);
        }
    }
}

fn views(s: &State) -> El {
    let recording = s.rec.is_recording();
    let segment = |key: &str, label: &str, mode: Mode| {
        let on = s.mode == mode;
        let b = el()
            .key(key)
            .role("radio")
            .label(label)
            .checked(on)
            .h(24.0)
            .px(10.0)
            .items_center()
            .radius(theme::RADIUS - 2.0)
            .child(text(label.to_string()).font(theme::LABEL).color(if on { theme::INK } else { theme::INK_DIM }));
        match (on, recording) {
            (true, _) => b.fill(theme::CONTROL_PRESS),
            (false, true) => b.disabled(true),
            (false, false) => b
                .focusable(true)
                .keyboard_focus_only()
                .hover_fill(theme::CONTROL_HOVER)
                .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                    s.set_mode(mode);
                    s.sync_title(tx);
                }),
        }
    };
    row()
        .key("views")
        .role("radiogroup")
        .label("View")
        .h(28.0)
        .padding(2.0)
        .gap(2.0)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL)
        .child(segment("view-wave", "Waveform", Mode::Waveform))
        .child(segment("view-multi", "Multitrack", Mode::Multitrack))
}

fn transport(s: &State, time: bool) -> El {
    let recording = s.rec.is_recording();
    let running = s.playhead.is_some();
    let can_play = match s.mode {
        Mode::Waveform => s.doc.is_some(),
        Mode::Multitrack => s.multi.session().is_some(),
    };
    let rate = match s.mode {
        Mode::Waveform => s.doc.as_ref().map(Doc::rate),
        Mode::Multitrack => s.multi.session().map(|x| x.rate),
    };
    let mut items = vec![
        button("play", if running { "Stop" } else { "Play" }, can_play || recording, |s, _| s.toggle_play()),
        record_button(s),
    ];
    if let Some(rate) = rate.filter(|_| time) {
        items.push(
            text(timecode(s.marker(), rate))
                .live_text(&s.live_time)
                .min_w(150.0)
                .pl(6.0)
                .font(theme::TIME)
                .color(if running || recording { theme::PLAYHEAD } else { theme::INK }),
        );
    }
    group(items).key("transport")
}

fn record_button(s: &State) -> El {
    let recording = s.rec.is_recording();
    let enabled = recording || s.can_record();
    let dot = el().w(8.0).h(8.0).radius(4.0).fill(if enabled { theme::RECORD } else { theme::INK_DIM });
    let label = text("Record").font(theme::LABEL).color(if enabled { theme::INK } else { theme::INK_DIM });
    let b = el()
        .key("record")
        .role("button")
        .label("Record")
        .checked(recording)
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .items_center()
        .radius(theme::RADIUS)
        .fill(if recording { theme::RECORD_ACTIVE } else { theme::CONTROL })
        .child(dot)
        .child(label);
    if !enabled {
        return b.disabled(true);
    }
    b.focusable(true)
        .keyboard_focus_only()
        .hover_fill(if recording { theme::RECORD_ACTIVE } else { theme::CONTROL_HOVER })
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(|s: &mut State, tx: &mut Tx| s.toggle_record(tx))
}

fn input_meter(s: &State) -> El {
    let picker = el()
        .key("input")
        .role("button")
        .label("Input")
        .a11y_value(s.rec.shown_name(s.audio).to_string())
        .w(METER_W + 12.0)
        .h(16.0)
        .gap(4.0)
        .items_center()
        .radius(4.0)
        .hover_fill(theme::CONTROL_HOVER)
        .focusable(true)
        .keyboard_focus_only()
        .child(text(s.rec.shown_name(s.audio).to_string()).font(theme::SMALL).color(theme::INK_DIM).truncate())
        .child(text("▾").font(theme::SMALL).color(theme::INK_DIM))
        .on_press_tx(|s: &mut State, tx: &mut Tx| {
            let menu = input_menu(s);
            tx.popup_menu(menu, "input", |s: &mut State, picked, tx| match picked {
                Some("meter") => s.meter_input(),
                Some(id) => {
                    if let Err(e) = s.rec.choose(s.audio, id) {
                        s.error = Some(e);
                    }
                    s.sync_title(tx);
                }
                None => {}
            });
        });
    let bars = col().gap(2.0).child(meter_bar(s, 0)).child(meter_bar(s, 1));
    let clip = el().w(6.0).h(8.0).radius(1.0).fill(theme::METER_TRACK).child(
        el().w(6.0).h(8.0).radius(1.0).fill(theme::RECORD).live_opacity(&s.rec.clip),
    );
    col()
        .key("input-meter")
        .label("Input level")
        .range_value(f64::from(s.rec.meter()[0]), 0.0, 1.0)
        .gap(3.0)
        .child(picker)
        .child(row().gap(4.0).items_center().child(bars).child(clip))
}

fn input_menu(s: &State) -> PopupMenu {
    let recording = s.rec.is_recording();
    let current = record::item_id(s.rec.shown_name(s.audio));
    let items = record::inputs(s.audio).into_iter().map(|(_, name)| {
        let id = record::item_id(&name);
        PopupItem::new(id.clone(), name).checked(id == current).enabled(!recording)
    });
    PopupMenu::new()
        .items(items)
        .separator()
        .item(PopupItem::new("meter", "Meter input").checked(s.rec.is_open()).enabled(!recording))
}

fn meter_bar(s: &State, c: usize) -> El {
    let warn_x = METER_W * record::meter_frac(10f32.powf(record::WARN_DB / 20.0));
    el().w(METER_W)
        .h(3.0)
        .clip_soft(0.0)
        .child(el().w(warn_x).h(3.0).fill(theme::WAVE).absolute(0.0, 0.0))
        .child(el().w(METER_W - warn_x).h(3.0).fill(theme::METER_WARN).absolute(warn_x, 0.0))
        .child(el().w(METER_W).h(3.0).fill(theme::METER_TRACK).origin(1.0, 0.5).live_w_frac(&s.rec.cover[c]).absolute(0.0, 0.0))
        .child(el().w(1.0).h(3.0).fill(theme::INK).absolute(0.0, 0.0).live_offset(&s.rec.hold[c]))
}

fn edit_groups(s: &State, shown: Shown) -> El {
    let selected = s.can_edit_selection();
    let mut clipboard = Vec::new();
    if shown.clipboard {
        clipboard.push(button("cut", "Cut", selected, |s, _| s.cut()));
        clipboard.push(button("copy", "Copy", selected, |s, _| s.copy()));
        clipboard.push(button("paste", "Paste", s.can_paste(), |s, _| s.paste()));
    }
    if shown.delete {
        clipboard.push(button("delete", "Delete", selected, |s, _| s.delete()));
    }
    let mut edit = row().key("edit").gap(12.0).items_center().child(group([
        button("undo", "Undo", s.can_undo(), |s, _| s.undo()),
        button("redo", "Redo", s.can_redo(), |s, _| s.redo()),
    ]));
    if !clipboard.is_empty() {
        edit = edit.child(group(clipboard));
    }
    edit.child(effects_button(s))
}

fn effects_button(s: &State) -> El {
    button("effects", "Effects", s.can_apply_effect(), |s, tx| {
        tx.popup_menu(dialog::menu(s.noise_print.is_some()), "effects", |s: &mut State, picked, tx| {
            if let Some(kind) = picked.and_then(Kind::from_id) {
                s.run_effect(kind);
                s.sync_title(tx);
            }
        });
    })
}

fn ruler(s: &State) -> El {
    let mut r = el().key("ruler").w_full().h(theme::RULER_H).clip_soft(0.0);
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
        .on_drop_files(|s: &mut State, paths: &[std::path::PathBuf], tx: &mut Tx| {
            if let Some(p) = paths.first() {
                s.request(Pending::Open(p.clone()), tx);
            }
        });
    match (&s.doc, &s.opening, &s.error) {
        (_, Some(path), _) => area.center().child(text(format!("Opening {}…", file_name(path))).font(theme::BODY).color(theme::INK_DIM)),
        (None, None, Some(e)) => area.center().child(text(e.clone()).font(theme::BODY).color(theme::DANGER)),
        (None, None, None) => area
            .center()
            .child(text(empty_hint(KeyPlatform::current())).font(theme::BODY).color(theme::INK_DIM)),
        (Some(doc), None, _) => area.child(waveform(s, doc)),
    }
}

const WAVE_SHARE: f32 = 0.4;

fn waveform(s: &State, doc: &Doc) -> El {
    let v = &s.viewport;
    let session = doc.session();
    let version = (
        Arc::as_ptr(session) as usize,
        v.start.to_bits(),
        v.frames_per_point.to_bits(),
        v.width.to_bits(),
        s.selection.map(|x| (x.start, x.end)),
        s.spectral.shown,
    );
    let wave = WaveView { session: session.clone(), viewport: v.clone(), selection: s.selection };
    let lanes = memo("wave-lanes", version, move || {
        canvas_with(move |size, scale| wave::shape(&wave, size, scale)).w_full().h_full()
    });
    let marker = el().key("marker").w(1.0).h_full().fill(theme::PLAYHEAD).absolute(0.0, 0.0).live_offset(&s.live_marker);
    let area = el().key("wave-canvas").w_full().h_full();
    let area = if s.spectral.shown {
        let top = wave_overlays(s, doc, el().key("wave-pane").w_full().h_frac(WAVE_SHARE).child(lanes));
        area.child(col().w_full().h_full().child(top).child(hairline()).child(crate::spectral::pane(s, doc)))
    } else {
        wave_overlays(s, doc, area.child(lanes))
    };
    area.child(marker)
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

fn wave_overlays(s: &State, doc: &Doc, mut area: El) -> El {
    let v = &s.viewport;
    if let Some(Target::Wave { at, .. }) = &s.rec.target {
        let columns = wave::live_columns(&s.rec.live, *at, v, v.width.ceil().max(1.0) as usize);
        let (at, viewport, channels) = (*at, v.clone(), doc.session().channels);
        area = area.child(
            canvas_with(move |size, _| wave::live_shape(&columns, at, &viewport, channels, size))
                .w_full()
                .h_full()
                .absolute(0.0, 0.0),
        );
    }
    if let Some(drag) = s.fade_drag {
        let (frames, viewport) = (doc.frames(), v.clone());
        area = area.child(
            canvas_with(move |size, _| wave::fade_shape(&drag, frames, &viewport, size)).w_full().h_full().absolute(0.0, 0.0),
        );
    }
    if s.can_apply_effect() {
        area = area.child(fade_handle(s, Edge::In)).child(fade_handle(s, Edge::Out));
    }
    area
}

fn fade_handle(s: &State, edge: Edge) -> El {
    let v = &s.viewport;
    let left = match edge {
        Edge::In => v.x_of(0.0),
        Edge::Out => v.x_of(s.frames() as f64) - handles::SIZE,
    };
    let (key, label) = match edge {
        Edge::In => ("fade-in-handle", "Fade in"),
        Edge::Out => ("fade-out-handle", "Fade out"),
    };
    if left < -handles::SIZE || left > v.width {
        return el();
    }
    el().key(key)
        .role("slider")
        .label(label)
        .w(handles::SIZE)
        .h(handles::SIZE)
        .fill(theme::HANDLE)
        .hover_fill(theme::INK)
        .absolute(left, 0.0)
        .on_drag(move |s: &mut State, d: &mut rune::Drag, _| match d.phase {
            Phase::Down => {}
            Phase::Move if d.dx.abs().max(d.dy.abs()) >= handles::DRAG_SLOP => s.fade_handle(edge, left + d.x, d.dy),
            Phase::Move => s.fade_drag = None,
            Phase::Up => s.release_fade_handle(!d.cancelled() && d.dx.abs().max(d.dy.abs()) >= handles::DRAG_SLOP),
        })
}

fn status(s: &State) -> El {
    let mut bar = row().key("status").w_full().h(theme::STATUS_H).px(12.0).gap(20.0).items_center();
    let fact = |label: &str, value: String| {
        row().gap(6.0).child(text(label.to_string()).font(theme::NUM).color(theme::INK_DIM)).child(text(value).font(theme::NUM).color(theme::INK))
    };
    let (name, session, selection) = match s.mode {
        Mode::Waveform => (s.doc.as_ref().map(|d| d.name.clone()), s.doc.as_ref().map(Doc::session), s.selection),
        Mode::Multitrack => (s.multi.name(), s.multi.session(), s.multi.selection),
    };
    if let (Some(name), Some(session)) = (name, session) {
        let rate = session.rate;
        bar = bar.child(text(name).font(theme::NUM).color(theme::INK).truncate());
        if let Some(sel) = selection {
            bar = bar
                .child(fact("Start", timecode(sel.start, rate)))
                .child(fact("End", timecode(sel.end, rate)))
                .child(fact("Duration", timecode(sel.len(), rate)));
        }
        bar = bar.child(el().grow(1.0));
        let channels = match session.channels {
            1 => "Mono".to_string(),
            2 => "Stereo".to_string(),
            n => format!("{n} ch"),
        };
        bar = bar
            .child(text(format!("{} Hz", rate)).font(theme::NUM).color(theme::INK_DIM))
            .child(text(channels).font(theme::NUM).color(theme::INK_DIM))
            .child(text(timecode(session.frames(), rate)).font(theme::NUM).color(theme::INK_DIM));
        if let Some(p) = &s.player {
            bar = bar.child(text(p.device.clone()).font(theme::NUM).color(theme::INK_DIM).truncate());
        }
    } else {
        bar = bar.child(text(sheet::version()).font(theme::NUM).color(theme::INK_DIM)).child(el().grow(1.0));
    }
    if s.mode == Mode::Multitrack && s.multi.adding > 0 {
        bar = bar.child(text("Adding files…").font(theme::NUM).color(theme::INK_DIM));
    }
    if s.saving {
        bar = bar.child(text("Saving…").font(theme::NUM).color(theme::INK_DIM));
    }
    if let Some(x) = &s.sheets.exporting {
        bar = bar
            .child(
                row()
                    .gap(4.0)
                    .shrink()
                    .child(text(format!("Exporting {}", x.name)).font(theme::NUM).color(theme::INK_DIM).truncate())
                    .child(text(format!("{}%", x.percent())).font(theme::NUM).color(theme::INK_DIM)),
            )
            .child(status_button("cancel-export", "Cancel", |s, _| sheet::cancel_export(s)));
    }
    if let Some(name) = &s.fx.running {
        bar = bar.child(text(format!("Applying {name}…")).font(theme::NUM).color(theme::INK_DIM));
    }
    if let Some(e) = s.error.as_ref().filter(|_| s.mode == Mode::Multitrack || s.doc.is_some()) {
        bar = bar.child(text(e.clone()).font(theme::NUM).color(theme::DANGER).truncate());
    }
    with_update(s, bar)
}

fn with_update(s: &State, bar: El) -> El {
    let Some(update) = &s.update else { return bar };
    let selecting = s.doc.is_some() && s.selection.is_some();
    let note = match update_line(update.version(), s.window_w, selecting) {
        UpdateLine::Hidden => return bar,
        UpdateLine::Button => None,
        UpdateLine::Note(note) => Some(text(note).font(theme::SMALL).color(theme::INK_DIM)),
    };
    let restart = status_button("restart-update", "Restart to update", |s, tx| s.request_update(tx));
    bar.child(note.into_iter().fold(row().gap(6.0).items_center(), El::child).child(restart))
}

fn status_button(key: &str, label: &str, on: fn(&mut State, &mut Tx)) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .keyboard_focus_only()
        .h(20.0)
        .px(6.0)
        .items_center()
        .radius(theme::RADIUS)
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(on)
        .child(text(label.to_string()).font(theme::SMALL).color(theme::INK))
}

pub fn empty_hint(platform: KeyPlatform) -> String {
    format!("Drop an audio file here, or press {}", Keybind::new("mod+o").label_on(platform))
}

#[derive(Debug, PartialEq)]
pub enum UpdateLine {
    Hidden,
    Button,
    Note(String),
}

pub fn update_line(version: &str, width: f32, selecting: bool) -> UpdateLine {
    let (button_min, note_min) = if selecting {
        (STATUS_UPDATE_SELECTION_BUTTON_MIN_W, STATUS_UPDATE_SELECTION_NOTE_MIN_W)
    } else {
        (0.0, STATUS_UPDATE_NOTE_MIN_W)
    };
    if width >= note_min {
        UpdateLine::Note(format!("FM Studio {version} is ready"))
    } else if width >= button_min {
        UpdateLine::Button
    } else {
        UpdateLine::Hidden
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
