use crate::app::LatencyReport;
use crate::app::{Doc, Mode, NEW_FILE_RATE, Shared, State, file_name};
use crate::dialog::{Configure, Dialog, Kind, Param, Values};
use crate::favorites::{self, Draft};
use crate::{message, multi, plugins, sheet_view};
use fm_studio_engine::{
    AudioHost, BatchProgress, BatchReport, BatchSettings, Chain, DEFAULT_CEILING_DBTP, ExportError, ExportFormat, ExportSettings,
    LoudnessPreset, LoudnessTarget, Mp3Mode, NoisePrint, Session, Span, WavFormat, default_plugin_dirs, export, run_batch,
};
use rune::{El, FileDialogOptions, Key, KeyEvent, MessageButton, MessageDialog, MessageResult, TextEdit, Tx};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

pub const FORMATS: [&str; 4] = ["WAV", "MP3", "FLAC", "OGG Vorbis"];
pub const WAV_DEPTHS: [(&str, WavFormat); 3] =
    [("16-bit", WavFormat::Int16), ("24-bit", WavFormat::Int24), ("32-bit (float)", WavFormat::Float32)];
pub const MP3_MODES: [(&str, Mp3Mode); 4] =
    [("320 kbps", Mp3Mode::Cbr(320)), ("V0", Mp3Mode::Vbr(0)), ("V2", Mp3Mode::Vbr(2)), ("V4", Mp3Mode::Vbr(4))];
pub const FLAC_DEPTHS: [(&str, u8); 2] = [("16-bit", 16), ("24-bit", 24)];
pub const AUDIO_EXTENSIONS: [&str; 8] = ["wav", "mp3", "flac", "ogg", "m4a", "aac", "aif", "aiff"];
const PERCENT: f32 = 100.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Open {
    Export,
    Batch,
    Preferences,
    Favorites,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Vorbis,
    Ceiling,
    Extra,
}

pub struct Output {
    pub format: usize,
    pub wav: usize,
    pub mp3: usize,
    pub flac: usize,
    pub vorbis: Param,
    pub loudness: usize,
    pub ceiling: Param,
}

impl Default for Output {
    fn default() -> Output {
        Output {
            format: 0,
            wav: 1,
            mp3: 2,
            flac: 1,
            vorbis: Param::new("Quality", "", (0.0, 10.0, 0.5), 1, 6.0),
            loudness: 0,
            ceiling: Param::new("Max True Peak Level", "dBTP", (-12.0, 0.0, 0.1), 1, DEFAULT_CEILING_DBTP),
        }
    }
}

pub fn loudness_options() -> Vec<&'static str> {
    std::iter::once("Off").chain(LoudnessPreset::ALL.iter().map(|p| p.label())).collect()
}

impl Output {
    pub fn format(&self) -> ExportFormat {
        match self.format {
            1 => ExportFormat::Mp3(MP3_MODES[self.mp3.min(MP3_MODES.len() - 1)].1),
            2 => ExportFormat::Flac { bits: FLAC_DEPTHS[self.flac.min(FLAC_DEPTHS.len() - 1)].1 },
            3 => ExportFormat::Vorbis { quality: self.vorbis.current() },
            _ => ExportFormat::Wav(WAV_DEPTHS[self.wav.min(WAV_DEPTHS.len() - 1)].1),
        }
    }

    pub fn loudness(&self) -> Option<LoudnessTarget> {
        let preset = LoudnessPreset::ALL.get(self.loudness.checked_sub(1)?)?;
        Some(preset.target(self.ceiling.current()))
    }

    pub fn settings(&self) -> ExportSettings {
        ExportSettings { format: self.format(), loudness: self.loudness() }
    }

    pub fn option(&self) -> Option<(&'static str, Vec<&'static str>, usize)> {
        match self.format {
            0 => Some(("Sample Type", WAV_DEPTHS.iter().map(|(l, _)| *l).collect(), self.wav)),
            1 => Some(("Quality", MP3_MODES.iter().map(|(l, _)| *l).collect(), self.mp3)),
            2 => Some(("Sample Type", FLAC_DEPTHS.iter().map(|(l, _)| *l).collect(), self.flac)),
            _ => None,
        }
    }

    pub fn set_option(&mut self, i: usize) {
        match self.format {
            0 => self.wav = i.min(WAV_DEPTHS.len() - 1),
            1 => self.mp3 = i.min(MP3_MODES.len() - 1),
            2 => self.flac = i.min(FLAC_DEPTHS.len() - 1),
            _ => {}
        }
    }

    pub fn commit_text(&mut self) {
        self.vorbis.commit_text();
        self.ceiling.commit_text();
    }
}

struct Progress<T> {
    fraction: AtomicU32,
    file: Mutex<Option<BatchProgress>>,
    done: Mutex<Option<T>>,
}

impl<T> Progress<T> {
    fn new() -> Arc<Progress<T>> {
        Arc::new(Progress { fraction: AtomicU32::new(0), file: Mutex::new(None), done: Mutex::new(None) })
    }

    fn percent(&self) -> u32 {
        self.fraction.load(Ordering::Relaxed)
    }

    fn report(&self, fraction: f32, shared: &Shared) {
        let percent = (fraction.clamp(0.0, 1.0) * PERCENT).floor() as u32;
        if self.fraction.swap(percent, Ordering::Relaxed) != percent {
            shared.wake();
        }
    }

    fn finish(&self, value: T, shared: &Shared) {
        if let Ok(mut done) = self.done.lock() {
            *done = Some(value);
        }
        shared.wake();
    }

    fn take(&self) -> Option<T> {
        self.done.lock().ok().and_then(|mut d| d.take())
    }
}

pub struct Exporting {
    pub name: String,
    progress: Arc<Progress<Option<String>>>,
    cancel: Arc<AtomicBool>,
    shown: u32,
    worker: Option<JoinHandle<()>>,
}

impl Exporting {
    pub fn shown(name: &str, percent: u32) -> Self {
        let progress = Progress::new();
        progress.fraction.store(percent, Ordering::Relaxed);
        Exporting { name: name.into(), progress, cancel: Arc::new(AtomicBool::new(false)), shown: percent, worker: None }
    }

    pub fn percent(&self) -> u32 {
        self.shown
    }
}

pub struct Running {
    progress: Arc<Progress<BatchReport>>,
    cancel: Arc<AtomicBool>,
    pub at: Option<BatchProgress>,
    pub percent: u32,
    worker: Option<JoinHandle<()>>,
}

impl Running {
    pub fn shown(at: BatchProgress, percent: u32) -> Self {
        let progress = Progress::new();
        progress.fraction.store(percent, Ordering::Relaxed);
        if let Ok(mut file) = progress.file.lock() {
            *file = Some(at);
        }
        Running { progress, cancel: Arc::new(AtomicBool::new(false)), at: Some(at), percent, worker: None }
    }

    pub fn stopping(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
pub struct Batch {
    pub inputs: Vec<PathBuf>,
    pub steps: Vec<Values>,
    pub output: Output,
    pub folder: Option<PathBuf>,
    pub overwrite: bool,
    pub run: Option<Running>,
    pub report: Option<BatchReport>,
    pub error: Option<String>,
}

impl Batch {
    pub fn can_run(&self) -> bool {
        self.run.is_none() && !self.inputs.is_empty() && self.folder.is_some()
    }

    pub fn add_inputs(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        if self.run.is_some() {
            return;
        }
        for p in paths {
            if !self.inputs.contains(&p) {
                self.inputs.push(p);
            }
        }
        self.report = None;
        self.error = None;
    }

    pub fn add_folder(&mut self, dir: &Path) {
        if self.run.is_some() {
            return;
        }
        match audio_files(dir) {
            Ok(paths) if paths.is_empty() => self.error = Some(format!("{} has no audio files", file_name(dir))),
            Ok(paths) => self.add_inputs(paths),
            Err(e) => self.error = Some(format!("The folder could not be read: {e}")),
        }
    }

    pub fn settings(&self) -> Option<BatchSettings> {
        Some(BatchSettings {
            inputs: self.inputs.clone(),
            out_dir: self.folder.clone()?,
            export: self.output.settings(),
            overwrite: self.overwrite,
        })
    }
}

pub fn move_step(steps: &mut [Values], i: usize, up: bool) {
    let j = if up { i.checked_sub(1) } else { Some(i + 1) };
    if let Some(j) = j.filter(|j| *j < steps.len() && i < steps.len()) {
        steps.swap(i, j);
    }
}

pub fn configured(steps: &mut Vec<Values>, configure: Configure, values: Values) {
    match configure {
        Configure::Add => steps.push(values),
        Configure::Step(i) => {
            if let Some(step) = steps.get_mut(i) {
                *step = values;
            }
        }
        Configure::Insert { .. } | Configure::Slot { .. } => {}
    }
}

pub struct Sheets {
    pub open: Option<Open>,
    pub export: Output,
    pub target: Target,
    pub range: Option<(Span, String)>,
    pub batch: Batch,
    pub favorite: Draft,
    pub extra: Param,
    pub host: AudioHost,
    pub hosts: Vec<AudioHost>,
    pub folders: Option<Vec<PathBuf>>,
    pub exporting: Option<Exporting>,
    pub typing: Option<usize>,
}

pub struct Target {
    pub name: TextEdit,
    pub location: TextEdit,
    pub error: Option<String>,
    picked: Option<PathBuf>,
    last: Option<PathBuf>,
}

impl Default for Target {
    fn default() -> Target {
        Target { name: TextEdit::new(""), location: TextEdit::new(""), error: None, picked: None, last: None }
    }
}

impl Target {
    pub fn path(&self, extension: &str) -> Result<PathBuf, String> {
        let name = self.name.text.trim();
        if name.is_empty() {
            return Err("Enter a file name".into());
        }
        if name.contains(['/', '\\']) {
            return Err("A file name cannot hold / or \\".into());
        }
        let folder = PathBuf::from(self.location.text.trim());
        if !folder.is_dir() {
            return Err(format!("{} is not a folder", folder.display()));
        }
        let audio = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| AUDIO_EXTENSIONS.iter().any(|a| a.eq_ignore_ascii_case(e)));
        let file = if audio { with_extension(PathBuf::from(name), extension) } else { PathBuf::from(format!("{name}.{extension}")) };
        Ok(folder.join(file))
    }

    fn set(&mut self, name: String, folder: &Path) {
        self.name = TextEdit::new(name);
        self.location = TextEdit::new(folder.display().to_string());
        self.error = None;
        self.picked = None;
    }

    fn swap_extension(&mut self, from: &str, to: &str) {
        let name = Path::new(self.name.text.trim());
        if name.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(from)) {
            self.name = TextEdit::new(name.with_extension(to).to_string_lossy().into_owned());
        }
    }
}

pub fn default_folder() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    let documents = home.join("Documents");
    if documents.is_dir() { documents } else { home }
}

impl Default for Sheets {
    fn default() -> Sheets {
        Sheets {
            open: None,
            export: Output::default(),
            target: Target::default(),
            range: None,
            batch: Batch::default(),
            favorite: Draft::default(),
            extra: Param::new("Move takes earlier", "ms", (-1000.0, 1000.0, 1.0), 0, 0.0),
            host: AudioHost::System,
            hosts: Vec::new(),
            folders: None,
            exporting: None,
            typing: None,
        }
    }
}

impl Sheets {
    pub fn output_mut(&mut self) -> &mut Output {
        match self.open {
            Some(Open::Batch) => &mut self.batch.output,
            _ => &mut self.export,
        }
    }

    pub fn steps(&self) -> &[Values] {
        match self.open {
            Some(Open::Favorites) => &self.favorite.steps,
            _ => &self.batch.steps,
        }
    }

    pub fn steps_mut(&mut self) -> &mut Vec<Values> {
        match self.open {
            Some(Open::Favorites) => &mut self.favorite.steps,
            _ => &mut self.batch.steps,
        }
    }

    pub fn plugin_folders(&self) -> Vec<PathBuf> {
        self.folders.clone().unwrap_or_else(default_plugin_dirs)
    }

    pub fn add_plugin_folder(&mut self, dir: PathBuf) {
        let mut folders = self.plugin_folders();
        if !folders.contains(&dir) {
            folders.push(dir);
        }
        self.stage_folders(folders);
    }

    pub fn remove_plugin_folder(&mut self, i: usize) {
        let mut folders = self.plugin_folders();
        if i < folders.len() {
            folders.remove(i);
        }
        self.stage_folders(folders);
    }

    pub fn default_plugin_folders(&mut self) {
        self.folders = None;
    }

    fn stage_folders(&mut self, folders: Vec<PathBuf>) {
        self.folders = Some(folders).filter(|f| *f != default_plugin_dirs());
    }

    pub fn field(&mut self, f: Field) -> &mut Param {
        match f {
            Field::Vorbis => &mut self.output_mut().vorbis,
            Field::Ceiling => &mut self.output_mut().ceiling,
            Field::Extra => &mut self.extra,
        }
    }
}

pub fn version() -> String {
    format!("FM Studio {}", env!("CARGO_PKG_VERSION"))
}

pub fn latency(ms: Option<f64>) -> String {
    ms.map_or_else(|| "Not measured yet".to_string(), |ms| format!("{ms:.1} ms"))
}

pub fn total_ms(report: &LatencyReport, extra_ms: f32) -> f64 {
    report.total_ms - f64::from(report.extra_ms) + f64::from(extra_ms.round())
}

pub fn progress_line(p: BatchProgress) -> String {
    format!("File {} of {}", p.file + 1, p.files)
}

fn files(n: usize) -> String {
    if n == 1 { "1 file".to_string() } else { format!("{n} files") }
}

pub fn summary(report: &BatchReport) -> String {
    let mut line = format!("{} written", files(report.written.len()));
    if !report.failed.is_empty() {
        line.push_str(&format!(", {} failed", report.failed.len()));
    }
    if report.cancelled {
        line.push_str(", then cancelled");
    }
    line
}

pub fn is_audio(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| AUDIO_EXTENSIONS.iter().any(|a| a.eq_ignore_ascii_case(e)))
}

pub fn audio_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found: Vec<PathBuf> =
        std::fs::read_dir(dir)?.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_file() && is_audio(p)).collect();
    found.sort();
    Ok(found)
}

pub fn with_extension(path: PathBuf, extension: &str) -> PathBuf {
    let matches = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(extension));
    if matches { path } else { path.with_extension(extension) }
}

fn stem(name: &str) -> String {
    Path::new(name).file_stem().map_or_else(|| name.to_string(), |s| s.to_string_lossy().into_owned())
}

fn file_safe(name: &str) -> String {
    name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) || c.is_control() { '_' } else { c }).collect()
}

pub fn export_name(mode: Mode, name: &str, range: Option<&str>, extension: &str) -> String {
    match (range, mode) {
        (Some(range), _) => format!("{} {}.{extension}", stem(name), file_safe(range)),
        (None, Mode::Waveform) => format!("{}.{extension}", stem(name)),
        (None, Mode::Multitrack) => format!("{} Mixdown.{extension}", stem(name)),
    }
}

pub fn can_export(s: &State) -> bool {
    let idle = !s.rec.is_recording() && s.sheets.exporting.is_none() && !s.fx.busy();
    idle && match s.mode {
        Mode::Waveform => s.opening.is_none() && s.doc.as_ref().is_some_and(|d| d.frames() > 0),
        Mode::Multitrack => s.multi.opening.is_none() && s.multi.adding == 0 && s.multi.session().is_some_and(|x| x.frames() > 0),
    }
}

fn subject(s: &State) -> Option<(Arc<Session>, Span, String, Option<PathBuf>)> {
    let (session, span, name, folder) = whole_subject(s)?;
    let span = match &s.sheets.range {
        Some((range, _)) => Span::between(range.start.min(session.frames()), range.end.min(session.frames())),
        None => span,
    };
    Some((session, span, name, folder))
}

fn whole_subject(s: &State) -> Option<(Arc<Session>, Span, String, Option<PathBuf>)> {
    match s.mode {
        Mode::Waveform => {
            let doc = s.doc.as_ref()?;
            let session = doc.session().clone();
            let span = Span::between(0, session.frames());
            let folder = doc.path.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf);
            Some((session, span, doc.name.clone(), folder))
        }
        Mode::Multitrack => {
            let session = s.multi.session()?.clone();
            let span = multi::mixdown_span(&session, s.multi.selection);
            let folder = s.multi.path().and_then(Path::parent).map(Path::to_path_buf);
            Some((session, span, s.multi.name().unwrap_or_default(), folder))
        }
    }
}

pub fn poll(s: &mut State) -> bool {
    let mut changed = false;
    if let Some(x) = &mut s.sheets.exporting {
        if let Some(error) = x.progress.take() {
            s.sheets.exporting = None;
            if error.is_some() {
                s.error = error;
            }
            changed = true;
        } else if x.progress.percent() != x.shown {
            x.shown = x.progress.percent();
            changed = true;
        }
    }
    if let Some(run) = &mut s.sheets.batch.run {
        if let Some(report) = run.progress.take() {
            s.sheets.batch.run = None;
            s.sheets.batch.report = Some(report);
            changed = true;
        } else {
            let at = run.progress.file.lock().ok().and_then(|f| *f);
            let percent = run.progress.percent();
            changed |= at != run.at || percent != run.percent;
            run.at = at;
            run.percent = percent;
        }
    }
    changed
}

pub fn is_open(s: &State) -> bool {
    s.sheets.open.is_some()
}

pub fn on_key(s: &mut State, e: &KeyEvent, _tx: &mut Tx) -> bool {
    if e.key != Key::Escape || e.mods.cmd || e.mods.ctrl || e.mods.alt || e.mods.shift {
        return false;
    }
    if s.dialog.is_some() {
        s.close_dialog();
    } else {
        cancel(s);
    }
    true
}

pub fn view(s: &State) -> Option<El> {
    sheet_view::view(s)
}

pub fn cancel(s: &mut State) {
    match (&s.sheets.open, &s.sheets.batch.run) {
        (Some(Open::Batch), Some(run)) => run.cancel.store(true, Ordering::Relaxed),
        (Some(Open::Favorites), _) => favorites::close(s),
        _ => close(s),
    }
}

pub fn close(s: &mut State) {
    s.sheets.open = None;
    s.sheets.range = None;
    s.sheets.typing = None;
}

pub fn open(s: &mut State, sheet: Open) {
    s.sheets.open = Some(sheet);
    s.sheets.range = None;
    s.sheets.typing = None;
}

pub fn open_export_range(s: &mut State, span: Span, name: String) {
    if can_export(s) && !span.is_empty() {
        open(s, Open::Export);
        s.sheets.range = Some((span, name));
        fill_target(s);
    }
}

pub fn open_export(s: &mut State) {
    if can_export(s) {
        open(s, Open::Export);
        fill_target(s);
    }
}

fn fill_target(s: &mut State) {
    let Some((_, _, name, folder)) = subject(s) else { return };
    let extension = s.sheets.export.format().extension();
    let range = s.sheets.range.as_ref().map(|(_, name)| name.as_str());
    let name = export_name(s.mode, &name, range, extension);
    let folder = folder.or_else(|| s.sheets.target.last.clone()).unwrap_or_else(default_folder);
    s.sheets.target.set(name, &folder);
}

pub fn set_format(s: &mut State, format: usize) {
    let from = s.sheets.output_mut().format().extension();
    s.sheets.output_mut().format = format;
    let to = s.sheets.output_mut().format().extension();
    if s.sheets.open == Some(Open::Export) {
        s.sheets.target.swap_extension(from, to);
    }
}

pub fn open_batch(s: &mut State) {
    open(s, Open::Batch);
}

pub fn open_preferences(s: &mut State) {
    if s.rec.is_recording() {
        return;
    }
    let extra = s.latency_report().extra_ms;
    s.sheets.extra.set(extra as f32);
    s.sheets.host = s.audio_host();
    s.sheets.hosts = AudioHost::available();
    s.sheets.folders = s.settings.plugin_folders.clone();
    open(s, Open::Preferences);
}

pub fn typed_ms(extra: &Param) -> i32 {
    extra.current().round() as i32
}

pub fn confirm_preferences(s: &mut State) {
    let ms = typed_ms(&s.sheets.extra);
    s.set_latency_ms(ms);
    if s.sheets.host != s.audio_host() {
        s.set_audio_host(s.sheets.host);
    }
    if s.sheets.folders != s.settings.plugin_folders {
        s.set_plugin_folders(s.sheets.folders.clone());
    }
    close(s);
}

pub fn browse_export(s: &mut State, tx: &mut Tx) {
    let format = s.sheets.export.format();
    let extension = format.extension();
    let target = &s.sheets.target;
    let folder = PathBuf::from(target.location.text.trim());
    let options = FileDialogOptions {
        title: "Export".into(),
        file_name: Some(target.name.text.trim().to_string()).filter(|n| !n.is_empty()),
        directory: folder.is_dir().then_some(folder),
        filters: vec![(format.label().into(), vec![extension.into()])],
        ..FileDialogOptions::default()
    };
    tx.save_file(options, move |s: &mut State, picked, _| match picked {
        Ok(Some(path)) => {
            let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
            s.sheets.target.set(file_name(&path), &folder);
            s.sheets.target.picked = s.sheets.target.path(extension).ok();
        }
        Ok(None) => {}
        Err(e) => s.sheets.target.error = Some(format!("The file dialog failed: {e}")),
    });
}

pub fn confirm_export(s: &mut State) {
    s.sheets.export.commit_text();
    if !can_export(s) {
        return;
    }
    let path = match s.sheets.target.path(s.sheets.export.format().extension()) {
        Ok(path) => path,
        Err(e) => {
            s.sheets.target.error = Some(e);
            return;
        }
    };
    let asked = s.sheets.target.picked.as_ref() == Some(&path);
    if path.exists() && !asked && !replace(&path) {
        return;
    }
    s.sheets.target.last = path.parent().map(Path::to_path_buf);
    start_export(s, path);
}

fn replace(path: &Path) -> bool {
    let answer = message::show(
        &MessageDialog::warning(format!("{} already exists. Replace it?", file_name(path)))
            .button(MessageButton::destructive("Replace"))
            .button(MessageButton::cancel("Cancel")),
    );
    answer == MessageResult::Clicked(0)
}

fn start_export(s: &mut State, path: PathBuf) {
    if s.mode == Mode::Multitrack {
        plugins::flush(s);
    }
    let Some((session, span, _, _)) = subject(s).filter(|_| can_export(s)) else { return };
    let settings = s.sheets.export.settings();
    let progress = Progress::new();
    let cancel = Arc::new(AtomicBool::new(false));
    let name = file_name(&path);
    close(s);
    s.error = None;
    let shared = s.shared.clone();
    let (reporting, cancelled, named) = (progress.clone(), cancel.clone(), name.clone());
    let worker = std::thread::spawn(move || {
        let result = catch_unwind(AssertUnwindSafe(|| {
            export(&session, span, &settings, &path, &mut |f| {
                reporting.report(f, &shared);
                !cancelled.load(Ordering::Relaxed)
            })
        }));
        let error = match result {
            Ok(Ok(())) | Ok(Err(ExportError::Cancelled)) => None,
            Ok(Err(e)) => Some(format!("{named}: {e}")),
            Err(_) => Some(format!("{named}: the export stopped unexpectedly")),
        };
        reporting.finish(error, &shared);
    });
    s.sheets.exporting = Some(Exporting { name, progress, cancel, shown: 0, worker: Some(worker) });
}

pub fn cancel_export(s: &mut State) {
    if let Some(x) = &s.sheets.exporting {
        x.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn leave_warning(exporting: bool, batch: bool) -> Option<&'static str> {
    match (exporting, batch) {
        (true, true) => Some("An export and a batch are still running."),
        (true, false) => Some("An export is still running."),
        (false, true) => Some("A batch is still running."),
        (false, false) => None,
    }
}

pub fn running_work(s: &State) -> Option<&'static str> {
    leave_warning(s.sheets.exporting.is_some(), s.sheets.batch.run.is_some())
}

pub fn stop_work(s: &mut State) {
    let export = s.sheets.exporting.as_mut().map(|x| (x.cancel.clone(), x.worker.take()));
    let batch = s.sheets.batch.run.as_mut().map(|r| (r.cancel.clone(), r.worker.take()));
    for (cancel, worker) in export.into_iter().chain(batch) {
        cancel.store(true, Ordering::Relaxed);
        if let Some(Err(e)) = worker.map(JoinHandle::join) {
            log::warn!("a background worker panicked: {e:?}");
        }
    }
    poll(s);
}

pub fn add_files(tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Add files".into(),
        filters: vec![("Audio".into(), AUDIO_EXTENSIONS.map(String::from).to_vec())],
        ..FileDialogOptions::default()
    };
    tx.open_files(options, |s: &mut State, picked, _| match picked {
        Ok(Some(paths)) => s.sheets.batch.add_inputs(paths),
        Ok(None) => {}
        Err(e) => s.sheets.batch.error = Some(format!("The file dialog failed: {e}")),
    });
}

pub fn add_folder(tx: &mut Tx) {
    let options = FileDialogOptions { title: "Add folder".into(), ..FileDialogOptions::default() };
    tx.open_folder(options, |s: &mut State, picked, _| match picked {
        Ok(Some(dir)) => s.sheets.batch.add_folder(&dir),
        Ok(None) => {}
        Err(e) => s.sheets.batch.error = Some(format!("The file dialog failed: {e}")),
    });
}

pub fn add_plugin_folder(tx: &mut Tx) {
    let options = FileDialogOptions { title: "Add plugin folder".into(), ..FileDialogOptions::default() };
    tx.open_folder(options, |s: &mut State, picked, _| match picked {
        Ok(Some(dir)) => s.sheets.add_plugin_folder(dir),
        Ok(None) => {}
        Err(e) => s.error = Some(format!("The file dialog failed: {e}")),
    });
}

pub fn choose_folder(tx: &mut Tx) {
    let options = FileDialogOptions { title: "Output folder".into(), ..FileDialogOptions::default() };
    tx.open_folder(options, |s: &mut State, picked, _| match picked {
        Ok(Some(dir)) if s.sheets.batch.run.is_none() => {
            s.sheets.batch.folder = Some(dir);
            s.sheets.batch.error = None;
        }
        Ok(_) => {}
        Err(e) => s.sheets.batch.error = Some(format!("The file dialog failed: {e}")),
    });
}

pub fn is_batch_step(kind: Kind) -> bool {
    !matches!(kind, Kind::CapturePrint | Kind::Silence | Kind::FadeIn | Kind::FadeOut)
}

pub fn use_favorite(s: &mut State, i: usize) {
    let Some(f) = s.settings.favorites.get(i) else { return };
    if s.noise_print.is_none() && f.chain.steps.iter().any(|v| v.kind == Kind::NoiseReduction) {
        s.sheets.batch.error = Some(favorites::NEEDS_PRINT.to_string());
        return;
    }
    s.sheets.batch.error = None;
    s.sheets.batch.steps = f.chain.steps.clone();
}

pub fn add_step(s: &mut State, kind: Kind) {
    if !is_batch_step(kind) || (kind == Kind::NoiseReduction && s.noise_print.is_none()) {
        return;
    }
    let values = Values::of(kind);
    if !kind.has_settings() {
        s.sheets.steps_mut().push(values);
        return;
    }
    let mut dialog = Dialog::configure(&values, Configure::Add);
    dialog.set_rate(step_rate(s));
    if kind == Kind::NoiseReduction {
        dialog.note = s.noise_from.clone();
    }
    s.dialog = Some(dialog);
}

fn step_rate(s: &State) -> u32 {
    let first_input = || s.sheets.batch.inputs.first().and_then(|p| fm_studio_engine::sample_rate(p).ok());
    s.doc.as_ref().map(Doc::rate).or_else(first_input).unwrap_or(NEW_FILE_RATE)
}

pub fn edit_step(s: &mut State, i: usize) {
    let Some(values) = s.sheets.steps().get(i) else { return };
    let mut dialog = Dialog::configure(values, Configure::Step(i));
    dialog.set_rate(step_rate(s));
    if values.kind == Kind::NoiseReduction {
        dialog.note = s.noise_from.clone();
    }
    s.dialog = Some(dialog);
}

pub fn confirm_configure(s: &mut State) {
    let Some(mut dialog) = s.dialog.take() else { return };
    let Some(configure) = dialog.configure else { return };
    dialog.params.iter_mut().for_each(Param::commit_text);
    match configure {
        Configure::Insert { .. } | Configure::Slot { .. } => multi::rack_dialog_applied(s, &dialog),
        Configure::Add | Configure::Step(_) => configured(s.sheets.steps_mut(), configure, dialog.values()),
    }
}

pub fn run_batch_sheet(s: &mut State) {
    s.sheets.batch.output.commit_text();
    let Some(settings) = s.sheets.batch.settings().filter(|_| s.sheets.batch.can_run()) else { return };
    let chain = Chain { steps: s.sheets.batch.steps.clone() };
    let print = s.noise_print.clone();
    let progress = Progress::new();
    let cancel = Arc::new(AtomicBool::new(false));
    s.sheets.batch.report = None;
    s.sheets.batch.error = None;
    let shared = s.shared.clone();
    let (reporting, cancelled) = (progress.clone(), cancel.clone());
    let worker = std::thread::spawn(move || {
        let mut process = |session: Session| run_chain(&chain, session, print.clone(), &cancelled);
        let mut moved = |p: BatchProgress| {
            if let Ok(mut file) = reporting.file.lock()
                && file.is_none_or(|f| f.file != p.file)
            {
                *file = Some(p);
                shared.wake();
            }
            reporting.report(p.fraction, &shared);
        };
        let report = catch_unwind(AssertUnwindSafe(|| run_batch(&settings, &mut process, &mut moved, &cancelled))).unwrap_or_else(|_| {
            BatchReport { failed: vec![(PathBuf::new(), "the batch stopped unexpectedly".to_string())], ..BatchReport::default() }
        });
        reporting.finish(report, &shared);
    });
    s.sheets.batch.run = Some(Running { progress, cancel, at: None, percent: 0, worker: Some(worker) });
}

fn run_chain(chain: &Chain, session: Session, print: Option<Arc<NoisePrint>>, cancel: &AtomicBool) -> io::Result<Session> {
    let whole = Span::between(0, session.frames());
    catch_unwind(AssertUnwindSafe(|| chain.apply(session, whole, print, cancel).map(|(next, _)| next)))
        .unwrap_or_else(|_| Err(io::Error::other("an effect stopped unexpectedly")))
}

#[cfg(test)]
#[path = "sheet_tests.rs"]
mod tests;
