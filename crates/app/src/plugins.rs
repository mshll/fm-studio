use crate::app::{Mode, Shared, State};
use crate::message;
use crate::multi;
use crate::plugin_window;
use crate::settings::{DATA_DIR_ENV, write_atomic};
use fm_studio_engine::{
    Player, PluginControl, PluginError, PluginEvent, PluginInfo, PluginSlot, PluginState, Precheck, RackTarget, Session, find_bundles,
    precheck, scan_bundle,
};
use rune::{MessageDialog, MessageResult, PopupItem};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt::Display;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, UNIX_EPOCH};

pub const SCAN_FLAG: &str = "--scan-plugin";
pub const ITEM: &str = "plugin:";
const SCANNING_ITEM: &str = "plugin-scanning";
const SCANNING: &str = "Scanning plugins…";
const CACHE: &str = "plugins.json";
const CACHE_VERSION: u32 = 1;
const MARKER: &str = "plugin-loading.txt";
pub const RUNNING_MARKER: &str = "plugin-running.txt";
const ANSWER: &str = "fm-studio-scan-answer";
const SCAN_TIMEOUT: Duration = Duration::from_secs(60);
const SCAN_JOBS: usize = 4;
const SCAN_FAILED: i32 = 1;
const MTIME_DEPTH: usize = 3;
const TOOLING: &[&str] = &["--scene", "--script", "--playground", "--window-script"];
const CRASHED: &str = "it crashed while loading";
const TIMED_OUT: &str = "it did not finish loading within 60 seconds";
const UNREADABLE: &str = "it gave an answer FM Studio could not read";
const NO_EFFECTS: &str = "it has no effects FM Studio can use";
const STOPPED: &str = "FM Studio closed while it was loading";

static CHILDREN: Mutex<Children> = Mutex::new(Children { stopped: false, running: Vec::new() });

pub type Scanner = Arc<dyn Fn(&Path) -> Result<Vec<PluginInfo>, String> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub modified: u64,
    #[serde(default)]
    pub plugins: Vec<PluginInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    version: u32,
    bundles: Vec<Entry>,
    blocked: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Live,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Reuse(Entry),
    Hide,
    Failed(String),
    Scan,
}

enum Arrival {
    Listed { run: u64, known: Vec<Entry> },
    Scanned { run: u64, entry: Entry },
    Done { run: u64 },
}

struct Job {
    bundle: PathBuf,
    modified: u64,
    before: Option<Entry>,
}

#[derive(Clone)]
struct Mail {
    inbox: Arc<Mutex<Vec<Arrival>>>,
    shared: Arc<Shared>,
}

impl Mail {
    fn send(&self, arrival: Arrival) {
        lock(&self.inbox).push(arrival);
        self.shared.wake();
    }
}

struct Children {
    stopped: bool,
    running: Vec<Arc<Mutex<Child>>>,
}

struct Loaded {
    slot: u64,
    latency: u64,
    state: Option<PluginState>,
}

pub struct Plugins {
    entries: Vec<Entry>,
    blocked: Vec<PathBuf>,
    dir: Option<PathBuf>,
    scanner: Scanner,
    run: Arc<AtomicU64>,
    scanning: bool,
    statuses: Vec<(u64, PathBuf, Status)>,
    pub notice: Option<String>,
    inbox: Arc<Mutex<Vec<Arrival>>>,
    jobs: Vec<JoinHandle<()>>,
}

impl Plugins {
    pub fn new(scanner: Scanner) -> Plugins {
        Plugins {
            entries: Vec::new(),
            blocked: Vec::new(),
            dir: None,
            scanner,
            run: Arc::new(AtomicU64::new(0)),
            scanning: false,
            statuses: Vec::new(),
            notice: None,
            inbox: Arc::new(Mutex::new(Vec::new())),
            jobs: Vec::new(),
        }
    }

    pub fn load(&mut self, dir: &Path) {
        self.dir = Some(dir.to_path_buf());
        let path = dir.join(CACHE);
        let stored = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Stored>(&bytes).unwrap_or_else(|e| {
                log::warn!("plugins: {} is damaged ({e}); scanning again", path.display());
                Stored::default()
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Stored::default(),
            Err(e) => {
                log::warn!("plugins: {}: {e}", path.display());
                Stored::default()
            }
        };
        if stored.version == CACHE_VERSION {
            self.entries = stored.bundles;
        } else if !stored.bundles.is_empty() {
            log::info!("plugins: {} is from an older FM Studio; scanning again", path.display());
        }
        self.blocked = stored.blocked;
        let crashed: Vec<(PathBuf, &str)> = [(MARKER, "loading"), (RUNNING_MARKER, "it ran")]
            .into_iter()
            .filter_map(|(file, when)| Some((left_by_crash(&dir.join(file))?, when)))
            .collect();
        for (bundle, when) in &crashed {
            self.notice = Some(format!(
                "{} closed FM Studio while {when}, so it is turned off. Click it in the rack to try again.",
                self.name(bundle)
            ));
            if !self.blocked.contains(bundle) {
                self.blocked.push(bundle.clone());
            }
        }
        if !crashed.is_empty() {
            self.save();
        }
        fm_studio_engine::set_blocked_plugins(self.blocked.clone());
    }

    fn save(&self) {
        let Some(dir) = &self.dir else { return };
        let stored = Stored { version: CACHE_VERSION, bundles: self.entries.clone(), blocked: self.blocked.clone() };
        let written = serde_json::to_vec_pretty(&stored)
            .map_err(io::Error::other)
            .and_then(|json| std::fs::create_dir_all(dir).and_then(|()| write_atomic(&dir.join(CACHE), &json)));
        if let Err(e) = written {
            log::warn!("plugins: the plugin list could not be saved: {e}");
        }
    }

    pub fn entry(&self, bundle: &Path) -> Option<&Entry> {
        self.entries.iter().find(|e| e.path == bundle)
    }

    pub fn remember(&mut self, entry: Entry) {
        self.entries.retain(|e| e.path != entry.path);
        self.entries.push(entry);
    }

    fn name(&self, bundle: &Path) -> String {
        self.entry(bundle).and_then(|e| e.plugins.first()).map_or_else(|| stem(bundle), |p| p.name.clone())
    }

    pub fn scanning(&self) -> bool {
        self.scanning
    }

    pub fn show_scanning(&mut self) {
        self.scanning = true;
    }

    pub fn failures(&self) -> Vec<(String, String)> {
        let mut list: Vec<(String, String)> =
            self.entries.iter().filter_map(|e| e.failed.as_ref().map(|why| (self.name(&e.path), why.clone()))).collect();
        list.sort_by_key(|(name, _)| name.to_lowercase());
        list
    }

    pub fn marker(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(MARKER))
    }

    pub fn status(&self, slot: u64, bundle: &Path) -> Option<&Status> {
        self.statuses.iter().find(|(id, path, _)| *id == slot && path == bundle).map(|(_, _, s)| s)
    }

    pub fn mark(&mut self, slot: u64, bundle: &Path, status: Status) {
        self.statuses.retain(|(id, _, _)| *id != slot);
        self.statuses.push((slot, bundle.to_path_buf(), status));
    }

    fn take_arrivals(&self) -> Vec<Arrival> {
        std::mem::take(&mut *lock(&self.inbox))
    }

    fn absorb(&mut self, arrivals: Vec<Arrival>) -> bool {
        let current = self.run.load(Ordering::Relaxed);
        let mut changed = false;
        for arrival in arrivals {
            match arrival {
                Arrival::Listed { run, known } if run == current => {
                    known.iter().for_each(warn_failed);
                    self.entries = known;
                    changed = true;
                }
                Arrival::Scanned { run, entry } if run == current => {
                    warn_failed(&entry);
                    self.remember(entry);
                    changed = true;
                }
                Arrival::Done { run } if run == current => self.scanning = false,
                Arrival::Listed { .. } | Arrival::Scanned { .. } | Arrival::Done { .. } => {}
            }
        }
        changed
    }
}

pub fn failed(error: &impl Display) -> Status {
    Status::Failed(format!("Could not load: {error}. Click to try again."))
}

pub fn isolated() -> bool {
    let tooling = rune::is_headless() || (cfg!(any(debug_assertions, feature = "tooling")) && tooled(std::env::args_os()));
    isolates(tooling, std::env::var_os(DATA_DIR_ENV))
}

pub fn isolates(tooling: bool, data_dir: Option<OsString>) -> bool {
    tooling && data_dir.is_none_or(|d| d.is_empty())
}

pub fn tooled(args: impl IntoIterator<Item = OsString>) -> bool {
    args.into_iter().any(|a| TOOLING.iter().any(|flag| a == *flag))
}

pub fn stem(bundle: &Path) -> String {
    bundle.file_stem().map_or_else(|| bundle.display().to_string(), |s| s.to_string_lossy().into_owned())
}

pub fn modified(path: &Path) -> u64 {
    walk_modified(path, MTIME_DEPTH)
}

fn walk_modified(path: &Path, depth: usize) -> u64 {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) => {
            log::debug!("plugins: {}: {e}", path.display());
            return 0;
        }
    };
    let own = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
    if !meta.is_dir() || depth == 0 {
        return own;
    }
    match std::fs::read_dir(path) {
        Ok(entries) => entries
            .filter_map(|e| e.map_err(|err| log::debug!("plugins: {}: {err}", path.display())).ok())
            .map(|e| walk_modified(&e.path(), depth - 1))
            .fold(own, u64::max),
        Err(e) => {
            log::debug!("plugins: {}: {e}", path.display());
            own
        }
    }
}

fn waker(shared: &Arc<Shared>) -> Arc<dyn Fn() + Send + Sync> {
    let shared = shared.clone();
    Arc::new(move || shared.wake())
}

pub fn decide(cached: Option<&Entry>, modified: u64, again: bool, check: impl FnOnce() -> Precheck) -> Decision {
    if let Some(entry) = cached.filter(|e| !again && e.modified == modified) {
        return Decision::Reuse(entry.clone());
    }
    match check() {
        Precheck::Skip => Decision::Hide,
        Precheck::Unusable(e) => Decision::Failed(e.to_string()),
        Precheck::Scan => Decision::Scan,
    }
}

fn outcome(bundle: PathBuf, modified: u64, result: Result<Vec<PluginInfo>, String>, before: Option<&Entry>) -> Entry {
    match result.and_then(|classes| if classes.is_empty() { Err(NO_EFFECTS.to_string()) } else { Ok(classes) }) {
        Ok(plugins) => Entry { path: bundle, modified, plugins, failed: None },
        Err(reason) => {
            let plugins = before.map(|e| e.plugins.clone()).unwrap_or_default();
            Entry { path: bundle, modified, plugins, failed: Some(reason) }
        }
    }
}

pub fn scan(s: &mut State, again: bool) {
    if isolated() {
        return;
    }
    let folders = s.settings.plugin_folders();
    start_scan(s, folders, again);
}

pub fn start_scan(s: &mut State, folders: Vec<PathBuf>, again: bool) {
    let p = &mut s.plugins;
    let run = p.run.fetch_add(1, Ordering::Relaxed) + 1;
    supersede(&CHILDREN);
    p.scanning = true;
    let current = p.run.clone();
    let cache = p.entries.clone();
    let scanner = p.scanner.clone();
    let mail = Mail { inbox: p.inbox.clone(), shared: s.shared.clone() };
    p.jobs.retain(|j| !j.is_finished());
    p.jobs.push(std::thread::spawn(move || {
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let mut known = Vec::new();
        for bundle in find_bundles(&folders) {
            let modified = modified(&bundle);
            let before = cache.iter().find(|e| e.path == bundle);
            match decide(before, modified, again, || precheck(&bundle)) {
                Decision::Reuse(entry) => known.push(entry),
                Decision::Hide => {}
                Decision::Failed(reason) => known.push(outcome(bundle, modified, Err(reason), before)),
                Decision::Scan => lock(&queue).push_back(Job { bundle, modified, before: before.cloned() }),
            }
        }
        mail.send(Arrival::Listed { run, known });
        let count = lock(&queue).len().min(SCAN_JOBS);
        let workers: Vec<JoinHandle<()>> = (0..count)
            .map(|_| {
                let (queue, scanner, current, mail) = (queue.clone(), scanner.clone(), current.clone(), mail.clone());
                std::thread::spawn(move || work(&queue, &scanner, run, &current, &mail))
            })
            .collect();
        for worker in workers {
            if worker.join().is_err() {
                log::warn!("plugins: a scan worker stopped unexpectedly");
            }
        }
        mail.send(Arrival::Done { run });
    }));
}

fn work(queue: &Mutex<VecDeque<Job>>, scanner: &Scanner, run: u64, current: &AtomicU64, mail: &Mail) {
    while current.load(Ordering::Relaxed) == run {
        let Some(job) = lock(queue).pop_front() else { return };
        let result = scanner(&job.bundle);
        if matches!(&result, Err(e) if e == STOPPED) {
            return;
        }
        mail.send(Arrival::Scanned { run, entry: outcome(job.bundle, job.modified, result, job.before.as_ref()) });
    }
}

pub fn arrive(s: &mut State) {
    let arrivals = s.plugins.take_arrivals();
    if s.plugins.absorb(arrivals) {
        s.plugins.save();
    }
}

fn warn_failed(entry: &Entry) {
    if let Some(reason) = &entry.failed {
        log::warn!("plugins: {} could not be used: {reason}", entry.path.display());
    }
}

pub fn menu(p: &Plugins) -> Vec<PopupItem> {
    let classes: Vec<(&Path, &PluginInfo)> =
        p.entries.iter().filter(|e| e.failed.is_none()).flat_map(|e| e.plugins.iter().map(|c| (e.path.as_path(), c))).collect();
    let shared = |name: &str| classes.iter().filter(|(_, c)| c.name == name).count() > 1;
    let mut items: Vec<(String, String)> = classes
        .iter()
        .map(|(bundle, c)| {
            let title = if shared(&c.name) { format!("{} ({})", c.name, c.format().name()) } else { c.name.clone() };
            (title, format!("{ITEM}{}:{}", c.class_id, bundle.display()))
        })
        .collect();
    items.sort_by_key(|(title, _)| title.to_lowercase());
    let mut menu: Vec<PopupItem> = items.into_iter().map(|(title, id)| PopupItem::new(id, title)).collect();
    if p.scanning {
        menu.push(PopupItem::new(SCANNING_ITEM, SCANNING).enabled(false));
    }
    menu
}

fn parse(id: &str) -> Option<(String, PathBuf)> {
    let (class, path) = id.strip_prefix(ITEM)?.split_once(':')?;
    Some((class.to_string(), PathBuf::from(path)))
}

pub fn pick(s: &mut State, target: RackTarget, id: &str) {
    let Some((class_id, bundle)) = parse(id) else { return };
    let found = s.plugins.entry(&bundle).filter(|e| e.failed.is_none()).and_then(|e| e.plugins.iter().find(|c| c.class_id == class_id));
    if let Some(info) = found.cloned() {
        insert(s, target, info);
    }
}

fn left_by_crash(marker: &Path) -> Option<PathBuf> {
    let text = match std::fs::read_to_string(marker) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            log::warn!("plugins: {}: {e}", marker.display());
            String::new()
        }
    };
    if let Err(e) = std::fs::remove_file(marker) {
        log::warn!("plugins: could not remove {}: {e}", marker.display());
    }
    text.lines().next().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from)
}

pub fn poll(s: &mut State) -> bool {
    let arrived = !lock(&s.plugins.inbox).is_empty();
    arrive(s);
    let events = settle(s);
    let edits = take_edits(s);
    let latencies = follow_latencies(s);
    arrived || events || edits || latencies
}

fn follow_latencies(s: &mut State) -> bool {
    if !steady(s) {
        return false;
    }
    let Some(session) = s.multi.session().cloned() else { return false };
    let Some(player) = s.player.as_mut() else { return false };
    let changed: Vec<Loaded> = session
        .slots()
        .filter_map(|(_, x)| Some((x.id, x.plugin.as_deref()?.latency)))
        .filter_map(|(slot, known)| {
            let latency = player.plugin(slot)?.latency();
            (latency != known).then_some(Loaded { slot, latency, state: None })
        })
        .collect();
    if changed.is_empty() {
        return false;
    }
    let mut next = Session::clone(&session);
    changed.iter().for_each(|l| {
        apply(&mut next, l);
    });
    s.multi.amend(next);
    show(s);
    true
}

pub fn show_notice(s: &mut State) {
    let Some(notice) = s.plugins.notice.take() else { return };
    if let MessageResult::Unsupported = message::show(&MessageDialog::warning(notice.clone())) {
        log::warn!("{notice}");
    }
}

pub fn prepare(player: &mut Player, plugins: &Plugins) {
    player.set_load_marker(plugins.marker());
    player.set_blocked(plugins.blocked.clone());
}

fn unblock(s: &mut State, bundle: &Path) {
    if s.plugins.blocked.iter().any(|b| b == bundle) {
        s.plugins.blocked.retain(|b| b != bundle);
        s.plugins.save();
        fm_studio_engine::set_blocked_plugins(s.plugins.blocked.clone());
    }
    let Some(p) = &mut s.player else { return };
    let mut once = s.plugins.blocked.clone();
    once.push(bundle.to_path_buf());
    // WARNING: the player forgets a bundle's failed loads only when the bundle leaves its blocked list
    p.set_blocked(once);
    p.set_blocked(s.plugins.blocked.clone());
}

pub fn insert(s: &mut State, target: RackTarget, info: PluginInfo) {
    if !multi::editable(s) {
        return;
    }
    unblock(s, &info.path);
    let plugin = PluginSlot { info, state: PluginState::default(), latency: 0 };
    let Some((mut next, id)) = s.multi.with_plugin(target, plugin) else { return };
    if s.mode == Mode::Multitrack {
        s.ensure_player(next.rate);
        if let Some(p) = s.player.as_mut().filter(|p| p.rate == next.rate) {
            p.set_session(Arc::new(next.clone()));
        }
    }
    for loaded in take_events(s, &next).0 {
        apply(&mut next, &loaded);
    }
    s.multi.commit(next);
    multi::sync_player(s);
    if s.player.as_mut().and_then(|p| p.plugin(id)).is_some_and(|c| c.has_editor()) {
        open_window(s, target, id, false);
    }
}

pub fn open_window(s: &mut State, target: RackTarget, id: u64, report: bool) {
    let Some(session) = s.multi.session().cloned() else { return };
    let Some(info) =
        session.rack(target).and_then(|r| r.slots.iter().find(|x| x.id == id)).and_then(|x| x.plugin.as_ref()).map(|p| p.info.clone())
    else {
        return;
    };
    let place = multi::target_name(&session, target);
    if matches!(s.plugins.status(id, &info.path), Some(Status::Failed(_))) {
        s.plugins.statuses.retain(|(slot, _, _)| *slot != id);
        unblock(s, &info.path);
    }
    if s.player.as_mut().and_then(|p| p.plugin(id)).is_none() {
        multi::sync_player(s);
    }
    if s.player.as_mut().and_then(|p| p.plugin(id)).is_some() {
        plugin_window::open(s, id, format!("{} - {place}", info.name), report);
    }
}

pub fn opened(s: &mut State, info: &PluginInfo, error: PluginError, report: bool) {
    match error {
        PluginError::NoEditor => {}
        e if report => s.error = Some(format!("{}: {e}", info.name)),
        e => log::info!("{}: {e}", info.name),
    }
}

fn take_events(s: &mut State, session: &Session) -> (Vec<Loaded>, bool) {
    let Some(events) = s.player.as_mut().map(Player::take_plugin_events) else { return (Vec::new(), false) };
    let handled = !events.is_empty();
    let wake = waker(&s.shared);
    let mut loaded = Vec::new();
    for event in events {
        match event {
            PluginEvent::Loaded { slot, latency } => {
                let Some(control) = s.player.as_mut().and_then(|p| p.plugin(slot)) else { continue };
                control.set_edit_waker(wake.clone());
                let empty = session
                    .slots()
                    .find(|(_, x)| x.id == slot)
                    .and_then(|(_, x)| x.plugin.as_ref())
                    .is_some_and(|p| p.state == PluginState::default());
                let state = if empty { read_state(control) } else { None };
                control.take_edited();
                let bundle = control.info().path.clone();
                s.plugins.mark(slot, &bundle, Status::Live);
                loaded.push(Loaded { slot, latency, state });
            }
            PluginEvent::Failed { slot, name, error } => {
                let bundle = session.slots().find(|(_, x)| x.id == slot).and_then(|(_, x)| x.plugin.as_ref()).map(|p| p.info.path.clone());
                let bundle = bundle.unwrap_or_default();
                let status = failed(&error);
                if s.plugins.status(slot, &bundle) != Some(&status) {
                    s.error = Some(format!("{name} could not load: {error}. It stays in the rack but does nothing."));
                }
                s.plugins.mark(slot, &bundle, status);
            }
        }
    }
    (loaded, handled)
}

fn read_state(control: &mut PluginControl) -> Option<PluginState> {
    control.state().map_err(|e| log::warn!("{}: {e}", control.info().name)).ok()
}

fn apply(session: &mut Session, loaded: &Loaded) -> bool {
    let Some(slot) = session_slot(session, loaded.slot) else { return false };
    let Some(plugin) = slot.plugin.as_deref() else { return false };
    let state = loaded.state.clone().filter(|_| plugin.state == PluginState::default()).unwrap_or_else(|| plugin.state.clone());
    let next = PluginSlot { info: plugin.info.clone(), state, latency: loaded.latency };
    if next == *plugin {
        return false;
    }
    slot.plugin = Some(Arc::new(next));
    true
}

fn session_slot(session: &mut Session, id: u64) -> Option<&mut fm_studio_engine::Slot> {
    let target = session.slots().find(|(_, x)| x.id == id).map(|(t, _)| t)?;
    session.slot_mut(target, id)
}

pub fn settle(s: &mut State) -> bool {
    let Some(session) = s.multi.session().cloned() else { return false };
    let (loaded, handled) = take_events(s, &session);
    if loaded.is_empty() {
        return handled;
    }
    let mut next = Session::clone(&session);
    let changed = loaded.iter().fold(false, |changed, l| apply(&mut next, l) | changed);
    if !changed {
        return true;
    }
    s.multi.amend(next);
    show(s);
    true
}

fn show(s: &mut State) {
    if let (Some(p), Some(session), Mode::Multitrack) = (s.player.as_mut(), s.multi.shown().cloned(), s.mode)
        && p.rate == session.rate
    {
        p.set_session(session);
    }
}

fn steady(s: &State) -> bool {
    s.multi.gesture.is_none() && s.multi.session().zip(s.multi.shown()).is_some_and(|(a, b)| Arc::ptr_eq(a, b))
}

fn take_edits(s: &mut State) -> bool {
    commit_edits(s, PluginControl::take_edited)
}

pub fn commit_edits(s: &mut State, edited: impl Fn(&PluginControl) -> bool) -> bool {
    if !steady(s) || s.rec.is_recording() {
        return false;
    }
    let Some(next) = read_live(s, edited) else { return false };
    s.multi.commit(next);
    plugin_window::follow_sound(s);
    show(s);
    true
}

pub fn discard_edits(s: &mut State) {
    let Some(session) = s.multi.session().cloned() else { return };
    let Some(player) = s.player.as_mut() else { return };
    for (_, slot) in session.slots().filter(|(_, x)| x.plugin.is_some()) {
        if let Some(control) = player.plugin(slot.id) {
            control.take_edited();
        }
    }
}

pub fn flush(s: &mut State) {
    if !steady(s) {
        return;
    }
    take_edits(s);
    if let Some(next) = read_live(s, |_| true) {
        s.multi.amend(next);
        plugin_window::follow_sound(s);
        show(s);
    }
}

fn read_live(s: &mut State, wanted: impl Fn(&PluginControl) -> bool) -> Option<Session> {
    let session = s.multi.session().cloned()?;
    let player = s.player.as_mut()?;
    let mut next = Session::clone(&session);
    let mut changed = false;
    for (target, slot) in session.slots().filter(|(_, x)| x.plugin.is_some()) {
        let Some(control) = player.plugin(slot.id).filter(|c| wanted(c)) else { continue };
        let Some(state) = read_state(control) else { continue };
        let Some(x) = next.slot_mut(target, slot.id) else { continue };
        let Some(plugin) = x.plugin.as_deref().filter(|p| p.state != state) else { continue };
        x.plugin = Some(Arc::new(PluginSlot { state, ..plugin.clone() }));
        changed = true;
    }
    changed.then_some(next)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn scan_child(bundle: &Path) -> Result<Vec<PluginInfo>, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(exe);
    command.arg(SCAN_FLAG).arg(bundle).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    watch(&mut command, SCAN_TIMEOUT, &CHILDREN)
}

fn watch(command: &mut Command, timeout: Duration, children: &Mutex<Children>) -> Result<Vec<PluginInfo>, String> {
    let child = spawn(command, children)?;
    hear(&child, timeout, children)
}

fn spawn(command: &mut Command, children: &Mutex<Children>) -> Result<Arc<Mutex<Child>>, String> {
    let mut list = lock(children);
    if list.stopped {
        return Err(STOPPED.into());
    }
    let child = Arc::new(Mutex::new(command.spawn().map_err(|e| e.to_string())?));
    list.running.push(child.clone());
    Ok(child)
}

fn hear(child: &Arc<Mutex<Child>>, timeout: Duration, children: &Mutex<Children>) -> Result<Vec<PluginInfo>, String> {
    let out = lock(child).stdout.take();
    let heard = out.map_or_else(|| Err(CRASHED.to_string()), |out| listen(out, timeout));
    let stopped = {
        let mut list = lock(children);
        let before = list.running.len();
        list.running.retain(|c| !Arc::ptr_eq(c, child));
        list.running.len() == before
    };
    let mut child = lock(child);
    if let Err(e) = child.kill() {
        log::debug!("plugins: the scan had already stopped: {e}");
    }
    if let Err(e) = child.wait() {
        log::warn!("plugins: a scan could not be waited for: {e}");
    }
    if stopped { Err(STOPPED.into()) } else { heard }
}

fn listen(out: ChildStdout, timeout: Duration) -> Result<Vec<PluginInfo>, String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if tx.send(answer(BufReader::new(out))).is_err() {
            log::debug!("plugins: a scan answered after it timed out");
        }
    });
    match rx.recv_timeout(timeout) {
        Ok(answer) => answer,
        Err(RecvTimeoutError::Timeout) => Err(TIMED_OUT.into()),
        Err(RecvTimeoutError::Disconnected) => Err(CRASHED.into()),
    }
}

pub fn stop_scans() {
    stop(&CHILDREN);
}

pub fn resume_scans() {
    resume(&CHILDREN);
}

fn stop(children: &Mutex<Children>) {
    let mut list = lock(children);
    list.stopped = true;
    kill_running(&mut list);
}

fn supersede(children: &Mutex<Children>) {
    kill_running(&mut lock(children));
}

fn kill_running(list: &mut Children) {
    for child in list.running.drain(..) {
        if let Err(e) = lock(&child).kill() {
            log::debug!("plugins: the scan had already stopped: {e}");
        }
    }
}

fn resume(children: &Mutex<Children>) {
    lock(children).stopped = false;
}

pub fn answer(mut out: impl BufRead) -> Result<Vec<PluginInfo>, String> {
    let mut line = Vec::new();
    let mut marked = false;
    loop {
        line.clear();
        match out.read_until(b'\n', &mut line) {
            Ok(0) => return Err(CRASHED.into()),
            Ok(_) if marked => return decode(line.trim_ascii()),
            Ok(_) => marked = line.trim_ascii() == ANSWER.as_bytes(),
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn decode(line: &[u8]) -> Result<Vec<PluginInfo>, String> {
    serde_json::from_slice::<Result<Vec<PluginInfo>, String>>(line).unwrap_or_else(|e| {
        log::warn!("plugins: a scan answered {:?}: {e}", String::from_utf8_lossy(line));
        Err(UNREADABLE.into())
    })
}

pub fn report(found: &Result<Vec<PluginInfo>, String>) -> Result<String, serde_json::Error> {
    serde_json::to_string(found).map(|json| format!("\n{ANSWER}\n{json}\n"))
}

pub fn scan_main(bundle: &Path) -> i32 {
    let found = scan_bundle(bundle).map_err(|e| e.to_string());
    let code = if found.is_ok() { 0 } else { SCAN_FAILED };
    let mut out = io::stdout().lock();
    let written = report(&found).map_err(io::Error::other).and_then(|text| out.write_all(text.as_bytes())).and_then(|()| out.flush());
    match written {
        Ok(()) => code,
        Err(e) => {
            eprintln!("{e}");
            SCAN_FAILED + 1
        }
    }
}

#[cfg(test)]
#[path = "plugins_tests.rs"]
mod tests;
