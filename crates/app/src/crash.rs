use crate::{settings, update};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rune::{MessageButton, MessageDialog, MessageResult, Tx};
use std::backtrace::Backtrace;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread::ThreadId;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_URL: usize = 8000;
const TITLE_CHARS: usize = 120;
const LOG_LINES: usize = 50;
const LOG_BYTES: u64 = 64 * 1024;
const BACKTRACE: &str = "Backtrace:";
const LOG: &str = "Log (last lines):";
const SHORTENED: &str = "This report was shortened to fit the link. The full report is on your clipboard.";
const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');
const MEDIA: [&str; 10] = ["wav", "mp3", "flac", "ogg", "m4a", "aac", "aif", "aiff", "fmsession", "sesx"];
const MODULES: [&str; 4] = ["vst3", "dll", "so", "dylib"];
const UNIX_ROOTS: [&str; 18] = [
    "home", "Users", "tmp", "var", "Volumes", "private", "mnt", "media", "opt", "root", "run", "srv", "Applications", "Library", "usr",
    "etc", "nix", "snap",
];
const STOPS: [char; 7] = ['"', '\'', '<', '>', '|', '*', '?'];
const TRAILING: [char; 6] = ['.', ',', ':', ';', ')', ']'];

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

#[derive(Debug, PartialEq)]
pub struct Pending {
    pub files: Vec<PathBuf>,
    pub report: String,
}

pub struct Hook {
    pub dir: PathBuf,
    pub log: Option<PathBuf>,
    pub fatal: ThreadId,
    pub redactor: Redactor,
    pub os: String,
}

#[derive(Debug, PartialEq)]
pub struct Link {
    pub url: String,
    pub shortened: bool,
}

enum Choice {
    Report,
    Copy,
    Dismiss,
}

pub fn start() {
    if rune::is_headless() {
        return;
    }
    let Some(dir) = settings::data_dir().map(|d| d.join("crashes")) else { return };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!("could not create {}: {e}", dir.display());
        return;
    }
    let log = update::log_path();
    let redactor = Redactor::from_env();
    *PENDING.lock().unwrap_or_else(PoisonError::into_inner) = pending(&dir, log.as_deref(), &redactor);
    fm_studio_native::install_crash_handler(dir.join(format!("native-{}.txt", millis())));
    install(Hook { dir, log, fatal: std::thread::current().id(), redactor, os: os_name() });
}

pub fn offer<S: 'static>(tx: &mut Tx) {
    let Some(pending) = PENDING.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
    let answer = MessageDialog::warning("FM Studio closed unexpectedly last time.")
        .detail("Send a report to help fix it. It opens on GitHub, where you can read it before you submit it.")
        .button(MessageButton::default_action("Report on GitHub"))
        .button(MessageButton::new("Copy Report"))
        .button(MessageButton::cancel("Dismiss"))
        .try_show();
    let choice = match answer {
        MessageResult::Clicked(0) => Choice::Report,
        MessageResult::Clicked(1) => Choice::Copy,
        MessageResult::Clicked(_) | MessageResult::Dismissed => Choice::Dismiss,
        MessageResult::Unsupported => return,
    };
    act::<S>(pending, choice, tx);
}

fn act<S: 'static>(pending: Pending, choice: Choice, tx: &mut Tx) {
    let Pending { files, report } = pending;
    match choice {
        Choice::Report => {
            let link = issue_link(&report);
            if link.shortened {
                tx.copy(report);
            }
            let opened = tx.open_url_then(&link.url, move |_: &mut S, result, _| match result {
                Ok(()) => remove(&files),
                Err(e) => log::error!("Opening the crash report failed: {e}"),
            });
            if let Err(e) = opened {
                log::error!("The crash report link was refused: {e}");
            }
        }
        Choice::Copy => tx.copy_then(report, move |_: &mut S, result, _| match result {
            Ok(()) => remove(&files),
            Err(e) => log::error!("Copying the crash report failed: {e}"),
        }),
        Choice::Dismiss => remove(&files),
    }
}

fn remove(files: &[PathBuf]) {
    for file in files {
        if let Err(e) = std::fs::remove_file(file) {
            log::warn!("could not remove {}: {e}", file.display());
        }
    }
}

pub fn pending(dir: &Path, log: Option<&Path>, redactor: &Redactor) -> Option<Pending> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            log::warn!("could not read {}: {e}", dir.display());
            return None;
        }
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            (name.starts_with("panic-") || name.starts_with("native-")) && name.ends_with(".txt")
        })
        .collect();
    files.sort_by_key(|path| {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        (name.starts_with("panic-"), name)
    });
    let newest = files.last()?;
    let text = match std::fs::read_to_string(newest) {
        Ok(text) => text,
        Err(e) => {
            log::warn!("could not read {}: {e}", newest.display());
            return None;
        }
    };
    let native = newest.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("native-"));
    let report = if native { redactor.redact(&format!("{text}{}", log_section(log))) } else { text };
    Some(Pending { files, report })
}

pub fn install(hook: Hook) {
    let previous = std::panic::take_hook();
    let earlier = Mutex::new(None);
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        let message = info.payload_as_str().unwrap_or("Box<dyn Any>");
        let location = info.location().map(|l| l.to_string()).unwrap_or_default();
        let mut earlier = earlier.lock().unwrap_or_else(PoisonError::into_inner);
        if thread.id() == hook.fatal {
            let report = hook.report(name, message, &location, &Backtrace::force_capture().to_string(), earlier.take());
            let path = hook.dir.join(format!("panic-{}.txt", millis()));
            if let Err(e) = std::fs::write(&path, report) {
                log::error!("could not write {}: {e}", path.display());
            }
        } else {
            *earlier = Some(format!("{message} (thread '{name}', {location})"));
        }
        drop(earlier);
        previous(info);
    }));
}

impl Hook {
    pub fn report(&self, thread: &str, message: &str, location: &str, backtrace: &str, earlier: Option<String>) -> String {
        let title = message.lines().next().unwrap_or_default();
        let version = env!("CARGO_PKG_VERSION");
        let mut report = format!(
            "Crash: {title}\n\nVersion: {version}\nOS: {}\nThread: {thread}\nMessage: {message}\nLocation: {location}\n\n{BACKTRACE}\n{}\n",
            self.os,
            backtrace.trim_end()
        );
        if let Some(earlier) = earlier {
            report.push_str(&format!("\nEarlier panic: {earlier}\n"));
        }
        report.push_str(&log_section(self.log.as_deref()));
        self.redactor.redact(&report)
    }
}

fn log_section(log: Option<&Path>) -> String {
    let lines = log.map(log_tail).unwrap_or_default();
    if lines.is_empty() {
        return String::new();
    }
    format!("\n{LOG}\n{}\n", lines.join("\n"))
}

fn log_tail(path: &Path) -> Vec<String> {
    let read = || -> std::io::Result<String> {
        let mut file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(LOG_BYTES)))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    match read() {
        Ok(text) => {
            let lines: Vec<String> = text.lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect();
            lines[lines.len().saturating_sub(LOG_LINES)..].to_vec()
        }
        Err(e) => {
            log::warn!("could not read the log {}: {e}", path.display());
            Vec::new()
        }
    }
}

pub fn issue_link(report: &str) -> Link {
    let title: String = report.lines().next().unwrap_or("Crash").chars().take(TITLE_CHARS).collect();
    let base = format!("{}/issues/new?title={}&body=", update::REPO, encode(&title));
    let full = format!("{base}{}", encode(report));
    if full.len() < MAX_URL {
        return Link { url: full, shortened: false };
    }
    let body = shorten(report, MAX_URL - base.len());
    Link { url: format!("{base}{}", encode(&body)), shortened: true }
}

fn shorten(report: &str, budget: usize) -> String {
    let lines: Vec<&str> = report.lines().collect();
    let cost = |line: &str| encode(line).len() + "%0A".len();
    let mut total = cost(SHORTENED) + cost("") + lines.iter().map(|l| cost(l)).sum::<usize>();
    let mut keep = vec![true; lines.len()];
    let log = section(&lines, LOG);
    let backtrace = section(&lines, BACKTRACE);
    for i in log.chain(backtrace.rev()) {
        if total < budget {
            break;
        }
        keep[i] = false;
        total -= cost(lines[i]);
    }
    let kept: Vec<&str> = lines.iter().zip(&keep).filter(|(_, k)| **k).map(|(l, _)| *l).collect();
    let body = format!("{SHORTENED}\n\n{}", kept.join("\n"));
    let mut fitted = String::new();
    let mut used = 0;
    for c in body.chars() {
        used += encode(c.encode_utf8(&mut [0; 4])).len();
        if used >= budget {
            break;
        }
        fitted.push(c);
    }
    fitted
}

fn section(lines: &[&str], header: &str) -> std::ops::Range<usize> {
    let Some(start) = lines.iter().position(|l| *l == header).map(|i| i + 1) else { return 0..0 };
    let end = lines[start..].iter().position(|l| l.is_empty()).map_or(lines.len(), |n| start + n);
    start..end
}

fn encode(text: &str) -> String {
    utf8_percent_encode(&text.replace('\0', ""), UNRESERVED).to_string()
}

fn millis() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

fn os_name() -> String {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    match os_version() {
        Some(version) => format!("{os} {version} {arch}"),
        None => format!("{os} {arch}"),
    }
}

#[cfg(windows)]
fn os_version() -> Option<String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok()?;
    let major: u32 = key.get_value("CurrentMajorVersionNumber").ok()?;
    let minor: u32 = key.get_value("CurrentMinorVersionNumber").ok()?;
    let build: String = key.get_value("CurrentBuildNumber").ok()?;
    Some(format!("{major}.{minor}.{build}"))
}

#[cfg(target_os = "macos")]
fn os_version() -> Option<String> {
    let plist = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").ok()?;
    let after = plist.split("<key>ProductVersion</key>").nth(1)?;
    let value = after.split("<string>").nth(1)?.split("</string>").next()?;
    Some(value.trim().to_string())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn os_version() -> Option<String> {
    let release = std::fs::read_to_string("/etc/os-release").ok()?;
    let line = release.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="))?;
    Some(line.trim_matches('"').to_string())
}

#[derive(Debug, Clone)]
pub struct Redactor {
    pub home: Option<String>,
    pub user: Option<String>,
    pub ignore_case: bool,
}

impl Redactor {
    pub fn from_env() -> Self {
        let var = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
        if cfg!(windows) {
            Redactor { home: var("USERPROFILE"), user: var("USERNAME"), ignore_case: true }
        } else {
            Redactor { home: var("HOME"), user: var("USER"), ignore_case: false }
        }
    }

    pub fn redact(&self, text: &str) -> String {
        let fold = self.ignore_case;
        let mut text = text.to_string();
        if let Some(home) = &self.home {
            let parts: Vec<&str> = home.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
            let leading = home.starts_with(['\\', '/']);
            if !parts.is_empty() {
                text = rewrite(&text, |s, i| home_at(s, i, &parts, leading, fold).map(|n| (n, "~".to_string())));
            }
        }
        text = rewrite(&text, path_at);
        if let Some(user) = self.user.as_deref().filter(|u| u.chars().count() >= 2) {
            text = rewrite(&text, |s, i| word_at(s, i, user, fold).map(|n| (n, "<user>".to_string())));
        }
        text = rewrite(&text, quoted_at);
        rewrite(&text, media_at)
    }
}

fn rewrite(text: &str, mut at: impl FnMut(&str, usize) -> Option<(usize, String)>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        match at(text, i) {
            Some((len, with)) if len > 0 => {
                out.push_str(&with);
                i += len;
            }
            _ => {
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

fn before(text: &str, i: usize) -> Option<char> {
    text[..i].chars().next_back()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn prefix_len(text: &str, word: &str, fold: bool) -> Option<usize> {
    let mut chars = text.char_indices();
    let mut len = 0;
    for w in word.chars() {
        let (i, c) = chars.next()?;
        if c != w && !(fold && c.to_lowercase().eq(w.to_lowercase())) {
            return None;
        }
        len = i + c.len_utf8();
    }
    Some(len)
}

fn separator_len(text: &str) -> Option<usize> {
    if text.starts_with("\\\\") {
        Some(2)
    } else if text.starts_with(['\\', '/']) {
        Some(1)
    } else {
        None
    }
}

fn home_at(text: &str, at: usize, parts: &[&str], leading: bool, fold: bool) -> Option<usize> {
    if before(text, at).is_some_and(is_word) {
        return None;
    }
    let mut i = at;
    for (k, part) in parts.iter().enumerate() {
        if k > 0 || leading {
            i += separator_len(&text[i..])?;
        }
        i += prefix_len(&text[i..], part, fold)?;
    }
    if text[i..].chars().next().is_some_and(is_word) {
        return None;
    }
    Some(i - at)
}

fn word_at(text: &str, at: usize, word: &str, fold: bool) -> Option<usize> {
    if before(text, at).is_some_and(is_word) {
        return None;
    }
    let len = prefix_len(&text[at..], word, fold)?;
    if text[at + len..].chars().next().is_some_and(is_word) {
        return None;
    }
    Some(len)
}

fn path_at(text: &str, at: usize) -> Option<(usize, String)> {
    let prev = before(text, at);
    if prev.is_some_and(is_word) {
        return None;
    }
    let rest = &text[at..];
    let mut i = path_start(rest, prev)?;
    while let Some(c) = rest[i..].chars().next() {
        let stops = c.is_whitespace() || STOPS.contains(&c);
        if stops && !(c == ' ' && continues(&rest[i + 1..])) {
            break;
        }
        i += c.len_utf8();
    }
    let path = rest[..i].trim_end_matches(TRAILING);
    Some((path.len(), path_replacement(path)))
}

fn path_start(text: &str, prev: Option<char>) -> Option<usize> {
    let b = text.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') {
        return Some(3);
    }
    if text.starts_with("\\\\?\\") {
        return Some(4);
    }
    if text.starts_with("\\\\") && prev.is_none_or(|c| !matches!(c, '\\' | '/')) && b.get(2).is_some_and(u8::is_ascii_alphanumeric) {
        return Some(2);
    }
    if text.starts_with("~/") || text.starts_with("~\\") {
        return Some(2);
    }
    let rest = text.strip_prefix('/').filter(|_| prev.is_none_or(|c| !matches!(c, '/' | '\\' | '.' | ':' | '~' | '-')))?;
    let root = rest.split('/').next()?;
    (UNIX_ROOTS.contains(&root) && rest[root.len()..].starts_with('/')).then_some(1)
}

fn continues(text: &str) -> bool {
    let end = text.find(|c: char| c.is_whitespace() || STOPS.contains(&c)).unwrap_or(text.len());
    let chunk = text[..end].trim_end_matches(TRAILING);
    !chunk.is_empty() && path_start(chunk, None).is_none() && (chunk.contains(['\\', '/']) || extension(without_position(chunk)).is_some_and(|e| known(&e)))
}

fn without_position(path: &str) -> &str {
    let mut path = path;
    while let Some((head, tail)) = path.rsplit_once(':')
        && !tail.is_empty()
        && tail.chars().all(|c| c.is_ascii_digit())
    {
        path = head;
    }
    path
}

fn extension(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    let valid = !stem.is_empty()
        && (1..=10).contains(&ext.len())
        && ext.starts_with(|c: char| c.is_ascii_alphabetic())
        && ext.chars().all(|c| c.is_ascii_alphanumeric());
    valid.then(|| ext.to_ascii_lowercase())
}

fn known(ext: &str) -> bool {
    ext == "rs" || MEDIA.contains(&ext) || MODULES.contains(&ext)
}

fn is_module(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    MODULES.iter().any(|m| lower.ends_with(&format!(".{m}"))) || lower.contains(".so.")
}

fn path_replacement(path: &str) -> String {
    let unified = path.replace("\\\\", "/").replace('\\', "/");
    if let Some(source) = source_tail(&unified) {
        return source;
    }
    let parts: Vec<&str> = unified.split('/').collect();
    match parts.iter().rposition(|p| is_module(p)) {
        Some(k) => format!("<path>/{}", parts[k..].join("/")),
        None => "<path>".to_string(),
    }
}

fn source_tail(path: &str) -> Option<String> {
    let file = without_position(path);
    if !file.ends_with(".rs") {
        return None;
    }
    let position = &path[file.len()..];
    let after = |marker: &str| file.find(marker).map(|k| &file[k + marker.len()..]);
    let tail = after("/registry/src/")
        .and_then(|rest| rest.split_once('/').map(|(_, t)| t))
        .or_else(|| after("/git/checkouts/").and_then(|rest| rest.splitn(3, '/').nth(2)))
        .or_else(|| after("/rustlib/src/rust/"))
        .or_else(|| file.find("/crates/").map(|k| &file[k + 1..]));
    Some(match tail {
        Some(tail) => format!("{tail}{position}"),
        None => format!("<path>/{}{position}", file.rsplit('/').next().unwrap_or_default()),
    })
}

fn quoted_at(text: &str, at: usize) -> Option<(usize, String)> {
    let inner = text[at..].strip_prefix('"')?;
    let end = inner.find(['"', '\n'])?;
    if !inner[end..].starts_with('"') {
        return None;
    }
    let name = &inner[..end];
    let ext = extension(name).filter(|e| e != "rs" && !MODULES.contains(&e.as_str()))?;
    let original = &name[name.len() - ext.len()..];
    Some((end + 2, format!("\"<file>.{original}\"")))
}

fn media_at(text: &str, at: usize) -> Option<(usize, String)> {
    let is_name = |c: char| is_word(c) || matches!(c, '-' | '.');
    if before(text, at).is_some_and(is_name) || !text[at..].starts_with(is_word) {
        return None;
    }
    let run_end = text[at..].find(|c: char| !is_name(c)).map_or(text.len(), |n| at + n);
    let run = &text[at..run_end];
    let lower = run.to_ascii_lowercase();
    MEDIA.iter().find_map(|ext| {
        let dotted = format!(".{ext}");
        let k = lower.find(&dotted).filter(|&k| k > 0)?;
        let end = k + dotted.len();
        if run[end..].starts_with(|c: char| c.is_alphanumeric()) {
            return None;
        }
        Some((end, format!("<file>.{}", &run[k + 1..end])))
    })
}

#[cfg(test)]
#[path = "crash_tests.rs"]
mod tests;
