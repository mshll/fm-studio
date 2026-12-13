use crate::app::{AfterSave, Mode, Pending, State, after_save, file_name};
use crate::dialog::{CUSTOM_PRESET, Configure, DEFAULT_PRESET, Dialog, GROUPS, Kind, Named, Param as Field, Values};
use crate::editor::{Selection, Viewport};
use crate::effect_presets;
use crate::keys::{Command, VerticalZoom};
use crate::message;
use crate::plugins;
use crate::settings::Favorite;
use envelope_edit::{Hit, Line, pos_at, value_at_y, y_of};
use fm_studio_engine::{
    CallbackStats, Chain, Clip, Document, Duck, Edge, Fade, FadeShape, Height, ImportNote, Imported, Marker, NoisePrint, Opened, Peaks,
    PluginSlot, RACK_OUTPUT_MAX_DB, RACK_OUTPUT_MIN_DB, Rack, RackTarget, Session, Slot, Span, Track, auto_duck, db_to_gain, duck_regions,
    gain_to_db, import_sesx, load_session_with_notes, resample, save_session,
};
use rune::{Drag, FileDialogOptions, Key, KeyEvent, Live, MessageDialog, MessageResult, Phase, PopupItem, PopupMenu, TextEdit, Tx};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use track_height::Row;

pub const NEW_RATE: u32 = 48_000;
pub const NEW_CHANNELS: usize = 2;
pub const MIN_DB: f32 = -60.0;
pub const MAX_DB: f32 = 15.0;
pub const METER_FLOOR_DB: f32 = -60.0;
const SILENT: &str = "-∞";
pub const TOO_SHORT: &str = "The take was too short to keep";
const DB_PER_POINT: f32 = 0.1;
const PAN_PER_POINT: f32 = 1.0;
const SHAPE_DY: f32 = 10.0;
const MOVE_SLOP: f32 = 3.0;
const METER_FALL: f32 = 0.85;
const SESSION_EXT: &str = "fmsession";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Body,
    Start,
    End,
    FadeIn,
    FadeOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param {
    Volume(usize),
    Pan(usize),
    BusVolume(usize),
    BusPan(usize),
    Master,
    RackOutput(RackTarget),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Mute,
    Solo,
    Arm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointRef {
    pub track: usize,
    pub clip: usize,
    pub line: Line,
    pub index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    Clip { track: usize, clip: usize, part: Part, grab: i64, lift: f32, shaped: bool, landed: Option<(usize, usize)> },
    Select { anchor: u64 },
    Mixer { param: Param, from: f32 },
    Point { at: PointRef, grab: i64, dy: f32, added: Option<(u64, f32)> },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RackDrag {
    pub target: RackTarget,
    pub id: u64,
    pub from: usize,
    pub gap: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizing {
    pub row: Row,
    pub from: f32,
    pub px: f32,
}

pub struct DuckForm {
    pub music: usize,
    pub voice: Option<usize>,
    pub fields: Vec<Field>,
    pub running: bool,
    pub typing: Option<usize>,
}

impl DuckForm {
    fn new(session: &Session, music: usize) -> DuckForm {
        let d = Duck::default();
        let others = || (0..session.tracks.len()).filter(move |&t| t != music);
        let voice = others().find(|&t| session.tracks[t].clips.iter().any(|c| c.source.is_some())).or_else(|| others().next());
        let fields = vec![
            Field::new("Threshold", "dB", (-60.0, 0.0, 1.0), 0, d.threshold_db),
            Field::new("Duck amount", "dB", (-40.0, 0.0, 0.5), 1, d.amount_db),
            Field::new("Fade down", "ms", (0.0, 5000.0, 10.0), 0, d.fade_down_ms),
            Field::new("Fade up", "ms", (0.0, 5000.0, 10.0), 0, d.fade_up_ms),
            Field::new("Hold", "ms", (0.0, 5000.0, 50.0), 0, d.hold_ms),
        ];
        DuckForm { music, voice, fields, running: false, typing: None }
    }

    pub fn duck(&self) -> Duck {
        let v = |i: usize| self.fields.get(i).map_or(0.0, Field::current);
        Duck { threshold_db: v(0), amount_db: v(1), fade_down_ms: v(2), fade_up_ms: v(3), hold_ms: v(4) }
    }
}

pub struct Stats(pub Option<CallbackStats>);

impl Drop for Stats {
    fn drop(&mut self) {
        if let Some(c) = self.0 {
            println!(
                "callbacks {} mean {:.3} ms max {:.3} ms over budget {}",
                c.callbacks,
                c.mean.as_secs_f64() * 1000.0,
                c.max.as_secs_f64() * 1000.0,
                c.over_budget
            );
        }
    }
}

enum Done {
    Opened { generation: u64, path: PathBuf, result: Result<Opened, String> },
    Imported { generation: u64, path: PathBuf, result: Result<Imported, String> },
    Added { generation: u64, at: u64, track: Option<usize>, files: Vec<(String, Result<Arc<Peaks>, String>)> },
    Saved { generation: u64, snapshot: Arc<Session>, path: PathBuf, result: Result<(), String> },
    Ducked { generation: u64, base: Arc<Session>, result: Option<Session> },
}

pub struct Multi {
    pub viewport: Viewport,
    pub selection: Option<Selection>,
    pub cursor: u64,
    pub selected: Option<(usize, usize)>,
    pub gesture: Option<Gesture>,
    pub hover: Option<(usize, Part)>,
    pub editing: Option<Param>,
    pub edit: TextEdit,
    pub meter_cover: [Live<f32>; 2],
    pub opening: Option<PathBuf>,
    pub adding: usize,
    pub rack: Option<RackTarget>,
    pub rack_drag: Option<RackDrag>,
    pub rack_naming: Option<(RackTarget, TextEdit)>,
    named_racks: Vec<(RackTarget, String, Rack)>,
    pub point: Option<PointRef>,
    pub hover_line: Option<(usize, Hit)>,
    pub duck: Option<DuckForm>,
    pub stats: Option<Stats>,
    pub sizing: Option<Sizing>,
    pub tracks_h: f32,
    preview: Option<Arc<Session>>,
    document: Option<Document>,
    path: Option<PathBuf>,
    imported: Option<PathBuf>,
    notes: Vec<ImportNote>,
    generation: u64,
    levels: [f32; 2],
    after: Option<Pending>,
    inbox: Arc<Mutex<Vec<Done>>>,
}

impl Multi {
    pub fn new() -> Multi {
        Multi {
            viewport: Viewport::new(),
            selection: None,
            cursor: 0,
            selected: None,
            gesture: None,
            hover: None,
            editing: None,
            edit: TextEdit::new(""),
            meter_cover: [Live::new(1.0), Live::new(1.0)],
            opening: None,
            adding: 0,
            rack: None,
            rack_drag: None,
            rack_naming: None,
            named_racks: Vec::new(),
            point: None,
            hover_line: None,
            duck: None,
            stats: None,
            sizing: None,
            tracks_h: 0.0,
            preview: None,
            document: None,
            path: None,
            imported: None,
            notes: Vec::new(),
            generation: 0,
            levels: [0.0; 2],
            after: None,
            inbox: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn session(&self) -> Option<&Arc<Session>> {
        self.document.as_ref().map(Document::session)
    }

    pub fn shown(&self) -> Option<&Arc<Session>> {
        self.preview.as_ref().or(self.session())
    }

    pub fn is_dirty(&self) -> bool {
        self.document.as_ref().is_some_and(|d| d.is_dirty() || self.imported.is_some())
    }

    pub fn name(&self) -> Option<String> {
        self.document.as_ref().map(|_| match (&self.path, &self.imported) {
            (Some(path), _) => file_name(path),
            (None, Some(sesx)) => sesx.file_stem().map_or_else(|| file_name(sesx), |s| s.to_string_lossy().into_owned()),
            (None, None) => "Untitled Session".to_string(),
        })
    }

    fn base_name(&self) -> String {
        let name = self.name().unwrap_or_default();
        if self.path.is_none() { name } else { stem(&name) }
    }

    fn folder(&self) -> Option<PathBuf> {
        self.path.as_deref().or(self.imported.as_deref()).and_then(Path::parent).map(Path::to_path_buf)
    }

    pub fn take_notice(&mut self) -> Option<MessageDialog> {
        if self.notes.is_empty() {
            return None;
        }
        let lines: Vec<String> = std::mem::take(&mut self.notes).iter().map(ToString::to_string).collect();
        let name = self.base_name();
        let verb = if self.imported.is_some() { "imported" } else { "opened" };
        Some(MessageDialog::info(format!("{name} was {verb} with these differences")).detail(lines.join("\n")))
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn armed(&self) -> Vec<usize> {
        self.session().map_or_else(Vec::new, |s| (0..s.tracks.len()).filter(|&i| s.tracks[i].armed).collect())
    }

    pub fn can_undo(&self) -> bool {
        self.document.as_ref().is_some_and(Document::can_undo)
    }

    pub fn can_redo(&self) -> bool {
        self.document.as_ref().is_some_and(Document::can_redo)
    }

    pub fn busy(&self) -> bool {
        self.opening.is_some() || self.adding > 0
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn set_session(&mut self, session: Session, path: Option<PathBuf>) {
        self.generation += 1;
        self.opening = None;
        self.install(session, path);
    }

    pub fn mark_unsaved(&mut self) {
        if let Some(doc) = self.document.take() {
            self.document = Some(Document::unsaved(Session::clone(doc.session())));
        }
    }

    pub fn close(&mut self) {
        self.generation += 1;
        self.opening = None;
        self.document = None;
        self.path = None;
        self.clear();
    }

    fn install(&mut self, session: Session, path: Option<PathBuf>) {
        let frames = extent(&session);
        self.document = Some(Document::new(session));
        self.path = path;
        self.clear();
        if self.viewport.width > 1.0 {
            self.viewport.fit(frames);
        }
    }

    fn clear(&mut self) {
        self.imported = None;
        self.notes.clear();
        self.preview = None;
        self.gesture = None;
        self.selection = None;
        self.selected = None;
        self.editing = None;
        self.rack = None;
        self.rack_drag = None;
        self.rack_naming = None;
        self.named_racks.clear();
        self.point = None;
        self.hover_line = None;
        self.duck = None;
        self.sizing = None;
        self.cursor = 0;
    }

    pub fn extent(&self) -> u64 {
        self.shown().map_or(u64::from(NEW_RATE) * 30, |s| extent(s))
    }

    fn span(&self) -> Span {
        self.selection.unwrap_or(Span::at(self.cursor))
    }

    fn edited(&self) -> Option<Session> {
        self.session().map(|s| Session::clone(s))
    }

    pub fn commit(&mut self, next: Session) {
        let span = self.span();
        let picked = self.picked();
        let Some(doc) = &mut self.document else { return };
        doc.commit(span, next);
        self.preview = None;
        self.point = None;
        self.reselect(picked);
    }

    pub fn amend(&mut self, next: Session) {
        if let Some(doc) = &mut self.document {
            doc.amend(next);
        }
    }

    pub fn with_plugin(&self, target: RackTarget, plugin: PluginSlot) -> Option<(Session, u64)> {
        let mut next = self.edited()?;
        let id = next.insert_plugin(target, usize::MAX, plugin)?;
        Some((next, id))
    }

    pub fn commit_markers(&mut self, markers: Vec<Marker>) {
        let Some(mut next) = self.edited() else { return };
        next.markers = markers;
        self.commit(next);
    }

    fn picked(&self) -> Option<(usize, ClipKey)> {
        let (t, c) = self.selected?;
        let clip = self.session()?.tracks.get(t)?.clips.get(c)?;
        Some((t, clip_key(clip)?))
    }

    fn reselect(&mut self, picked: Option<(usize, ClipKey)>) {
        self.selected = picked.and_then(|(t, key)| locate(self.session()?, t, key));
    }

    pub fn highlighted(&self) -> Option<(usize, usize)> {
        match self.gesture {
            Some(Gesture::Clip { landed, .. }) if self.preview.is_some() => landed,
            _ => self.selected,
        }
    }

    fn back(&mut self, span: Option<Span>, picked: Option<(usize, ClipKey)>) {
        let Some(span) = span else { return };
        self.preview = None;
        self.gesture = None;
        self.point = None;
        self.rack = self.rack.filter(|&r| self.session().is_some_and(|s| s.rack(r).is_some()));
        self.rack_drag = None;
        self.selection = (!span.is_empty()).then_some(span);
        self.cursor = span.start;
        self.reselect(picked);
    }

    pub fn undo(&mut self) {
        let span = self.span();
        let picked = self.picked();
        let heights = self.session().cloned();
        let back = self.document.as_mut().and_then(|d| d.undo(span));
        self.keep_heights(heights);
        self.back(back, picked);
    }

    pub fn redo(&mut self) {
        let span = self.span();
        let picked = self.picked();
        let heights = self.session().cloned();
        let back = self.document.as_mut().and_then(|d| d.redo(span));
        self.keep_heights(heights);
        self.back(back, picked);
    }

    fn keep_heights(&mut self, from: Option<Arc<Session>>) {
        let (Some(from), Some(doc)) = (from, &mut self.document) else { return };
        if track_height::same(&from, doc.session()) {
            return;
        }
        let mut next = Session::clone(doc.session());
        track_height::carry(&from, &mut next);
        doc.replace(next);
    }

    pub fn height(&self, session: &Session, row: Row) -> Height {
        match self.sizing {
            Some(z) if z.row == row => Height { px: Some(z.px), collapsed: false },
            _ => row.height(session).unwrap_or_default(),
        }
    }

    pub fn row_h(&self, session: &Session, row: Row) -> f32 {
        track_height::resolve(self.height(session, row), row.default_h())
    }

    fn reshape(&mut self, edit: impl FnOnce(&mut Session)) {
        if self.gesture.is_some() || self.preview.is_some() {
            return;
        }
        let Some(doc) = &mut self.document else { return };
        let mut next = Session::clone(doc.session());
        edit(&mut next);
        if track_height::same(doc.session(), &next) {
            return;
        }
        doc.replace(next);
        let hidden = |t: usize| self.session().is_some_and(|s| track_height::is_strip(self.row_h(s, Row::Track(t))));
        let (point, line) = (self.point.is_some_and(|p| hidden(p.track)), self.hover_line.is_some_and(|(t, _)| hidden(t)));
        if point {
            self.point = None;
        }
        if line {
            self.hover_line = None;
        }
    }

    pub fn toggle_collapsed(&mut self, row: Row) {
        self.reshape(|s| {
            if let Some(h) = row.height_mut(s) {
                h.collapsed = !h.collapsed;
            }
        });
    }

    pub fn begin_resize(&mut self, row: Row) {
        let Some(from) = self.session().map(|s| self.row_h(s, row)) else { return };
        if self.gesture.is_none() && self.preview.is_none() {
            self.sizing = Some(Sizing { row, from, px: from });
        }
    }

    pub fn resize_by(&mut self, d: f32) {
        if let Some(z) = &mut self.sizing {
            z.px = (z.from + d).round().clamp(track_height::MIN_H, track_height::MAX_H);
        }
    }

    pub fn end_resize(&mut self, cancelled: bool) {
        let Some(z) = self.sizing.take() else { return };
        if cancelled || z.px == z.from {
            return;
        }
        self.reshape(|s| {
            if let Some(h) = z.row.height_mut(s) {
                *h = Height { px: Some(z.px), collapsed: false };
            }
        });
    }

    pub fn zoom_tracks(&mut self, factor: f32) {
        self.reshape(|s| track_height::zoom(s, factor));
    }

    pub fn fit_tracks(&mut self) {
        let available = self.tracks_h;
        self.reshape(|s| track_height::fit(s, available));
    }

    pub fn vertical_zoom(&mut self, zoom: VerticalZoom) {
        match zoom {
            VerticalZoom::In => self.zoom_tracks(track_height::ZOOM_STEP),
            VerticalZoom::Out => self.zoom_tracks(1.0 / track_height::ZOOM_STEP),
            VerticalZoom::Fit => self.fit_tracks(),
        }
    }

    pub fn record(&mut self, take: Arc<Peaks>, at: u64, tracks: &[usize], latency_ms: f64, crossfade: bool) -> Result<(), String> {
        let Some(mut next) = self.edited() else { return Ok(()) };
        let before = next.rate;
        if !place_take(&mut next, take, at, tracks, latency_ms, crossfade)? {
            return Ok(());
        }
        let rate = next.rate;
        self.commit(next);
        if rate != before {
            self.cursor = rescale(self.cursor, before, rate);
            self.selection = None;
        }
        Ok(())
    }

    pub fn toggle(&mut self, track: usize, toggle: Toggle) {
        let Some(mut next) = self.edited() else { return };
        let Some(t) = next.tracks.get_mut(track) else { return };
        let flag = match toggle {
            Toggle::Mute => &mut t.mute,
            Toggle::Solo => &mut t.solo,
            Toggle::Arm => &mut t.armed,
        };
        *flag = !*flag;
        self.commit(next);
    }

    pub fn toggle_bus_mute(&mut self, bus: usize) {
        let Some(mut next) = self.edited() else { return };
        let Some(b) = next.buses.get_mut(bus) else { return };
        b.mute = !b.mute;
        self.commit(next);
    }

    pub fn delete_clip(&mut self) -> bool {
        let Some((t, c)) = self.selected else { return false };
        let Some(mut next) = self.edited() else { return false };
        if !is_audio(&next, t, c) {
            return false;
        }
        next.tracks[t].clips.remove(c);
        self.selected = None;
        self.point = None;
        self.gesture = None;
        self.commit(next);
        true
    }

    pub fn split(&mut self) -> bool {
        self.split_clips(self.selected)
    }

    pub fn split_all(&mut self) -> bool {
        self.split_clips(None)
    }

    fn split_clips(&mut self, only: Option<(usize, usize)>) -> bool {
        let Some(mut next) = self.edited() else { return false };
        let before = clip_count(&next);
        next.split_at(self.cursor, only);
        if clip_count(&next) == before {
            return false;
        }
        self.commit(next);
        true
    }

    pub fn restack(&mut self, to_front: bool) -> bool {
        let Some((t, c)) = self.selected else { return false };
        let Some(mut next) = self.edited() else { return false };
        if !next.restack(t, c, to_front) {
            return false;
        }
        self.commit(next);
        true
    }

    pub fn shape_fade(&mut self, edge: Edge, shape: FadeShape) -> bool {
        let Some((t, c)) = self.selected else { return false };
        let Some(mut next) = self.edited() else { return false };
        next.set_fade_shape(t, c, edge, shape);
        self.commit_if_changed(next)
    }

    pub fn set_asymmetric(&mut self, edge: Edge, asymmetric: bool) -> bool {
        let Some((t, c)) = self.selected else { return false };
        let Some(mut next) = self.edited() else { return false };
        next.set_asymmetric(t, c, edge, asymmetric);
        self.commit_if_changed(next)
    }

    fn commit_if_changed(&mut self, next: Session) -> bool {
        if self.session().is_some_and(|base| same_clips(base, &next)) {
            return false;
        }
        self.commit(next);
        true
    }

    pub fn nudge_clip(&mut self, right: bool) -> bool {
        let Some((t, c)) = self.selected else { return false };
        let Some(mut next) = self.edited() else { return false };
        let Some(clip) = next.tracks.get(t).and_then(|t| t.clips.get(c)) else { return false };
        let step = self.viewport.frames_per_point.round().max(1.0) as u64;
        let to = if right { clip.at.saturating_add(step) } else { clip.at.saturating_sub(step) };
        if to == clip.at {
            return false;
        }
        let moved = next.nudge_clip(t, c, to);
        self.commit(next);
        self.selected = Some((t, moved));
        true
    }

    pub fn add_track(&mut self) {
        let Some(mut next) = self.edited() else { return };
        let name = format!("Track {}", next.tracks.len() + 1);
        next.add_track(name);
        self.commit(next);
    }

    pub fn set_param(&mut self, param: Param, value: f32) {
        let Some(mut next) = self.edited() else { return };
        if get_param(&next, param) == Some(clamp_param(param, value)) {
            return;
        }
        set_param(&mut next, param, value);
        self.commit(next);
    }

    pub fn select_all(&mut self) {
        let frames = self.session().map_or(0, |s| s.frames());
        self.selection = (frames > 0).then(|| Selection::between(0, frames));
    }

    pub fn move_cursor(&mut self, frame: u64) {
        let frames = self.extent();
        self.cursor = frame.min(frames);
        self.selection = None;
        self.viewport.reveal(self.cursor, frames);
    }

    pub fn zoom(&mut self, factor: f64, marker: u64) {
        let x = self.viewport.x_of(marker as f64).clamp(0.0, self.viewport.width);
        let frames = self.extent();
        self.viewport.zoom_at(x, factor, frames);
    }

    pub fn fit(&mut self) {
        let frames = self.extent();
        self.viewport.fit(frames);
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
        self.selected = None;
        self.point = None;
    }

    pub fn frame_at(&self, x: f32) -> u64 {
        self.viewport.frame_at(x).clamp(0.0, self.extent() as f64).round() as u64
    }

    pub fn press_lane(&mut self, track: usize, hit: Option<(usize, Part)>, x: f32, y: f32) {
        let frame = self.frame_at(x);
        self.preview = None;
        self.selection = None;
        self.point = None;
        match hit {
            Some((clip, part)) => {
                let held = self.session().and_then(|s| held_at(s.tracks.get(track)?, clip, part)).unwrap_or(0);
                let row_h = self.session().map_or(track_height::TRACK_H, |s| self.row_h(s, Row::Track(track)));
                self.selected = Some((track, clip));
                if part == Part::Body {
                    self.cursor = frame;
                }
                self.gesture = Some(Gesture::Clip {
                    track,
                    clip,
                    part,
                    grab: frame as i64 - held as i64,
                    lift: y - row_h / 2.0,
                    shaped: false,
                    landed: None,
                });
            }
            None => {
                self.selected = None;
                self.cursor = frame;
                self.gesture = Some(Gesture::Select { anchor: frame });
            }
        }
    }

    pub fn drag_lane(&mut self, x: f32, dx: f32, dy: f32, crossfade: bool) {
        let frame = self.frame_at(x);
        match self.gesture {
            Some(Gesture::Select { anchor }) => {
                self.selection = (frame != anchor).then(|| Selection::between(anchor, frame));
            }
            Some(Gesture::Clip { track, clip, part, grab, lift, shaped, .. }) => {
                if self.preview.is_none() && dx.abs() < MOVE_SLOP && dy.abs() < MOVE_SLOP {
                    return;
                }
                let to = (frame as i64 - grab).max(0) as u64;
                let Some(base) = self.session() else { return };
                let Some(original) = base.tracks.get(track).and_then(|t| t.clips.get(clip)) else { return };
                let mut next = Session::clone(base);
                let mut landed = Some((track, clip));
                let mut shaped = shaped;
                match part {
                    Part::Body => {
                        let dest = target_track(track, dy + lift, &track_height::track_heights(&next));
                        landed = Some((dest, next.move_clip(track, clip, dest, to, crossfade)));
                    }
                    Part::Start => landed = Some((track, next.trim_clip(track, clip, Edge::Start, to))),
                    Part::End => landed = Some((track, next.trim_clip(track, clip, Edge::End, to))),
                    Part::FadeIn | Part::FadeOut => {
                        let edge = if part == Part::FadeIn { Edge::Start } else { Edge::End };
                        let shown = base.tracks[track].fades(clip).unwrap_or((original.fade_in, original.fade_out));
                        let current = if edge == Edge::Start { shown.0 } else { shown.1 };
                        let crossfaded = base.tracks[track].crossfade(clip, edge).is_some();
                        let (shape, now) = fade_shape(dy, shaped, current.shape);
                        shaped = now;
                        if crossfaded {
                            next.set_fade_shape(track, clip, edge, crossfade_shape(shape));
                        } else {
                            next.set_fade(track, clip, edge, Fade { len: fade_len(original, edge, to), shape, skip: 0 });
                        }
                    }
                }
                self.preview = Some(Arc::new(next));
                self.gesture = Some(Gesture::Clip { track, clip, part, grab, lift, shaped, landed });
            }
            _ => {}
        }
    }

    pub fn release_lane(&mut self, cancelled: bool) {
        let gesture = self.gesture.take();
        let Some(preview) = self.preview.take() else { return };
        if cancelled {
            return;
        }
        let landed = match gesture {
            Some(Gesture::Clip { landed, .. }) => landed,
            _ => self.selected,
        };
        if !self.session().is_some_and(|base| same_clips(base, &preview)) {
            self.commit(Session::clone(&preview));
        }
        self.selected = landed;
    }

    pub fn cancel_gesture(&mut self) {
        match self.gesture {
            None => {}
            Some(Gesture::Point { .. }) => self.release_envelope(true),
            Some(Gesture::Mixer { .. }) => self.release_param(true),
            Some(Gesture::Clip { .. } | Gesture::Select { .. }) => self.release_lane(true),
        }
    }

    pub fn press_param(&mut self, param: Param) {
        let Some(from) = self.session().and_then(|s| get_param(s, param)) else { return };
        self.preview = None;
        self.gesture = Some(Gesture::Mixer { param, from });
    }

    pub fn drag_param(&mut self, dx: f32) {
        let Some(Gesture::Mixer { param, from }) = self.gesture else { return };
        let Some(base) = self.session() else { return };
        let mut next = Session::clone(base);
        let from = if from.is_finite() { from } else { MIN_DB - step(param) };
        set_param(&mut next, param, from + dx * step(param));
        self.preview = Some(Arc::new(next));
    }

    pub fn release_param(&mut self, cancelled: bool) {
        self.gesture = None;
        let Some(preview) = self.preview.take() else { return };
        let Some(base) = self.session() else { return };
        if cancelled || same_mix(base, &preview) {
            return;
        }
        self.commit(Session::clone(&preview));
    }

    pub fn begin_edit(&mut self, param: Param) {
        let Some(value) = self.session().and_then(|s| get_param(s, param)) else { return };
        let text = match param {
            Param::Pan(_) | Param::BusPan(_) => pan_label(value),
            Param::Volume(_) | Param::BusVolume(_) | Param::Master | Param::RackOutput(_) if value.is_finite() => format!("{value:.1}"),
            Param::Volume(_) | Param::BusVolume(_) | Param::Master | Param::RackOutput(_) => SILENT.to_string(),
        };
        let len = text.len();
        self.edit = TextEdit::new(text);
        self.edit.focused = true;
        self.edit.set_selection(0, len);
        self.editing = Some(param);
    }

    pub fn submit_edit(&mut self) {
        let Some(param) = self.editing.take() else { return };
        self.edit.focused = false;
        let parsed = match param {
            Param::Pan(_) | Param::BusPan(_) => parse_pan(&self.edit.text),
            Param::Volume(_) | Param::BusVolume(_) | Param::Master | Param::RackOutput(_) => parse_db(&self.edit.text),
        };
        if let Some(value) = parsed {
            self.set_param(param, value);
        }
    }

    pub fn cancel_edit(&mut self) {
        self.editing = None;
        self.edit.focused = false;
    }

    pub fn press_envelope(&mut self, track: usize, hit: Hit, x: f32, y: f32, lane_h: f32) {
        let frame = self.frame_at(x) as i64;
        let Some(clip) = self.session().and_then(|s| s.tracks.get(track)?.clips.get(hit.clip)) else { return };
        let line = hit.line;
        let env = line.envelope(clip);
        let held = pos_at(clip, frame);
        let (index, added, pos, value) = match hit.point.and_then(|i| Some((i, *env.points.get(i)?))) {
            Some((i, p)) => (i, None, p.pos, p.value),
            None => {
                let value = env.value_at(held, line.default_value());
                (env.points.partition_point(|p| p.pos < held), Some((held, value)), held, value)
            }
        };
        let at = PointRef { track, clip: hit.clip, line, index };
        let preview = added.and_then(|_| self.moved_point(at, added, pos, value));
        self.selection = None;
        self.selected = Some((track, hit.clip));
        self.point = Some(at);
        self.preview = preview.map(Arc::new);
        self.gesture = Some(Gesture::Point { at, grab: pos as i64 - held as i64, dy: y_of(line, value, lane_h) - y, added });
    }

    pub fn drag_envelope(&mut self, x: f32, y: f32, dx: f32, dy: f32, lane_h: f32) {
        let Some(Gesture::Point { at, grab, dy: offset, added }) = self.gesture else { return };
        if added.is_none() && self.preview.is_none() && dx.abs() < MOVE_SLOP && dy.abs() < MOVE_SLOP {
            return;
        }
        let frame = self.frame_at(x) as i64;
        let Some(clip) = self.session().and_then(|s| s.tracks.get(at.track)?.clips.get(at.clip)) else { return };
        let pos = (pos_at(clip, frame) as i64 + grab).max(0) as u64;
        let value = value_at_y(at.line, y + offset, lane_h);
        if let Some(next) = self.moved_point(at, added, pos, value) {
            self.preview = Some(Arc::new(next));
        }
    }

    pub fn release_envelope(&mut self, cancelled: bool) {
        let gesture = self.gesture.take();
        let Some(preview) = self.preview.take() else { return };
        if cancelled {
            if matches!(gesture, Some(Gesture::Point { added: Some(_), .. })) {
                self.point = None;
            }
            return;
        }
        let point = self.point;
        self.commit(Session::clone(&preview));
        self.point = point;
    }

    fn moved_point(&self, at: PointRef, added: Option<(u64, f32)>, pos: u64, value: f32) -> Option<Session> {
        let mut next = Session::clone(self.session()?);
        let clip = next.tracks.get_mut(at.track)?.clips.get_mut(at.clip)?;
        let (lo, hi) = (clip.offset, clip.offset + clip.len);
        let env = at.line.envelope_mut(clip);
        let index = match added {
            Some((p, v)) => env.insert(p, v),
            None => at.index,
        };
        env.move_point(index, pos.clamp(lo, hi), value);
        Some(next)
    }

    pub fn delete_point(&mut self) -> bool {
        let Some(at) = self.point.take() else { return false };
        if let Some(gesture) = self.gesture.take() {
            self.preview = None;
            if matches!(gesture, Gesture::Point { added: Some(_), .. }) {
                return true;
            }
        }
        let Some(mut next) = self.edited() else { return false };
        let Some(env) = next.tracks.get_mut(at.track).and_then(|t| t.clips.get_mut(at.clip)).map(|c| at.line.envelope_mut(c)) else {
            return false;
        };
        if at.index >= env.points.len() {
            return false;
        }
        env.remove(at.index);
        self.commit(next);
        true
    }

    fn rack_edit(&mut self, edit: impl FnOnce(&mut Session) -> bool) -> bool {
        let Some(mut next) = self.edited() else { return false };
        if !edit(&mut next) {
            return false;
        }
        self.commit(next);
        true
    }

    pub fn insert_effect(&mut self, target: RackTarget, index: usize, settings: Values, print: Option<Arc<NoisePrint>>) -> Option<u64> {
        self.place_effect(target, index, settings, print, false, None)
    }

    pub fn place_effect(
        &mut self,
        target: RackTarget,
        index: usize,
        settings: Values,
        print: Option<Arc<NoisePrint>>,
        bypass: bool,
        preset: Option<String>,
    ) -> Option<u64> {
        let mut id = None;
        self.rack_edit(|s| {
            id = s.insert_slot(target, index, settings, print);
            if let Some(slot) = id.and_then(|id| s.slot_mut(target, id)) {
                slot.bypass = bypass;
                slot.preset = preset;
            }
            id.is_some()
        });
        id
    }

    pub fn set_effect(
        &mut self,
        target: RackTarget,
        id: u64,
        settings: Values,
        bypass: bool,
        preset: Option<String>,
        print: Option<Arc<NoisePrint>>,
    ) -> bool {
        self.rack_edit(|s| match s.slot_mut(target, id) {
            Some(slot) => {
                let print = print.or_else(|| slot.print.clone());
                let same_print = match (&slot.print, &print) {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (a, b) => a.is_none() && b.is_none(),
                };
                if slot.settings == settings && slot.bypass == bypass && slot.preset == preset && same_print {
                    return false;
                }
                slot.settings = settings;
                slot.bypass = bypass;
                slot.preset = preset;
                slot.print = print;
                true
            }
            None => false,
        })
    }

    pub fn toggle_bypass(&mut self, target: RackTarget, id: u64) -> bool {
        self.rack_edit(|s| s.slot_mut(target, id).map(|slot| slot.bypass = !slot.bypass).is_some())
    }

    pub fn remove_effect(&mut self, target: RackTarget, id: u64) -> bool {
        self.rack_edit(|s| {
            let found = s.rack(target).is_some_and(|r| r.slots.iter().any(|x| x.id == id));
            s.remove_slot(target, id);
            found
        })
    }

    pub fn move_effect(&mut self, target: RackTarget, id: u64, index: usize) -> bool {
        self.rack_edit(|s| {
            let Some(rack) = s.rack(target) else { return false };
            let Some(from) = rack.slots.iter().position(|x| x.id == id) else { return false };
            if from == index.min(rack.slots.len().saturating_sub(1)) {
                return false;
            }
            s.move_slot(target, id, index);
            true
        })
    }

    pub fn apply_rack(&mut self, target: RackTarget, rack: Rack) -> bool {
        self.rack_edit(|s| s.replace_rack(target, rack))
    }

    pub fn name_rack(&mut self, target: RackTarget, name: String) {
        let Some(rack) = self.session().and_then(|x| x.rack(target)).cloned() else { return };
        self.named_racks.push((target, name, rack));
    }

    pub fn forget_rack_name(&mut self, name: &str) {
        self.named_racks.retain(|(_, held, _)| held != name);
    }

    pub fn rack_preset_name(&self, target: RackTarget) -> String {
        let Some(rack) = self.shown().and_then(|x| x.rack(target)) else { return CUSTOM_PRESET.to_string() };
        let named = self.named_racks.iter().rev().find(|(t, _, held)| *t == target && same_effects(held, rack));
        match named {
            Some((_, name, _)) => name.clone(),
            None if rack.slots.is_empty() && rack.output_db == 0.0 => DEFAULT_PRESET.to_string(),
            None => CUSTOM_PRESET.to_string(),
        }
    }

    pub fn add_chain(&mut self, target: RackTarget, chain: &Chain, print: Option<Arc<NoisePrint>>) -> Vec<Kind> {
        let (live, left): (Vec<&Values>, Vec<&Values>) = chain.steps.iter().partition(|v| runs_live(v.kind, print.is_some()));
        if !live.is_empty() {
            self.rack_edit(|s| {
                for v in live {
                    let print = print.clone().filter(|_| v.kind == Kind::NoiseReduction);
                    s.insert_slot(target, usize::MAX, v.clone(), print);
                }
                true
            });
        }
        left.iter().map(|v| v.kind).collect()
    }

    pub fn audition_slot(
        &mut self,
        configure: Configure,
        values: Values,
        on: bool,
        print: Option<Arc<NoisePrint>>,
        taken: Option<Arc<NoisePrint>>,
        preset: Option<String>,
    ) {
        let Some(mut next) = self.edited() else { return };
        let slot = match configure {
            Configure::Slot { target, id } => next.slot_mut(target, id),
            Configure::Insert { target, index } => {
                let print = print.filter(|_| values.kind == Kind::NoiseReduction);
                next.insert_slot(target, index, values.clone(), print).and_then(|id| next.slot_mut(target, id))
            }
            Configure::Add | Configure::Step(_) => return,
        };
        let Some(slot) = slot else { return };
        slot.settings = values;
        slot.bypass = !on;
        slot.preset = preset;
        if let (Configure::Slot { .. }, Some(print)) = (configure, taken) {
            slot.print = Some(print);
        }
        self.preview = Some(Arc::new(next));
    }

    pub fn end_audition(&mut self) {
        self.preview = None;
    }

    pub fn open_duck(&mut self, music: usize) {
        let Some(session) = self.session() else { return };
        if music >= session.tracks.len() || session.tracks.len() < 2 {
            return;
        }
        self.duck = Some(DuckForm::new(session, music));
    }

    fn awaits(&self, generation: u64, path: &Path) -> bool {
        generation == self.generation && self.opening.as_deref() == Some(path)
    }

    fn take_done(&self) -> Vec<Done> {
        self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default()
    }

    fn place_files(&mut self, at: u64, track: Option<usize>, files: Vec<(String, Arc<Peaks>)>, crossfade: bool) -> Vec<String> {
        if self.document.is_none() {
            self.install(Session::multitrack(NEW_RATE, NEW_CHANNELS), None);
        }
        let Some(mut next) = self.edited() else { return Vec::new() };
        let before = next.rate;
        let (placed, errors) = arrange(&mut next, at, track, files, crossfade);
        if placed {
            let (frames, rate) = (extent(&next), next.rate);
            self.commit(next);
            if rate != before {
                self.cursor = rescale(self.cursor, before, rate);
                self.viewport.fit(frames);
            }
            self.viewport.clamp(frames);
        }
        errors
    }

    fn meter_tick(&mut self, peaks: Option<[f32; 2]>) {
        let next = match peaks {
            Some(p) => [0, 1].map(|c| p[c].max(self.levels[c] * METER_FALL)),
            None => [0.0; 2],
        };
        if next != self.levels {
            self.levels = next;
            for (live, level) in self.meter_cover.iter().zip(next) {
                live.set(1.0 - meter_frac(level));
            }
        }
    }
}

pub fn rack_dialog_changed(s: &mut State) {
    let Some((configure, values, on, preset)) = s.dialog.as_ref().and_then(|d| Some((d.configure?, d.values(), d.on, d.named_preset())))
    else {
        return;
    };
    let print = rack_print(s);
    let taken = s.dialog.as_ref().and_then(|d| d.taken_print.clone());
    s.multi.audition_slot(configure, values, on, print, taken, preset);
    sync_player(s);
}

pub fn rack_dialog_applied(s: &mut State, dialog: &Dialog) {
    let Some(configure) = dialog.configure else { return };
    let (values, on, preset) = (dialog.values(), dialog.on, dialog.named_preset());
    s.multi.end_audition();
    let print = rack_print(s).filter(|_| values.kind == Kind::NoiseReduction);
    match configure {
        Configure::Insert { target, index } => {
            s.multi.place_effect(target, index, values, print, !on, preset);
        }
        Configure::Slot { target, id } => {
            s.multi.set_effect(target, id, values, !on, preset, dialog.taken_print.clone());
        }
        Configure::Add | Configure::Step(_) => {}
    }
    sync_player(s);
}

pub fn rack_dialog_cancelled(s: &mut State) {
    s.multi.end_audition();
    sync_player(s);
}

pub fn target_name(session: &Session, target: RackTarget) -> String {
    match target {
        RackTarget::Track(t) => session.tracks.get(t).map_or_else(String::new, |t| t.name.clone()),
        RackTarget::Bus(b) => session.buses.get(b).map_or_else(String::new, |b| b.name.clone()),
        RackTarget::Master => "Master".to_string(),
    }
}

pub fn runs_live(kind: Kind, has_print: bool) -> bool {
    kind.is_live() && kind != Kind::Plugin && (kind != Kind::NoiseReduction || has_print)
}

pub fn slot_runs(slot: &Slot, rate: u32) -> bool {
    slot.settings.kind != Kind::NoiseReduction || slot.print.as_ref().is_some_and(|p| p.rate() == rate && !p.power().is_empty())
}

pub fn rack_print(s: &State) -> Option<Arc<NoisePrint>> {
    let rate = s.multi.session()?.rate;
    s.noise_print.clone().filter(|p| p.rate() == rate)
}

pub const EARLIER_PRINT: &str = "an earlier capture";
pub const NO_PRINT: &str = "none";

fn slot_print(s: &State, configure: Configure) -> Option<(RackTarget, u64, Option<Arc<NoisePrint>>)> {
    let Configure::Slot { target, id } = configure else { return None };
    let slot = s.multi.session()?.rack(target)?.slots.iter().find(|x| x.id == id)?;
    Some((target, id, slot.print.clone()))
}

fn runs_current_print(s: &State, own: Option<&Arc<NoisePrint>>) -> bool {
    own.zip(s.noise_print.as_ref()).is_some_and(|(a, b)| Arc::ptr_eq(a, b))
}

pub fn can_take_print(s: &State) -> bool {
    let Some(d) = s.dialog.as_ref().filter(|d| d.kind == Kind::NoiseReduction) else { return false };
    let Some(configure) = d.configure else { return false };
    slot_print(s, configure).is_some_and(|(_, _, own)| {
        let own = d.taken_print.clone().or(own);
        rack_print(s).is_some() && !runs_current_print(s, own.as_ref())
    })
}

pub fn take_current_print(s: &mut State) {
    if !can_take_print(s) || !editable(s) {
        return;
    }
    let (Some(print), note) = (rack_print(s), s.noise_from.clone()) else { return };
    if let Some(d) = &mut s.dialog {
        d.taken_print = Some(print);
        d.note = note;
    }
    rack_dialog_changed(s);
}

pub fn rack_menu(has_print: bool, favorites: &[Favorite], plugins: Vec<PopupItem>) -> PopupMenu {
    let menu = GROUPS.iter().fold(PopupMenu::new(), |menu, (title, kinds)| {
        let items: Vec<PopupItem> = kinds
            .iter()
            .filter(|k| k.is_live())
            .map(|k| {
                let live = runs_live(*k, has_print);
                let title = match (live, k.has_settings()) {
                    (false, _) => format!("{} ({NEEDS_PRINT})", k.name()),
                    (true, true) => format!("{}…", k.name()),
                    (true, false) => k.name().to_string(),
                };
                PopupItem::new(k.id(), title).enabled(live)
            })
            .collect();
        if items.is_empty() { menu } else { menu.submenu(*title, PopupMenu::new().items(items)) }
    });
    let menu = if plugins.is_empty() { menu } else { menu.separator().submenu("Plugins", PopupMenu::new().items(plugins)) };
    if favorites.is_empty() {
        return menu;
    }
    let items = favorites.iter().enumerate().map(|(i, f)| PopupItem::new(format!("{FAVORITE}{i}"), f.name.clone()));
    menu.separator().submenu("Favorites", PopupMenu::new().items(items))
}

const FAVORITE: &str = "favorite-";
const NEEDS_PRINT: &str = "needs a noise print at the session rate";
pub const STALE_PRINT: &str = "Capture a noise print at the session rate (Shift+P), then add Noise Reduction again";

pub fn left_out(kinds: &[Kind]) -> Option<String> {
    if kinds.is_empty() {
        return None;
    }
    let names: Vec<String> = kinds
        .iter()
        .map(|k| match k {
            Kind::NoiseReduction => format!("{} ({NEEDS_PRINT})", k.name()),
            Kind::Plugin => k.name().to_string(),
            _ => format!("{} (Waveform view only)", k.name()),
        })
        .collect();
    Some(format!("Left out of the rack: {}", names.join(", ")))
}

pub fn toggle_rack(s: &mut State, target: RackTarget) {
    s.multi.rack = (s.multi.rack != Some(target)).then_some(target);
    s.multi.rack_naming = None;
}

pub fn rack_pick(s: &mut State, target: RackTarget, id: &str) {
    if id.starts_with(plugins::ITEM) {
        plugins::pick(s, target, id);
    } else if let Some(i) = id.strip_prefix(FAVORITE).and_then(|i| i.parse::<usize>().ok()) {
        insert_favorite(s, target, i);
    } else if let Some(kind) = Kind::from_id(id) {
        insert_kind(s, target, kind);
    }
}

pub fn insert_kind(s: &mut State, target: RackTarget, kind: Kind) {
    let print = rack_print(s);
    if !editable(s) || !runs_live(kind, print.is_some()) {
        return;
    }
    let Some(index) = s.multi.session().and_then(|x| x.rack(target)).map(|r| r.slots.len()) else { return };
    if !kind.has_settings() {
        s.multi.insert_effect(target, index, Values::of(kind), None);
        sync_player(s);
        return;
    }
    open_rack_dialog(s, &Values::of(kind), Configure::Insert { target, index }, true, None);
}

pub fn edit_effect(s: &mut State, target: RackTarget, id: u64) {
    let Some((settings, bypass, preset)) = s
        .multi
        .session()
        .and_then(|x| x.rack(target)?.slots.iter().find(|x| x.id == id))
        .map(|x| (x.settings.clone(), x.bypass, x.preset.clone()))
    else {
        return;
    };
    if editable(s) && settings.kind == Kind::Plugin {
        plugins::open_window(s, target, id, true);
    } else if editable(s) && settings.kind.has_settings() {
        open_rack_dialog(s, &settings, Configure::Slot { target, id }, !bypass, preset);
    }
}

fn open_rack_dialog(s: &mut State, values: &Values, configure: Configure, on: bool, preset: Option<String>) {
    let mut dialog = Dialog::configure(values, configure);
    if let Some(session) = s.multi.session() {
        dialog.set_rate(session.rate);
    }
    dialog.on = on;
    if let Some(name) = preset {
        dialog.hold_preset(Named::ReadOnly(name));
    }
    if values.kind == Kind::NoiseReduction {
        dialog.note = match slot_print(s, configure) {
            Some((_, _, None)) => Some(NO_PRINT.to_string()),
            Some((_, _, own)) if !runs_current_print(s, own.as_ref()) => Some(EARLIER_PRINT.to_string()),
            _ => s.noise_from.clone(),
        };
    }
    s.dialog = Some(dialog);
    rack_dialog_changed(s);
}

pub fn insert_favorite(s: &mut State, target: RackTarget, i: usize) {
    let Some(favorite) = s.settings.favorites.get(i).cloned() else { return };
    if !editable(s) {
        return;
    }
    let print = rack_print(s);
    let left = s.multi.add_chain(target, &favorite.chain, print);
    s.error = left_out(&left);
    sync_player(s);
}

pub fn apply_rack(s: &mut State, target: RackTarget, mut rack: Rack) -> bool {
    let Some(rate) = s.multi.session().map(|x| x.rate).filter(|_| editable(s)) else { return false };
    effect_presets::drop_stale_rack_names(&mut rack, rate, s.data_dir.as_deref());
    close_rack_dialog(s);
    let applied = s.multi.apply_rack(target, rack);
    if applied {
        sync_player(s);
    }
    applied
}

fn same_effects(a: &Rack, b: &Rack) -> bool {
    let same = |x: &Slot, y: &Slot| x.settings == y.settings && x.bypass == y.bypass && x.plugin == y.plugin && x.imported == y.imported;
    a.output_db == b.output_db && a.slots.len() == b.slots.len() && a.slots.iter().zip(&b.slots).all(|(x, y)| same(x, y))
}

pub fn rack_edit(s: &mut State, edit: impl FnOnce(&mut Multi) -> bool) {
    if editable(s) && edit(&mut s.multi) {
        sync_player(s);
    }
}

pub fn open_duck(s: &mut State, music: usize) {
    if editable(s) {
        s.multi.open_duck(music);
    }
}

pub fn run_duck(s: &mut State) {
    let ready = editable(s);
    let base = s.multi.session().cloned();
    let Some(form) = s.multi.duck.as_mut() else { return };
    form.fields.iter_mut().for_each(Field::commit_text);
    let (music, duck) = (form.music, form.duck());
    let (Some(voice), Some(base)) = (form.voice, base) else { return };
    if form.running || !ready {
        return;
    }
    form.running = true;
    let generation = s.multi.generation;
    spawn(s, move || {
        let result = (!duck_regions(&base, voice, &duck).is_empty()).then(|| auto_duck(&base, music, voice, &duck));
        Done::Ducked { generation, base, result }
    });
}

fn land_duck(s: &mut State, generation: u64, base: &Arc<Session>, result: Option<Session>) {
    if generation != s.multi.generation {
        return;
    }
    let Some(form) = s.multi.duck.take() else { return };
    let Some(current) = s.multi.session().filter(|x| Arc::ptr_eq(x, base)) else {
        s.error = Some("The session changed while Auto-Duck ran. Run it again".into());
        return;
    };
    let Some(result) = result else {
        let voice = form.voice.and_then(|v| current.tracks.get(v)).map_or_else(String::new, |t| t.name.clone());
        s.error = Some(format!("Nothing to duck: {voice} never rises above {:.0} dB", form.duck().threshold_db));
        return;
    };
    s.multi.commit(result);
    sync_player(s);
}

pub fn extent(session: &Session) -> u64 {
    let rate = u64::from(session.rate);
    (session.frames() + rate * 5).max(rate * 30).max(session.length())
}

pub fn has_audio(session: &Session) -> bool {
    session.tracks.iter().any(|t| t.clips.iter().any(|c| c.source.is_some()))
}

pub fn rescale(frame: u64, from: u32, to: u32) -> u64 {
    if from == to || from == 0 {
        return frame;
    }
    u64::try_from(u128::from(frame) * u128::from(to) / u128::from(from)).unwrap_or(u64::MAX)
}

fn set_rate(session: &mut Session, rate: u32) {
    for m in &mut session.markers {
        m.at = rescale(m.at, session.rate, rate);
        m.len = rescale(m.len, session.rate, rate);
    }
    session.rate = rate;
}

pub fn latency_frames(ms: f64, rate: u32) -> i64 {
    (ms * f64::from(rate) / 1000.0).round() as i64
}

pub fn shifted(mut clip: Clip, shift: i64) -> Option<Clip> {
    let early = shift.unsigned_abs();
    if shift < 0 {
        clip.at = clip.at.saturating_add(early);
        return Some(clip);
    }
    let trim = early.saturating_sub(clip.at);
    if trim >= clip.len {
        return None;
    }
    clip.at -= early - trim;
    clip.offset += trim;
    clip.len -= trim;
    Some(clip)
}

pub fn place_take(
    session: &mut Session,
    take: Arc<Peaks>,
    at: u64,
    tracks: &[usize],
    latency_ms: f64,
    crossfade: bool,
) -> Result<bool, String> {
    let tracks: Vec<usize> = tracks.iter().copied().filter(|&t| t < session.tracks.len()).collect();
    if tracks.is_empty() {
        return Ok(false);
    }
    let rate = take.data().rate;
    let at = match rate_for(session, rate) {
        Ok(rate) => {
            let at = rescale(at, session.rate, rate);
            set_rate(session, rate);
            at
        }
        Err(own) => return Err(format!("The take is {rate} Hz and the session is {own} Hz")),
    };
    let Some(clip) = shifted(Clip::whole(take, at), latency_frames(latency_ms, rate)) else { return Err(TOO_SHORT.into()) };
    for t in tracks {
        session.add_clip(t, crossfading(clip.clone(), crossfade));
    }
    Ok(true)
}

fn is_audio(session: &Session, track: usize, clip: usize) -> bool {
    session.tracks.get(track).and_then(|t| t.clips.get(clip)).is_some_and(|c| c.source.is_some())
}

fn clip_count(session: &Session) -> usize {
    session.tracks.iter().map(|t| t.clips.len()).sum()
}

fn same_mix(a: &Session, b: &Session) -> bool {
    let outputs = |s: &Session| {
        s.tracks
            .iter()
            .map(|t| &t.rack)
            .chain(s.buses.iter().map(|b| &b.rack))
            .chain([&s.master_rack])
            .map(|r| r.output_db)
            .collect::<Vec<_>>()
    };
    a.master == b.master
        && outputs(a) == outputs(b)
        && a.tracks.iter().zip(&b.tracks).all(|(x, y)| x.gain == y.gain && x.pan == y.pan && x.mute == y.mute && x.solo == y.solo)
        && a.buses.iter().zip(&b.buses).all(|(x, y)| x.gain == y.gain && x.pan == y.pan && x.mute == y.mute)
}

type ClipKey = (usize, u64, u64, u64);

fn clip_key(clip: &Clip) -> Option<ClipKey> {
    clip.source.as_ref().map(|s| (Arc::as_ptr(s) as usize, clip.at, clip.offset, clip.z))
}

fn locate(session: &Session, track: usize, key: ClipKey) -> Option<(usize, usize)> {
    let find = |same: &dyn Fn(ClipKey) -> bool| {
        std::iter::once(track)
            .chain(0..session.tracks.len())
            .find_map(|t| Some((t, session.tracks.get(t)?.clips.iter().position(|c| clip_key(c).is_some_and(same))?)))
    };
    find(&|k| k == key).or_else(|| find(&|k| k.0 == key.0 && k.1 == key.1 && k.2 == key.2))
}

fn same_clips(a: &Session, b: &Session) -> bool {
    a.tracks.len() == b.tracks.len()
        && a.tracks
            .iter()
            .zip(&b.tracks)
            .all(|(x, y)| x.clips.len() == y.clips.len() && x.clips.iter().zip(&y.clips).all(|(p, q)| same_clip(p, q)))
}

fn same_clip(a: &Clip, b: &Clip) -> bool {
    let source = match (&a.source, &b.source) {
        (Some(x), Some(y)) => Arc::ptr_eq(x, y),
        (None, None) => true,
        _ => false,
    };
    source
        && a.at == b.at
        && a.len == b.len
        && a.offset == b.offset
        && a.fade_in == b.fade_in
        && a.fade_out == b.fade_out
        && a.gain == b.gain
        && (a.z, a.head, a.tail) == (b.z, b.head, b.tail)
}

fn held_at(track: &Track, clip: usize, part: Part) -> Option<u64> {
    let c = track.clips.get(clip)?;
    let (fade_in, fade_out) = track.fades(clip)?;
    Some(match part {
        Part::Body | Part::Start => c.at,
        Part::End => c.end(),
        Part::FadeIn => c.at + visible(fade_in, c.len),
        Part::FadeOut => c.end() - visible(fade_out, c.len),
    })
}

pub fn visible(fade: Fade, len: u64) -> u64 {
    fade.len.saturating_sub(fade.skip).min(len)
}

pub fn target_track(track: usize, dy: f32, heights: &[f32]) -> usize {
    let pitch = |h: &f32| h + track_height::HAIRLINE;
    let top: f32 = heights.iter().take(track).map(pitch).sum();
    let y = top + heights.get(track).copied().unwrap_or(0.0) / 2.0 + dy;
    let mut bottom = 0.0;
    for (i, h) in heights.iter().enumerate() {
        bottom += pitch(h);
        if y < bottom {
            return i;
        }
    }
    heights.len().saturating_sub(1)
}

pub fn drop_index(from: usize, gap: usize) -> Option<usize> {
    match gap {
        g if g == from || g == from + 1 => None,
        g if g < from => Some(g),
        g => Some(g - 1),
    }
}

pub fn fade_len(clip: &Clip, edge: Edge, frame: u64) -> u64 {
    match edge {
        Edge::Start => frame.saturating_sub(clip.at),
        Edge::End => clip.end().saturating_sub(frame),
    }
    .min(clip.len)
}

fn crossfading(mut clip: Clip, crossfade: bool) -> Clip {
    clip.set_crossfade(crossfade);
    clip
}

pub fn crossfade_shape(shape: FadeShape) -> FadeShape {
    match shape {
        FadeShape::Logarithmic => FadeShape::Linear,
        other => other,
    }
}

pub fn fade_shape(dy: f32, shaped: bool, current: FadeShape) -> (FadeShape, bool) {
    if !shaped && dy.abs() < SHAPE_DY {
        return (current, false);
    }
    let shape = if dy <= -SHAPE_DY {
        FadeShape::Logarithmic
    } else if dy >= SHAPE_DY {
        FadeShape::SCurve
    } else {
        FadeShape::Linear
    };
    (shape, true)
}

pub fn step(param: Param) -> f32 {
    match param {
        Param::Pan(_) | Param::BusPan(_) => PAN_PER_POINT,
        Param::Volume(_) | Param::BusVolume(_) | Param::Master | Param::RackOutput(_) => DB_PER_POINT,
    }
}

fn clamp_param(param: Param, value: f32) -> f32 {
    match param {
        Param::Pan(_) | Param::BusPan(_) => value.round().clamp(-100.0, 100.0),
        Param::Volume(_) | Param::BusVolume(_) | Param::Master => fader_db(value),
        Param::RackOutput(_) => ((value * 10.0).round() / 10.0).clamp(RACK_OUTPUT_MIN_DB, RACK_OUTPUT_MAX_DB),
    }
}

fn fader_db(value: f32) -> f32 {
    let db = (value * 10.0).round() / 10.0;
    if db < MIN_DB { f32::NEG_INFINITY } else { db.min(MAX_DB) }
}

pub fn gain_db(gain: f32) -> f32 {
    clamp_param(Param::Master, gain_to_db(gain))
}

pub fn get_param(session: &Session, param: Param) -> Option<f32> {
    let db = gain_db;
    match param {
        Param::Volume(t) => session.tracks.get(t).map(|t| db(t.gain)),
        Param::Pan(t) => session.tracks.get(t).map(|t| (t.pan * 100.0).round()),
        Param::BusVolume(b) => session.buses.get(b).map(|b| db(b.gain)),
        Param::BusPan(b) => session.buses.get(b).map(|b| (b.pan * 100.0).round()),
        Param::Master => Some(db(session.master)),
        Param::RackOutput(target) => session.rack(target).map(|r| r.output_db),
    }
}

pub fn set_param(session: &mut Session, param: Param, value: f32) {
    let value = clamp_param(param, value);
    match param {
        Param::Volume(t) => {
            if let Some(t) = session.tracks.get_mut(t) {
                t.gain = db_to_gain(value);
            }
        }
        Param::Pan(t) => {
            if let Some(t) = session.tracks.get_mut(t) {
                t.pan = value / 100.0;
            }
        }
        Param::BusVolume(b) => {
            if let Some(b) = session.buses.get_mut(b) {
                b.gain = db_to_gain(value);
            }
        }
        Param::BusPan(b) => {
            if let Some(b) = session.buses.get_mut(b) {
                b.pan = value / 100.0;
            }
        }
        Param::Master => session.master = db_to_gain(value),
        Param::RackOutput(target) => {
            if let Some(r) = session.rack_mut(target) {
                r.output_db = value;
            }
        }
    }
}

pub fn db_label(db: f32) -> String {
    if db == f32::NEG_INFINITY {
        return format!("{SILENT} dB");
    }
    let db = (db * 10.0).round() / 10.0;
    if db < 0.0 { format!("{db} dB") } else { format!("+{} dB", db.abs()) }
}

pub fn pan_label(pan: f32) -> String {
    let pan = pan.round();
    if pan < 0.0 {
        format!("L{}", -pan)
    } else if pan > 0.0 {
        format!("R{pan}")
    } else {
        "0".to_string()
    }
}

fn number(text: &str) -> Option<f32> {
    text.trim().replace('\u{2212}', "-").parse::<f32>().ok().filter(|v| v.is_finite())
}

pub fn parse_db(text: &str) -> Option<f32> {
    let t = text.trim();
    let t = t.strip_suffix("dB").or_else(|| t.strip_suffix("db")).or_else(|| t.strip_suffix("DB")).unwrap_or(t).trim();
    let silent = matches!(t.replace('\u{2212}', "-").to_ascii_lowercase().as_str(), "-inf" | "-∞");
    if silent { Some(f32::NEG_INFINITY) } else { number(t).map(|v| v.min(MAX_DB)) }
}

pub fn parse_pan(text: &str) -> Option<f32> {
    let t = text.trim();
    let value = match t.chars().next().map(|c| c.to_ascii_uppercase()) {
        Some('C') if t.len() == 1 => Some(0.0),
        Some('L') => number(&t[1..]).map(|v| -v.abs()),
        Some('R') => number(&t[1..]).map(f32::abs),
        _ => number(t),
    };
    value.map(|v| v.round().clamp(-100.0, 100.0))
}

pub fn meter_frac(peak: f32) -> f32 {
    if peak <= 0.0 {
        return 0.0;
    }
    ((gain_to_db(peak) - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0)
}

pub fn rate_for(session: &Session, rate: u32) -> Result<u32, u32> {
    if !has_audio(session) || session.rate == rate { Ok(rate) } else { Err(session.rate) }
}

fn arrange(session: &mut Session, at: u64, track: Option<usize>, files: Vec<(String, Arc<Peaks>)>, crossfade: bool) -> (bool, Vec<String>) {
    let mut errors = Vec::new();
    let mut placed = false;
    let mut next_at = at;
    for (name, peaks) in files {
        let rate = peaks.data().rate;
        match rate_for(session, rate) {
            Ok(rate) => {
                next_at = rescale(next_at, session.rate, rate);
                set_rate(session, rate);
            }
            Err(own) => {
                errors.push(format!("{name} is {rate} Hz and the session is {own} Hz"));
                continue;
            }
        }
        let clip = crossfading(Clip::whole(peaks, next_at), crossfade);
        match track.filter(|&t| t < session.tracks.len()) {
            Some(t) => {
                next_at = clip.end();
                session.add_clip(t, clip);
            }
            None => {
                let t = session.add_track(stem(&name));
                session.add_clip(t, clip);
            }
        }
        placed = true;
    }
    (placed, errors)
}

fn stem(name: &str) -> String {
    Path::new(name).file_stem().map_or_else(|| name.to_string(), |s| s.to_string_lossy().into_owned())
}

pub fn with_session_extension(path: PathBuf) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(SESSION_EXT)) {
        path
    } else {
        let mut name = path.into_os_string();
        name.push(".");
        name.push(SESSION_EXT);
        PathBuf::from(name)
    }
}

fn spawn(s: &State, job: impl FnOnce() -> Done + Send + 'static) {
    let inbox = s.multi.inbox.clone();
    let shared = s.shared.clone();
    std::thread::spawn(move || {
        let done = job();
        if let Ok(mut i) = inbox.lock() {
            i.push(done);
        }
        if let Some(wake) = shared.waker.get() {
            wake();
        }
    });
}

pub fn sync_player(s: &mut State) {
    if s.mode != Mode::Multitrack {
        return;
    }
    let Some(session) = s.multi.shown().cloned() else { return };
    if session.slots().any(|(_, x)| x.plugin.is_some()) {
        s.ensure_player(session.rate);
    }
    if let Some(p) = s.player.as_mut().filter(|p| p.rate == session.rate) {
        p.set_session(session);
    }
    plugins::settle(s);
}

pub fn editable(s: &State) -> bool {
    s.multi.session().is_some() && !s.rec.is_recording()
}

fn close_rack_dialog(s: &mut State) {
    if s.dialog.as_ref().is_some_and(|d| matches!(d.configure, Some(Configure::Insert { .. } | Configure::Slot { .. }))) {
        s.close_dialog();
    }
}

pub fn replace_session(s: &mut State, mut session: Session, path: Option<PathBuf>) {
    effect_presets::drop_stale_names(&mut session, s.data_dir.as_deref());
    close_rack_dialog(s);
    s.multi.set_session(session, path);
    sync_player(s);
}

pub fn new_session(s: &mut State) {
    s.stop();
    s.set_mode(Mode::Multitrack);
    replace_session(s, Session::multitrack(NEW_RATE, NEW_CHANNELS), None);
    s.error = None;
}

pub fn close_session(s: &mut State) {
    s.stop();
    close_rack_dialog(s);
    s.multi.close();
    s.markers.selected.take_if(|(mode, _)| *mode == Mode::Multitrack);
    if s.mode == Mode::Multitrack {
        s.drop_player();
    }
    s.error = None;
}

pub fn open_session(s: &mut State, path: PathBuf) {
    s.multi.opening = Some(path.clone());
    s.error = None;
    let generation = s.multi.generation;
    spawn(s, move || open_job(generation, path));
}

fn open_job(generation: u64, path: PathBuf) -> Done {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sesx")) {
        let result = import_sesx(&path).map_err(|e| format!("{}: {e}", file_name(&path)));
        return Done::Imported { generation, path, result };
    }
    let result = load_session_with_notes(&path).map_err(|e| format!("{}: {e}", file_name(&path)));
    Done::Opened { generation, path, result }
}

pub fn add_files(s: &mut State, paths: Vec<PathBuf>) {
    add_files_to(s, paths, None);
}

pub fn add_files_to(s: &mut State, paths: Vec<PathBuf>, track: Option<usize>) {
    if paths.is_empty() || s.rec.is_recording() || s.multi.opening.is_some() {
        return;
    }
    s.set_mode(Mode::Multitrack);
    s.multi.adding += 1;
    s.error = None;
    let at = s.multi.cursor;
    let generation = s.multi.generation;
    let rate = s.multi.session().filter(|x| has_audio(x)).map(|x| x.rate);
    spawn(s, move || {
        let mut rate = rate;
        let files = paths
            .iter()
            .map(|p| {
                let name = file_name(p);
                let peaks = fm_studio_engine::load(p).map_err(|e| e.to_string()).and_then(|peaks| {
                    let peaks = Arc::new(peaks);
                    let target = *rate.get_or_insert(peaks.data().rate);
                    resample(&peaks, target).map_err(|e| e.to_string())
                });
                (name.clone(), peaks.map_err(|e| format!("{name}: {e}")))
            })
            .collect();
        Done::Added { generation, at, track, files }
    });
}

fn resample_files(s: &mut State, generation: u64, at: u64, track: Option<usize>, files: Vec<(String, Arc<Peaks>)>, rate: u32) {
    s.multi.adding += 1;
    spawn(s, move || {
        let files = files
            .into_iter()
            .map(|(name, peaks)| {
                let peaks = resample(&peaks, rate).map_err(|e| format!("{name}: {e}"));
                (name, peaks)
            })
            .collect();
        Done::Added { generation, at, track, files }
    });
}

pub fn add_dialog(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Add files".into(),
        filters: vec![("Audio".into(), ["wav", "mp3", "flac", "ogg", "m4a", "aac", "aif", "aiff"].map(String::from).to_vec())],
        ..FileDialogOptions::default()
    };
    tx.open_files(options, |s: &mut State, picked, _| match picked {
        Ok(Some(paths)) => add_files(s, paths),
        Ok(None) => {}
        Err(e) => s.error = Some(format!("The file dialog failed: {e}")),
    });
}

pub fn add_recording(s: &mut State, take: Arc<Peaks>, at: u64, tracks: &[usize]) {
    let latency_ms = s.latency_report().total_ms;
    match s.multi.record(take, at, tracks, latency_ms, s.settings.auto_crossfade) {
        Ok(()) => s.last_take_ms = Some(latency_ms),
        Err(e) => s.error = Some(e),
    }
    sync_player(s);
}

pub fn delete_clip(s: &mut State) {
    if editable(s) && s.multi.duck.is_none() && (s.multi.delete_point() || s.multi.delete_clip()) {
        sync_player(s);
    }
}

pub fn add_track(s: &mut State) {
    if editable(s) {
        s.multi.add_track();
        sync_player(s);
    }
}

pub fn toggle(s: &mut State, track: usize, toggle: Toggle) {
    if editable(s) {
        s.multi.toggle(track, toggle);
        sync_player(s);
        if toggle == Toggle::Arm && !s.multi.armed().is_empty() && !s.rec.is_open() {
            s.meter_input();
        }
    }
}

pub fn toggle_bus_mute(s: &mut State, bus: usize) {
    if editable(s) {
        s.multi.toggle_bus_mute(bus);
        sync_player(s);
    }
}

pub fn split(s: &mut State) {
    if editable(s) && s.multi.split() {
        sync_player(s);
    }
}

pub fn split_all(s: &mut State) {
    if editable(s) && s.multi.split_all() {
        sync_player(s);
    }
}

pub fn nudge_clip(s: &mut State, right: bool) -> bool {
    let moved = editable(s) && s.multi.duck.is_none() && s.multi.nudge_clip(right);
    if moved {
        sync_player(s);
    }
    moved
}

pub fn clip_menu(s: &State) -> PopupMenu {
    let on = editable(s) && s.multi.duck.is_none();
    let found = s.multi.selected.filter(|_| on).and_then(|(t, c)| Some((s.multi.session()?.tracks.get(t)?, c)));
    let overlaps = found.map(|(track, _)| track.overlaps());
    let fades = |edge: Edge, id: &str| {
        let state = found.zip(overlaps.as_ref()).and_then(|((track, c), overlaps)| {
            let (fade_in, fade_out) = overlaps.fades(c)?;
            let fade = if edge == Edge::Start { fade_in } else { fade_out };
            let crossfade = overlaps.crossfade(c, edge);
            Some((fade.shape, visible(fade, track.clips[c].len) > 0, crossfade.is_some(), crossfade.is_some_and(|x| x.asymmetric)))
        });
        let (shape, faded, crossfaded, asymmetric) = state.unwrap_or((FadeShape::Linear, false, false, false));
        let item = |suffix: &str, label: &str, checked: bool, enabled: bool| {
            PopupItem::new(format!("{id}-{suffix}"), label).checked(checked && enabled).enabled(enabled)
        };
        PopupMenu::new()
            .item(item("symmetric", "Symmetrical", !asymmetric, crossfaded))
            .item(item("asymmetric", "Asymmetrical", asymmetric, crossfaded))
            .separator()
            .item(item("linear", "Linear", shape == FadeShape::Linear, faded))
            .item(item("cosine", "Cosine", shape == FadeShape::SCurve, faded))
    };
    let rank = found.map(|(track, c)| {
        let order = track.front_order();
        let at = order.iter().position(|&i| i == c).unwrap_or(0);
        let over = |i: usize| track.clips[i].at < track.clips[c].end() && track.clips[c].at < track.clips[i].end();
        (order[at + 1..].iter().any(|&i| over(i)), order[..at].iter().any(|&i| over(i)))
    });
    let (behind, ahead) = rank.unwrap_or((false, false));
    PopupMenu::new()
        .submenu_enabled("Fade In", fades(Edge::Start, "fade-in"), found.is_some())
        .submenu_enabled("Fade Out", fades(Edge::End, "fade-out"), found.is_some())
        .separator()
        .item(PopupItem::new("auto-crossfade", "Automatic Crossfades Enabled").checked(s.settings.auto_crossfade))
        .separator()
        .item(PopupItem::new("front", "Bring Clip to Front").enabled(behind))
        .item(PopupItem::new("back", "Send Clip to Back").enabled(ahead))
}

pub fn clip_command(s: &mut State, id: &str) {
    if id == "auto-crossfade" {
        s.set_auto_crossfade(!s.settings.auto_crossfade);
        return;
    }
    if !editable(s) || s.multi.duck.is_some() {
        return;
    }
    let (edge, what) = match id.split_once('-').and_then(|(a, rest)| Some((a, rest.split_once('-')?))) {
        Some(("fade", ("in", what))) => (Edge::Start, what),
        Some(("fade", ("out", what))) => (Edge::End, what),
        _ => (Edge::Start, id),
    };
    let changed = match what {
        "symmetric" => s.multi.set_asymmetric(edge, false),
        "asymmetric" => s.multi.set_asymmetric(edge, true),
        "linear" => s.multi.shape_fade(edge, FadeShape::Linear),
        "cosine" => s.multi.shape_fade(edge, FadeShape::SCurve),
        "front" => s.multi.restack(true),
        "back" => s.multi.restack(false),
        _ => false,
    };
    if changed {
        sync_player(s);
    }
}

pub fn undo(s: &mut State) {
    if editable(s) {
        s.multi.undo();
        sync_player(s);
        plugins::discard_edits(s);
    }
}

pub fn redo(s: &mut State) {
    if editable(s) {
        s.multi.redo();
        sync_player(s);
        plugins::discard_edits(s);
    }
}

pub fn lane_drag(s: &mut State, track: usize, hit: Option<(usize, Part)>, d: &Drag) {
    if !editable(s) {
        return;
    }
    match d.phase {
        Phase::Down => s.multi.press_lane(track, hit, d.x, d.y),
        Phase::Move => s.multi.drag_lane(d.x, d.dx, d.dy, s.settings.auto_crossfade),
        Phase::Up => {
            s.multi.drag_lane(d.x, d.dx, d.dy, s.settings.auto_crossfade);
            s.multi.release_lane(d.cancelled());
            sync_player(s);
        }
    }
}

pub fn envelope_drag(s: &mut State, track: usize, hit: Hit, d: &Drag, lane_h: f32) {
    if !editable(s) {
        return;
    }
    match d.phase {
        Phase::Down => s.multi.press_envelope(track, hit, d.x, d.y, lane_h),
        Phase::Move => s.multi.drag_envelope(d.x, d.y, d.dx, d.dy, lane_h),
        Phase::Up => {
            s.multi.drag_envelope(d.x, d.y, d.dx, d.dy, lane_h);
            s.multi.release_envelope(d.cancelled());
            sync_player(s);
        }
    }
}

pub fn ground_drag(s: &mut State, d: &Drag, x: f32) {
    if s.multi.session().is_none() {
        return;
    }
    match d.phase {
        Phase::Down if x < 0.0 => {}
        Phase::Down => {
            let frame = s.multi.frame_at(x);
            s.multi.selected = None;
            s.multi.selection = None;
            s.multi.cursor = frame;
            s.multi.gesture = Some(Gesture::Select { anchor: frame });
        }
        Phase::Move => s.multi.drag_lane(x, d.dx, d.dy, s.settings.auto_crossfade),
        Phase::Up => {
            s.multi.drag_lane(x, d.dx, d.dy, s.settings.auto_crossfade);
            s.multi.gesture = None;
        }
    }
}

pub fn param_drag(s: &mut State, param: Param, d: &Drag) {
    if !editable(s) {
        return;
    }
    match d.phase {
        Phase::Down => s.multi.press_param(param),
        Phase::Move => {
            s.multi.drag_param(d.dx);
            sync_player(s);
        }
        Phase::Up => {
            let click = !d.cancelled() && d.dx.abs() < MOVE_SLOP && d.dy.abs() < MOVE_SLOP;
            s.multi.release_param(d.cancelled() || click);
            if click {
                s.multi.begin_edit(param);
            }
            sync_player(s);
        }
    }
}

pub fn submit_edit(s: &mut State) {
    s.multi.submit_edit();
    sync_player(s);
}

pub fn save(s: &mut State, tx: &mut Tx) {
    if s.saving || s.multi.session().is_none() {
        return;
    }
    match s.multi.path.clone() {
        Some(path) => start_save(s, path),
        None => save_as(s, tx),
    }
}

pub fn save_as(s: &mut State, tx: &mut Tx) {
    if s.saving || s.multi.session().is_none() {
        return;
    }
    let options = FileDialogOptions {
        title: "Save session".into(),
        file_name: Some(format!("{}.{SESSION_EXT}", s.multi.base_name())),
        directory: s.multi.folder(),
        filters: vec![("FM Studio session".into(), vec![SESSION_EXT.into()])],
        ..FileDialogOptions::default()
    };
    tx.save_file(options, |s: &mut State, picked, _| match picked {
        Ok(Some(path)) => start_save(s, with_session_extension(path)),
        Ok(None) => s.pending = None,
        Err(e) => {
            s.pending = None;
            s.error = Some(format!("The file dialog failed: {e}"));
        }
    });
}

fn start_save(s: &mut State, path: PathBuf) {
    plugins::flush(s);
    let Some(snapshot) = s.multi.session().cloned() else { return };
    s.saving = true;
    s.error = None;
    let generation = s.multi.generation;
    spawn(s, move || {
        let result = save_session(&snapshot, &path).map_err(|e| format!("{}: {e}", file_name(&path)));
        Done::Saved { generation, snapshot, path, result }
    });
}

pub fn mixdown_span(session: &Session, selection: Option<Selection>) -> Span {
    selection.filter(|s| !s.is_empty()).unwrap_or(Span::between(0, session.frames()))
}

pub fn poll(s: &mut State) -> bool {
    let done = if s.multi.gesture.is_some() { Vec::new() } else { s.multi.take_done() };
    let changed = !done.is_empty();
    for d in done {
        match d {
            Done::Opened { generation, path, result } => {
                if !s.multi.awaits(generation, &path) {
                    continue;
                }
                s.multi.opening = None;
                match result {
                    Ok(opened) => {
                        replace_session(s, opened.session, Some(path));
                        if opened.resolved > 0 {
                            s.multi.mark_unsaved();
                        }
                        s.multi.notes = opened.notes;
                    }
                    Err(e) => s.error = Some(e),
                }
            }
            Done::Imported { generation, path, result } => {
                if !s.multi.awaits(generation, &path) {
                    continue;
                }
                s.multi.opening = None;
                match result {
                    Ok(imported) => {
                        replace_session(s, imported.session, None);
                        s.multi.imported = Some(path);
                        s.multi.notes = imported.notes;
                    }
                    Err(e) => s.error = Some(e),
                }
            }
            Done::Added { generation, at, track, files } => {
                s.multi.adding = s.multi.adding.saturating_sub(1);
                if generation != s.multi.generation {
                    continue;
                }
                let mut errors = Vec::new();
                let mut decoded = Vec::new();
                for (name, peaks) in files {
                    match peaks {
                        Ok(p) => decoded.push((name, p)),
                        Err(e) => errors.push(e),
                    }
                }
                let rate = s.multi.session().filter(|x| has_audio(x)).map(|x| x.rate);
                match rate {
                    Some(rate) if decoded.iter().any(|(_, p)| p.data().rate != rate) => {
                        resample_files(s, generation, at, track, decoded, rate)
                    }
                    _ => errors.extend(s.multi.place_files(at, track, decoded, s.settings.auto_crossfade)),
                }
                s.error = (!errors.is_empty()).then(|| errors.join("; "));
                sync_player(s);
            }
            Done::Saved { generation, snapshot, path, result } => {
                s.saving = false;
                let pending = s.pending.take();
                if let Err(e) = result {
                    s.error = Some(e);
                    continue;
                }
                if generation == s.multi.generation
                    && let Some(doc) = s.multi.document.as_mut()
                {
                    doc.mark_saved(&snapshot);
                    s.multi.path = Some(path);
                    s.multi.imported = None;
                    if let Some(r) = &mut s.recovery {
                        r.soon();
                    }
                }
                s.multi.after = match after_save(pending, s.multi.is_dirty()) {
                    AfterSave::Nothing => None,
                    AfterSave::Run(action) | AfterSave::Ask(action) => Some(action),
                };
            }
            Done::Ducked { generation, base, result } => land_duck(s, generation, &base, result),
        }
    }
    let peaks = match (&s.player, s.playhead, s.mode) {
        (Some(p), Some(_), Mode::Multitrack) => Some(p.meter()),
        _ => None,
    };
    s.multi.meter_tick(peaks);
    if let (Some(stats), Some(p)) = (&mut s.multi.stats, &s.player) {
        stats.0 = Some(p.callback_stats());
    }
    changed
}

pub fn finish(s: &mut State, tx: &mut Tx) {
    if let Some(action) = s.multi.after.take() {
        s.request(action, tx);
    }
    s.sync_title(tx);
    if let Some(notice) = s.multi.take_notice()
        && let MessageResult::Unsupported = message::show(&notice)
    {
        log::warn!("{}: {}", notice.message_text(), notice.detail_text().unwrap_or_default());
    }
}

pub fn on_command(s: &mut State, c: Command, tx: &mut Tx) -> bool {
    if s.multi.session().is_none() {
        return false;
    }
    match c {
        Command::Undo => undo(s),
        Command::Redo => redo(s),
        Command::Save => save(s, tx),
        Command::SaveAs => save_as(s, tx),
        Command::Split => split(s),
        Command::SplitAll => split_all(s),
        Command::SelectAll => s.multi.select_all(),
        _ => return false,
    }
    true
}

pub fn on_key(s: &mut State, e: &KeyEvent) -> bool {
    if s.multi.editing.is_some() && e.key == Key::Escape {
        s.multi.cancel_edit();
        return true;
    }
    if s.multi.session().is_none() || e.mods.cmd || e.mods.ctrl || e.mods.alt {
        return false;
    }
    let marker = s.marker();
    match &e.key {
        Key::Home => s.multi.move_cursor(0),
        Key::End => {
            let frames = s.multi.session().map_or(0, |x| x.frames());
            s.multi.move_cursor(frames);
        }
        Key::Text(t) if t == "=" => s.multi.zoom(0.5, marker),
        Key::Text(t) if t == "-" => s.multi.zoom(2.0, marker),
        _ => return false,
    }
    true
}

#[path = "envelope_edit.rs"]
pub mod envelope_edit;
#[path = "track_height.rs"]
pub mod track_height;

#[cfg(test)]
#[path = "multi_tests.rs"]
mod tests;
