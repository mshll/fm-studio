use super::*;
use std::panic::PanicHookInfo;
use std::sync::Arc;
use std::time::Duration;

static HOOKS: Mutex<()> = Mutex::new(());

type PanicHook = Box<dyn Fn(&PanicHookInfo<'_>) + Sync + Send>;

fn windows_user() -> Redactor {
    Redactor { home: Some(r"C:\Users\Dana".into()), user: Some("Dana".into()), ignore_case: true }
}

fn unix_user() -> Redactor {
    Redactor { home: Some("/home/dana".into()), user: Some("dana".into()), ignore_case: false }
}

fn nobody() -> Redactor {
    Redactor { home: None, user: None, ignore_case: true }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-crash-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn decode(text: &str) -> String {
    percent_encoding::percent_decode_str(text).decode_utf8().expect("utf-8").into_owned()
}

fn query(link: &str) -> (url::Url, String, String) {
    let url = url::Url::parse(link).expect("valid url");
    let raw = url.query().expect("query").to_string();
    let mut title = None;
    let mut body = None;
    for pair in raw.split('&') {
        match pair.split_once('=') {
            Some(("title", v)) => title = Some(decode(v)),
            Some(("body", v)) => body = Some(decode(v)),
            other => panic!("unexpected query part {other:?}"),
        }
    }
    (url, title.expect("title"), body.expect("body"))
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !is_word(c)).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

fn hidden(r: &Redactor, input: &str, secret: &str, expected: &str) {
    let out = r.redact(input);
    assert_eq!(out, expected, "{input}");
    let kept = words(&out);
    let leaked: Vec<String> = words(secret).into_iter().filter(|w| kept.contains(w)).collect();
    assert!(leaked.is_empty(), "{input} kept {leaked:?}");
}

#[test]
fn home_dir_becomes_tilde_in_either_slash_style_and_any_case() {
    let r = windows_user();
    assert_eq!(r.redact(r"home is C:\Users\Dana."), "home is ~.");
    assert_eq!(r.redact("home is c:/users/DANA"), "home is ~");
    assert_eq!(r.redact(r#"home: "C:\\Users\\Dana""#), r#"home: "~""#);
}

#[test]
fn home_dir_match_is_case_sensitive_off_windows() {
    let r = unix_user();
    assert_eq!(r.redact("in /home/dana now"), "in ~ now");
    assert_eq!(r.redact("in /HOME/DANA now"), "in <path>");
}

#[test]
fn user_name_is_replaced_only_as_a_whole_word() {
    let r = Redactor { home: None, user: Some("MSHL".into()), ignore_case: true };
    assert_eq!(r.redact("signed in as mshl, repo mshll/fm-studio"), "signed in as <user>, repo mshll/fm-studio");
}

#[test]
fn paths_under_home_are_replaced_whole() {
    let r = windows_user();
    assert_eq!(r.redact(r"open C:\Users\Dana\Music\Interview.wav failed"), "open <path>");
    assert_eq!(r.redact(r#"Err("C:\\Users\\Dana\\Music\\a.wav")"#), r#"Err("<path>")"#);
    assert_eq!(unix_user().redact("open /home/dana/Music/a.wav: denied"), "open <path>: denied");
}

#[test]
fn a_path_runs_to_the_end_of_the_line_even_with_spaces() {
    let r = windows_user();
    let dad = r"C:\Users\Dana\Music\My Dad Interview.wav failed";
    hidden(&r, &format!("open {dad}"), dad, "open <path>");
    hidden(&r, r"open D:\Radio Shows 2024\ep1.wav", r"D:\Radio Shows 2024\ep1.wav", "open <path>");
    let drive = r"C:\Users\Dana\OneDrive - Contoso Ltd\Shows\Ep 1 Final Mix.wav";
    hidden(&r, drive, drive, "<path>");
    hidden(&r, "open d:/radio shows/Ep 1.wav now", "d:/radio shows/Ep 1.wav now", "open <path>");
    let tapes = r"D:\My Music\Old Tapes\take 3.wav failed (os error 2)";
    hidden(&r, &format!("open {tapes}"), tapes, "open <path>");
    let unix = "/home/dana/Mobile Documents/My Show/Ep 1 Final Mix.wav";
    hidden(&unix_user(), unix, unix, "<path>");
}

#[test]
fn any_rooted_unix_path_is_a_path() {
    for root in ["data", "storage", "srv", "mnt", "media", "opt"] {
        let path = format!("/{root}/music/Mom Birthday/x.wav");
        hidden(&nobody(), &format!("open {path}"), &path, "open <path>");
    }
}

#[test]
fn a_path_ends_at_its_closing_quote_or_a_colon_and_space() {
    let r = nobody();
    hidden(&r, r#"Err("D:\\My Music\\a b.wav") then"#, r"My Music\\a b", r#"Err("<path>") then"#);
    hidden(&r, r"open 'D:\Dad Tapes\a.wav' later", r"Dad Tapes\a", "open '<path>' later");
    hidden(&r, "open /home/x/My Show.wav: denied", "home/x/My Show", "open <path>: denied");
}

#[test]
fn drive_unc_verbatim_and_unix_paths_are_replaced() {
    let r = Redactor { home: None, user: None, ignore_case: false };
    assert_eq!(r.redact(r"\\nas\share\music\x.flac gone"), "<path>");
    assert_eq!(r.redact(r"\\?\C:\Work\x gone"), "<path>");
    assert_eq!(r.redact("/Users/dana/x and /tmp/fm/a"), "<path>");
    assert_eq!(r.redact("/rustc/abc123/library/std/src/panicking.rs:12:5"), "/rustc/abc123/library/std/src/panicking.rs:12:5");
    assert_eq!(r.redact("see https://github.com/mshll/fm-studio/issues"), "see https://github.com/mshll/fm-studio/issues");
    assert_eq!(r.redact("1/2/3 at 4 KB/s"), "1/2/3 at 4 KB/s");
}

#[test]
fn paths_right_after_punctuation_are_still_replaced() {
    let r = nobody();
    assert_eq!(r.redact(r"key:D:\Tapes\x.wav"), "key:<path>");
    assert_eq!(r.redact("file:///C:/Work/x.wav"), "file:///<path>");
    assert_eq!(r.redact("a=/tmp/x"), "a=<path>");
    assert_eq!(r.redact("b-/tmp/y"), "b-/tmp/y");
}

#[test]
fn source_paths_keep_their_repo_relative_tail() {
    let r = windows_user();
    assert_eq!(r.redact(r"at C:\Users\Dana\src\fm\crates\engine\src\player.rs:42:9"), "at crates/engine/src/player.rs:42:9");
    assert_eq!(
        r.redact(r"at C:\Users\Dana\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\velopack-1.2.161\src\lib.rs:7"),
        "at velopack-1.2.161/src/lib.rs:7"
    );
    assert_eq!(
        r.redact(r"at C:\Users\Dana\.cargo\git\checkouts\rune-c9b805e9ed8a3730\2a6675f\crates\rune\src\app.rs:3:1"),
        "at crates/rune/src/app.rs:3:1"
    );
    assert_eq!(unix_user().redact("at /home/dana/work/main.rs:1"), "at <path>/main.rs:1");
}

#[test]
fn plugin_modules_keep_their_names_only_without_a_path() {
    let r = nobody();
    assert_eq!(r.redact(r"in C:\Program Files\Common Files\VST3\Echo.vst3\Contents\x86_64-win\Echo.vst3 at 0x1"), "in <path>");
    assert_eq!(r.redact("/Library/Audio/Plug-Ins/VST3/Echo.vst3/Contents/MacOS/Echo"), "<path>");
    assert_eq!(r.redact("module Echo.vst3 +0x10, libfoo.so, x.dylib"), "module Echo.vst3 +0x10, libfoo.so, x.dylib");
}

#[test]
fn bare_media_and_session_names_lose_their_stem() {
    let r = nobody();
    assert_eq!(r.redact("saved Interview_final.WAV and talk.mp3."), "<file>.WAV <file>.mp3.");
    assert_eq!(r.redact("opened Sunday-show.fmsession, old.sesx and a.aiff"), "<file>.fmsession, <file>.sesx <file>.aiff");
    assert_eq!(r.redact("a.wave stays"), "a.wave stays");
}

#[test]
fn a_bare_media_name_is_cut_back_to_the_nearest_delimiter() {
    let r = nobody();
    hidden(&r, "saved My Song.mp3", "My Song", "<file>.mp3");
    hidden(&r, "[INFO] saved My Song.mp3", "My Song", "[INFO] <file>.mp3");
    hidden(&r, "[fm-studio:42] [10:00:00] [INFO] saved My Song.mp3", "My Song", "[fm-studio:42] [10:00:00] [INFO] <file>.mp3");
    hidden(&r, "opened 'take 3.wav'", "take 3", "opened '<file>.wav'");
    hidden(&r, "Message: saved Dad's Song.wav (copy)", "Dad's Song", "Message: <file>.wav (copy)");
    hidden(&r, "x=Mom Birthday.flac", "Mom Birthday", "x=<file>.flac");
}

#[test]
fn quoted_names_in_log_lines_lose_their_stem() {
    let r = nobody();
    assert_eq!(r.redact(r#"[INFO] opened "take 3.wav" and "Notes for Mom.txt""#), r#"[INFO] opened "<file>.wav" and "<file>.txt""#);
    assert_eq!(r.redact(r#"loaded "Echo.vst3"; said "hello there""#), r#"loaded "Echo.vst3"; said "hello there""#);
    assert_eq!(r.redact("read 'Notes for Mom.txt' and 'it'"), "read '<file>.txt' and 'it'");
}

fn hook(dir: &Path, log: Option<PathBuf>, launch: u128) -> Hook {
    Hook { dir: dir.to_path_buf(), log, launch, redactor: Redactor::from_env(), os: os_name() }
}

fn with_hook(hook: Hook, panics: impl FnOnce()) {
    let _serial = HOOKS.lock().unwrap_or_else(PoisonError::into_inner);
    let original: Arc<PanicHook> = Arc::new(std::panic::take_hook());
    let inner = original.clone();
    std::panic::set_hook(Box::new(move |info| inner(info)));
    install(hook);
    panics();
    drop(std::panic::take_hook());
    std::panic::set_hook(Box::new(move |info| original(info)));
}

fn panic_on(name: &str, message: String) {
    let thread = std::thread::Builder::new().name(name.into()).spawn(move || std::panic::panic_any(message));
    assert!(thread.expect("spawn").join().is_err());
}

fn caught(message: String) {
    assert!(std::panic::catch_unwind(move || std::panic::panic_any(message)).is_err());
}

fn reports(dir: &Path, marker: &str) -> Vec<String> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir).expect("dir").map(|e| e.expect("entry").path()).collect();
    names.sort();
    names
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "txt"))
        .map(|p| std::fs::read_to_string(p).expect("report"))
        .filter(|r| r.contains(marker))
        .collect()
}

#[test]
fn a_fatal_panic_writes_a_redacted_report_that_round_trips_through_the_issue_link() {
    let dir = temp("fatal");
    let log = dir.join("app.log");
    let mut redactor = Redactor::from_env();
    let home = redactor.home.clone().expect("a home dir");
    let user = redactor.user.get_or_insert_with(|| "Dana".into()).clone();
    let marker = format!("crash-marker-{}", std::process::id());
    let lines: Vec<String> = (0..60).map(|i| format!("[INFO] line {i} opened \"Song {i}.mp3\"")).collect();
    std::fs::write(&log, lines.join("\n")).expect("log");
    let sep = std::path::MAIN_SEPARATOR;
    let message = format!("{marker} by {user}: {home}{sep}Music{sep}Secret Interview.wav in Echo.vst3");
    with_hook(Hook { redactor, ..hook(&dir, Some(log.clone()), 1) }, || panic_on("main", message));
    let found = reports(&dir, &marker);
    assert_eq!(found.len(), 1);
    let report = &found[0];
    let lower = report.to_lowercase();
    assert!(report.starts_with(&format!("Crash: {marker} by <user>: <path>\n")), "{report}");
    assert!(!lower.contains(&home.to_lowercase()), "{report}");
    assert!(!report.split(|c: char| !is_word(c)).any(|w| w.to_lowercase() == user.to_lowercase()), "{report}");
    assert!(!report.contains("Secret Interview"), "{report}");
    assert!(!report.contains("Song 59"), "{report}");
    assert!(report.contains("[INFO] line 59 opened \"<file>.mp3\""), "{report}");
    assert!(!report.contains("line 9 opened"), "only the last 50 log lines: {report}");
    assert!(report.contains(&format!("Version: {}\n", env!("CARGO_PKG_VERSION"))));
    assert!(report.contains("Thread: main\n"), "{report}");
    assert!(report.lines().any(|l| l.starts_with("Location: crates") && l.contains("crash_tests.rs:")), "{report}");
    assert!(report.contains(&format!("\n{BACKTRACE}\n")));
    let link = issue_link(report);
    assert!(link.url.len() < MAX_URL, "{}", link.url.len());
    let (url, title, body) = query(&link.url);
    assert_eq!(url.host_str(), Some("github.com"));
    assert_eq!(url.path(), "/mshll/fm-studio/issues/new");
    assert_eq!(title, report.lines().next().expect("title"));
    match body.strip_prefix(&format!("{SHORTENED}\n\n")) {
        Some(kept) => {
            assert!(link.shortened);
            let lines: Vec<&str> = report.lines().collect();
            assert!(kept.lines().all(|l| lines.contains(&l)), "{kept}");
            assert!(kept.starts_with(&format!("Crash: {marker}")));
        }
        None => assert_eq!(&body, report),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_report_that_fits_round_trips_through_the_issue_link_unchanged() {
    let dir = temp("round-trip");
    let hook = hook(&dir, None, 1);
    let report = hook.report("main", "index out of bounds: \"a.wav\" & 100% = ?", "crates/app/src/x.rs:1:2", "   0: main\n");
    let link = issue_link(&report);
    assert!(!link.shortened);
    let (_, title, body) = query(&link.url);
    assert_eq!(title, "Crash: index out of bounds: \"<file>.wav\" & 100% = ?");
    assert_eq!(body, report);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_caught_panic_followed_by_a_normal_quit_leaves_nothing_to_offer() {
    let dir = temp("caught");
    let marker = format!("caught-marker-{}", std::process::id());
    with_hook(hook(&dir, None, 7), || caught(marker.clone()));
    assert_eq!(reports(&dir, &marker).len(), 1);
    discard(&dir, 7);
    assert_eq!(pending(&dir, None, &windows_user()), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_quit_keeps_the_reports_of_other_launches() {
    let dir = temp("other-launch");
    std::fs::write(dir.join("panic-6-0.txt"), "Crash: before\n").expect("write");
    std::fs::write(dir.join("panic-1000.txt"), "Crash: older build\n").expect("write");
    discard(&dir, 7);
    assert_eq!(pending(&dir, None, &windows_user()).expect("pending").files.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_panic_without_a_quit_is_offered_next_launch() {
    let dir = temp("unquit");
    let marker = format!("unquit-marker-{}", std::process::id());
    with_hook(hook(&dir, None, 7), || caught(marker.clone()));
    let found = pending(&dir, None, &windows_user()).expect("pending");
    assert!(found.report.contains(&format!("Crash: {marker}")), "{}", found.report);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_panic_on_another_thread_writes_a_report_too() {
    let dir = temp("worker");
    let marker = format!("worker-marker-{}", std::process::id());
    with_hook(hook(&dir, None, 7), || panic_on("audio", marker.clone()));
    let found = reports(&dir, &marker);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("Thread: audio\n"), "{}", found[0]);
    discard(&dir, 7);
    assert!(reports(&dir, &marker).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

fn written(dir: &Path, name: &str, text: &str, age: u64) {
    let path = dir.join(name);
    std::fs::write(&path, text).expect("write");
    let file = std::fs::File::options().write(true).open(&path).expect("open");
    file.set_modified(SystemTime::now() - Duration::from_secs(age)).expect("mtime");
}

#[test]
fn the_newest_report_wins_and_lists_the_others() {
    let dir = temp("pending");
    written(&dir, "native-1.txt", "Crash: exception 0xC0000005 in Echo.vst3\n", 0);
    written(&dir, "panic-1-0.txt", "Crash: caught first\n\nMessage: x\n", 20);
    written(&dir, "panic-1-1.txt", "Crash: caught second\n", 10);
    std::fs::write(dir.join("notes.md"), "x").expect("write");
    let found = pending(&dir, None, &windows_user()).expect("pending");
    assert_eq!(found.report, format!("Crash: exception 0xC0000005 in Echo.vst3\n\n{OTHERS}\nCrash: caught second\nCrash: caught first\n"));
    assert_eq!(found.files.len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_newer_panic_wins_over_an_older_native_report() {
    let dir = temp("pending-panic");
    written(&dir, "native-1.txt", "Crash: exception\n", 30);
    written(&dir, "panic-2-0.txt", "Crash: new\n", 0);
    let found = pending(&dir, None, &windows_user()).expect("pending");
    assert_eq!(found.report, format!("Crash: new\n\n{OTHERS}\nCrash: exception\n"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_native_report_is_redacted_and_gets_the_log() {
    let dir = temp("native");
    let log = dir.join("app.log");
    std::fs::write(&log, r"[INFO] loading C:\Users\Dana\VST3\Echo.vst3").expect("log");
    std::fs::write(dir.join("native-1.txt"), "Crash: exception 0xC0000005 in Echo.vst3\n\nModule: Echo.vst3 +0x10\n").expect("write");
    let found = pending(&dir, Some(&log), &windows_user()).expect("pending");
    assert_eq!(
        found.report,
        format!("Crash: exception 0xC0000005 in Echo.vst3\n\nModule: Echo.vst3 +0x10\n\n{LOG}\n[INFO] loading <path>\n")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn no_reports_means_nothing_to_offer() {
    let dir = temp("empty");
    assert_eq!(pending(&dir, None, &windows_user()), None);
    let _ = std::fs::remove_dir_all(&dir);
}

fn sample(backtrace_frames: usize, log_lines: usize) -> String {
    let frames: Vec<String> =
        (0..backtrace_frames).map(|i| format!("  {i}: fm_studio::frame_{i}\n             at crates/app/src/x.rs:{i}")).collect();
    let log: Vec<String> = (0..log_lines).map(|i| format!("[INFO] log line {i} with ümlaut & = ? # signs")).collect();
    format!("Crash: boom\n\nVersion: 1\nThread: main\n\n{BACKTRACE}\n{}\n\n{LOG}\n{}\n", frames.join("\n"), log.join("\n"))
}

#[test]
fn an_oversized_log_is_trimmed_from_its_oldest_line() {
    let report = sample(5, 400);
    let link = issue_link(&report);
    assert!(link.shortened);
    assert!(link.url.len() < MAX_URL, "{}", link.url.len());
    assert!(link.url.len() > MAX_URL - 200, "the budget is used: {}", link.url.len());
    let (_, title, body) = query(&link.url);
    assert_eq!(title, "Crash: boom");
    assert!(body.starts_with(SHORTENED));
    assert!(body.contains("fm_studio::frame_4"));
    assert!(body.contains("log line 399 "));
    assert!(!body.contains("log line 0 "));
}

#[test]
fn a_huge_backtrace_loses_its_bottom_frames_after_the_log() {
    let report = sample(400, 20);
    let link = issue_link(&report);
    assert!(link.shortened);
    assert!(link.url.len() < MAX_URL);
    let (_, _, body) = query(&link.url);
    assert!(!body.contains("log line"));
    assert!(body.contains("fm_studio::frame_0\n"));
    assert!(!body.contains("fm_studio::frame_399"));
}

#[test]
fn a_huge_message_is_cut_to_fit() {
    let report = format!("Crash: x\n\nMessage: {}\n", "é".repeat(5000));
    let link = issue_link(&report);
    assert!(link.shortened);
    assert!(link.url.len() < MAX_URL);
    let (_, _, body) = query(&link.url);
    assert!(body.starts_with(SHORTENED));
}

#[test]
fn the_link_uses_only_characters_rune_accepts() {
    let link = issue_link("Crash: a\0b \"q\" <t> {x} [y] | ^ ` \\ % +\nnext");
    assert!(link.url.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~%:/?&=".contains(&b)), "{}", link.url);
    assert!(!link.url.contains("%00"));
}

struct Probe;

fn probe_view(_: &Probe, _: &mut rune::Cx<Probe>) -> rune::El {
    rune::el()
}

fn acted(name: &str, report: &str, choice: Choice) -> (Vec<String>, Option<String>, bool) {
    let dir = temp(name);
    let file = dir.join("panic-1.txt");
    std::fs::write(&file, report).expect("write");
    let clipboard = rune::clipboard::memory();
    let mut rt = rune::Runtime::new(Probe, probe_view, (100.0, 100.0), rune::Env::new(true, 1.0));
    rt.use_clipboard(&clipboard);
    rt.frame(0.0);
    let pending = Pending { files: vec![file.clone()], report: report.to_string() };
    rt.update(|_, tx| act::<Probe>(pending, choice, tx));
    rt.frame(0.0);
    rt.frame(0.0);
    let kept = file.exists();
    let _ = std::fs::remove_dir_all(&dir);
    (rt.take_url_requests(), clipboard.text().map(|t| t.to_string()), kept)
}

#[test]
fn report_opens_the_issue_link_and_removes_the_report() {
    let report = "Crash: boom\n\nMessage: boom\n";
    let (urls, copied, kept) = acted("act-report", report, Choice::Report);
    assert_eq!(urls, vec![issue_link(report).url]);
    assert_eq!(copied, None);
    assert!(!kept);
}

#[test]
fn reporting_a_shortened_report_also_copies_it_whole() {
    let report = sample(5, 400);
    let (urls, copied, kept) = acted("act-long", &report, Choice::Report);
    assert_eq!(urls, vec![issue_link(&report).url]);
    assert_eq!(copied.as_deref(), Some(report.as_str()));
    assert!(!kept);
}

#[test]
fn copy_puts_the_report_on_the_clipboard_and_removes_it() {
    let (urls, copied, kept) = acted("act-copy", "Crash: boom\n", Choice::Copy);
    assert!(urls.is_empty());
    assert_eq!(copied.as_deref(), Some("Crash: boom\n"));
    assert!(!kept);
}

#[test]
fn dismiss_removes_the_report_without_sending_anything() {
    let (urls, copied, kept) = acted("act-dismiss", "Crash: boom\n", Choice::Dismiss);
    assert!(urls.is_empty());
    assert_eq!(copied, None);
    assert!(!kept);
}
