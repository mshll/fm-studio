use crate::dialog::{Configure, Dialog, Kind, Values};
use crate::disk::FreeSpace;
use crate::editor::{Selection, Side, Viewport, timecode};
use crate::fx::{self, Done, Fx, Job, Outcome, Work};
use crate::handles::{self, Edge, FadeDrag};
use crate::keys::VerticalZoom;
use crate::markers_ui::MarkerUi;
use crate::message;
use crate::multi::{self, Multi};
use crate::plugin_window;
use crate::plugins::{self, Plugins};
use crate::record::{Rec, Target, meter_frac};
use crate::recovery::{self, MultiMeta, Recovered, Recovery, TakeMeta, TakeTarget, Want, WaveMeta};
use crate::settings::{self, Settings};
use crate::sheet::{self, Sheets};
use crate::spectral::{self, Spectral};
use crate::update::{self, Update};
use crate::wave;
use fm_studio_engine::{
    AudioHost, Band, Chain, Clip, Clipboard, Document, FadeIn, FadeOut, Marker, NoisePrint, Output, Peaks, Player, PlayerError, Session,
    Span, Track, WavFormat, apply, read_markers, spectral_delete, spectral_heal, write_markers,
};
use rune::{
    CloseResponse, FileDialogOptions, Live, LiveText, MessageButton, MessageDialog, MessageResult, Phase, QuitResponse, TextEdit, Tx, Waker,
};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub const AUDIO_MARKER: &str = "audio-opening.txt";
const UPDATE_DELAY: Duration = Duration::from_secs(3);
pub const NEW_FILE_RATE: u32 = 48_000;
pub const UNTITLED: &str = "Untitled";
const RECOVERED_TAKE: &str = "Recovered take.wav";
const EMPTY_SECONDS: f64 = 30.0;
const AUTO_SCROLL: f32 = 48.0;

pub struct Doc {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    pub document: Document,
    pub format: Option<WavFormat>,
    pub markers_unread: bool,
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

    pub fn is_blank(&self) -> bool {
        self.format.is_none() && self.frames() == 0 && !self.document.can_undo() && self.path == Path::new(UNTITLED)
    }
}

struct Opened {
    path: PathBuf,
    peaks: Arc<Peaks>,
    format: Option<WavFormat>,
    markers: Result<Vec<Marker>, String>,
}

struct Saved {
    doc: u64,
    snapshot: Arc<Session>,
    path: PathBuf,
    format: WavFormat,
    result: Result<(), String>,
    markers: Result<(), String>,
    kept_markers: bool,
}

#[derive(Default)]
pub struct Shared {
    pub waker: OnceLock<Waker>,
    inbox: Mutex<Option<(PathBuf, Result<Opened, String>)>>,
    saves: Mutex<Option<Saved>>,
    update: Mutex<Option<Update>>,
    fx: Mutex<Vec<Done>>,
    pub ticking: AtomicBool,
}

impl Shared {
    pub fn wake(&self) {
        if let Some(wake) = self.waker.get() {
            wake();
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pending {
    Close,
    CloseFile,
    CloseSession,
    Quit,
    Open(PathBuf),
    NewFile,
    NewSession,
    Update,
}

enum Answer {
    Save,
    Discard,
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Repeat {
    Effect(Values),
    Favorite(String, Chain),
    Silence,
    Heal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Waveform,
    Multitrack,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LatencyReport {
    pub output_ms: Option<f64>,
    pub input_ms: Option<f64>,
    pub extra_ms: i32,
    pub total_ms: f64,
    pub last_take_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Measured {
    pub output: Option<Duration>,
    pub input: Option<Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Announce {
    Autosaved,
    BackedUp,
    Landed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    Recover,
    Discard,
    Later,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioMode {
    Device(AudioHost),
    Simulated,
}

pub struct State {
    pub doc: Option<Doc>,
    pub viewport: Viewport,
    pub amplitude: u8,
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
    pub live_overview: Live<[f32; 2]>,
    pub play_cover: [Live<f32>; 2],
    pub looping: bool,
    pub fit: bool,
    pub mode: Mode,
    pub audio: AudioMode,
    pub opener: fn(u32, Output) -> Result<Player, PlayerError>,
    pub multi: Multi,
    pub markers: MarkerUi,
    pub rec: Rec,
    pub dialog: Option<Dialog>,
    pub noise_print: Option<Arc<NoisePrint>>,
    pub noise_from: Option<String>,
    pub fx: Fx,
    pub repeat: Option<Repeat>,
    pub free: FreeSpace,
    pub fade_drag: Option<FadeDrag>,
    pub spectral: Spectral,
    pub sheets: Sheets,
    pub plugins: Plugins,
    pub plugin_windows: plugin_window::Windows,
    pub window_w: f32,
    pub window_h: f32,
    pub spare_edit: TextEdit,
    pub settings: Settings,
    pub data_dir: Option<PathBuf>,
    pub measured: Measured,
    pub last_take_ms: Option<f64>,
    pub recovery: Option<Recovery>,
    recovered_from: Option<(PathBuf, Option<Vec<PathBuf>>)>,
    unoffered: Vec<PathBuf>,
    offered: usize,
    launch: Option<PathBuf>,
    pub announce: Option<Announce>,
    resume_scrub: Option<bool>,
    skip_doc: Option<(Pending, Option<Arc<Session>>)>,
    title: String,
    next_id: u64,
}

impl State {
    pub fn new() -> State {
        let shared = Arc::new(Shared::default());
        State {
            doc: None,
            viewport: Viewport::new(),
            amplitude: 0,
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
            spectral: Spectral::new(shared.clone()),
            shared,
            live_marker: Live::new([0.0, 0.0]),
            live_time: LiveText::new(timecode(0, 1)),
            live_overview: Live::new([-10.0, 0.0]),
            play_cover: [Live::new(1.0), Live::new(1.0)],
            looping: false,
            fit: true,
            mode: Mode::Waveform,
            audio: if rune::is_headless() { AudioMode::Simulated } else { AudioMode::Device(AudioHost::System) },
            opener: Player::open,
            multi: Multi::new(),
            markers: MarkerUi::new(),
            rec: Rec::new(),
            dialog: None,
            noise_print: None,
            noise_from: None,
            fx: Fx::default(),
            repeat: None,
            free: FreeSpace::default(),
            fade_drag: None,
            sheets: Sheets::default(),
            plugins: Plugins::new(Arc::new(plugins::scan_child)),
            plugin_windows: plugin_window::Windows::default(),
            window_w: 0.0,
            window_h: 0.0,
            spare_edit: TextEdit::new(""),
            settings: Settings::default(),
            data_dir: None,
            measured: Measured::default(),
            last_take_ms: None,
            recovery: None,
            recovered_from: None,
            unoffered: Vec::new(),
            offered: 0,
            launch: None,
            announce: None,
            resume_scrub: None,
            skip_doc: None,
            title: title(None),
            next_id: 0,
        }
    }

    pub fn frames(&self) -> u64 {
        self.doc.as_ref().map_or(0, Doc::frames)
    }

    pub fn launch(&mut self) -> Vec<PathBuf> {
        self.data_dir = settings::data_dir();
        let Some(dir) = self.data_dir.clone() else { return Vec::new() };
        self.settings = Settings::load(&dir);
        if !plugins::isolated() {
            self.plugins.load(&dir);
        }
        self.guard_audio(&dir);
        self.start_audio(&AudioHost::available());
        let found = recovery::found(&dir);
        match Recovery::claim(&dir) {
            Ok(r) => self.recovery = Some(r),
            Err(e) => log::warn!("recovery: autosave is off: {e}"),
        }
        found
    }

    pub fn guard_audio(&mut self, dir: &Path) {
        let marker = dir.join(AUDIO_MARKER);
        fm_studio_engine::set_driver_marker(Some(marker.clone()));
        match std::fs::remove_file(&marker) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return,
            Err(e) => {
                log::warn!("audio: could not remove {}: {e}", marker.display());
                return;
            }
        }
        let host = self.settings.audio_host;
        if host == AudioHost::System {
            return;
        }
        self.settings.audio_host = AudioHost::System;
        if let Err(e) = self.settings.save(dir) {
            log::warn!("audio: the settings could not be saved: {e}");
        }
        let (name, system) = (host.name(), AudioHost::System.name());
        self.error = Some(format!("{name} closed FM Studio while it started. Using {system} until you choose {name} again."));
    }

    pub fn start_audio(&mut self, available: &[AudioHost]) {
        let host = self.settings.audio_host;
        if matches!(self.audio, AudioMode::Device(_)) {
            self.audio = AudioMode::Device(host);
            if !available.contains(&host) {
                self.fall_back(format!("{} is not available", host.name()));
            }
        }
    }

    pub fn offer_recovery(&mut self, found: &[PathBuf]) {
        self.unoffered = found.to_vec();
        self.offered = 0;
        self.offer_next(ask_recover);
    }

    fn holds_recovery(&self) -> bool {
        self.recovered_from.is_some() || self.is_dirty() || self.multi.is_dirty()
    }

    fn offer_next(&mut self, mut ask: impl FnMut(&Path, Option<String>) -> Offer) {
        while !self.unoffered.is_empty() && !self.holds_recovery() {
            let count = recovery_count(self.offered + 1, self.offered + self.unoffered.len());
            let dir = self.unoffered.remove(0);
            let offer = ask(&dir, count);
            self.offered += 1;
            match offer {
                Offer::Recover => self.recover(&dir),
                Offer::Discard => recovery::discard(&dir),
                Offer::Later => self.unoffered.clear(),
            }
        }
    }

    fn offer_when_idle(&mut self) {
        let idle = self.dialog.is_none()
            && !sheet::is_open(self)
            && sheet::running_work(self).is_none()
            && !self.rec.is_recording()
            && self.playhead.is_none()
            && !self.fx.busy()
            && self.opening.is_none()
            && !self.multi.busy()
            && !self.saving
            && self.pending.is_none();
        if idle && !self.unoffered.is_empty() {
            self.offer_next(ask_recover);
        }
    }

    pub fn recover(&mut self, dir: &Path) {
        let Recovered { mut wave, mut multi, takes, mut problems, read, take_records } = recovery::read(dir);
        let mut unplaced = Vec::new();
        for (peaks, meta) in takes {
            let belongs = |path: Option<&Path>| match (meta.document.as_deref(), path) {
                (Some(document), Some(path)) => recovery::same_file(document, path),
                (Some(_), None) => false,
                (None, _) => true,
            };
            let placed = match (meta.target, &mut wave, &mut multi) {
                (TakeTarget::Waveform, Some((_, m)), _) if !belongs(Some(&m.path)) => Err(elsewhere(&meta)),
                (TakeTarget::Multitrack, _, Some((_, m))) if !belongs(m.path.as_deref()) => Err(elsewhere(&meta)),
                (TakeTarget::Waveform, Some((session, _)), _) => place_wave_take(session, peaks, meta.at, meta.limit).map(|_| ()),
                (TakeTarget::Multitrack, _, Some((session, _))) => {
                    multi::place_take(session, peaks, meta.at, &meta.tracks, meta.latency_ms, self.settings.auto_crossfade).map(|_| ())
                }
                (_, None, _) => {
                    let meta = WaveMeta { name: RECOVERED_TAKE.into(), path: PathBuf::from(RECOVERED_TAKE), format: None, rate: meta.rate };
                    wave = Some((Session::single(peaks, RECOVERED_TAKE), meta));
                    Ok(())
                }
                (_, Some(_), None) => Err("the interrupted take has nowhere to go".to_string()),
            };
            if let Err(e) = placed
                && e != multi::TOO_SHORT
            {
                problems.push(e);
                unplaced.push(meta.file);
            }
        }
        let has_wave = wave.is_some();
        if let Some((session, meta)) = wave {
            self.set_mode(Mode::Waveform);
            self.close_dialog();
            self.next_id += 1;
            let format = meta.format.as_deref().and_then(recovery::parse_format);
            let document = Document::unsaved(session);
            self.spectral.marquee = None;
            self.doc = Some(Doc { id: self.next_id, name: meta.name, path: meta.path, document, format, markers_unread: false });
            self.markers.selected.take_if(|(mode, _)| *mode == Mode::Waveform);
            self.opening = None;
            self.selection = None;
            self.cursor = 0;
            self.fit_view();
        }
        if let Some((session, meta)) = multi {
            multi::replace_session(self, session, meta.path);
            self.multi.mark_unsaved();
            if !has_wave {
                self.set_mode(Mode::Multitrack);
            }
        }
        if !problems.is_empty() {
            self.error = Some(format!("Some changes could not be recovered: {}", problems.join("; ")));
        }
        let mut forget = read;
        forget.extend(take_records.into_iter().filter(|(file, _)| !unplaced.contains(file)).map(|(_, path)| path));
        self.recovered_from = match (problems.is_empty(), forget.is_empty()) {
            (true, _) => Some((dir.to_path_buf(), None)),
            (false, false) => Some((dir.to_path_buf(), Some(forget))),
            (false, true) => None,
        };
        if let Some(r) = &mut self.recovery {
            r.soon();
        }
    }

    fn want(&self) -> Want {
        let target = self.rec.target.as_ref();
        let wave = self
            .doc
            .as_ref()
            .filter(|d| d.document.is_dirty() || matches!(target, Some(Target::Wave { doc, .. }) if *doc == d.id))
            .map(|d| {
                let meta =
                    WaveMeta { name: d.name.clone(), path: d.path.clone(), format: d.format.map(recovery::format_name), rate: d.rate() };
                (d.session().clone(), meta)
            });
        let multi = self
            .multi
            .session()
            .filter(|_| self.multi.is_dirty() || matches!(target, Some(Target::Multi { .. })))
            .map(|session| (session.clone(), MultiMeta { path: self.multi.path().map(Path::to_path_buf) }));
        Want { wave, multi }
    }

    pub fn autosave(&mut self) {
        if self.recovery.as_ref().is_some_and(|r| r.due(&self.want())) {
            plugins::flush(self);
        }
        let want = self.want();
        let shared = self.shared.clone();
        let Some(r) = &mut self.recovery else { return };
        r.tick(want, move || shared.wake());
        let now = self.want();
        // WARNING: check settled before taking the problem: a failed job records it before it stops being busy
        let settled = self.recovery.as_ref().is_some_and(|r| r.settled(&now));
        let problem = self.recovery.as_mut().and_then(Recovery::problem);
        if let Some(e) = &problem {
            self.error = Some(format!("Autosave failed: {e}"));
        }
        let settled = settled && problem.is_none();
        if settled {
            let_go(self.recovered_from.take());
        }
        let ready = match self.announce {
            Some(Announce::Autosaved) => settled,
            Some(Announce::BackedUp) => {
                let rate = u64::from(self.rec.rate().unwrap_or(1));
                settled && self.rec.recorded() >= rate * 3 / 2
            }
            Some(Announce::Landed) => {
                let rate = u64::from(self.rec.rate().unwrap_or(1));
                let landing = settled && self.rec.recorded() >= rate * 3 / 2;
                if landing {
                    self.finish_record();
                }
                landing
            }
            None => false,
        };
        if ready {
            let landed = self.announce == Some(Announce::Landed);
            self.announce = None;
            let mut out = io::stdout().lock();
            if let Err(e) = writeln!(out, "READY").and_then(|()| out.flush()) {
                log::warn!("could not announce: {e}");
            }
            if landed {
                std::process::exit(0);
            }
        }
    }

    pub fn end_recovery(&mut self) {
        if let Some(r) = self.recovery.take() {
            r.close();
        }
        let_go(self.recovered_from.take());
    }

    fn backup(&self) -> Option<PathBuf> {
        self.recovery.as_ref().map(Recovery::take_path)
    }

    fn note_take(&mut self, target: TakeTarget, at: u64, tracks: Vec<usize>, limit: Option<u64>) {
        let rate = self.rec.rate().unwrap_or(1);
        let latency_ms = self.latency_report().total_ms;
        let document = match target {
            TakeTarget::Waveform => self.doc.as_ref().filter(|d| !d.document.is_dirty()).map(|d| d.path.clone()),
            TakeTarget::Multitrack => self.multi.path().filter(|_| !self.multi.is_dirty()).map(Path::to_path_buf),
        }
        .filter(|p| p.is_file());
        let Some(r) = self.recovery.as_mut().filter(|r| r.take_path().is_file()) else { return };
        if let Err(e) = r.start_take(&TakeMeta { target, at, tracks, rate, latency_ms, file: None, limit, document }) {
            log::warn!("recovery: could not describe the take: {e}");
        }
    }

    pub fn set_latency_ms(&mut self, ms: i32) {
        let ms = settings::clamp_latency(ms);
        if ms == self.settings.latency_ms {
            return;
        }
        self.settings.latency_ms = ms;
        self.save_settings();
    }

    pub fn set_plugin_folders(&mut self, folders: Option<Vec<PathBuf>>) {
        self.settings.plugin_folders = folders;
        self.save_settings();
        plugins::scan(self, false);
    }

    pub fn set_auto_crossfade(&mut self, on: bool) {
        self.settings.auto_crossfade = on;
        self.save_settings();
    }

    fn save_settings(&mut self) {
        let Some(dir) = &self.data_dir else { return };
        if let Err(e) = self.settings.save(dir) {
            self.error = Some(format!("The settings could not be saved: {e}"));
        }
    }

    pub fn audio_host(&self) -> AudioHost {
        match self.audio {
            AudioMode::Device(host) => host,
            AudioMode::Simulated => self.settings.audio_host,
        }
    }

    pub fn set_audio_host(&mut self, host: AudioHost) {
        if self.rec.is_recording() {
            return;
        }
        self.settings.audio_host = host;
        self.save_settings();
        self.use_host(host);
    }

    fn use_host(&mut self, host: AudioHost) {
        if self.rec.is_recording() {
            return;
        }
        if matches!(self.audio, AudioMode::Device(_)) {
            self.audio = AudioMode::Device(host);
        }
        self.stop();
        match self.rec.reset_input(self.audio) {
            Err(e) if host != AudioHost::System => return self.fall_back(format!("{} could not start: {e}", host.name())),
            Err(e) => self.error = Some(e),
            Ok(()) => {}
        }
        let Some(rate) = self.player.as_ref().map(|p| p.rate) else { return };
        self.drop_player();
        self.ensure_player(rate);
        multi::sync_player(self);
        if let Some(doc) = &self.doc
            && let Some(p) = &mut self.player
            && self.mode == Mode::Waveform
            && p.rate == doc.rate()
        {
            p.set_session(doc.session().clone());
        }
    }

    fn fall_back(&mut self, problem: String) {
        let system = AudioHost::System.name();
        log::warn!("audio: {problem}; using {system}");
        self.use_host(AudioHost::System);
        self.error = Some(format!("{problem}. Using {system}."));
    }

    pub fn latency_report(&self) -> LatencyReport {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let output_ms = self.measured.output.map(ms);
        let input_ms = self.measured.input.map(ms);
        let extra_ms = self.settings.latency_ms;
        let total_ms = output_ms.unwrap_or(0.0) + input_ms.unwrap_or(0.0) + f64::from(extra_ms);
        LatencyReport { output_ms, input_ms, extra_ms, total_ms, last_take_ms: self.last_take_ms }
    }

    fn measure_latency(&mut self) {
        if let Some(d) = self.player.as_ref().and_then(Player::output_latency) {
            self.measured.output = Some(d);
        }
        if let Some(d) = self.rec.input_latency() {
            self.measured.input = Some(d);
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.document.is_dirty())
    }

    fn ready(&self) -> Option<&Doc> {
        self.doc.as_ref().filter(|_| self.mode == Mode::Waveform && self.opening.is_none() && !self.rec.is_recording() && !self.fx.busy())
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
        self.finish_record();
        self.close_dialog();
        self.stop();
        if is_session(&path) {
            self.set_mode(Mode::Multitrack);
            multi::open_session(self, path);
            return;
        }
        self.set_mode(Mode::Waveform);
        self.opening = Some(path.clone());
        self.error = None;
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let opened = fm_studio_engine::load(&path)
                .map(|peaks| Opened {
                    markers: read_markers(&path, peaks.data().rate).map_err(|e| e.to_string()),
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

    pub fn open_at_launch(&mut self, path: PathBuf) {
        let (doc, session) = concerns(&Pending::Open(path.clone()));
        if (doc && self.is_dirty()) || (session && self.multi.is_dirty()) {
            self.launch = Some(path);
        } else {
            self.open(path);
        }
    }

    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        if let Some(path) = self.launch.take() {
            self.request(Pending::Open(path), tx);
        }
        self.forget_unfinished_skip();
        self.offer_when_idle();
        self.measure_latency();
        let opened =
            self.shared.inbox.lock().ok().and_then(|mut i| i.take()).and_then(|(path, opened)| self.latest_open(&path).then_some(opened));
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
        let finished = self.shared.fx.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        changed |= !finished.is_empty();
        for done in finished {
            self.finish_fx(done);
        }
        if changed {
            self.sync_title(tx);
        }
        changed |= self.rec.poll();
        if self.rec.failed() {
            self.finish_record();
            changed = true;
        }
        if self.fx.previewing && !self.player.as_ref().is_some_and(Player::is_playing) {
            self.end_preview();
            changed = true;
        }
        if self.take_full() {
            self.finish_record();
            changed = true;
        }
        if self.rec.is_recording() {
            changed |= self.follow_recording();
        } else if let (Some(player), Some(_)) = (&self.player, self.playhead) {
            let frames = self.view_frames();
            if player.is_playing() {
                let at = player.position().min(frames);
                if self.mode == Mode::Waveform {
                    let peaks = player.meter();
                    for (live, peak) in self.play_cover.iter().zip(peaks) {
                        live.set(1.0 - meter_frac(peak));
                    }
                }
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
        self.sync_ticking();
        self.sync_live();
        changed
    }

    fn take_full(&self) -> bool {
        let Some(Target::Wave { limit: Some(limit), .. }) = self.rec.target else { return false };
        let (Some(input), Some(doc)) = (self.rec.rate(), self.doc.as_ref()) else { return false };
        reached_limit(self.rec.recorded(), input, doc.rate(), limit)
    }

    fn follow_recording(&mut self) -> bool {
        let Some(at) = self.rec.target.as_ref().map(Target::at) else { return false };
        let rate = match self.mode {
            Mode::Waveform => self.doc.as_ref().map(Doc::rate),
            Mode::Multitrack => self.multi.session().map(|s| s.rate),
        };
        let recorded = self.rec.recorded();
        let marker = at + rate.zip(self.rec.rate()).map_or(recorded, |(to, from)| multi::rescale(recorded, from, to));
        self.playhead = Some(marker);
        let frames = self.view_frames().max(marker);
        let viewport = self.view_mut();
        let before = viewport.start;
        viewport.reveal(marker, frames);
        viewport.start != before
    }

    pub fn sync_ticking(&self) {
        let ticking = self.playhead.is_some() || self.rec.is_open() || self.fx.previewing;
        self.shared.ticking.store(ticking, Ordering::Relaxed);
    }

    fn latest_open(&self, path: &Path) -> bool {
        self.opening.as_deref() == Some(path)
    }

    pub fn sync_title(&mut self, tx: &mut Tx) {
        if tx.window_key().is_some_and(plugin_window::is_window_key) {
            return;
        }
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
        let frames = self.frames();
        let overview = match self.mode {
            Mode::Waveform if frames > 0 => {
                ((self.marker() as f64 / frames as f64) as f32 * self.viewport.width).min(self.viewport.width - 1.0)
            }
            _ => -10.0,
        };
        self.live_overview.set([overview, 0.0]);
    }

    fn view_frames(&self) -> u64 {
        match self.mode {
            Mode::Waveform => self.frames(),
            Mode::Multitrack => self.multi.session().map_or(0, |s| multi::extent(s)),
        }
    }

    fn view_mut(&mut self) -> &mut Viewport {
        match self.mode {
            Mode::Waveform => &mut self.viewport,
            Mode::Multitrack => &mut self.multi.viewport,
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if mode == self.mode {
            return;
        }
        self.finish_record();
        self.close_dialog();
        self.stop();
        if self.mode == Mode::Multitrack {
            plugins::flush(self);
        }
        self.mode = mode;
        multi::sync_player(self);
    }

    pub fn ensure_player(&mut self, rate: u32) {
        if self.player.as_ref().is_some_and(|p| p.rate == rate) {
            return;
        }
        self.drop_player();
        let opened = match self.audio {
            AudioMode::Simulated => (self.opener)(rate, Output::Null),
            AudioMode::Device(host) => match (self.opener)(rate, Output::Device(host)) {
                Err(e) if host != AudioHost::System => {
                    self.fall_back(format!("{} could not start: {e}", host.name()));
                    (self.opener)(rate, Output::Device(AudioHost::System))
                }
                opened => opened,
            },
        };
        match opened {
            Ok(mut p) => {
                plugins::prepare(&mut p, &self.plugins);
                self.player = Some(p);
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn drop_player(&mut self) {
        if self.player.is_some() {
            plugins::flush(self);
        }
        self.player = None;
    }

    pub fn load_generated(&mut self, name: &str, peaks: Arc<Peaks>) {
        self.set_doc(Opened { path: PathBuf::from(name), peaks, format: None, markers: Ok(Vec::new()) });
    }

    fn set_doc(&mut self, opened: Opened) {
        self.close_dialog();
        let name = file_name(&opened.path);
        let mut session = Session::single(opened.peaks, name.clone());
        let markers_unread = opened.markers.is_err();
        match opened.markers {
            Ok(markers) => session.markers = markers,
            Err(e) => self.error = Some(format!("The markers of {name} could not be read: {e}")),
        }
        let document = Document::new(session);
        if self.mode == Mode::Waveform {
            self.ensure_player(document.session().rate);
            if let Some(p) = &mut self.player {
                p.set_session(document.session().clone());
            }
        }
        self.next_id += 1;
        self.spectral.marquee = None;
        self.doc = Some(Doc { id: self.next_id, name, path: opened.path, document, format: opened.format, markers_unread });
        self.markers.selected.take_if(|(mode, _)| *mode == Mode::Waveform);
        self.selection = None;
        self.cursor = 0;
        self.amplitude = 0;
        self.fit_view();
    }

    pub fn request(&mut self, action: Pending, tx: &mut Tx) {
        if self.resolve(action.clone(), tx) {
            self.run(action, tx);
        }
    }

    fn resolve(&mut self, action: Pending, tx: &mut Tx) -> bool {
        self.finish_record();
        let (doc, session) = concerns(&action);
        let skip = self.skips_file_prompt(&action);
        if doc && !skip && self.is_dirty() {
            let name = self.doc.as_ref().map_or(String::new(), |d| d.name.clone());
            match ask(&name) {
                Answer::Save if self.refuse_save() => return false,
                Answer::Save => {
                    self.pending = Some(action);
                    self.save(tx);
                    return false;
                }
                Answer::Discard => {}
                Answer::Cancel => return false,
            }
        }
        if session && self.multi.is_dirty() {
            match ask(&self.multi.name().unwrap_or_default()) {
                Answer::Save => {
                    self.skip_file_prompt(action.clone());
                    self.pending = Some(action);
                    multi::save(self, tx);
                    return false;
                }
                Answer::Discard => {}
                Answer::Cancel => return false,
            }
        }
        true
    }

    fn refuse_save(&mut self) -> bool {
        let Some(name) = &self.fx.running else { return false };
        self.error = Some(format!("Wait for {name} to finish, then save"));
        true
    }

    fn skip_file_prompt(&mut self, action: Pending) {
        self.skip_doc = Some((action, self.doc.as_ref().map(|d| d.session().clone())));
    }

    fn forget_unfinished_skip(&mut self) {
        if self.pending.is_none() && !self.saving {
            self.skip_doc = None;
        }
    }

    fn skips_file_prompt(&mut self, action: &Pending) -> bool {
        let Some((skipped, seen)) = self.skip_doc.take() else { return false };
        let current = self.doc.as_ref().map(Doc::session);
        let unchanged = match (&seen, current) {
            (Some(seen), Some(current)) => Arc::ptr_eq(seen, current),
            (seen, current) => seen.is_none() && current.is_none(),
        };
        skipped == *action && unchanged && !self.multi.is_dirty()
    }

    pub fn close_request(&mut self, tx: &mut Tx) -> CloseResponse {
        if self.may_leave(Pending::Close, tx) { CloseResponse::Close } else { CloseResponse::Defer }
    }

    pub fn quit_request(&mut self, tx: &mut Tx) -> QuitResponse {
        if self.may_leave(Pending::Quit, tx) { QuitResponse::Quit } else { QuitResponse::Defer }
    }

    pub fn exit(&mut self, tx: &mut Tx) {
        if self.may_leave(Pending::Quit, tx) {
            tx.quit();
        }
    }

    fn may_leave(&mut self, action: Pending, tx: &mut Tx) -> bool {
        self.finish_record();
        if !self.confirm_stop_work(&action) {
            return false;
        }
        let quitting = action == Pending::Quit;
        let dirty = self.is_dirty() || self.multi.is_dirty();
        let leave = match close_step(self.saving, dirty) {
            CloseStep::Close => true,
            CloseStep::AfterSave => {
                self.pending = Some(action);
                false
            }
            CloseStep::Ask => self.resolve(action, tx),
        };
        if leave {
            sheet::stop_work(self);
            self.end_recovery();
            if quitting {
                plugins::stop_scans();
            }
        }
        leave
    }

    fn confirm_stop_work(&self, action: &Pending) -> bool {
        let Some(warning) = sheet::running_work(self) else { return true };
        let answer = message::show(
            &MessageDialog::warning(warning).button(MessageButton::destructive(stop_label(action))).button(MessageButton::cancel("Cancel")),
        );
        answer == MessageResult::Clicked(0)
    }

    fn run(&mut self, action: Pending, tx: &mut Tx) {
        self.skip_doc = None;
        match action {
            Pending::Close => {
                self.finish_record();
                sheet::stop_work(self);
                self.end_recovery();
                tx.close_window();
            }
            Pending::Quit => {
                self.finish_record();
                sheet::stop_work(self);
                self.end_recovery();
                plugins::stop_scans();
                tx.quit();
            }
            Pending::Open(path) => self.open(path),
            Pending::NewFile => self.new_file(),
            Pending::NewSession => multi::new_session(self),
            Pending::CloseFile => self.close_file(),
            Pending::CloseSession => multi::close_session(self),
            Pending::Update => self.restart_to_update(),
        }
    }

    pub fn can_close(&self) -> bool {
        let idle = !self.rec.is_recording() && !self.saving;
        idle && match self.mode {
            Mode::Waveform => self.doc.is_some() && self.opening.is_none(),
            Mode::Multitrack => self.multi.session().is_some() && !self.multi.busy(),
        }
    }

    pub fn close(&mut self, tx: &mut Tx) {
        if !self.can_close() {
            return;
        }
        let action = match self.mode {
            Mode::Waveform => Pending::CloseFile,
            Mode::Multitrack => Pending::CloseSession,
        };
        self.request(action, tx);
    }

    fn close_file(&mut self) {
        self.stop();
        self.close_dialog();
        if self.mode == Mode::Waveform {
            self.drop_player();
        }
        self.doc = None;
        self.selection = None;
        self.cursor = 0;
        self.spectral.marquee = None;
        self.markers.selected.take_if(|(mode, _)| *mode == Mode::Waveform);
        self.error = None;
        self.amplitude = 0;
        self.fit = true;
    }

    pub fn request_update(&mut self, tx: &mut Tx) {
        if update_allowed(self.saving, self.pending.as_ref()) && self.confirm_stop_work(&Pending::Update) {
            self.request(Pending::Update, tx);
        }
    }

    fn restart_to_update(&mut self) {
        sheet::stop_work(self);
        plugins::stop_scans();
        self.stop();
        let Some(update) = &self.update else {
            plugins::resume_scans();
            return;
        };
        let file = self.opening.as_deref().or(self.doc.as_ref().map(|d| d.path.as_path())).filter(|p| p.is_file());
        if let Some(r) = self.recovery.take() {
            r.close();
        }
        let_go(self.recovered_from.take());
        crate::crash::quit();
        if let Err(e) = update.restart(file) {
            self.error = Some(format!("The update could not start: {e}"));
            plugins::resume_scans();
            self.recovery = self.data_dir.as_deref().and_then(|dir| Recovery::claim(dir).ok());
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
            directory: doc.path.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf),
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
        let kept_markers = doc.markers_unread && path == doc.path && snapshot.markers.is_empty();
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let result = fm_studio_engine::save_wav(&snapshot, format, &path).map_err(|e| format!("{}: {e}", file_name(&path)));
            let markers = match &result {
                Ok(()) if !kept_markers => write_markers(&path, snapshot.rate, &snapshot.markers).map_err(|e| e.to_string()),
                _ => Ok(()),
            };
            if let Ok(mut saves) = shared.saves.lock() {
                *saves = Some(Saved { doc: id, snapshot, path, format, result, markers, kept_markers });
            }
            shared.wake();
        });
    }

    fn finish_save(&mut self, saved: Saved, tx: &mut Tx) {
        if let Some(action) = self.land_save(saved) {
            self.request(action, tx);
        }
    }

    fn land_save(&mut self, saved: Saved) -> Option<Pending> {
        self.saving = false;
        let pending = self.pending.take();
        if let Err(e) = saved.result {
            self.error = Some(e);
            return None;
        }
        let markers_saved = saved.markers.is_ok();
        if let Err(e) = saved.markers {
            self.error = Some(format!("The markers of {} could not be saved: {e}", file_name(&saved.path)));
        }
        let doc = self.doc.as_mut().filter(|d| d.id == saved.doc)?;
        doc.name = file_name(&saved.path);
        doc.path = saved.path;
        doc.format = Some(saved.format);
        if !markers_saved {
            return None;
        }
        doc.markers_unread &= saved.kept_markers;
        doc.document.mark_saved(&saved.snapshot);
        if let Some(r) = &mut self.recovery {
            r.soon();
        }
        match after_save(pending, doc.document.is_dirty()) {
            AfterSave::Run(action) | AfterSave::Ask(action) => Some(action),
            AfterSave::Nothing => None,
        }
    }

    fn span(&self) -> Span {
        self.selection.unwrap_or(Span::at(self.cursor))
    }

    fn edited(&self) -> Option<Session> {
        self.ready().map(|d| Session::clone(d.session()))
    }

    pub fn cut(&mut self) {
        if let Some(marquee) = spectral::active(self) {
            self.start_job("Cut", marquee.span, fx::cut_band(marquee.band), false);
            return;
        }
        let Some(sel) = self.selection.filter(|s| !s.is_empty()) else { return };
        let Some(mut next) = self.edited() else { return };
        self.clipboard = Some(next.cut(sel));
        self.commit(next, Span::at(sel.start));
    }

    pub fn copy(&mut self) {
        if let Some(marquee) = spectral::active(self) {
            self.start_job("Copy", marquee.span, fx::copy_band(marquee.band), false);
            return;
        }
        let Some(sel) = self.selection.filter(|s| !s.is_empty()) else { return };
        if let Some(doc) = self.ready() {
            self.clipboard = Some(doc.session().copy(sel));
        }
    }

    pub fn paste(&mut self) {
        if let (Some(doc), Some(clipboard)) = (self.ready(), &self.clipboard)
            && doc.is_blank()
            && (clipboard.rate, clipboard.channels) != (doc.rate(), doc.session().channels)
        {
            let (rate, channels) = (clipboard.rate, clipboard.channels);
            self.new_doc(rate, channels);
            self.fit = true;
        }
        let target = self.span();
        let (Some(doc), Some(clipboard)) = (self.ready(), &self.clipboard) else { return };
        if clipboard.rate != doc.rate() {
            let (clipboard, rate) = (clipboard.clone(), doc.rate());
            let work: Work = Box::new(move |session, span| {
                let clipboard = clipboard.resample(rate)?;
                let mut next = Session::clone(session);
                let pasted = next.paste(span, &clipboard).map_err(|e| io::Error::other(e.to_string()))?;
                Ok(Outcome::Edit(next, pasted))
            });
            self.start_job("Paste", target, work, false);
            return;
        }
        let mut next = Session::clone(doc.session());
        match next.paste(target, clipboard) {
            Ok(pasted) => self.commit(next, pasted),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn delete(&mut self) {
        if let Some(marquee) = spectral::active(self) {
            let band = marquee.band;
            self.start_job("Delete", marquee.span, fx::edit(move |s, span| spectral_delete(s, span, band)), false);
            return;
        }
        let Some(sel) = self.selection.filter(|s| !s.is_empty()) else { return };
        let Some(mut next) = self.edited() else { return };
        next.delete(sel);
        self.commit(next, Span::at(sel.start));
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

    pub fn commit_markers(&mut self, markers: Vec<Marker>) {
        let Some(mut next) = self.edited() else { return };
        next.markers = markers;
        let span = self.span();
        self.commit(next, span);
    }

    fn show(&mut self, span: Span) {
        let Some(doc) = &self.doc else { return };
        let session = doc.session().clone();
        let frames = session.frames();
        if self.mode == Mode::Waveform {
            if let Some(p) = &mut self.player {
                p.set_session(session);
            }
            if let Some(at) = self.playhead {
                self.playhead = Some(at.min(frames));
            }
        }
        let span = Span::between(span.start.min(frames), span.end.min(frames));
        self.selection = (!span.is_empty()).then_some(span);
        self.cursor = span.start;
        if self.fit && frames > 0 {
            self.viewport.fit(frames);
        } else {
            self.viewport.clamp(frames);
            self.viewport.reveal(self.cursor, frames);
        }
    }

    pub fn toggle_play(&mut self) {
        if self.rec.is_recording() {
            self.finish_record();
            return;
        }
        if self.playhead.is_some() {
            self.stop();
            return;
        }
        let (session, selection, cursor) = match self.mode {
            Mode::Waveform => match &self.doc {
                Some(doc) => (doc.session().clone(), self.selection, self.cursor),
                None => return,
            },
            Mode::Multitrack => match self.multi.session() {
                Some(session) => (session.clone(), self.multi.selection, self.multi.cursor),
                None => return,
            },
        };
        let frames = match self.mode {
            Mode::Waveform => session.frames(),
            Mode::Multitrack => session.frames().max(selection.map_or(0, |s| s.end)),
        };
        let Some(plan) = play_plan(frames, selection, cursor, self.looping) else { return };
        if let Some(span) = plan.span {
            match self.mode {
                Mode::Waveform => self.cursor = span.start,
                Mode::Multitrack => self.multi.cursor = span.start,
            }
        }
        self.ensure_player(session.rate);
        let Some(player) = &mut self.player else { return };
        player.set_session(session);
        match (self.mode, plan.span) {
            (_, None) => player.play_whole(plan.from, plan.looping),
            (Mode::Waveform, Some(span)) => player.play_span(plan.from, span, plan.looping),
            (Mode::Multitrack, Some(span)) => player.play_span_into_silence(plan.from, span, plan.looping),
        }
        self.playhead = Some(plan.from);
        self.sync_ticking();
    }

    fn is_playing(&self) -> bool {
        self.playhead.is_some() && !self.rec.is_recording()
    }

    pub fn new_file(&mut self) {
        if self.rec.is_recording() {
            return;
        }
        self.stop();
        let rate = self.rec.rate().unwrap_or(NEW_FILE_RATE);
        let channels = if self.rec.is_open() { self.rec.channels() } else { 2 };
        self.new_doc(rate, channels);
        self.set_mode(Mode::Waveform);
    }

    fn new_doc(&mut self, rate: u32, channels: usize) {
        self.close_dialog();
        let mut session = Session::empty(rate, channels);
        session.tracks.push(Track::new(UNTITLED));
        self.next_id += 1;
        let document = Document::new(session);
        self.spectral.marquee = None;
        self.doc = Some(Doc {
            id: self.next_id,
            name: UNTITLED.into(),
            path: PathBuf::from(UNTITLED),
            document,
            format: None,
            markers_unread: false,
        });
        self.markers.selected.take_if(|(mode, _)| *mode == Mode::Waveform);
        self.opening = None;
        self.error = None;
        self.selection = None;
        self.cursor = 0;
        self.amplitude = 0;
        self.viewport.start = 0.0;
        self.viewport.frames_per_point = f64::from(rate) * EMPTY_SECONDS / f64::from(self.viewport.width.max(1.0));
        self.fit = false;
    }

    pub fn toggle_record(&mut self, tx: &mut Tx) {
        self.record();
        self.sync_title(tx);
    }

    pub fn record(&mut self) {
        if self.rec.is_recording() {
            self.finish_record();
        } else if self.can_record() {
            self.error = None;
            if let Err(e) = match self.mode {
                Mode::Waveform => self.record_wave(),
                Mode::Multitrack => self.record_multi(),
            } {
                self.error = Some(e);
            }
        }
        self.sync_ticking();
    }

    pub fn can_record(&self) -> bool {
        let opening = self.opening.is_some() || self.multi.busy();
        let target = self.mode == Mode::Waveform || self.multi.session().is_some();
        target && !opening && !self.fx.busy() && self.dialog.is_none()
    }

    fn record_wave(&mut self) -> Result<(), String> {
        let fresh = self.doc.as_ref().is_none_or(Doc::is_blank);
        let rate = if fresh { None } else { self.doc.as_ref().map(Doc::rate) };
        self.open_input(rate)?;
        if fresh {
            self.new_doc(self.rec.rate().unwrap_or(NEW_FILE_RATE), self.rec.channels());
        }
        self.stop();
        let backup = self.backup();
        let Some(doc) = &self.doc else { return Ok(()) };
        let selection = self.selection.filter(|s| !s.is_empty() && s.start < doc.frames());
        let at = selection.map_or(self.cursor, |s| s.start).min(doc.frames());
        let limit = selection.map(|s| s.end.min(doc.frames()) - s.start);
        self.rec.start(Target::Wave { doc: doc.id, at, limit }, backup)?;
        self.note_take(TakeTarget::Waveform, at, Vec::new(), limit);
        self.playhead = Some(at);
        Ok(())
    }

    fn record_multi(&mut self) -> Result<(), String> {
        let Some(session) = self.multi.session().cloned() else { return Ok(()) };
        let armed = self.multi.armed();
        if armed.is_empty() {
            return Err("Arm a track to record".into());
        }
        self.open_input(multi::has_audio(&session).then_some(session.rate))?;
        self.stop();
        self.multi.cancel_gesture();
        let at = self.multi.selection.map_or(self.multi.cursor, |s| s.start);
        self.ensure_player(session.rate);
        if let Some(player) = &mut self.player {
            player.set_session(session);
            player.play(at);
        }
        let backup = self.backup();
        if let Err(e) = self.rec.start(Target::Multi { at, tracks: armed.clone() }, backup) {
            self.stop();
            return Err(e);
        }
        self.note_take(TakeTarget::Multitrack, at, armed, None);
        self.playhead = Some(at);
        Ok(())
    }

    pub fn finish_record(&mut self) {
        if !self.rec.is_recording() {
            return;
        }
        let stopped = self.rec.stop();
        if let Some(p) = &mut self.player {
            p.stop();
        }
        self.playhead = None;
        let take = stopped.take.unwrap_or_else(|e| {
            self.error = Some(e);
            None
        });
        match (stopped.target, &take) {
            (Some(Target::Wave { doc, at, limit }), Some(take)) => self.place_take(doc, take.clone(), at, limit),
            (Some(Target::Multi { at, tracks }), Some(take)) => multi::add_recording(self, take.clone(), at, &tracks),
            _ => {}
        }
        if let Some(r) = &mut self.recovery {
            match &take {
                Some(take) => r.adopt_take(take),
                None => r.end_take(),
            }
        }
        if let Some(problem) = stopped.problem {
            self.error = Some(problem);
        }
        if let Some(doc) = &self.doc
            && let Some(p) = &mut self.player
            && self.mode == Mode::Waveform
            && p.rate == doc.rate()
        {
            p.set_session(doc.session().clone());
        }
        self.sync_ticking();
    }

    fn place_take(&mut self, id: u64, take: Arc<Peaks>, at: u64, limit: Option<u64>) {
        let Some(doc) = self.doc.as_ref().filter(|d| d.id == id) else { return };
        let mut next = Session::clone(doc.session());
        match place_wave_take(&mut next, take, at, limit) {
            Ok(span) => self.commit(next, span),
            Err(e) => self.error = Some(e),
        }
    }

    fn open_input(&mut self, rate: Option<u32>) -> Result<(), String> {
        match (self.rec.open(self.audio, rate), self.audio) {
            (Err(e), AudioMode::Device(host)) if host != AudioHost::System => {
                self.fall_back(format!("{} could not start: {e}", host.name()));
                self.rec.open(self.audio, rate)
            }
            (opened, _) => opened,
        }
    }

    pub fn meter_input(&mut self) {
        if self.rec.is_recording() {
            return;
        }
        if self.rec.is_open() {
            self.rec.close();
        } else if let Err(e) = self.open_input(None) {
            self.error = Some(e);
        }
        self.sync_ticking();
    }

    pub fn can_apply_effect(&self) -> bool {
        self.ready().is_some_and(|d| d.frames() > 0)
    }

    pub fn effect_span(&self) -> Span {
        let frames = self.frames();
        self.selection.filter(|s| !s.is_empty()).unwrap_or(Span::between(0, frames))
    }

    pub fn run_effect(&mut self, kind: Kind) {
        if !self.can_apply_effect() {
            return;
        }
        if kind.has_settings() {
            self.open_effect(kind);
            return;
        }
        if kind == Kind::Silence {
            self.repeat = Some(Repeat::Silence);
        }
        if kind == Kind::Silence && spectral::active(self).is_some() {
            self.delete();
            return;
        }
        if kind == Kind::Silence {
            let span = self.effect_span();
            let Some(mut next) = self.edited() else { return };
            next.silence(span);
            self.commit(next, span);
            return;
        }
        if kind != Kind::CapturePrint {
            self.repeat = Some(Repeat::Effect(Values::of(kind)));
        }
        if let Some(work) = crate::dialog::instant_work(kind) {
            self.start_effect(kind.name(), work);
        }
    }

    pub fn can_repeat(&self) -> bool {
        self.mode == Mode::Waveform && !self.rec.is_recording() && self.repeat.is_some() && self.can_apply_effect()
    }

    pub fn repeat_last(&mut self) {
        if !self.can_repeat() {
            return;
        }
        match self.repeat.clone() {
            Some(Repeat::Effect(values)) => self.apply_values(values),
            Some(Repeat::Favorite(name, chain)) => crate::favorites::apply_chain(self, name, chain),
            Some(Repeat::Silence) => self.run_effect(Kind::Silence),
            Some(Repeat::Heal) => self.auto_heal(),
            None => {}
        }
    }

    fn apply_values(&mut self, values: Values) {
        let print = self.noise_print.clone().filter(|_| values.kind == Kind::NoiseReduction);
        let problem = match (&print, values.kind) {
            (None, Kind::NoiseReduction) => Some(crate::favorites::NEEDS_PRINT.to_string()),
            (Some(p), _) => self.print_mismatch(p),
            (None, _) => None,
        };
        if let Some(e) = problem {
            self.error = Some(e);
            return;
        }
        if let Some(work) = crate::dialog::work(&values, print, self.band()) {
            self.repeat = Some(Repeat::Effect(values.clone()));
            self.start_effect(values.kind.name(), work);
        }
    }

    pub fn start_effect(&mut self, name: &str, work: Work) {
        let work = self.boxed(work);
        self.start_job(name, self.effect_span(), work, false);
    }

    pub fn band(&self) -> Band {
        spectral::active(self).map_or(Band::FULL, |m| m.band)
    }

    fn boxed(&self, work: Work) -> Work {
        match spectral::active(self) {
            Some(marquee) => fx::within(work, marquee.band),
            None => work,
        }
    }

    pub fn can_heal(&self) -> bool {
        self.can_apply_effect() && self.selection.is_some_and(|s| !s.is_empty())
    }

    pub fn auto_heal(&mut self) {
        if !self.can_heal() {
            return;
        }
        let band = self.band();
        self.repeat = Some(Repeat::Heal);
        self.start_job("Auto Heal", self.effect_span(), fx::edit(move |s, span| spectral_heal(s, span, band)), false);
    }

    fn open_effect(&mut self, kind: Kind) {
        let mut dialog = Dialog::new(kind);
        if let Some(doc) = &self.doc {
            dialog.set_rate(doc.rate());
        }
        if kind == Kind::NoiseReduction {
            let Some(print) = &self.noise_print else {
                self.error = Some("Capture a noise print first (Shift+P)".into());
                return;
            };
            if let Some(e) = self.print_mismatch(print) {
                self.error = Some(e);
                return;
            }
            dialog.note = self.noise_from.clone();
        }
        self.stop();
        self.error = None;
        self.dialog = Some(dialog);
    }

    pub fn print_mismatch(&self, print: &NoisePrint) -> Option<String> {
        let rate = self.doc.as_ref().map_or(0, Doc::rate);
        (print.rate() != rate).then(|| format!("The noise print is {} Hz and this file is {rate} Hz", print.rate()))
    }

    pub fn start_job(&mut self, name: &str, span: Span, work: Work, preview: bool) {
        let Some((id, base)) = self.ready().map(|d| (d.id, d.session().clone())) else { return };
        let job = Job { generation: self.fx.next(), doc: id, base, span, name: name.to_string(), work };
        if preview {
            self.fx.rendering_preview = true;
        } else {
            self.fx.running = Some(name.to_string());
            self.error = None;
        }
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let done = job.run();
            if let Ok(mut slot) = shared.fx.lock() {
                slot.push(done);
            }
            shared.wake();
        });
    }

    fn finish_fx(&mut self, done: Done) {
        if done.generation != self.fx.generation {
            return;
        }
        self.fx.running = None;
        self.fx.rendering_preview = false;
        let current = self.doc.as_ref().filter(|d| d.id == done.doc && Arc::ptr_eq(d.session(), &done.base));
        match done.result {
            Err(e) => self.error = Some(e),
            Ok(_) if current.is_none() => {}
            Ok(Outcome::Edit(next, span)) => self.commit(next, span),
            Ok(Outcome::Copy(clipboard)) => self.clipboard = Some(clipboard),
            Ok(Outcome::Cut(next, span, clipboard)) => {
                self.clipboard = Some(clipboard);
                self.commit(next, span);
            }
            Ok(Outcome::Print(print)) => {
                let name = current.map_or(String::new(), |d| d.name.clone());
                let rate = done.base.rate;
                self.noise_from = Some(format!("{name} {}–{}", timecode(done.span.start, rate), timecode(done.span.end, rate)));
                self.noise_print = Some(Arc::new(print));
            }
            Ok(Outcome::Preview(session)) if self.dialog.is_some() => self.play_preview(session),
            Ok(Outcome::Preview(_)) => {}
        }
    }

    pub fn capture_noise_print(&mut self) {
        self.run_effect(Kind::CapturePrint);
    }

    fn play_preview(&mut self, session: Session) {
        self.ensure_player(session.rate);
        let Some(player) = &mut self.player else { return };
        player.set_session(Arc::new(session));
        player.play(0);
        self.fx.previewing = true;
        self.sync_ticking();
    }

    fn end_preview(&mut self) {
        self.fx.previewing = false;
        if let Some(player) = &mut self.player {
            player.stop();
            if let Some(doc) = &self.doc {
                player.set_session(doc.session().clone());
            }
        }
        self.sync_ticking();
    }

    pub fn toggle_preview(&mut self) {
        if self.fx.previewing || self.fx.rendering_preview {
            self.fx.next();
            self.fx.rendering_preview = false;
            self.end_preview();
            return;
        }
        let rate = self.doc.as_ref().map_or(1, Doc::rate);
        let print = self.noise_print.clone();
        let band = self.band();
        let Some(work) = self.dialog.as_mut().and_then(|d| {
            d.params.iter_mut().for_each(crate::dialog::Param::commit_text);
            d.preview_work(print, rate, band)
        }) else {
            return;
        };
        let work = self.boxed(work);
        self.start_job("Preview", self.effect_span(), work, true);
    }

    pub fn apply_dialog(&mut self) {
        let print = self.noise_print.clone();
        let Some(mut dialog) = self.dialog.take() else { return };
        dialog.params.iter_mut().for_each(crate::dialog::Param::commit_text);
        self.close_preview();
        let mismatch = print.as_deref().filter(|_| dialog.kind == Kind::NoiseReduction).and_then(|p| self.print_mismatch(p));
        if let Some(e) = mismatch {
            self.error = Some(e);
            return;
        }
        if let Some(work) = dialog.apply_work(print, self.band()) {
            self.repeat = Some(Repeat::Effect(dialog.values()));
            self.start_effect(dialog.kind.name(), work);
        }
    }

    pub fn close_dialog(&mut self) {
        if self.dialog.as_ref().is_some_and(|d| matches!(d.configure, Some(Configure::Insert { .. } | Configure::Slot { .. }))) {
            multi::rack_dialog_cancelled(self);
        }
        self.dialog = None;
        self.close_preview();
    }

    fn close_preview(&mut self) {
        if self.fx.rendering_preview {
            self.fx.next();
            self.fx.rendering_preview = false;
        }
        if self.fx.previewing {
            self.end_preview();
        }
    }

    pub fn fade_handle(&mut self, edge: Edge, x: f32, dy: f32) {
        let frames = self.frames();
        let frame = self.frame_at(x);
        self.fade_drag = Some(handles::drag(edge, frames, frame, dy));
    }

    pub fn release_fade_handle(&mut self, commit: bool) {
        let Some(drag) = self.fade_drag.take() else { return };
        if !commit || drag.len < 2 || !self.can_apply_effect() {
            return;
        }
        let span = drag.span(self.frames());
        let shape = drag.shape;
        let work = match drag.edge {
            Edge::In => fx::edit(move |s, span| apply(s, span, &mut FadeIn::new(shape))),
            Edge::Out => fx::edit(move |s, span| apply(s, span, &mut FadeOut::new(shape))),
        };
        let name = match drag.edge {
            Edge::In => Kind::FadeIn.name(),
            Edge::Out => Kind::FadeOut.name(),
        };
        self.start_job(name, span, work, false);
    }

    pub fn stop(&mut self) {
        if let Some(p) = &mut self.player {
            p.stop();
        }
        self.finish_playback();
    }

    fn finish_playback(&mut self) {
        self.playhead = None;
        self.play_cover.iter().for_each(|m| {
            m.set(1.0);
        });
        self.sync_ticking();
    }

    pub fn press_at(&mut self, x: f32, clicks: u32, shift: bool) {
        let frame = self.frame_at(x);
        self.drag_anchor = None;
        self.spectral.marquee = None;
        match clicks {
            0 | 1 if shift => {
                let anchor = match self.selection.filter(|s| !s.is_empty()) {
                    Some(s) if frame.abs_diff(s.start) < frame.abs_diff(s.end) => s.end,
                    Some(s) => s.start,
                    None => self.cursor,
                };
                self.drag_anchor = Some(anchor);
                self.select_between(anchor, frame);
            }
            0 | 1 => {
                self.drag_anchor = Some(frame);
                self.cursor = frame;
                self.selection = None;
            }
            2 => {
                let frames = self.frames();
                let start = (self.viewport.start.max(0.0).round() as u64).min(frames);
                let end = ((self.viewport.start + self.viewport.visible()).round() as u64).min(frames);
                self.select_between(start, end);
            }
            _ => self.select_all(),
        }
    }

    pub fn grab_edge(&mut self, side: Side) {
        let Some(s) = self.selection.filter(|s| !s.is_empty()) else { return };
        self.drag_anchor = Some(match side {
            Side::Start => s.end,
            Side::End => s.start,
        });
    }

    pub fn release_drag(&mut self) {
        self.drag_anchor = None;
    }

    pub fn scrub(&mut self, x: f32, phase: Phase) {
        if self.mode != Mode::Waveform || self.doc.is_none() || self.rec.is_recording() {
            return;
        }
        if phase == Phase::Down {
            self.resume_scrub = Some(self.playhead.is_some());
            self.stop();
        }
        self.move_cursor(self.frame_at(x));
        if phase == Phase::Up && self.resume_scrub.take() == Some(true) {
            self.toggle_play();
        }
    }

    pub fn nudge(&mut self, right: bool) {
        let (viewport, cursor) = match self.mode {
            Mode::Waveform => (&self.viewport, self.cursor),
            Mode::Multitrack => (&self.multi.viewport, self.multi.cursor),
        };
        let step = ((viewport.visible() / 20.0).round() as u64).max(1);
        let to = if right { cursor.saturating_add(step) } else { cursor.saturating_sub(step) };
        match self.mode {
            Mode::Waveform => self.move_cursor(to),
            Mode::Multitrack => self.multi.move_cursor(to),
        }
    }

    pub fn zoom_amplitude(&mut self, zoom: VerticalZoom) {
        self.amplitude = match zoom {
            VerticalZoom::In => (self.amplitude + 1).min(wave::MAX_ZOOM),
            VerticalZoom::Out => self.amplitude.saturating_sub(1),
            VerticalZoom::Fit => 0,
        };
    }

    pub fn escape(&mut self) {
        if self.is_playing() {
            self.stop();
            return;
        }
        self.deselect_all();
    }

    pub fn deselect_all(&mut self) {
        match self.mode {
            Mode::Waveform => {
                self.selection = None;
                self.spectral.marquee = None;
            }
            Mode::Multitrack => self.multi.clear_selection(),
        }
    }

    pub fn fit(&mut self) {
        match self.mode {
            Mode::Waveform => self.fit_view(),
            Mode::Multitrack => self.multi.fit(),
        }
    }

    pub fn toggle_loop(&mut self) {
        self.looping = !self.looping;
        if self.is_playing()
            && let Some(p) = &mut self.player
        {
            p.set_looping(self.looping);
        }
    }

    pub fn go_to_start(&mut self) {
        if self.rec.is_recording() {
            return;
        }
        let playing = self.is_playing();
        self.move_cursor(0);
        if playing {
            self.stop();
            self.toggle_play();
        }
    }

    pub fn can_crop(&self) -> bool {
        self.can_edit_selection()
    }

    pub fn crop(&mut self) {
        let Some(sel) = self.selection.filter(|s| !s.is_empty()) else { return };
        let Some(mut next) = self.edited() else { return };
        let frames = next.frames();
        next.delete(Span::between(sel.end, frames));
        next.delete(Span::between(0, sel.start));
        self.commit(next, Span::at(0));
        self.fit_view();
    }

    pub fn fit_view(&mut self) {
        let frames = self.frames();
        self.viewport.fit(frames);
        self.fit = true;
    }

    pub fn center_on(&mut self, frame: f64) {
        let frames = self.frames();
        self.viewport.start = frame - self.viewport.visible() / 2.0;
        self.viewport.clamp(frames);
        self.fit = false;
    }

    pub fn set_view_width(&mut self, width: f32) {
        let first = self.viewport.width <= 1.0;
        self.viewport.width = width;
        if first || (self.fit && self.frames() > 0) {
            self.fit_view();
        } else {
            let frames = self.frames();
            self.viewport.clamp(frames);
        }
    }

    pub fn zoom_at(&mut self, x: f32, factor: f64) {
        let frames = self.frames();
        self.viewport.zoom_at(x, factor, frames);
        self.fit = false;
    }

    pub fn scroll_by(&mut self, points: f32) {
        let frames = self.frames();
        self.viewport.scroll_by(points, frames);
        self.fit = false;
    }

    pub fn drag_to(&mut self, x: f32) {
        let Some(anchor) = self.drag_anchor else { return };
        let width = self.viewport.width;
        let past = if x < 0.0 { x.max(-AUTO_SCROLL) } else { (x - width).clamp(0.0, AUTO_SCROLL) };
        if past != 0.0 {
            let (before, frames) = (self.viewport.start, self.frames());
            self.viewport.scroll_by(past, frames);
            self.fit &= self.viewport.start == before;
        }
        let frame = self.frame_at(x.clamp(0.0, width));
        let before = self.selection;
        self.select_between(anchor, frame);
        if let (Some(marquee), Some(now)) = (&mut self.spectral.marquee, self.selection)
            && Some(marquee.span) == before
        {
            marquee.span = now;
        }
    }

    fn select_between(&mut self, anchor: u64, frame: u64) {
        self.selection = (frame != anchor).then(|| Selection::between(anchor, frame));
        if let Some(s) = self.selection {
            self.cursor = s.start;
        }
    }

    pub fn select_all(&mut self) {
        self.spectral.marquee = None;
        let frames = self.frames();
        self.selection = (frames > 0).then(|| Selection::between(0, frames));
    }

    pub fn zoom(&mut self, factor: f64) {
        let x = self.viewport.x_of(self.playhead.unwrap_or(self.cursor) as f64);
        let x = x.clamp(0.0, self.viewport.width);
        self.zoom_at(x, factor);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub from: u64,
    pub span: Option<Span>,
    pub looping: bool,
}

pub fn play_plan(frames: u64, selection: Option<Selection>, cursor: u64, looping: bool) -> Option<Plan> {
    if frames == 0 {
        return None;
    }
    let selection = selection.map(|s| Span::between(s.start.min(frames), s.end.min(frames))).filter(|s| !s.is_empty());
    Some(match selection {
        Some(span) => Plan { from: span.start, span: Some(span), looping },
        None => Plan { from: if cursor >= frames { 0 } else { cursor }, span: None, looping },
    })
}

pub fn reached_limit(recorded: u64, input_rate: u32, doc_rate: u32, limit: u64) -> bool {
    multi::rescale(recorded, input_rate, doc_rate) >= limit
}

pub fn place_wave_take(session: &mut Session, take: Arc<Peaks>, at: u64, limit: Option<u64>) -> Result<Span, String> {
    let take = fm_studio_engine::resample(&take, session.rate).map_err(|e| format!("The take could not be placed: {e}"))?;
    let mut clip = Clip::whole(take, at);
    clip.len = limit.map_or(clip.len, |limit| clip.len.min(limit));
    let len = clip.len;
    session.overwrite(0, clip);
    Ok(Span::between(at, at + len))
}

fn let_go(recovered: Option<(PathBuf, Option<Vec<PathBuf>>)>) {
    match recovered {
        Some((dir, None)) => recovery::discard(&dir),
        Some((dir, Some(read))) => recovery::forget(&dir, &read),
        None => {}
    }
}

fn ask_recover(dir: &Path, count: Option<String>) -> Offer {
    match message::show(&recovery_dialog(&recovery::names(dir), count)) {
        MessageResult::Clicked(0) => Offer::Recover,
        MessageResult::Clicked(1) => Offer::Discard,
        _ => Offer::Later,
    }
}

pub fn recovery_dialog(names: &[String], count: Option<String>) -> MessageDialog {
    let dialog = MessageDialog::warning(recovery_question(names))
        .button(MessageButton::default_action("Recover"))
        .button(MessageButton::destructive("Discard"));
    match count {
        Some(count) => dialog.detail(count),
        None => dialog,
    }
}

fn elsewhere(meta: &TakeMeta) -> String {
    let name = meta.document.as_deref().map(file_name).unwrap_or_default();
    format!("the take recorded into {name} is offered again on the next launch")
}

pub fn recovery_count(place: usize, total: usize) -> Option<String> {
    (total > 1).then(|| format!("Recovered work {place} of {total}"))
}

pub fn recovery_question(names: &[String]) -> String {
    let work = match names {
        [] => "your changes".to_string(),
        [one] => format!("your changes to {one}"),
        [rest @ .., last] => format!("your changes to {} and {last}", rest.join(", ")),
    };
    format!("FM Studio closed before {work} were saved. Recover them?")
}

fn ask(name: &str) -> Answer {
    let answer = message::show(
        &MessageDialog::warning(format!("Save changes to {name}?"))
            .button(MessageButton::default_action("Save"))
            .button(MessageButton::destructive("Don't Save"))
            .button(MessageButton::cancel("Cancel")),
    );
    match answer {
        MessageResult::Clicked(0) => Answer::Save,
        MessageResult::Clicked(1) => Answer::Discard,
        _ => Answer::Cancel,
    }
}

pub fn is_session(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fmsession") || e.eq_ignore_ascii_case("sesx"))
}

pub fn concerns(action: &Pending) -> (bool, bool) {
    match action {
        Pending::Close | Pending::Quit | Pending::Update => (true, true),
        Pending::Open(path) if is_session(path) => (false, true),
        Pending::NewSession | Pending::CloseSession => (false, true),
        Pending::Open(_) | Pending::NewFile | Pending::CloseFile => (true, false),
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

pub fn stop_label(action: &Pending) -> &'static str {
    match action {
        Pending::Update => "Stop and Restart",
        _ => "Stop and Quit",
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
