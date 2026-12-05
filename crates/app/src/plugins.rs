use crate::app::{Mode, Shared, State};
use crate::multi;
use crate::settings::write_atomic;
use fm_studio_engine::{
    Player, PluginControl, PluginEvent, PluginInfo, PluginSlot, PluginState, RackTarget, Session, find_bundles, scan_bundle,
};
use rune::{MessageDialog, MessageResult, PopupItem, PopupMenu, Tx};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fmt::Display;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, UNIX_EPOCH};

pub const SCAN_FLAG: &str = "--scan-vst3";
pub const ITEM: &str = "vst3:";
const CACHE: &str = "plugins.json";
const MARKER: &str = "plugin-loading.txt";
const ANSWER: &str = "fm-studio-scan-answer";
const SCAN_TIMEOUT: Duration = Duration::from_secs(20);
const SCAN_FAILED: i32 = 1;
const MTIME_DEPTH: usize = 3;
const TOOLING: &[&str] = &["--scene", "--script", "--playground", "--window-script"];
const CRASHED: &str = "it crashed while loading";
const TIMED_OUT: &str = "it did not finish loading within 20 seconds";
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
    bundles: Vec<Entry>,
    blocked: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Live { editor: bool },
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub target: RackTarget,
    pub generation: u64,
    pub layout: u64,
    pub class_id: String,
}

enum Arrival {
    Listed(Vec<(PathBuf, u64)>),
    Scanned { bundle: PathBuf, modified: u64, result: Result<Vec<PluginInfo>, String>, pick: Pick },
}

pub struct Choice {
    pub pick: Pick,
    pub classes: Vec<PluginInfo>,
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
    pub bundles: Vec<(PathBuf, u64)>,
    entries: Vec<Entry>,
    blocked: Vec<PathBuf>,
    dir: Option<PathBuf>,
    scanner: Scanner,
    scanning: Vec<PathBuf>,
    statuses: Vec<(u64, PathBuf, Status)>,
    notice: Option<String>,
    inbox: Arc<Mutex<Vec<Arrival>>>,
    jobs: Vec<JoinHandle<()>>,
}

impl Plugins {
    pub fn new(scanner: Scanner) -> Plugins {
        Plugins {
            bundles: Vec::new(),
            entries: Vec::new(),
            blocked: Vec::new(),
            dir: None,
            scanner,
            scanning: Vec::new(),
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
        self.entries = stored.bundles;
        self.blocked = stored.blocked;
        let marker = dir.join(MARKER);
        let crashed = match std::fs::read_to_string(&marker) {
            Ok(text) => text.lines().next().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return,
            Err(e) => {
                log::warn!("plugins: {}: {e}", marker.display());
                None
            }
        };
        if let Err(e) = std::fs::remove_file(&marker) {
            log::warn!("plugins: could not remove {}: {e}", marker.display());
        }
        let Some(bundle) = crashed else { return };
        self.notice = Some(format!(
            "{} closed FM Studio while loading, so it is turned off. Click it in the rack to try again.",
            self.name(&bundle)
        ));
        if !self.blocked.contains(&bundle) {
            self.blocked.push(bundle);
        }
        self.save();
    }

    fn save(&self) {
        let Some(dir) = &self.dir else { return };
        let stored = Stored { bundles: self.entries.clone(), blocked: self.blocked.clone() };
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

    fn fresh(&self, bundle: &Path, modified: u64) -> Option<&Entry> {
        self.entry(bundle).filter(|e| e.modified == modified)
    }

    fn name(&self, bundle: &Path) -> String {
        self.entry(bundle).and_then(|e| e.plugins.first()).map_or_else(|| stem(bundle), |p| p.name.clone())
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
        self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default()
    }
}

pub fn failed(error: &impl Display) -> Status {
    Status::Failed(format!("Could not load: {error}. Click to try again."))
}

pub fn isolated() -> bool {
    rune::is_headless() || (cfg!(any(debug_assertions, feature = "tooling")) && tooled(std::env::args_os()))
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

fn spawn(s: &mut State, job: impl FnOnce() -> Arrival + Send + 'static) {
    let inbox = s.plugins.inbox.clone();
    let shared = s.shared.clone();
    s.plugins.jobs.retain(|j| !j.is_finished());
    s.plugins.jobs.push(std::thread::spawn(move || {
        let arrival = job();
        if let Ok(mut i) = inbox.lock() {
            i.push(arrival);
        }
        shared.wake();
    }));
}

pub fn start_listing(s: &mut State, roots: Vec<PathBuf>) {
    spawn(s, move || Arrival::Listed(find_bundles(&roots).into_iter().map(|b| (b.clone(), modified(&b))).collect()));
}

pub fn menu(p: &Plugins) -> Vec<PopupItem> {
    let mut items: Vec<(String, PopupItem)> = Vec::new();
    for (bundle, modified) in &p.bundles {
        let id = |class: &str| format!("{ITEM}{class}:{}", bundle.display());
        match p.entry(bundle) {
            Some(e) if !e.plugins.is_empty() => {
                items.extend(e.plugins.iter().map(|c| (c.name.clone(), PopupItem::new(id(&c.class_id), c.name.clone()))));
            }
            Some(e) if e.failed.is_some() && e.modified == *modified => {
                let title = format!("{} (could not load)", stem(bundle));
                items.push((title.clone(), PopupItem::new(id(""), title)));
            }
            _ => items.push((stem(bundle), PopupItem::new(id(""), stem(bundle)))),
        }
    }
    items.sort_by_key(|(title, _)| title.to_lowercase());
    items.into_iter().map(|(_, item)| item).collect()
}

fn parse(id: &str) -> Option<(String, PathBuf)> {
    let (class, path) = id.strip_prefix(ITEM)?.split_once(':')?;
    Some((class.to_string(), PathBuf::from(path)))
}

pub fn pick(s: &mut State, target: RackTarget, id: &str) {
    let Some((class_id, bundle)) = parse(id) else { return };
    if !multi::editable(s) {
        return;
    }
    let modified = s.plugins.bundles.iter().find(|(b, _)| *b == bundle).map_or_else(|| modified(&bundle), |(_, m)| *m);
    let known = s.plugins.fresh(&bundle, modified).and_then(|e| chosen(&e.plugins, &class_id)).cloned();
    if let Some(info) = known {
        insert(s, target, info);
        return;
    }
    if s.plugins.scanning.contains(&bundle) {
        return;
    }
    s.plugins.scanning.push(bundle.clone());
    let pick = Pick { target, generation: s.multi.generation(), layout: s.multi.layout(), class_id };
    let scanner = s.plugins.scanner.clone();
    spawn(s, move || {
        let result = scanner(&bundle);
        Arrival::Scanned { bundle, modified, result, pick }
    });
}

fn chosen<'a>(classes: &'a [PluginInfo], class_id: &str) -> Option<&'a PluginInfo> {
    classes.iter().find(|c| c.class_id == class_id).or_else(|| classes.first().filter(|_| classes.len() == 1))
}

pub fn arrive(s: &mut State) -> Option<Choice> {
    let mut choice = None;
    for arrival in s.plugins.take_arrivals() {
        match arrival {
            Arrival::Listed(found) => s.plugins.bundles = found,
            Arrival::Scanned { bundle, modified, result, pick } => {
                s.plugins.scanning.retain(|b| *b != bundle);
                choice = scanned(s, bundle, modified, result, pick).or(choice);
            }
        }
    }
    choice
}

fn scanned(s: &mut State, bundle: PathBuf, modified: u64, result: Result<Vec<PluginInfo>, String>, pick: Pick) -> Option<Choice> {
    let result = result.and_then(|classes| if classes.is_empty() { Err(NO_EFFECTS.to_string()) } else { Ok(classes) });
    let entry = match &result {
        Ok(classes) => Entry { path: bundle.clone(), modified, plugins: classes.clone(), failed: None },
        Err(e) => Entry { path: bundle.clone(), modified, plugins: Vec::new(), failed: Some(e.clone()) },
    };
    s.plugins.entries.retain(|e| e.path != bundle);
    s.plugins.entries.push(entry);
    s.plugins.save();
    let classes = match result {
        Ok(classes) => classes,
        Err(e) => {
            s.error = Some(format!("{} could not load: {e}", stem(&bundle)));
            return None;
        }
    };
    if let Some(info) = chosen(&classes, &pick.class_id).cloned() {
        if lands(s, &pick, &info.name) {
            insert(s, pick.target, info);
        }
        return None;
    }
    lands(s, &pick, &stem(&bundle)).then_some(Choice { pick, classes })
}

fn lands(s: &mut State, pick: &Pick, name: &str) -> bool {
    if pick.generation != s.multi.generation() {
        return false;
    }
    let moved = matches!(pick.target, RackTarget::Track(_)) && pick.layout != s.multi.layout();
    if moved {
        s.error = Some(format!("The tracks changed while {name} was loading, so it was not added."));
    }
    !moved
}

pub fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let arrived = !s.plugins.inbox.lock().is_ok_and(|i| i.is_empty());
    if let Some(choice) = arrive(s) {
        let Choice { pick, classes } = choice;
        let items: Vec<PopupItem> = classes.iter().map(|c| PopupItem::new(c.class_id.clone(), c.name.clone())).collect();
        tx.popup_menu(PopupMenu::new().items(items), "rack-add", move |s: &mut State, picked, tx| {
            if let Some(info) = picked.and_then(|id| classes.iter().find(|c| c.class_id == id))
                && lands(s, &pick, &info.name)
            {
                insert(s, pick.target, info.clone());
                s.sync_title(tx);
            }
        });
    }
    let events = settle(s);
    let edits = take_edits(s);
    arrived || events || edits
}

pub fn show_notice(s: &mut State) {
    let Some(notice) = s.plugins.notice.take() else { return };
    if let MessageResult::Unsupported = MessageDialog::warning(notice.clone()).try_show() {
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
    open_window(s, target, id, false);
}

pub fn open_window(s: &mut State, target: RackTarget, id: u64, report: bool) {
    let Some(session) = s.multi.session().cloned() else { return };
    let Some(info) = session.rack(target).and_then(|r| r.slots.iter().find(|x| x.id == id)).and_then(|x| x.plugin.as_ref()).map(|p| p.info.clone())
    else {
        return;
    };
    let place = match target {
        RackTarget::Track(t) => session.tracks.get(t).map_or_else(String::new, |t| t.name.clone()),
        RackTarget::Master => "Master".to_string(),
    };
    if matches!(s.plugins.status(id, &info.path), Some(Status::Failed(_))) {
        s.plugins.statuses.retain(|(slot, _, _)| *slot != id);
        unblock(s, &info.path);
    }
    if s.player.as_mut().and_then(|p| p.plugin(id)).is_none() {
        multi::sync_player(s);
    }
    let Some(control) = s.player.as_mut().and_then(|p| p.plugin(id)) else { return };
    if !control.has_editor() {
        return;
    }
    match control.open_editor(&format!("{} - {place}", info.name)) {
        Ok(()) => {}
        Err(e) if report => s.error = Some(format!("{}: {e}", info.name)),
        Err(e) => log::info!("{}: {e}", info.name),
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
                let empty = session.slots().find(|(_, x)| x.id == slot).and_then(|(_, x)| x.plugin.as_ref()).is_some_and(|p| p.state == PluginState::default());
                let state = if empty { read_state(control) } else { None };
                control.take_edited();
                let (bundle, editor) = (control.info().path.clone(), control.has_editor());
                s.plugins.mark(slot, &bundle, Status::Live { editor });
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
    let child = {
        let mut list = lock(children);
        if list.stopped {
            return Err(STOPPED.into());
        }
        let child = Arc::new(Mutex::new(command.spawn().map_err(|e| e.to_string())?));
        list.running.push(child.clone());
        child
    };
    let out = lock(&child).stdout.take();
    let heard = out.map_or_else(|| Err(CRASHED.to_string()), |out| listen(out, timeout));
    lock(children).running.retain(|c| !Arc::ptr_eq(c, &child));
    let mut child = lock(&child);
    if let Err(e) = child.kill() {
        log::debug!("plugins: the scan had already stopped: {e}");
    }
    if let Err(e) = child.wait() {
        log::warn!("plugins: a scan could not be waited for: {e}");
    }
    heard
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

fn stop(children: &Mutex<Children>) {
    let mut list = lock(children);
    list.stopped = true;
    for child in &list.running {
        if let Err(e) = lock(child).kill() {
            log::debug!("plugins: the scan had already stopped: {e}");
        }
    }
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
