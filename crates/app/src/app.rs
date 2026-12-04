use crate::editor::{Selection, Viewport, timecode};
use rune::{Live, LiveText, Waker};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use takes_engine::{Peaks, Player, Session};

pub struct Doc {
    pub name: String,
    pub peaks: Arc<Peaks>,
    pub session: Arc<Session>,
}

impl Doc {
    pub fn frames(&self) -> u64 {
        self.session.frames()
    }

    pub fn rate(&self) -> u32 {
        self.session.rate
    }
}

type Loaded = Result<(String, Arc<Peaks>), String>;

#[derive(Default)]
pub struct Shared {
    pub waker: OnceLock<Waker>,
    pub inbox: Mutex<Option<Loaded>>,
    pub ticking: AtomicBool,
}

pub struct State {
    pub doc: Option<Doc>,
    pub viewport: Viewport,
    pub selection: Option<Selection>,
    pub cursor: u64,
    pub playhead: Option<u64>,
    pub player: Option<Player>,
    pub opening: Option<String>,
    pub error: Option<String>,
    pub drag_anchor: Option<u64>,
    pub shared: Arc<Shared>,
    pub live_marker: Live<[f32; 2]>,
    pub live_time: LiveText,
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
            shared: Arc::new(Shared::default()),
            live_marker: Live::new([0.0, 0.0]),
            live_time: LiveText::new(timecode(0, 1)),
        }
    }

    pub fn frames(&self) -> u64 {
        self.doc.as_ref().map_or(0, Doc::frames)
    }

    pub fn open(&mut self, path: PathBuf) {
        self.stop();
        self.opening = Some(file_name(&path));
        self.error = None;
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let loaded = takes_engine::load(&path)
                .map(|data| (file_name(&path), Arc::new(Peaks::build(Arc::new(data)))))
                .map_err(|e| format!("{}: {e}", file_name(&path)));
            if let Ok(mut inbox) = shared.inbox.lock() {
                *inbox = Some(loaded);
            }
            if let Some(wake) = shared.waker.get() {
                wake();
            }
        });
    }

    pub fn poll(&mut self) -> bool {
        let loaded = self.shared.inbox.lock().ok().and_then(|mut i| i.take());
        let mut changed = loaded.is_some();
        if let Some(loaded) = loaded {
            self.opening = None;
            match loaded {
                Ok((name, peaks)) => self.set_doc(name, peaks),
                Err(e) => self.error = Some(e),
            }
        }
        if let (Some(player), Some(_)) = (&self.player, self.playhead) {
            let frames = self.frames();
            if player.is_playing() {
                let at = player.position().min(frames);
                self.playhead = Some(at);
                let before = self.viewport.start;
                self.viewport.reveal(at, frames);
                changed |= self.viewport.start != before;
            } else {
                self.finish_playback();
                changed = true;
            }
        }
        self.sync_live();
        changed
    }

    pub fn marker(&self) -> u64 {
        self.playhead.unwrap_or(self.cursor)
    }

    pub fn sync_live(&self) {
        let x = self.viewport.x_of(self.marker() as f64);
        self.live_marker.set([if (0.0..=self.viewport.width).contains(&x) { x } else { -10.0 }, 0.0]);
        let rate = self.doc.as_ref().map_or(1, Doc::rate);
        self.live_time.set(timecode(self.marker(), rate));
    }

    fn set_doc(&mut self, name: String, peaks: Arc<Peaks>) {
        let session = Arc::new(Session::single(peaks.clone(), name.clone()));
        let rate = session.rate;
        if self.player.as_ref().is_none_or(|p| p.rate != rate) {
            self.player = None;
            match Player::open(rate) {
                Ok(p) => self.player = Some(p),
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        if let Some(p) = &mut self.player {
            p.set_session(session.clone());
        }
        self.doc = Some(Doc { name, peaks, session });
        self.selection = None;
        self.cursor = 0;
        self.viewport.fit(self.frames());
    }

    pub fn toggle_play(&mut self) {
        if self.playhead.is_some() {
            self.stop();
            return;
        }
        let from = self.selection.map_or(self.cursor, |s| s.start);
        let from = if from >= self.frames() { 0 } else { from };
        let Some(player) = &mut self.player else { return };
        player.play(from);
        self.playhead = Some(from);
        self.shared.ticking.store(true, Ordering::Relaxed);
    }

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
