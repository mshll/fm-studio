use fm_studio_engine::{load, load_session};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

struct Running {
    child: Child,
    lines: std::io::Lines<BufReader<ChildStdout>>,
}

impl Running {
    fn start(data: &Path, scene: &str) -> Running {
        let snap = data.with_extension("png");
        let mut child = Command::new(env!("CARGO_BIN_EXE_fm-studio"))
            .args(["--scene", scene, "--snap"])
            .arg(&snap)
            .args(["--at", "120", "--realtime"])
            .env("FM_STUDIO_DATA_DIR", data)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start fm-studio");
        let stdout = child.stdout.take().expect("piped stdout");
        Running { child, lines: BufReader::new(stdout).lines() }
    }

    fn wait_for(&mut self, prefix: &str) -> String {
        self.lines
            .by_ref()
            .map_while(Result::ok)
            .find(|line| line.starts_with(prefix))
            .unwrap_or_else(|| panic!("fm-studio ended without printing {prefix}"))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Err(e) = self.child.kill() {
            eprintln!("could not stop fm-studio: {e}");
        }
        if let Err(e) = self.child.wait() {
            eprintln!("could not reap fm-studio: {e}");
        }
    }
}

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-crash-{}-{name}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear old test data");
    }
    dir
}

fn folders(data: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(data.join("Recovery"))
        .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
        .unwrap_or_default()
}

fn crash(data: &Path, scene: &str) -> PathBuf {
    let mut run = Running::start(data, scene);
    run.wait_for("READY");
    drop(run);
    let found = folders(data);
    assert_eq!(found.len(), 1, "one recovery folder after the crash: {found:?}");
    found.into_iter().next().unwrap_or_default()
}

fn recover(data: &Path, crashed: &Path) -> Vec<(String, String)> {
    let mut run = Running::start(data, "crash-recover");
    let line = run.wait_for("RECOVERED");
    run.wait_for("READY");
    assert!(!crashed.exists(), "the crashed folder is removed once the recovered work is autosaved");
    let own = folders(data);
    assert_eq!(own.len(), 1, "only the new folder is left: {own:?}");
    for path in ["waveform.fmsession", "multitrack.fmsession"].map(|n| own[0].join(n)).iter().filter(|p| p.exists()) {
        load_session(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }
    line.split_whitespace()
        .skip(1)
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn value(fields: &[(String, String)], key: &str) -> String {
    fields.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).unwrap_or_else(|| panic!("no {key} in {fields:?}"))
}

#[test]
fn an_edit_survives_a_crash_and_comes_back_unsaved() {
    let data = data_dir("edit");
    let folder = crash(&data, "crash-edit");

    let session = load_session(&folder.join("waveform.fmsession")).expect("autosaved waveform");
    assert_eq!(session.frames(), 5 * 48_000);

    let fields = recover(&data, &folder);
    assert_eq!(value(&fields, "wave_frames"), (5 * 48_000).to_string());
    assert_eq!(value(&fields, "wave_dirty"), "true");
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_take_survives_a_crash_and_lands_where_it_was_recorded() {
    let data = data_dir("record");
    let folder = crash(&data, "crash-record");

    let session = load_session(&folder.join("multitrack.fmsession")).expect("autosaved session");
    let take = load(&folder.join("take.wav")).expect("take backup");
    assert_eq!(take.data().rate, session.rate);
    assert!(take.data().frames() >= session.rate as usize, "{} frames backed up", take.data().frames());

    let fields = recover(&data, &folder);
    let shift = (25 * 44_100 + 500) / 1000;
    assert_eq!(value(&fields, "rate"), "44100");
    assert_eq!(value(&fields, "take_at"), (44_100 - shift).to_string());
    assert!(value(&fields, "take_len").parse::<usize>().is_ok_and(|len| len >= 44_100));
    assert_eq!(value(&fields, "multi_dirty"), "true");
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_take_that_landed_right_before_a_crash_comes_back() {
    let data = data_dir("landed");
    let folder = crash(&data, "crash-landed");

    let session = load_session(&folder.join("waveform.fmsession")).expect("autosaved waveform");
    assert_eq!(session.frames(), 3 * 48_000);
    let names: Vec<String> = std::fs::read_dir(&folder).expect("folder").flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(names.iter().any(|n| n.starts_with("take-") && n.ends_with(".json")), "a landed take record in {names:?}");

    let fields = recover(&data, &folder);
    let frames: usize = value(&fields, "wave_frames").parse().expect("frames");
    assert!(frames >= 4 * 48_000, "{frames} frames: the 3 s file lacks the take recorded at its end");
    assert_eq!(value(&fields, "wave_dirty"), "true");
    std::fs::remove_dir_all(&data).expect("clean up");
}
