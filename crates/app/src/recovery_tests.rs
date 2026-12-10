use super::*;
use fm_studio_engine::{AudioData, Clip};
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

fn take_meta() -> TakeMeta {
    TakeMeta {
        target: TakeTarget::Waveform,
        at: 0,
        tracks: Vec::new(),
        rate: 48_000,
        latency_ms: 0.0,
        file: None,
        limit: None,
        document: None,
    }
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
fn a_failed_autosave_keeps_the_description_of_a_landed_take() {
    let data = temp("failed-take");
    let mut r = Recovery::claim(&data).expect("claim");
    let take = backed_up(&mut r, 4_800);
    let want = wave(&take);
    let same = Want { wave: want.wave.clone(), multi: None };
    r.adopt_take(&take);
    let landed = std::mem::take(&mut *r.landing.lock().expect("landing"));
    autosave(&mut r, want);
    *r.landing.lock().expect("landing") = landed;
    *r.failed.lock().expect("lock") = Some("disk full".into());

    r.tick(same, || {});

    assert!(r.dir.join(landed_meta(0)).is_file());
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
    r.start_take(&take_meta()).expect("describe");

    r.adopt_take(&take);
    autosave(&mut r, wave(&take));

    assert_eq!(files(&r.dir), vec!["lock", "src-0.wav", WAVE, WAVE_META]);
    assert_eq!(load(&r.dir.join("src-0.wav")).expect("adopted backup").data().sample(0, 100), 0.25);
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_short_backup_with_no_description_is_removed() {
    let data = temp("short");
    let mut r = Recovery::claim(&data).expect("claim");
    save_wav(&Session::single(tone(100), ""), WavFormat::Float32, &r.take_path()).expect("backup");

    r.adopt_take(&tone(4_800));

    assert_eq!(files(&r.dir), vec!["lock"]);
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

fn short_backed_up(r: &mut Recovery) -> Arc<Peaks> {
    save_wav(&Session::single(tone(100), ""), WavFormat::Float32, &r.take_path()).expect("backup");
    r.start_take(&take_meta()).expect("describe");
    tone(4_800)
}

#[test]
fn a_short_take_survives_a_crash_before_the_next_autosave() {
    let data = temp("short-crash");
    let mut r = Recovery::claim(&data).expect("claim");
    let take = short_backed_up(&mut r);
    let dir = r.dir.clone();

    r.adopt_take(&take);
    drop(r);

    assert_eq!(found(&data), vec![dir.clone()]);
    let back = read(&dir);
    assert!(back.problems.is_empty(), "{:?}", back.problems);
    assert_eq!(back.takes.iter().map(|(p, _)| p.data().frames()).collect::<Vec<_>>(), [100]);
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_short_take_autosaved_comes_back_once_and_whole() {
    let data = temp("short-saved");
    let mut r = Recovery::claim(&data).expect("claim");
    let take = short_backed_up(&mut r);
    r.adopt_take(&take);
    autosave(&mut r, wave(&take));
    let dir = r.dir.clone();
    drop(r);

    let back = read(&dir);

    assert!(landed_records(&dir).is_empty());
    assert!(back.takes.is_empty());
    assert_eq!(back.wave.expect("autosaved waveform").0.frames(), 4_800);
    assert_eq!(load(&dir.join("src-0.wav")).expect("rewritten backup").data().frames(), 4_800);
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_short_take_already_in_the_autosave_is_not_placed_twice() {
    let data = temp("short-twice");
    let mut r = Recovery::claim(&data).expect("claim");
    let take = short_backed_up(&mut r);
    r.adopt_take(&take);
    r.landing.lock().expect("landing").clear();
    autosave(&mut r, wave(&take));
    let dir = r.dir.clone();
    drop(r);

    let back = read(&dir);

    assert!(dir.join(landed_meta(0)).is_file());
    assert!(back.takes.is_empty());
    assert_eq!(back.wave.expect("autosaved waveform").0.frames(), 4_800);
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_landed_take_autosaved_comes_back_once() {
    let data = temp("landed-saved");
    let mut r = Recovery::claim(&data).expect("claim");
    let take = backed_up(&mut r, 4_800);
    r.adopt_take(&take);
    autosave(&mut r, wave(&take));
    let dir = r.dir.clone();
    drop(r);

    let back = read(&dir);

    assert!(landed_records(&dir).is_empty());
    assert!(!dir.join(TAKE_META).exists());
    assert!(back.takes.is_empty());
    assert_eq!(back.wave.expect("autosaved waveform").0.frames(), 4_800);
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn wav_formats_round_trip_by_name() {
    for f in [WavFormat::Int16, WavFormat::Int24, WavFormat::Int32, WavFormat::Float32] {
        assert_eq!(parse_format(&format_name(f)), Some(f));
    }
    assert_eq!(parse_format("mp3"), None);
}

fn backed_up(r: &mut Recovery, frames: usize) -> Arc<Peaks> {
    let take = tone(frames);
    save_wav(&Session::single(take.clone(), ""), WavFormat::Float32, &r.take_path()).expect("backup");
    r.start_take(&take_meta()).expect("describe");
    take
}

#[test]
fn a_take_that_landed_survives_a_crash_before_the_next_autosave() {
    let data = temp("landed");
    let mut r = Recovery::claim(&data).expect("claim");
    let take = backed_up(&mut r, 4_800);
    let dir = r.dir.clone();

    r.adopt_take(&take);
    drop(r);

    assert_eq!(found(&data), vec![dir.clone()]);
    let back = read(&dir);
    let (peaks, meta) = back.takes.into_iter().next().expect("the take comes back");
    assert_eq!(peaks.data().frames(), 4_800);
    assert_eq!(meta.file.as_deref(), Some("src-0.wav"));
    assert!(back.problems.is_empty());
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn an_autosave_started_before_the_take_landed_keeps_its_description() {
    let data = temp("before");
    let mut r = Recovery::claim(&data).expect("claim");
    let take = backed_up(&mut r, 4_800);
    let (tx, rx) = mpsc::channel();
    r.soon();
    r.tick(wave(&tone(480)), move || tx.send(()).expect("test is waiting"));

    r.adopt_take(&take);
    rx.recv().expect("autosave finished");

    assert_eq!(landed_records(&r.dir).len(), 1);
    autosave(&mut r, wave(&take));
    assert!(landed_records(&r.dir).is_empty());
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_take_already_in_the_autosave_is_not_placed_twice() {
    let data = temp("twice");
    let mut r = Recovery::claim(&data).expect("claim");
    let take = backed_up(&mut r, 4_800);
    r.adopt_take(&take);
    r.landing.lock().expect("landing").clear();
    autosave(&mut r, wave(&take));
    let dir = r.dir.clone();
    drop(r);

    let back = read(&dir);

    assert!(dir.join(landed_meta(0)).is_file());
    assert!(back.takes.is_empty());
    assert_eq!(back.wave.expect("autosaved waveform").0.frames(), 4_800);
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_new_take_keeps_its_description_from_an_older_landing() {
    let data = temp("epoch");
    let mut r = Recovery::claim(&data).expect("claim");
    let first = backed_up(&mut r, 4_800);
    r.adopt_take(&first);
    let (tx, rx) = mpsc::channel();
    r.soon();
    r.tick(wave(&first), move || tx.send(()).expect("test is waiting"));
    backed_up(&mut r, 4_800);
    rx.recv().expect("autosave finished");

    assert!(r.dir.join(TAKE_META).is_file());
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_landed_take_dropped_during_an_older_autosave_keeps_its_file() {
    let data = temp("dropped");
    let mut r = Recovery::claim(&data).expect("claim");
    let take = backed_up(&mut r, 4_800);
    let writing = r.writing.clone();
    let gate = writing.lock().expect("gate");
    let (tx, rx) = mpsc::channel();
    r.soon();
    r.tick(wave(&tone(480)), move || tx.send(()).expect("test is waiting"));

    r.adopt_take(&take);
    drop(take);
    drop(gate);
    rx.recv().expect("autosave finished");
    let dir = r.dir.clone();
    drop(r);

    let back = read(&dir);
    assert!(back.problems.is_empty(), "{:?}", back.problems);
    assert_eq!(back.takes.iter().map(|(p, _)| p.data().frames()).collect::<Vec<_>>(), [4_800]);
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_landed_take_survives_a_crash_during_the_next_take() {
    let data = temp("next-take");
    let mut r = Recovery::claim(&data).expect("claim");
    let first = backed_up(&mut r, 4_800);
    r.adopt_take(&first);
    backed_up(&mut r, 2_400);
    let dir = r.dir.clone();
    drop(r);

    let back = read(&dir);
    assert!(back.problems.is_empty(), "{:?}", back.problems);
    assert_eq!(back.takes.iter().map(|(p, _)| p.data().frames()).collect::<Vec<_>>(), [4_800, 2_400]);
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_folder_names_the_work_it_holds() {
    let data = temp("names");
    let mut r = Recovery::claim(&data).expect("claim");
    let session = Arc::new(Session::single(tone(480), "a"));
    autosave(
        &mut r,
        Want {
            wave: Some((session.clone(), meta())),
            multi: Some((session, MultiMeta { path: Some(PathBuf::from("C:/shows/Show.fmsession")) })),
        },
    );

    assert_eq!(names(&r.dir), vec!["take.wav".to_string(), "Show.fmsession".to_string()]);
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}

#[test]
fn a_recovered_waveform_plays_at_unity_and_a_recovered_session_keeps_constant_power() {
    let data = temp("pan-law");
    let mut r = Recovery::claim(&data).expect("claim");
    let stereo = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.25; 4_800], vec![-0.25; 4_800]]))));
    let mut session = Session::multitrack(48_000, 2);
    let track = session.add_track("a");
    session.tracks[track].clips.push(Clip::whole(stereo, 0));
    let session = Arc::new(session);
    autosave(&mut r, Want { wave: Some((session.clone(), meta())), multi: Some((session, MultiMeta { path: None })) });

    let back = read(&r.dir);

    assert!(back.problems.is_empty(), "{:?}", back.problems);
    let (wave, _) = back.wave.expect("recovered waveform");
    let (multi, _) = back.multi.expect("recovered session");
    assert_eq!((wave.channels, wave.pan_law), (2, PanLaw::Balance));
    assert_eq!((multi.channels, multi.pan_law), (2, PanLaw::ConstantPower));
    r.close();
    std::fs::remove_dir_all(&data).expect("clean up");
}
