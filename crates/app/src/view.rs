use crate::app::{Doc, Mode, Pending, State, file_name};
use crate::dialog::{self, Kind};
use crate::editor::{Side, timecode};
use crate::handles::{self, Edge};
use crate::icons::{self, Glyph};
use crate::keys::VerticalZoom;
use crate::record::{self, METER_W, Target};
use crate::update::Update;
use crate::wave::{self, WaveView};
use crate::{dialog_view, disk, favorites, marker_view, multi, multi_view, ruler, sheet, theme};
use fm_studio_engine::WavFormat;
use rune::{
    Align, Color, Cursor, Cx, El, FileDialogOptions, KeyPlatform, Keybind, Live, Phase, PopupItem, PopupMenu, Tx, WheelEvent, canvas,
    canvas_with, col, el, memo, row, text,
};
use std::sync::Arc;

const EDGE_HIT: f32 = 8.0;
const SCALE_H: f32 = 12.0;
const SCALE_LABEL_W: f32 = 24.0;
const INPUT_TICKS: [f32; 3] = [-48.0, -24.0, 0.0];
const PLAY_TICKS: [f32; 6] = [-48.0, -36.0, -24.0, -12.0, -6.0, 0.0];
const PLAY_METER_H: f32 = 36.0;
const DB_LABEL_HALF_H: f32 = 7.0;
const TOOLBAR_UNDO_MIN_W: f32 = 660.0;
const TOOLBAR_TIME_MIN_W: f32 = 820.0;
const TOOLBAR_INPUT_MIN_W: f32 = 960.0;
const TOOLBAR_ZOOM_MIN_W: f32 = 1120.0;
const TOOLBAR_SPECTRAL_MIN_W: f32 = 1020.0;
const TOOLBAR_CLIPBOARD_MIN_W: f32 = 1280.0;
const TOOLBAR_DELETE_MIN_W: f32 = 1340.0;
const TOOLBAR_MULTI_CLIP_MIN_W: f32 = 690.0;
const TOOLBAR_MULTI_UNDO_MIN_W: f32 = 818.0;
const TOOLBAR_MULTI_MIXDOWN_MIN_W: f32 = 878.0;
const TOOLBAR_MULTI_SAVE_SESSION_MIN_W: f32 = 978.0;
const TOOLBAR_MULTI_TIME_MIN_W: f32 = 1138.0;
const TOOLBAR_MULTI_ZOOM_MIN_W: f32 = 1398.0;
const TOOLBAR_MULTI_INPUT_MIN_W: f32 = 1278.0;
const STATUS_PAD: f32 = 12.0;
const STATUS_GAP: f32 = 20.0;
const FACT_GAP: f32 = 6.0;
const UPDATE_GAP: f32 = 6.0;
const EXPORT_GAP: f32 = 4.0;
const STATUS_BUTTON_PAD: f32 = 6.0;
const NAME_FLOOR: f32 = 120.0;
const DEVICE_FLOOR: f32 = 96.0;
const BUSY_FLOOR: f32 = 120.0;
const ERROR_FLOOR: f32 = 200.0;

pub fn view(s: &State, _: &mut Cx<State>) -> El {
    s.sync_live();
    let page = col()
        .key("page")
        .w_full()
        .h_full()
        .fill(theme::GROUND)
        .on_layout(|s: &mut State, rect: [f32; 4]| {
            s.window_w = rect[2];
            s.window_h = rect[3];
        })
        .child(toolbar(s))
        .child(hairline());
    let page = match (s.mode, &s.doc) {
        (Mode::Waveform, Some(doc)) if s.opening.is_none() => page.child(body(s)).child(hairline()).child(play_meter(s, doc)),
        (Mode::Waveform, _) => page.child(body(s)),
        (Mode::Multitrack, _) => page.child(multi_view::body(s)),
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

pub fn keycaps(spec: &str) -> Vec<String> {
    let platform = KeyPlatform::current();
    Keybind::new(spec).chords_on(platform).first().map(|c| c.keycaps_on(platform)).unwrap_or_default()
}

pub(crate) fn tip(e: El, name: &str, keys: Option<&str>) -> El {
    let e = e.help(name);
    match keys {
        Some(spec) => e.help_keys(keycaps(spec)),
        None => e,
    }
}

pub(crate) fn shortcut_tip(e: El, spec: &str) -> El {
    e.help(Keybind::new(spec).label())
}

fn pressable(b: El, enabled: bool, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    if !enabled {
        return b.disabled(true);
    }
    b.focusable(true).keyboard_focus_only().hover_fill(theme::CONTROL_HOVER).press_fill(theme::CONTROL_PRESS).on_press_tx(
        move |s: &mut State, tx: &mut Tx| {
            on(s, tx);
            s.sync_title(tx);
        },
    )
}

pub(crate) fn icon_button(
    key: &str,
    label: &str,
    glyph: Glyph,
    color: Color,
    enabled: bool,
    on: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let b = el()
        .key(key)
        .role("button")
        .label(label)
        .w(theme::CONTROL_H)
        .h(theme::CONTROL_H)
        .center()
        .radius(theme::RADIUS)
        .child(canvas(icons::glyph(glyph, if enabled { color } else { theme::INK_DISABLED })).w(icons::SIZE).h(icons::SIZE));
    pressable(b, enabled, on)
}

pub(crate) fn segment_button(key: &str, label: &str, enabled: bool, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let b = el()
        .key(key)
        .role("button")
        .label(label)
        .h(theme::CONTROL_H)
        .px(theme::BUTTON_PX)
        .items_center()
        .radius(theme::RADIUS)
        .child(text(label).font(theme::LABEL).color(if enabled { theme::INK } else { theme::INK_DISABLED }));
    pressable(b, enabled, on)
}

pub(crate) fn strip(children: impl IntoIterator<Item = El>) -> El {
    let strip = row().h(theme::CONTROL_H).gap(theme::SPACE_S).items_center().radius(theme::RADIUS).fill(theme::CONTROL);
    children.into_iter().fold(strip, El::child)
}

pub(crate) fn toggle(b: El, on: bool, enabled: bool) -> El {
    let b = b.checked(on);
    if on && enabled { b.fill(theme::CONTROL_PRESS) } else { b }
}

pub(crate) fn button(key: &str, label: &str, enabled: bool, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let b = el()
        .key(key)
        .role("button")
        .label(label)
        .h(theme::CONTROL_H)
        .px(theme::BUTTON_PX)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL);
    if !enabled {
        return b.disabled(true).child(text(label).font(theme::LABEL).color(theme::INK_DISABLED));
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
    pub clip: bool,
    pub undo: bool,
    pub mixdown: bool,
    pub save_session: bool,
    pub time: bool,
    pub zoom: bool,
    pub input: bool,
    pub spectral: bool,
}

pub fn shown(mode: Mode, width: f32) -> Shown {
    let wave = mode == Mode::Waveform;
    Shown {
        clipboard: wave && width >= TOOLBAR_CLIPBOARD_MIN_W,
        delete: wave && width >= TOOLBAR_DELETE_MIN_W,
        clip: !wave && width >= TOOLBAR_MULTI_CLIP_MIN_W,
        undo: width >= if wave { TOOLBAR_UNDO_MIN_W } else { TOOLBAR_MULTI_UNDO_MIN_W },
        mixdown: !wave && width >= TOOLBAR_MULTI_MIXDOWN_MIN_W,
        save_session: !wave && width >= TOOLBAR_MULTI_SAVE_SESSION_MIN_W,
        time: width >= if wave { TOOLBAR_TIME_MIN_W } else { TOOLBAR_MULTI_TIME_MIN_W },
        zoom: width >= if wave { TOOLBAR_ZOOM_MIN_W } else { TOOLBAR_MULTI_ZOOM_MIN_W },
        input: width >= if wave { TOOLBAR_INPUT_MIN_W } else { TOOLBAR_MULTI_INPUT_MIN_W },
        spectral: wave && width >= TOOLBAR_SPECTRAL_MIN_W,
    }
}

fn toolbar(s: &State) -> El {
    let shown = shown(s.mode, s.window_w);
    let recording = s.rec.is_recording();
    let mut bar = row().key("toolbar").w_full().h(theme::BAR_H).px(12.0).gap(12.0).items_center();
    let file = file_button();
    bar = match s.mode {
        Mode::Waveform => bar.child(strip([file, edit_button(), save_button(s)]).key("file-group")),
        Mode::Multitrack if shown.clip => bar.child(strip([file, view_button(s), clip_button(s)]).key("file-group")),
        Mode::Multitrack => bar.child(strip([file, view_button(s)]).key("file-group")),
    };
    bar = bar.child(views(s)).child(transport(s, shown.time));
    if shown.input {
        bar = bar.child(input_meter(s));
    }
    bar = match s.mode {
        Mode::Waveform if s.doc.is_some() => bar.child(edit_groups(s, shown)),
        Mode::Waveform => bar.child(effects_button(s)),
        Mode::Multitrack => {
            if shown.undo {
                bar = bar.child(
                    strip([
                        shortcut_tip(segment_button("undo", "Undo", s.multi.can_undo() && !recording, |s, _| multi::undo(s)), "mod+z"),
                        shortcut_tip(
                            segment_button("redo", "Redo", s.multi.can_redo() && !recording, |s, _| multi::redo(s)),
                            "mod+shift+z",
                        ),
                    ])
                    .key("history"),
                );
            }
            bar.child(multi_view::toolbar(s, shown).key("multi-tools"))
        }
    };
    if s.mode == Mode::Waveform && s.doc.is_none() {
        return bar;
    }
    match (shown.zoom, s.mode) {
        (true, _) => bar.child(el().key("spacer").grow(1.0)).child(view_tools(s)),
        (false, Mode::Waveform) if shown.spectral => bar.child(el().key("spacer").grow(1.0)).child(spectral_toggle(s)),
        (false, _) => bar,
    }
}

fn spectral_toggle(s: &State) -> El {
    let color = if s.spectral.shown { theme::WAVE } else { theme::INK };
    let spectral =
        icon_button("spectral-toggle", "Spectral display", Glyph::Spectral, color, true, |s, _| s.spectral.toggle()).fill(theme::CONTROL);
    tip(toggle(spectral, s.spectral.shown, true), "Spectral display", Some("shift+d"))
}

fn view_tools(s: &State) -> El {
    let wave = s.mode == Mode::Waveform;
    let zoom = strip([
        tip(icon_button("zoom-out", "Zoom out", Glyph::ZoomOut, theme::INK, true, |s, _| zoom(s, 2.0)), "Zoom out", Some("-")),
        tip(icon_button("zoom-in", "Zoom in", Glyph::ZoomIn, theme::INK, true, |s, _| zoom(s, 0.5)), "Zoom in", Some("=")),
        tip(icon_button("zoom-fit", "Zoom to fit", Glyph::Fit, theme::INK, true, |s, _| s.fit()), "Zoom to fit", Some("backslash")),
    ])
    .key("zoom");
    if !wave {
        return zoom;
    }
    row().key("view-tools").gap(12.0).items_center().child(spectral_toggle(s)).child(zoom)
}

fn save_button(s: &State) -> El {
    shortcut_tip(segment_button("save", "Save", s.can_save(), |s, tx| s.save(tx)), "mod+s")
}

fn file_button() -> El {
    segment_button("file", "File", true, |s, tx| {
        tx.popup_menu(file_menu(s), "file", |s: &mut State, picked, tx| {
            if let Some(id) = picked {
                file_command(s, id, tx);
                s.sync_title(tx);
            }
        });
    })
}

pub const VERTICAL_ZOOM: [(&str, &str, &str, VerticalZoom); 3] = [
    ("zoom-in-vertically", "Zoom In Vertically", "alt+=", VerticalZoom::In),
    ("zoom-out-vertically", "Zoom Out Vertically", "alt+-", VerticalZoom::Out),
    ("fit-vertically", "Fit Tracks Vertically", "alt+backslash", VerticalZoom::Fit),
];

pub fn view_menu(s: &State) -> PopupMenu {
    let on = s.multi.session().is_some() && !s.rec.is_recording();
    VERTICAL_ZOOM
        .iter()
        .fold(PopupMenu::new(), |menu, (id, label, keys, _)| menu.item(shortcut(PopupItem::new(*id, *label).enabled(on), keys)))
}

fn view_button(s: &State) -> El {
    segment_button("view", "View", s.multi.session().is_some(), |s, tx| {
        tx.popup_menu(view_menu(s), "view", |s: &mut State, picked, tx| {
            if let Some((.., zoom)) = VERTICAL_ZOOM.iter().find(|x| Some(x.0) == picked) {
                s.multi.vertical_zoom(*zoom);
                s.sync_title(tx);
            }
        });
    })
}

fn clip_button(s: &State) -> El {
    segment_button("clip", "Clip", s.multi.session().is_some(), |s, tx| {
        tx.popup_menu(multi::clip_menu(s), "clip", |s: &mut State, picked, tx| {
            if let Some(id) = picked {
                multi::clip_command(s, id);
                s.sync_title(tx);
            }
        });
    })
}

fn edit_button() -> El {
    segment_button("edit", "Edit", true, |s, tx| {
        tx.popup_menu(edit_menu(s), "edit", |s: &mut State, picked, tx| {
            if let Some(id) = picked {
                edit_command(s, id);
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
    let session = s.multi.session().is_some() && !s.saving;
    let (save, save_as) = match s.mode {
        Mode::Waveform => (s.can_save(), s.can_save_as()),
        Mode::Multitrack => (session && (s.multi.is_dirty() || s.multi.path().is_none()), session),
    };
    let menu = PopupMenu::new()
        .item(shortcut(PopupItem::new("new-session", "New Multitrack Session").enabled(!recording), "mod+n"))
        .item(shortcut(PopupItem::new("new-file", "New Audio File").enabled(!recording), "mod+shift+n"))
        .item(shortcut(PopupItem::new("open", "Open…").enabled(!recording), "mod+o"))
        .separator()
        .item(shortcut(PopupItem::new("close", "Close").enabled(s.can_close()), "mod+w"))
        .separator()
        .item(shortcut(PopupItem::new("save", "Save").enabled(save), "mod+s"))
        .item(shortcut(PopupItem::new("save-as", "Save As…").enabled(save_as), "mod+shift+s"))
        .separator()
        .item(shortcut(PopupItem::new("export", "Export…").enabled(sheet::can_export(s)), "mod+shift+e"))
        .item(PopupItem::new("batch", "Batch Process…").enabled(!recording))
        .separator()
        .item(PopupItem::new("preferences", "Preferences…").enabled(!recording));
    if cfg!(target_os = "macos") { menu } else { menu.separator().item(shortcut(PopupItem::new("exit", "Exit"), "mod+q")) }
}

fn file_command(s: &mut State, id: &str, tx: &mut Tx) {
    match (id, s.mode) {
        ("new-file", _) => s.request(Pending::NewFile, tx),
        ("new-session", _) => s.request(Pending::NewSession, tx),
        ("open", _) => open_dialog(tx),
        ("close", _) => s.close(tx),
        ("save", Mode::Waveform) if s.can_save() => s.save(tx),
        ("save", Mode::Multitrack) => multi::save(s, tx),
        ("save-as", Mode::Waveform) if s.can_save_as() => s.save_as(tx),
        ("save-as", Mode::Multitrack) => multi::save_as(s, tx),
        ("export", _) => sheet::open_export(s),
        ("batch", _) => sheet::open_batch(s),
        ("preferences", _) => sheet::open_preferences(s),
        ("exit", _) => s.exit(tx),
        _ => {}
    }
}

pub fn edit_menu(s: &State) -> PopupMenu {
    let selected = s.can_edit_selection();
    let item = |id: &str, label: &str, enabled: bool, keys: &str| shortcut(PopupItem::new(id, label).enabled(enabled), keys);
    PopupMenu::new()
        .item(item("undo", "Undo", s.can_undo(), "mod+z"))
        .item(item("redo", "Redo", s.can_redo(), "mod+shift+z"))
        .item(item("repeat", "Repeat Last Command", s.can_repeat(), "mod+r"))
        .separator()
        .item(item("cut", "Cut", selected, "mod+x"))
        .item(item("copy", "Copy", selected, "mod+c"))
        .item(item("paste", "Paste", s.can_paste(), "mod+v"))
        .item(item("delete", "Delete", selected, "delete"))
        .separator()
        .item(item("crop", "Crop", s.can_crop(), "mod+t"))
        .item(item("select-all", "Select All", can_select_all(s), "mod+a"))
        .item(item("deselect-all", "Deselect All", can_deselect(s), "mod+shift+a"))
}

fn can_deselect(s: &State) -> bool {
    s.doc.is_some() && !s.rec.is_recording() && (s.selection.is_some() || s.spectral.marquee.is_some())
}

fn can_select_all(s: &State) -> bool {
    s.doc.is_some() && !s.rec.is_recording()
}

fn edit_command(s: &mut State, id: &str) {
    let selected = s.can_edit_selection();
    match id {
        "undo" if s.can_undo() => s.undo(),
        "redo" if s.can_redo() => s.redo(),
        "repeat" => s.repeat_last(),
        "cut" if selected => s.cut(),
        "copy" if selected => s.copy(),
        "paste" if s.can_paste() => s.paste(),
        "delete" if selected => s.delete(),
        "crop" if s.can_crop() => s.crop(),
        "select-all" if can_select_all(s) => s.select_all(),
        "deselect-all" if can_deselect(s) => s.deselect_all(),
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
    let segment = |key: &str, label: &str, mode: Mode, keys: &str| {
        let on = s.mode == mode;
        let b = el()
            .key(key)
            .role("radio")
            .label(label)
            .checked(on)
            .h(theme::SEGMENT_H)
            .px(theme::BUTTON_PX)
            .items_center()
            .radius(theme::RADIUS_SEGMENT)
            .child(text(label.to_string()).font(theme::LABEL).color(if on {
                theme::INK
            } else if recording {
                theme::INK_DISABLED
            } else {
                theme::INK_DIM
            }));
        let b = shortcut_tip(b, keys);
        match (on, recording) {
            (true, _) => b.fill(theme::CONTROL_PRESS),
            (false, true) => b.disabled(true),
            (false, false) => {
                b.focusable(true).keyboard_focus_only().hover_fill(theme::CONTROL_HOVER).on_press_tx(move |s: &mut State, tx: &mut Tx| {
                    s.set_mode(mode);
                    s.sync_title(tx);
                })
            }
        }
    };
    row()
        .key("views")
        .role("radiogroup")
        .label("View")
        .h(theme::CONTROL_H)
        .padding(theme::SEGMENT_PAD)
        .gap(theme::SEGMENT_PAD)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL)
        .child(segment("view-wave", "Waveform", Mode::Waveform, "9"))
        .child(segment("view-multi", "Multitrack", Mode::Multitrack, "0"))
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
    let to_start = icon_button("to-start", "Go to start", Glyph::ToStart, theme::INK, can_play && !recording, |s, _| match s.mode {
        Mode::Waveform => s.go_to_start(),
        Mode::Multitrack => s.multi.move_cursor(0),
    });
    let (glyph, label) = if running { (Glyph::Stop, "Stop") } else { (Glyph::Play, "Play") };
    let play = icon_button("play", label, glyph, theme::INK, can_play || recording, |s, _| s.toggle_play());
    let loop_on = icon_button("loop", "Loop", Glyph::Loop, if s.looping { theme::WAVE } else { theme::INK }, can_play, |s, _| {
        s.toggle_loop();
    });
    let mut items = vec![strip([
        tip(to_start, "Go to start", Some("home")),
        tip(play, label, Some("space")),
        tip(record_button(s), "Record", Some("shift+space")),
        tip(toggle(loop_on, s.looping, can_play), "Loop", Some("mod+l")),
    ])];
    if let Some(rate) = rate.filter(|_| time) {
        let readout = text(timecode(s.marker(), rate))
            .live_text(&s.live_time)
            .min_w(144.0)
            .align(Align::Center)
            .font(theme::TIME)
            .color(if running || recording { theme::PLAYHEAD } else { theme::INK });
        items.push(row().h(theme::CONTROL_H).px(3.0).items_center().radius(theme::RADIUS).fill(theme::LANE).child(readout));
    }
    group(items).key("transport")
}

fn record_button(s: &State) -> El {
    let recording = s.rec.is_recording();
    let enabled = recording || s.can_record();
    let b = icon_button("record", "Record", Glyph::Record, theme::RECORD, enabled, |s, tx| s.toggle_record(tx)).checked(recording);
    if recording { b.fill(theme::RECORD_ACTIVE).hover_fill(theme::RECORD_ACTIVE) } else { b }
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
        .radius(theme::RADIUS_SM)
        .hover_fill(theme::CONTROL_HOVER)
        .focusable(true)
        .keyboard_focus_only()
        .help("Input")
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
    let clip = el()
        .w(6.0)
        .h(8.0)
        .radius(1.0)
        .fill(theme::METER_TRACK)
        .child(el().w(6.0).h(8.0).radius(1.0).fill(theme::RECORD).live_opacity(&s.rec.clip));
    col()
        .key("input-meter")
        .label("Input level")
        .range_value(f64::from(s.rec.meter()[0]), 0.0, 1.0)
        .gap(2.0)
        .child(picker)
        .child(row().gap(4.0).items_center().child(bars).child(clip))
        .child(meter_scale(&INPUT_TICKS, METER_W))
}

fn meter_scale(ticks: &[f32], width: f32) -> El {
    ticks.iter().fold(el().w(width).h(SCALE_H), |scale, &db| {
        let x = record::meter_frac(10f32.powf(db / 20.0)) * width;
        let label = text(format!("{db}").replace('-', "−")).font(theme::SMALL).color(theme::INK_DIM);
        let slot = row().w(SCALE_LABEL_W).h(SCALE_H).items_center();
        let slot = if x + SCALE_LABEL_W / 2.0 > width {
            slot.justify_end().absolute(width - SCALE_LABEL_W, 0.0)
        } else {
            slot.justify_center().absolute((x - SCALE_LABEL_W / 2.0).max(0.0), 0.0)
        };
        scale.child(slot.child(label))
    })
}

fn input_menu(s: &State) -> PopupMenu {
    let recording = s.rec.is_recording();
    let current = record::item_id(s.rec.shown_name(s.audio));
    let items = record::inputs(s.audio).into_iter().map(|(_, name)| {
        let id = record::item_id(&name);
        PopupItem::new(id.clone(), name).checked(id == current).enabled(!recording)
    });
    PopupMenu::new().items(items).separator().item(PopupItem::new("meter", "Meter input").checked(s.rec.is_open()).enabled(!recording))
}

fn meter_bar(s: &State, c: usize) -> El {
    level_bar([METER_W, 3.0], record::meter_frac, &s.rec.cover[c], theme::METER_TRACK)
        .child(el().w(1.0).h(3.0).fill(theme::INK).absolute(0.0, 0.0).live_offset(&s.rec.hold[c]))
}

pub fn zone_edges(w: f32, frac: fn(f32) -> f32) -> [f32; 2] {
    [record::WARN_DB, record::HOT_DB].map(|db| w * frac(10f32.powf(db / 20.0)))
}

pub fn level_bar([w, h]: [f32; 2], frac: fn(f32) -> f32, cover: &Live<f32>, track: Color) -> El {
    let [warn, hot] = zone_edges(w, frac);
    el().w(w)
        .h(h)
        .clip_soft(0.0)
        .child(el().w(warn).h(h).fill(theme::WAVE).absolute(0.0, 0.0))
        .child(el().w(hot - warn).h(h).fill(theme::METER_WARN).absolute(warn, 0.0))
        .child(el().w(w - hot).h(h).fill(theme::METER_HOT).absolute(hot, 0.0))
        .child(el().w(w).h(h).fill(track).origin(1.0, 0.5).live_w_frac(cover).absolute(0.0, 0.0))
}

fn edit_groups(s: &State, shown: Shown) -> El {
    let selected = s.can_edit_selection();
    let mut clipboard = Vec::new();
    if shown.clipboard {
        clipboard.push(shortcut_tip(segment_button("cut", "Cut", selected, |s, _| s.cut()), "mod+x"));
        clipboard.push(shortcut_tip(segment_button("copy", "Copy", selected, |s, _| s.copy()), "mod+c"));
        clipboard.push(shortcut_tip(segment_button("paste", "Paste", s.can_paste(), |s, _| s.paste()), "mod+v"));
    }
    if shown.delete {
        clipboard.push(shortcut_tip(segment_button("delete", "Delete", selected, |s, _| s.delete()), "delete"));
    }
    let mut edit = row().key("edit-tools").gap(12.0).items_center();
    if shown.undo {
        edit = edit.child(strip([
            shortcut_tip(segment_button("undo", "Undo", s.can_undo(), |s, _| s.undo()), "mod+z"),
            shortcut_tip(segment_button("redo", "Redo", s.can_redo(), |s, _| s.redo()), "mod+shift+z"),
        ]));
    }
    if !clipboard.is_empty() {
        edit = edit.child(strip(clipboard));
    }
    edit.child(effects_button(s))
}

fn effects_button(s: &State) -> El {
    button("effects", "Effects", !s.rec.is_recording(), |s, tx| {
        tx.popup_menu(effects_menu(s), "effects", |s: &mut State, picked, tx| {
            if let Some(id) = picked {
                effects_command(s, id);
                s.sync_title(tx);
            }
        });
    })
}

const AUTO_HEAL: &str = "auto-heal";

pub fn effects_menu(s: &State) -> PopupMenu {
    let heal = PopupItem::new(AUTO_HEAL, "Auto Heal Selection").enabled(s.can_heal());
    let heal = match "mod+u".parse() {
        Ok(shortcut) => heal.key_equivalent(shortcut),
        Err(_) => heal,
    };
    dialog::menu(heal, s.noise_print.is_some(), s.can_apply_effect()).submenu("Favorites", favorites::menu(s))
}

fn effects_command(s: &mut State, id: &str) {
    if id == AUTO_HEAL {
        s.auto_heal();
        return;
    }
    match Kind::from_id(id) {
        Some(kind) => s.run_effect(kind),
        None => favorites::pick(s, id),
    }
}

fn ruler(s: &State, doc: &Doc) -> El {
    el().key("ruler")
        .w_full()
        .h(theme::RULER_H)
        .clip_soft(0.0)
        .cursor(Cursor::Pointer)
        .on_drag(|s: &mut State, d: &mut rune::Drag, _| s.scrub(d.x, d.phase))
        .child(ruler::scale(&s.viewport, f64::from(doc.rate()), &marker_view::flag_spans(s, Mode::Waveform)))
        .child(marker_view::ruler_marks(s, Mode::Waveform))
}

fn body(s: &State) -> El {
    let area = el()
        .key("wave")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(theme::LANE)
        .on_layout(|s: &mut State, rect: [f32; 4]| s.set_view_width(rect[2]))
        .on_drop_files(|s: &mut State, paths: &[std::path::PathBuf], tx: &mut Tx| {
            if let Some(p) = paths.first() {
                s.request(Pending::Open(p.clone()), tx);
            }
        });
    match (&s.doc, &s.opening, &s.error) {
        (_, Some(path), _) => area.center().child(text(format!("Opening {}…", file_name(path))).font(theme::BODY).color(theme::INK_DIM)),
        (None, None, Some(e)) => area.center().child(text(e.clone()).font(theme::BODY).color(theme::DANGER)),
        (None, None, None) => area.center().child(text(empty_hint(KeyPlatform::current())).font(theme::BODY).color(theme::INK_DIM)),
        (Some(doc), None, _) => {
            let column = col()
                .key("wave-column")
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .child(overview(s, doc))
                .child(ruler(s, doc))
                .child(area.child(waveform(s, doc)));
            row().key("wave-body").w_full().grow(1.0).min_h(0.0).child(column).child(gutter(s, doc))
        }
    }
}

// Adapted from Howl (MIT, Copyright (c) 2026 Ryan Vogel): apps/howl/src/view.rs
fn overview(s: &State, doc: &Doc) -> El {
    let v = &s.viewport;
    let session = doc.session().clone();
    let version = (Arc::as_ptr(&session) as usize, v.width.to_bits());
    let shape =
        memo("overview-shape", version, move || canvas_with(move |size, scale| wave::overview(&session, size, scale)).w_full().h_full());
    let mut strip = el()
        .key("overview")
        .w_full()
        .h(theme::OVERVIEW_H)
        .fill(theme::OVERVIEW_BG)
        .clip_soft(0.0)
        .cursor(Cursor::Pointer)
        .on_drag(|s: &mut State, d: &mut rune::Drag, _| {
            let frame = f64::from(d.x.clamp(0.0, d.w) / d.w.max(1.0)) * s.frames() as f64;
            s.center_on(frame);
        })
        .child(shape);
    let frames = doc.frames();
    if !s.fit && frames > 0 {
        let x = |frame: f64| (frame / frames as f64) as f32 * v.width;
        let w = (x(v.start + v.visible()) - x(v.start)).max(3.0);
        let a = x(v.start).min(v.width - w);
        strip = strip.child(el().key("overview-window").absolute(a, 0.0).w(w).h(theme::OVERVIEW_H).fill(theme::SELECTION));
    }
    strip
        .child(el().key("overview-head").w(1.0).h(theme::OVERVIEW_H).fill(theme::PLAYHEAD).absolute(0.0, 0.0).live_offset(&s.live_overview))
}

// Adapted from Howl (MIT, Copyright (c) 2026 Ryan Vogel): apps/howl/src/view.rs
fn gutter(s: &State, doc: &Doc) -> El {
    let channels = doc.session().channels.max(1);
    let wave_h = s.spectral.wave_h;
    let lane_h = wave_h / channels as f32;
    let mut scale = el().key("db-scale").w(theme::GUTTER_W).h(wave_h);
    for c in (0..channels).filter(|_| lane_h > 0.0) {
        for (y, label) in wave::db_marks(lane_h, s.amplitude) {
            scale = scale.child(
                row()
                    .w(theme::GUTTER_W)
                    .h(DB_LABEL_HALF_H * 2.0)
                    .pr(4.0)
                    .items_center()
                    .justify_end()
                    .absolute(0.0, c as f32 * lane_h + y - DB_LABEL_HALF_H)
                    .child(text(label).font(theme::SMALL).color(theme::INK_DIM)),
            );
        }
    }
    col().key("gutter").w(theme::GUTTER_W).h_full().clip_soft(0.0).child(el().h(theme::OVERVIEW_H + theme::RULER_H)).child(scale)
}

const WAVE_SHARE: f32 = 0.4;

fn waveform(s: &State, doc: &Doc) -> El {
    let v = &s.viewport;
    let session = doc.session();
    let version =
        (Arc::as_ptr(session) as usize, v.start.to_bits(), v.frames_per_point.to_bits(), v.width.to_bits(), s.spectral.shown, s.amplitude);
    let wave = WaveView { session: session.clone(), viewport: v.clone(), zoom: s.amplitude };
    let lanes = memo("wave-lanes", version, move || canvas_with(move |size, scale| wave::shape(&wave, size, scale)).w_full().h_full());
    let measure = |s: &mut State, rect: [f32; 4]| s.spectral.wave_h = rect[3];
    let marker = el().key("marker").w(1.0).h_full().fill(theme::PLAYHEAD).absolute(0.0, 0.0).live_offset(&s.live_marker);
    let pane = el().key("wave-pane").w_full().on_layout(measure).child(lanes);
    let pane = if s.spectral.shown { pane.h_frac(WAVE_SHARE) } else { pane.h_full() };
    let panes = col().w_full().h_full().child(wave_overlays(s, doc, selection_band(s, pane)));
    let panes = if s.spectral.shown { panes.child(hairline()).child(crate::spectral::pane(s, doc)) } else { panes };
    let area = selection_edges(s, el().key("wave-canvas").w_full().h_full().child(panes));
    let area = if s.can_apply_effect() { area.child(fade_handle(s, Edge::In)).child(fade_handle(s, Edge::Out)) } else { area };
    area.child(marker)
        .on_drag(|s: &mut State, d: &mut rune::Drag, tx: &mut Tx| match d.phase {
            Phase::Down => s.press_at(d.x, d.clicks, tx.mods().shift),
            Phase::Move => s.drag_to(d.x),
            Phase::Up => {
                s.drag_to(d.x);
                s.release_drag();
            }
        })
        .on_wheel(|s: &mut State, e: WheelEvent, _| {
            if e.mods.shift || e.dx.abs() > e.dy.abs() {
                s.scroll_by(-if e.dx != 0.0 { e.dx } else { e.dy });
            } else if e.precise && !e.mods.cmd {
                s.scroll_by(-e.dy);
            } else {
                s.zoom_at(e.x, if e.dy > 0.0 { 0.8 } else { 1.25 });
            }
            true
        })
}

fn selection_band(s: &State, area: El) -> El {
    let Some(selection) = s.selection else { return area };
    let viewport = s.viewport.clone();
    area.child(
        canvas_with(move |size, scale| wave::band(Some(selection), &viewport, size, 1.0 / scale))
            .key("selection")
            .w_full()
            .h_full()
            .absolute(0.0, 0.0),
    )
}

// Adapted from Howl (MIT, Copyright (c) 2026 Ryan Vogel): apps/howl/src/view.rs
fn selection_edges(s: &State, mut area: El) -> El {
    let Some(sel) = s.selection else { return area };
    let v = &s.viewport;
    let edges = [("selection-start", "Selection start", Side::Start, sel.start), ("selection-end", "Selection end", Side::End, sel.end)];
    for (key, label, side, frame) in edges {
        let x = v.x_of(frame as f64);
        if x < -EDGE_HIT / 2.0 || x > v.width + EDGE_HIT / 2.0 {
            continue;
        }
        area = area.child(
            el().key(key)
                .role("slider")
                .label(label)
                .pin(Some(x - EDGE_HIT / 2.0), Some(0.0), None, Some(0.0))
                .w(EDGE_HIT)
                .cursor(Cursor::ResizeEw)
                .on_drag(move |s: &mut State, d: &mut rune::Drag, _| match d.phase {
                    Phase::Down => {
                        d.data = x;
                        s.grab_edge(side);
                    }
                    Phase::Move => s.drag_to(d.data + d.dx),
                    Phase::Up => {
                        s.drag_to(d.data + d.dx);
                        s.release_drag();
                    }
                })
                .child(el().pin(Some(EDGE_HIT / 2.0 - 0.5), Some(0.0), None, Some(0.0)).w(1.0).fill(theme::SELECTION_EDGE)),
        );
    }
    area
}

fn wave_overlays(s: &State, doc: &Doc, mut area: El) -> El {
    let v = &s.viewport;
    if let Some(Target::Wave { at, .. }) = &s.rec.target {
        let columns = wave::live_columns(&s.rec.live, *at, v, v.width.ceil().max(1.0) as usize);
        let (at, viewport, channels, zoom) = (*at, v.clone(), doc.session().channels, s.amplitude);
        area = area.child(
            canvas_with(move |size, _| wave::live_shape(&columns, at, &viewport, channels, zoom, size))
                .w_full()
                .h_full()
                .absolute(0.0, 0.0),
        );
    }
    if let Some(drag) = s.fade_drag {
        let (frames, viewport) = (doc.frames(), v.clone());
        area =
            area.child(canvas_with(move |size, _| wave::fade_shape(&drag, frames, &viewport, size)).w_full().h_full().absolute(0.0, 0.0));
    }
    area = area.child(marker_view::lane_marks(s, Mode::Waveform));
    area
}

fn play_meter(s: &State, doc: &Doc) -> El {
    let width = (s.viewport.width - 24.0).max(0.0);
    let bar = |c: usize| level_bar([width, 5.0], record::meter_frac, &s.play_cover[c], theme::METER_TRACK);
    let bars = (0..doc.session().channels.clamp(1, 2)).fold(col().gap(3.0), |bars, c| bars.child(bar(c)));
    row()
        .key("play-meter")
        .label("Playback level")
        .w_full()
        .h(PLAY_METER_H)
        .items_center()
        .child(col().px(12.0).gap(3.0).child(bars).child(meter_scale(&PLAY_TICKS, width)))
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
    status_bar(s, s.update.as_ref().map(Update::version))
}

struct Part {
    el: El,
    need: Need,
    min: f32,
    joins: bool,
}

impl Part {
    fn fixed(el: El, w: f32) -> Part {
        Part { el, need: Need { fixed: w + STATUS_GAP, floor: 0.0, rank: None }, min: 0.0, joins: false }
    }

    fn cut(el: El, w: f32, floor: f32) -> Part {
        Part { el, need: Need { fixed: STATUS_GAP, floor: w.min(floor), rank: None }, min: 0.0, joins: false }
    }

    fn drops(mut self, rank: Rank) -> Part {
        self.need.rank = Some(rank);
        self
    }
}

fn width(t: &str, style: rune::TextStyle) -> f32 {
    rune::text::measure(t, &[], style, None).0
}

fn status_text(t: String, ink: Color) -> (El, f32) {
    let w = width(&t, theme::NUM);
    (text(t).font(theme::NUM).color(ink), w)
}

fn status_parts(s: &State, update: Option<&str>) -> Vec<Part> {
    let mut parts = Vec::new();
    let fact = |label: &str, value: String| {
        let w = width(label, theme::NUM) + FACT_GAP + width(&value, theme::NUM);
        let el = row()
            .gap(FACT_GAP)
            .child(text(label.to_string()).font(theme::NUM).color(theme::INK_DIM))
            .child(text(value).font(theme::NUM).color(theme::INK));
        (el, w)
    };
    let dim = |t: String| status_text(t, theme::INK_DIM);
    let (name, session, selection) = match s.mode {
        Mode::Waveform => (s.doc.as_ref().map(|d| d.name.clone()), s.doc.as_ref().map(Doc::session), s.selection),
        Mode::Multitrack => (s.multi.name(), s.multi.session(), s.multi.selection),
    };
    let spacer = Part::fixed(el().grow(1.0), 0.0);
    if let (Some(name), Some(session)) = (name, session) {
        let rate = session.rate;
        let (name, w) = status_text(name, theme::INK);
        parts.push(Part::cut(name.truncate(), w, NAME_FLOOR));
        if let Some(sel) = selection {
            let (start, w) = fact("Start", timecode(sel.start, rate));
            parts.push(Part::fixed(start, w).drops(Rank::SelectionEnds));
            let (end, w) = fact("End", timecode(sel.end, rate));
            parts.push(Part::fixed(end, w).drops(Rank::SelectionEnds));
            let (len, w) = fact("Duration", timecode(sel.len(), rate));
            parts.push(Part::fixed(len, w));
        }
        parts.push(spacer);
        let rate_text = format!("{rate} Hz");
        let (format, bits) = match s.mode {
            Mode::Waveform => {
                let wav = s.doc.as_ref().and_then(|d| d.format);
                let channels = match session.channels {
                    1 => "Mono".to_string(),
                    2 => "Stereo".to_string(),
                    n => format!("{n} ch"),
                };
                let parts = [Some(rate_text.as_str()), wav.map(bit_depth), Some(channels.as_str())];
                (parts.into_iter().flatten().collect::<Vec<_>>().join(" • "), disk::bits(wav))
            }
            Mode::Multitrack => (format!("{rate_text} • {MIXING}"), session.bit_depth),
        };
        let (format, w) = dim(format);
        parts.push(Part::fixed(format, w).drops(Rank::Format));
        let (size, w) = dim(disk::size_text(disk::size(session, bits)));
        parts.push(Part::fixed(size, w).drops(Rank::Size));
        let (length, w) = dim(timecode(session.length(), rate));
        parts.push(Part::fixed(length, w).drops(Rank::Length));
        if let Some(free) = disk::folder(s).and_then(|f| s.free.of(&f)) {
            let (free, w) = dim(format!("{} free", disk::size_text(free)));
            parts.push(Part::fixed(free, w).drops(Rank::Free));
        }
        if let Some(p) = &s.player {
            let (device, w) = dim(p.device.clone());
            parts.push(Part::cut(device.truncate(), w, DEVICE_FLOOR).drops(Rank::Device));
        }
    } else {
        let (version, w) = dim(sheet::version());
        parts.push(Part::fixed(version, w));
        parts.push(spacer);
    }
    let busy = |t: &str| {
        let (el, w) = dim(t.to_string());
        Part::cut(el.truncate(), w, BUSY_FLOOR)
    };
    if s.mode == Mode::Multitrack && s.multi.adding > 0 {
        parts.push(busy("Adding files…"));
    }
    if s.saving {
        parts.push(busy("Saving…"));
    }
    if let Some(x) = &s.sheets.exporting {
        let (name, name_w) = dim(format!("Exporting {}", x.name));
        let (percent, percent_w) = dim(format!("{}%", x.percent()));
        let fixed = EXPORT_GAP + percent_w;
        let el = row().gap(EXPORT_GAP).shrink().child(name.truncate()).child(percent);
        parts.push(Part {
            el,
            need: Need { fixed: fixed + STATUS_GAP, floor: name_w.min(BUSY_FLOOR), rank: None },
            min: fixed,
            joins: false,
        });
        let (cancel, w) = status_button("cancel-export", "Cancel", |s, _| sheet::cancel_export(s));
        parts.push(Part::fixed(cancel, w));
    }
    if let Some(name) = &s.fx.running {
        parts.push(busy(&format!("Applying {name}…")));
    }
    if let Some(e) = s.error.as_ref().filter(|_| s.mode == Mode::Multitrack || s.doc.is_some()) {
        let (el, w) = status_text(e.clone(), theme::DANGER);
        parts.push(Part::cut(el.truncate(), w, ERROR_FLOOR));
    }
    if let Some(version) = update {
        let note = format!("FM Studio {version} is ready");
        let w = width(&note, theme::SMALL);
        let el = text(note).font(theme::SMALL).color(theme::INK_DIM);
        parts.push(Part { el, need: Need { fixed: w + UPDATE_GAP, floor: 0.0, rank: Some(Rank::UpdateNote) }, min: 0.0, joins: true });
        let (restart, w) = status_button("restart-update", "Restart to update", |s, tx| s.request_update(tx));
        parts.push(Part::fixed(restart, w).drops(Rank::UpdateButton));
    }
    parts
}

fn status_bar(s: &State, update: Option<&str>) -> El {
    let parts = status_parts(s, update);
    let needs: Vec<Need> = parts.iter().map(|p| p.need).collect();
    let fit = status_fit(s.window_w - 2.0 * STATUS_PAD + STATUS_GAP, &needs);
    let mut bar = row().key("status").w_full().h(theme::STATUS_H).px(STATUS_PAD).gap(STATUS_GAP).items_center();
    let mut held: Option<El> = None;
    for (part, shown) in parts.into_iter().zip(fit.shown) {
        if !shown {
            continue;
        }
        let el = if part.need.floor > 0.0 { part.el.min_w(part.min + part.need.floor * fit.scale) } else { part.el };
        if part.joins {
            held = Some(el);
            continue;
        }
        bar = match held.take() {
            Some(note) => bar.child(row().gap(UPDATE_GAP).items_center().child(note).child(el)),
            None => bar.child(el),
        };
    }
    bar
}

fn status_button(key: &str, label: &str, on: fn(&mut State, &mut Tx)) -> (El, f32) {
    let el = el()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .keyboard_focus_only()
        .h(theme::COMPACT_H)
        .px(STATUS_BUTTON_PAD)
        .items_center()
        .radius(theme::RADIUS)
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(on)
        .child(text(label.to_string()).font(theme::SMALL).color(theme::INK));
    (el, width(label, theme::SMALL) + 2.0 * STATUS_BUTTON_PAD)
}

pub fn bit_depth(format: WavFormat) -> &'static str {
    match format {
        WavFormat::Int16 => "16-bit",
        WavFormat::Int24 => "24-bit",
        WavFormat::Int32 => "32-bit",
        WavFormat::Float32 => "32-bit (float)",
    }
}

const MIXING: &str = "32-bit Mixing";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Free,
    Size,
    UpdateNote,
    Device,
    UpdateButton,
    Format,
    Length,
    SelectionEnds,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Need {
    fixed: f32,
    floor: f32,
    rank: Option<Rank>,
}

#[derive(Debug, PartialEq)]
struct Fit {
    shown: Vec<bool>,
    scale: f32,
}

fn status_fit(room: f32, needs: &[Need]) -> Fit {
    let mut shown = vec![true; needs.len()];
    let total = |shown: &[bool]| needs.iter().zip(shown).filter(|(_, s)| **s).map(|(n, _)| n.fixed + n.floor).sum::<f32>();
    let mut ranks: Vec<Rank> = needs.iter().filter_map(|n| n.rank).collect();
    ranks.sort_unstable();
    ranks.dedup();
    for rank in ranks {
        if total(&shown) <= room {
            break;
        }
        for (n, s) in needs.iter().zip(shown.iter_mut()) {
            *s &= n.rank != Some(rank);
        }
    }
    let kept = needs.iter().zip(&shown).filter(|(_, s)| **s);
    let (fixed, floor) = kept.fold((0.0, 0.0), |(f, l), (n, _)| (f + n.fixed, l + n.floor));
    let scale = if fixed + floor <= room || floor == 0.0 { 1.0 } else { ((room - fixed) / floor).clamp(0.0, 1.0) };
    Fit { shown, scale }
}

pub fn empty_hint(platform: KeyPlatform) -> String {
    format!("Drop an audio file here, or press {}", Keybind::new("mod+o").label_on(platform))
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
