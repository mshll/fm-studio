use crate::dialog::Dialog;
use crate::editor::{Selection, Viewport, timecode};
use crate::multi::{self, Multi};
use crate::record::Rec;
use crate::update::{self, Update};
use rune::{CloseResponse, FileDialogOptions, Live, LiveText, MessageButton, MessageDialog, MessageResult, QuitResponse, Tx, Waker};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use fm_studio_engine::{Clipboard, Document, NoisePrint, Output, Peaks, Player, Session, Span, WavFormat};

const UPDATE_DELAY: Duration = Duration::from_secs(3);

pub struct Doc {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    pub document: Document,
    pub format: Option<WavFormat>,
}

impl Doc {
    pub fn session(&self) -> &Arc<Session> {
        self.document.session()
    }

    pub fn frames(&self) -> u64 {
        self.session().frames()
    }

    pub fn rate(&self) -> u32 {
        self.session().rate
    }
}

struct Opened {
    path: PathBuf,
    peaks: Arc<Peaks>,
    format: Option<WavFormat>,
}

struct Saved {
    doc: u64,
    snapshot: Arc<Session>,
    path: PathBuf,
    format: WavFormat,
    result: Result<(), String>,
}

#[derive(Default)]
pub struct Shared {
    pub waker: OnceLock<Waker>,
    inbox: Mutex<Option<(PathBuf, Result<Opened, String>)>>,
    saves: Mutex<Option<Saved>>,
    update: Mutex<Option<Update>>,
    pub ticking: AtomicBool,
}

impl Shared {
    fn wake(&self) {
        if let Some(wake) = self.waker.get() {
            wake();
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pending {
    Close,
    Quit,
    Open(PathBuf),
    Update,
}

enum Answer {
    Save,
    Discard,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Waveform,
    Multitrack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioMode {
    Device,
    Simulated,
}

pub struct State {
    pub doc: Option<Doc>,
    pub viewport: Viewport,
    pub selection: Option<Selection>,
    pub cursor: u64,
    pub playhead: Option<u64>,
    pub player: Option<Player>,
    pub opening: Option<PathBuf>,
    pub error: Option<String>,
    pub drag_anchor: Option<u64>,
    pub clipboard: Option<Clipboard>,
    pub saving: bool,
    pub pending: Option<Pending>,
    pub update: Option<Update>,
    pub shared: Arc<Shared>,
    pub live_marker: Live<[f32; 2]>,
    pub live_time: LiveText,
    pub mode: Mode,
    pub audio: AudioMode,
    pub multi: Multi,
    pub rec: Rec,
    pub dialog: Option<Dialog>,
    pub noise_print: Option<Arc<NoisePrint>>,
    title: String,
    next_id: u64,
}

impl State {
    pub fn new() -> State {
        State {
            doc: None,
            viewport: Viewport::new(),
            selection: None,
            cursor: 0,
            playhead: None,
            player: None,
            opening: None,
            error: None,
            drag_anchor: None,
            clipboard: None,
            saving: false,
            pending: None,
            update: None,
            shared: Arc::new(Shared::default()),
            live_marker: Live::new([0.0, 0.0]),
            live_time: LiveText::new(timecode(0, 1)),
            mode: Mode::Waveform,
            audio: if rune::is_headless() { AudioMode::Simulated } else { AudioMode::Device },
            multi: Multi::new(),
            rec: Rec::new(),
            dialog: None,
            noise_print: None,
            title: title(None),
            next_id: 0,
        }
    }

    pub fn frames(&self) -> u64 {
        self.doc.as_ref().map_or(0, Doc::frames)
    }

    pub fn is_dirty(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.document.is_dirty())
    }

    fn ready(&self) -> Option<&Doc> {
        self.doc.as_ref().filter(|_| self.mode == Mode::Waveform && self.opening.is_none() && !self.rec.is_recording())
    }

    pub fn can_undo(&self) -> bool {
        self.ready().is_some_and(|d| d.document.can_undo())
    }

    pub fn can_redo(&self) -> bool {
        self.ready().is_some_and(|d| d.document.can_redo())
    }

    pub fn has_selection(&self) -> bool {
        self.doc.is_some() && self.selection.is_some_and(|s| !s.is_empty())
    }

    pub fn can_edit_selection(&self) -> bool {
        self.ready().is_some() && self.has_selection()
    }

    pub fn can_paste(&self) -> bool {
        self.ready().is_some() && self.clipboard.is_some()
    }

    pub fn can_save(&self) -> bool {
        self.can_save_as() && self.is_dirty()
    }

    pub fn can_save_as(&self) -> bool {
        self.ready().is_some() && !self.saving
    }

    pub fn open(&mut self, path: PathBuf) {
        self.stop();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fmsession")) {
            self.set_mode(Mode::Multitrack);
            multi::open_session(self, path);
            return;
        }
        self.opening = Some(path.clone());
        self.error = None;
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let opened = fm_studio_engine::load(&path)
                .map(|peaks| Opened {
                    peaks: Arc::new(peaks),
                    format: fm_studio_engine::wav_format(&path),
                    path: path.clone(),
                })
                .map_err(|e| format!("{}: {e}", file_name(&path)));
            if let Ok(mut inbox) = shared.inbox.lock() {
                *inbox = Some((path, opened));
            }
            shared.wake();
        });
    }

    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let opened = self.shared.inbox.lock().ok().and_then(|mut i| i.take()).and_then(|(path, opened)| self.latest_open(&path).then_some(opened));
        let saved = self.shared.saves.lock().ok().and_then(|mut i| i.take());
        let update = self.shared.update.lock().ok().and_then(|mut i| i.take());
        let mut changed = opened.is_some() || saved.is_some() || update.is_some();
        if update.is_some() {
            self.update = update;
        }
        if let Some(opened) = opened {
            self.opening = None;
            match opened {
                Ok(opened) => self.set_doc(opened),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(saved) = saved {
            self.finish_save(saved, tx);
        }
        if changed {
            self.sync_title(tx);
        }
        if let (Some(player), Some(_)) = (&self.player, self.playhead) {
            let frames = self.view_frames();
            if player.is_playing() {
                let at = player.position().min(frames);
                self.playhead = Some(at);
                let viewport = self.view_mut();
                let before = viewport.start;
                viewport.reveal(at, frames);
                changed |= viewport.start != before;
            } else {
                self.finish_playback();
                changed = true;
            }
        }
        self.sync_live();
        changed
    }

    fn latest_open(&self, path: &Path) -> bool {
        self.opening.as_deref() == Some(path)
    }

    pub fn sync_title(&mut self, tx: &mut Tx) {
        let session = self.multi.name();
        let next = title(match self.mode {
            Mode::Waveform => self.doc.as_ref().map(|d| (d.name.as_str(), d.document.is_dirty())),
            Mode::Multitrack => session.as_deref().map(|name| (name, self.multi.is_dirty())),
        });
        if next != self.title {
            tx.set_title(next.clone());
            self.title = next;
        }
    }

    pub fn marker(&self) -> u64 {
        self.playhead.unwrap_or(match self.mode {
            Mode::Waveform => self.cursor,
            Mode::Multitrack => self.multi.cursor,
        })
    }

    pub fn sync_live(&self) {
        let (viewport, rate) = match self.mode {
            Mode::Waveform => (&self.viewport, self.doc.as_ref().map_or(1, Doc::rate)),
            Mode::Multitrack => (&self.multi.viewport, self.multi.session().map_or(1, |s| s.rate)),
        };
        let x = viewport.x_of(self.marker() as f64);
        self.live_marker.set([if (0.0..=viewport.width).contains(&x) { x } else { -10.0 }, 0.0]);
        self.live_time.set(timecode(self.marker(), rate));
    }

    fn view_frames(&self) -> u64 {
        match self.mode {
            Mode::Waveform => self.frames(),
            Mode::Multitrack => self.multi.session().map_or(0, |s| s.frames()),
        }
    }

    fn view_mut(&mut self) -> &mut Viewport {
        match self.mode {
            Mode::Waveform => &mut self.viewport,
            Mode::Multitrack => &mut self.multi.viewport,
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    pub fn ensure_player(&mut self, rate: u32) {
        if self.player.as_ref().is_some_and(|p| p.rate == rate) {
            return;
        }
        self.player = None;
        let output = match self.audio {
            AudioMode::Device => Output::Device,
            AudioMode::Simulated => Output::Null,
        };
        match Player::open(rate, output) {
            Ok(p) => self.player = Some(p),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn set_doc(&mut self, opened: Opened) {
        let name = file_name(&opened.path);
        let session = Session::single(opened.peaks, name.clone());
        let rate = session.rate;
        self.ensure_player(rate);
        if self.noise_print.as_ref().is_some_and(|p| p.rate() != rate) {
            self.noise_print = None;
        }
        let document = Document::new(session);
        if let Some(p) = &mut self.player {
            p.set_session(document.session().clone());
        }
        self.next_id += 1;
        self.doc = Some(Doc { id: self.next_id, name, path: opened.path, document, format: opened.format });
        self.selection = None;
        self.cursor = 0;
        self.viewport.fit(self.frames());
    }

    pub fn request(&mut self, action: Pending, tx: &mut Tx) {
        if !self.is_dirty() {
            self.run(action, tx);
            return;
        }
        match self.ask() {
            Answer::Save => {
                self.pending = Some(action);
                self.save(tx);
            }
            Answer::Discard => self.run(action, tx),
            Answer::Cancel => {}
        }
    }

    pub fn close_request(&mut self, tx: &mut Tx) -> CloseResponse {
        if self.may_leave(Pending::Close, tx) { CloseResponse::Close } else { CloseResponse::Defer }
    }

    pub fn quit_request(&mut self, tx: &mut Tx) -> QuitResponse {
        if self.may_leave(Pending::Quit, tx) { QuitResponse::Quit } else { QuitResponse::Defer }
    }

    fn may_leave(&mut self, action: Pending, tx: &mut Tx) -> bool {
        match close_step(self.saving, self.is_dirty()) {
            CloseStep::Close => return true,
            CloseStep::AfterSave => {
                self.pending = Some(action);
                return false;
            }
            CloseStep::Ask => {}
        }
        match self.ask() {
            Answer::Save => {
                self.pending = Some(action);
                self.save(tx);
                false
            }
            Answer::Discard => true,
            Answer::Cancel => false,
        }
    }

    fn ask(&self) -> Answer {
        let name = self.doc.as_ref().map_or("", |d| d.name.as_str());
        let answer = MessageDialog::warning(format!("Save changes to {name}?"))
            .button(MessageButton::default_action("Save"))
            .button(MessageButton::destructive("Don't Save"))
            .button(MessageButton::cancel("Cancel"))
            .try_show();
        match answer {
            MessageResult::Clicked(0) => Answer::Save,
            MessageResult::Clicked(1) => Answer::Discard,
            _ => Answer::Cancel,
        }
    }

    fn run(&mut self, action: Pending, tx: &mut Tx) {
        match action {
            Pending::Close => tx.close_window(),
            Pending::Quit => tx.quit(),
            Pending::Open(path) => self.open(path),
            Pending::Update => self.restart_to_update(),
        }
    }

    pub fn request_update(&mut self, tx: &mut Tx) {
        if update_allowed(self.saving, self.pending.as_ref()) {
            self.request(Pending::Update, tx);
        }
    }

    fn restart_to_update(&mut self) {
        self.stop();
        let Some(update) = &self.update else { return };
        let file = self.opening.as_deref().or(self.doc.as_ref().map(|d| d.path.as_path()));
        if let Err(e) = update.restart(file) {
            self.error = Some(format!("The update could not start: {e}"));
        }
    }

    pub fn check_for_updates(&self) {
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            std::thread::sleep(UPDATE_DELAY);
            let Some(found) = update::find() else { return };
            if let Ok(mut slot) = shared.update.lock() {
                *slot = Some(found);
            }
            shared.wake();
        });
    }

    pub fn save(&mut self, tx: &mut Tx) {
        if self.saving {
            return;
        }
        let Some(doc) = &self.doc else { return };
        match doc.format {
            Some(format) => {
                let path = doc.path.clone();
                self.start_save(path, format);
            }
            None => self.save_as(tx),
        }
    }

    pub fn save_as(&mut self, tx: &mut Tx) {
        if self.saving {
            return;
        }
        let Some(doc) = &self.doc else { return };
        let options = FileDialogOptions {
            title: "Save as".into(),
            file_name: Some(save_name(&doc.path)),
            directory: doc.path.parent().map(Path::to_path_buf),
            filters: vec![("WAV".into(), vec!["wav".into()])],
            ..FileDialogOptions::default()
        };
        tx.save_file(options, |s: &mut State, picked, _| match picked {
            Ok(Some(path)) => {
                let format = s.doc.as_ref().and_then(|d| d.format).unwrap_or(WavFormat::DEFAULT);
                s.start_save(with_wav_extension(path), format);
            }
            Ok(None) => s.pending = None,
            Err(e) => {
                s.pending = None;
                s.error = Some(format!("The file dialog failed: {e}"));
            }
        });
    }

    fn start_save(&mut self, path: PathBuf, format: WavFormat) {
        let Some(doc) = &self.doc else { return };
        self.saving = true;
        self.error = None;
        let id = doc.id;
        let snapshot = doc.session().clone();
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let result = fm_studio_engine::save_wav(&snapshot, format, &path).map_err(|e| format!("{}: {e}", file_name(&path)));
            if let Ok(mut saves) = shared.saves.lock() {
                *saves = Some(Saved { doc: id, snapshot, path, format, result });
            }
            shared.wake();
        });
    }

    fn finish_save(&mut self, saved: Saved, tx: &mut Tx) {
        self.saving = false;
        let pending = self.pending.take();
        if let Err(e) = saved.result {
            self.error = Some(e);
            return;
        }
        let Some(doc) = self.doc.as_mut().filter(|d| d.id == saved.doc) else { return };
        doc.document.mark_saved(&saved.snapshot);
        doc.name = file_name(&saved.path);
        doc.path = saved.path;
        doc.format = Some(saved.format);
        match after_save(pending, doc.document.is_dirty()) {
            AfterSave::Run(action) => self.run(action, tx),
            AfterSave::Ask(action) => self.request(action, tx),
            AfterSave::Nothing => {}
        }
    }

    fn span(&self) -> Span {
        self.selection.unwrap_or(Span::at(self.cursor))
    }

    fn edited(&self) -> Option<Session> {
        self.ready().map(|d| Session::clone(d.session()))
    }

    pub fn cut(&mut self) {
        let Some(sel) = self.selection.filter(|s| !s.is_empty()) else { return };
        let Some(mut next) = self.edited() else { return };
        self.clipboard = Some(next.cut(sel));
        self.commit(next, Span::at(sel.start));
    }

    pub fn copy(&mut self) {
        let Some(sel) = self.selection.filter(|s| !s.is_empty()) else { return };
        if let Some(doc) = self.ready() {
            self.clipboard = Some(doc.session().copy(sel));
        }
    }

    pub fn paste(&mut self) {
        let target = self.span();
        let (Some(doc), Some(clipboard)) = (self.ready(), &self.clipboard) else { return };
        let mut next = Session::clone(doc.session());
        match next.paste(target, clipboard) {
            Ok(pasted) => self.commit(next, pasted),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn delete(&mut self) {
        let Some(sel) = self.selection.filter(|s| !s.is_empty()) else { return };
        let Some(mut next) = self.edited() else { return };
        next.delete(sel);
        self.commit(next, Span::at(sel.start));
    }

    pub fn silence(&mut self) {
        let Some(sel) = self.selection.filter(|s| !s.is_empty()) else { return };
        let Some(mut next) = self.edited() else { return };
        next.silence(sel);
        self.commit(next, sel);
    }

    pub fn undo(&mut self) {
        if self.ready().is_none() {
            return;
        }
        let span = self.span();
        if let Some(back) = self.doc.as_mut().and_then(|d| d.document.undo(span)) {
            self.show(back);
        }
    }

    pub fn redo(&mut self) {
        if self.ready().is_none() {
            return;
        }
        let span = self.span();
        if let Some(back) = self.doc.as_mut().and_then(|d| d.document.redo(span)) {
            self.show(back);
        }
    }

    fn commit(&mut self, next: Session, after: Span) {
        let span = self.span();
        let Some(doc) = &mut self.doc else { return };
        doc.document.commit(span, next);
        self.error = None;
        self.show(after);
    }

    fn show(&mut self, span: Span) {
        let Some(doc) = &self.doc else { return };
        let session = doc.session().clone();
        let frames = session.frames();
        if let Some(p) = &mut self.player {
            p.set_session(session);
        }
        let span = Span::between(span.start.min(frames), span.end.min(frames));
        self.selection = (!span.is_empty()).then_some(span);
        self.cursor = span.start;
        if let Some(at) = self.playhead {
            self.playhead = Some(at.min(frames));
        }
        self.viewport.clamp(frames);
        self.viewport.reveal(self.cursor, frames);
    }

    pub fn toggle_play(&mut self) {
        if self.playhead.is_some() {
            self.stop();
            return;
        }
        let (session, from) = match self.mode {
            Mode::Waveform => match &self.doc {
                Some(doc) => (doc.session().clone(), self.selection.map_or(self.cursor, |s| s.start)),
                None => return,
            },
            Mode::Multitrack => match self.multi.session() {
                Some(session) => (session.clone(), self.multi.selection.map_or(self.multi.cursor, |s| s.start)),
                None => return,
            },
        };
        let from = if from >= session.frames() { 0 } else { from };
        self.ensure_player(session.rate);
        let Some(player) = &mut self.player else { return };
        player.set_session(session);
        player.play(from);
        self.playhead = Some(from);
        self.shared.ticking.store(true, Ordering::Relaxed);
    }

    pub fn toggle_record(&mut self, _tx: &mut Tx) {}

    pub fn stop(&mut self) {
        if let Some(p) = &mut self.player {
            p.stop();
        }
        self.finish_playback();
    }

    fn finish_playback(&mut self) {
        self.playhead = None;
        self.shared.ticking.store(false, Ordering::Relaxed);
    }

    pub fn press_at(&mut self, x: f32) {
        let frame = self.frame_at(x);
        self.drag_anchor = Some(frame);
        self.cursor = frame;
        self.selection = None;
    }

    pub fn drag_to(&mut self, x: f32) {
        let Some(anchor) = self.drag_anchor else { return };
        let frame = self.frame_at(x);
        self.selection = (frame != anchor).then(|| Selection::between(anchor, frame));
        if let Some(s) = self.selection {
            self.cursor = s.start;
        }
    }

    pub fn select_all(&mut self) {
        let frames = self.frames();
        self.selection = (frames > 0).then(|| Selection::between(0, frames));
    }

    pub fn zoom(&mut self, factor: f64) {
        let x = self.viewport.x_of(self.playhead.unwrap_or(self.cursor) as f64);
        let x = x.clamp(0.0, self.viewport.width);
        let frames = self.frames();
        self.viewport.zoom_at(x, factor, frames);
    }

    pub fn move_cursor(&mut self, frame: u64) {
        self.cursor = frame.min(self.frames());
        self.selection = None;
        let frames = self.frames();
        self.viewport.reveal(self.cursor, frames);
    }

    fn frame_at(&self, x: f32) -> u64 {
        self.viewport.frame_at(x).clamp(0.0, self.frames() as f64).round() as u64
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

#[derive(Debug, PartialEq)]
pub enum CloseStep {
    Close,
    AfterSave,
    Ask,
}

pub fn close_step(saving: bool, dirty: bool) -> CloseStep {
    match (saving, dirty) {
        (true, _) => CloseStep::AfterSave,
        (false, true) => CloseStep::Ask,
        (false, false) => CloseStep::Close,
    }
}

#[derive(Debug, PartialEq)]
pub enum AfterSave {
    Nothing,
    Run(Pending),
    Ask(Pending),
}

pub fn after_save(pending: Option<Pending>, dirty: bool) -> AfterSave {
    match pending {
        None => AfterSave::Nothing,
        Some(action) if dirty => AfterSave::Ask(action),
        Some(action) => AfterSave::Run(action),
    }
}

pub fn update_allowed(saving: bool, pending: Option<&Pending>) -> bool {
    !saving && pending.is_none()
}

pub fn launch_path(args: &[OsString], cwd: Option<&Path>) -> Option<PathBuf> {
    let path = PathBuf::from(args.first()?);
    Some(match cwd {
        Some(cwd) if path.is_relative() => cwd.join(path),
        _ => path,
    })
}

pub fn title(doc: Option<(&str, bool)>) -> String {
    match doc {
        None => "FM Studio".to_string(),
        Some((name, false)) => format!("{name} - FM Studio"),
        Some((name, true)) => format!("{name}* - FM Studio"),
    }
}

pub fn save_name(path: &Path) -> String {
    let stem = path.file_stem().map_or_else(|| "Untitled".into(), |s| s.to_string_lossy());
    format!("{stem}.wav")
}

pub fn with_wav_extension(path: PathBuf) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")) {
        path
    } else {
        let mut name = path.into_os_string();
        name.push(".wav");
        PathBuf::from(name)
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
