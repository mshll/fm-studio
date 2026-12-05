use super::*;
use fm_studio_engine::AudioData;
use std::sync::mpsc;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-recovery-{}-{name}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear old test dir");
    }
    dir
}

fn tone(frames: usize) -> Arc<Peaks> {
    let samples = (0..frames).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![samples]))))
}

fn meta() -> WaveMeta {
    WaveMeta { name: "take.wav".into(), path: PathBuf::from("C:/audio/take.wav"), format: Some("int24".into()), rate: 48_000 }
}

fn wave(peaks: &Arc<Peaks>) -> Want {
    Want { wave: Some((Arc::new(Session::single(peaks.clone(), "take")), meta())), multi: None }
}

fn autosave(r: &mut Recovery, want: Want) {
    let (tx, rx) = mpsc::channel();
    r.soon();
    r.tick(want, move || tx.send(()).expect("test is waiting"));
    rx.recv().expect("autosave finished");
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> =
        std::fs::read_dir(dir).expect("folder").flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

#[test]
fn a_live_folder_is_never_offered() {
    let data = temp("live");
    let r = Recovery::claim(&data).expect("claim");
    std::fs::write(r.dir.join(WAVE_META), b"{}").expect("write");

    assert!(found(&data).is_empty());
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_dirty_waveform_is_autosaved_and_reads_back() {
    let data = temp("wave");
    let mut r = Recovery::claim(&data).expect("claim");
    let peaks = tone(4_800);

    autosave(&mut r, wave(&peaks));
    let back = read(&r.dir);

    let (session, meta_back) = back.wave.expect("recovered waveform");
    assert_eq!(session.frames(), 4_800);
    assert_eq!(meta_back, meta());
    assert!(back.problems.is_empty());
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_source_without_a_file_is_written_once() {
    let data = temp("once");
    let mut r = Recovery::claim(&data).expect("claim");
    let peaks = tone(4_800);

    autosave(&mut r, wave(&peaks));
    autosave(&mut r, wave(&peaks));

    assert_eq!(files(&r.dir), vec!["lock", "src-0.wav", WAVE, WAVE_META]);
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn nothing_dirty_removes_the_snapshot() {
    let data = temp("clean");
    let mut r = Recovery::claim(&data).expect("claim");
    let peaks = tone(4_800);
    autosave(&mut r, wave(&peaks));

    autosave(&mut r, Want::default());

    assert!(!r.dir.join(WAVE).exists());
    assert!(!r.dir.join(WAVE_META).exists());
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn an_unchanged_want_starts_no_autosave() {
    let data = temp("settled");
    let mut r = Recovery::claim(&data).expect("claim");
    let peaks = tone(4_800);
    let want = wave(&peaks);
    let same = Want { wave: want.wave.clone(), multi: None };
    autosave(&mut r, want);

    r.tick(same, || panic!("nothing changed, so nothing is written"));

    assert!(!r.busy.load(Ordering::Acquire));
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_change_within_ten_seconds_waits() {
    let data = temp("throttle");
    let mut r = Recovery::claim(&data).expect("claim");
    autosave(&mut r, wave(&tone(4_800)));

    r.tick(wave(&tone(100)), || {});

    assert!(!r.busy.load(Ordering::Acquire));
    assert!(r.timer.load(Ordering::Acquire));
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_failed_autosave_is_tried_again() {
    let data = temp("retry");
    let mut r = Recovery::claim(&data).expect("claim");
    let peaks = tone(4_800);
    let want = wave(&peaks);
    let same = Want { wave: want.wave.clone(), multi: None };
    autosave(&mut r, want);
    *r.failed.lock().expect("lock") = Some("disk full".into());

    assert_eq!(r.problem().as_deref(), Some("disk full"));

    assert!(!r.settled(&same));
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn closing_removes_the_folder() {
    let data = temp("close");
    let r = Recovery::claim(&data).expect("claim");
    let dir = r.dir.clone();

    r.close();

    assert!(!dir.exists());
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_dead_folder_with_work_is_offered_and_an_empty_one_is_removed() {
    let data = temp("dead");
    let root = data.join(FOLDER);
    let (work, empty) = (root.join("1-1"), root.join("2-2"));
    for dir in [&work, &empty] {
        std::fs::create_dir_all(dir).expect("dir");
        std::fs::write(dir.join(LOCK), b"").expect("lock");
    }
    std::fs::write(work.join(TAKE_META), b"{}").expect("take");

    assert_eq!(found(&data), vec![work]);
    assert!(!empty.exists());
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn an_adopted_take_becomes_a_source_and_its_description_goes() {
    let data = temp("adopt");
    let mut r = Recovery::claim(&data).expect("claim");
    let take = tone(4_800);
    let backup = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.25; 4_800]]))));
    save_wav(&Session::single(backup, ""), WavFormat::Float32, &r.take_path()).expect("backup");
    r.start_take(&TakeMeta { target: TakeTarget::Waveform, at: 0, tracks: Vec::new(), rate: 48_000, latency_ms: 0.0 })
        .expect("describe");

    r.adopt_take(&take);
    autosave(&mut r, wave(&take));

    assert_eq!(files(&r.dir), vec!["lock", "src-0.wav", WAVE, WAVE_META]);
    assert_eq!(load(&r.dir.join("src-0.wav")).expect("adopted backup").data().sample(0, 100), 0.25);
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_short_backup_is_not_adopted() {
    let data = temp("short");
    let mut r = Recovery::claim(&data).expect("claim");
    save_wav(&Session::single(tone(100), ""), WavFormat::Float32, &r.take_path()).expect("backup");

    r.adopt_take(&tone(4_800));

    assert_eq!(files(&r.dir), vec!["lock"]);
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn wav_formats_round_trip_by_name() {
    for f in [WavFormat::Int16, WavFormat::Int24, WavFormat::Int32, WavFormat::Float32] {
        assert_eq!(parse_format(&format_name(f)), Some(f));
    }
    assert_eq!(parse_format("mp3"), None);
}
