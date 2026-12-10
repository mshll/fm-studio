use super::*;
use fm_studio_engine::{AudioData, Peaks};
use std::time::Instant;

fn tone(rate: u32, frames: usize) -> Session {
    let wave: Vec<f32> = (0..frames).map(|i| 0.25 * (i as f32 * 0.05).sin()).collect();
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(rate, vec![wave])))), "Tone")
}

fn temp_dir(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-sheet-{name}-")).tempdir().expect("temp dir")
}

#[test]
fn the_option_lists_name_every_format_and_its_choices() {
    assert_eq!(FORMATS, ["WAV", "MP3", "FLAC", "OGG Vorbis"]);
    let o = Output::default();
    assert_eq!(o.option(), Some(("Sample Type", vec!["16-bit", "24-bit", "32-bit (float)"], 1)));
    let mp3 = Output { format: 1, ..Output::default() };
    assert_eq!(mp3.option(), Some(("Quality", vec!["320 kbps", "V0", "V2", "V4"], 2)));
    let flac = Output { format: 2, ..Output::default() };
    assert_eq!(flac.option(), Some(("Sample Type", vec!["16-bit", "24-bit"], 1)));
    assert_eq!(Output { format: 3, ..Output::default() }.option(), None);
    assert_eq!(loudness_options(), ["Off", "-16 LUFS podcast", "-23 LUFS EBU R128", "-14 LUFS music"]);
}

#[test]
fn the_default_export_is_24_bit_wav_without_loudness() {
    assert_eq!(Output::default().settings(), ExportSettings { format: ExportFormat::Wav(WavFormat::Int24), loudness: None });
}

#[test]
fn each_format_builds_its_export_format() {
    let with = |format, option| {
        let mut o = Output { format, ..Output::default() };
        o.set_option(option);
        o.format()
    };
    assert_eq!(with(0, 2), ExportFormat::Wav(WavFormat::Float32));
    assert_eq!(with(0, 0), ExportFormat::Wav(WavFormat::Int16));
    assert_eq!(with(1, 0), ExportFormat::Mp3(Mp3Mode::Cbr(320)));
    assert_eq!(with(1, 1), ExportFormat::Mp3(Mp3Mode::Vbr(0)));
    assert_eq!(with(1, 9), ExportFormat::Mp3(Mp3Mode::Vbr(4)));
    assert_eq!(with(2, 0), ExportFormat::Flac { bits: 16 });
    assert_eq!(with(3, 0), ExportFormat::Vorbis { quality: 6.0 });
}

#[test]
fn a_typed_vorbis_quality_counts_before_the_field_loses_focus() {
    let mut o = Output { format: 3, ..Output::default() };
    o.vorbis.edit.replace_text("8.5");
    assert_eq!(o.format(), ExportFormat::Vorbis { quality: 8.5 });
}

#[test]
fn a_loudness_preset_carries_the_typed_ceiling() {
    let mut o = Output { loudness: 2, ..Output::default() };
    assert_eq!(o.loudness(), Some(LoudnessTarget { lufs: -23.0, ceiling_dbtp: -1.0 }));
    o.ceiling.edit.replace_text("-2 dBTP");
    assert_eq!(o.settings().loudness, Some(LoudnessTarget { lufs: -23.0, ceiling_dbtp: -2.0 }));
    o.loudness = 0;
    assert_eq!(o.loudness(), None);
}

#[test]
fn the_save_name_follows_the_view_and_the_format() {
    assert_eq!(export_name(Mode::Waveform, "Interview.wav", None, "mp3"), "Interview.mp3");
    assert_eq!(export_name(Mode::Multitrack, "Show.fmsession", None, "flac"), "Show Mixdown.flac");
    assert_eq!(export_name(Mode::Waveform, "Interview.wav", Some("Intro"), "mp3"), "Interview Intro.mp3");
    assert_eq!(export_name(Mode::Multitrack, "Show.fmsession", Some("Ad break"), "wav"), "Show Ad break.wav");
    assert_eq!(with_extension(PathBuf::from("a/Show"), "mp3"), PathBuf::from("a/Show.mp3"));
    assert_eq!(with_extension(PathBuf::from("a/Show.MP3"), "mp3"), PathBuf::from("a/Show.MP3"));
    assert_eq!(with_extension(PathBuf::from("a/Show.wav"), "ogg"), PathBuf::from("a/Show.ogg"));
}

#[test]
fn a_range_name_is_made_safe_for_a_file_name() {
    assert_eq!(export_name(Mode::Waveform, "Show.wav", Some("Verse: 1"), "wav"), "Show Verse_ 1.wav");
    assert_eq!(export_name(Mode::Waveform, "Show.wav", Some("A/B\\C*?\"<>|\t"), "mp3"), "Show A_B_C_______.mp3");
}

#[test]
fn a_folder_adds_its_audio_files_only_and_not_its_subfolders() {
    let dir = temp_dir("folder");
    for name in ["b.mp3", "a.WAV", "notes.txt"] {
        std::fs::write(dir.path().join(name), b"x").expect("write");
    }
    std::fs::create_dir_all(dir.path().join("inner")).expect("inner");
    std::fs::write(dir.path().join("inner").join("c.wav"), b"x").expect("write");
    assert_eq!(audio_files(dir.path()).expect("read"), vec![dir.path().join("a.WAV"), dir.path().join("b.mp3")]);
}

#[test]
fn files_are_added_once() {
    let mut b = Batch::default();
    b.add_inputs([PathBuf::from("a.wav"), PathBuf::from("b.wav")]);
    b.add_inputs([PathBuf::from("a.wav"), PathBuf::from("c.wav")]);
    assert_eq!(b.inputs, ["a.wav", "b.wav", "c.wav"].map(PathBuf::from));
}

#[test]
fn a_batch_runs_only_with_files_and_a_folder() {
    let mut b = Batch::default();
    assert!(!b.can_run());
    b.add_inputs([PathBuf::from("a.wav")]);
    assert!(!b.can_run());
    b.folder = Some(PathBuf::from("out"));
    assert!(b.can_run());
    let settings = b.settings().expect("settings");
    assert_eq!(settings.out_dir, PathBuf::from("out"));
    assert!(!settings.overwrite);
    assert_eq!(settings.export, Output::default().settings());
}

#[test]
fn steps_are_added_edited_and_reordered() {
    let mut steps = Vec::new();
    configured(&mut steps, Configure::Add, Values::of(Kind::Amplify));
    configured(&mut steps, Configure::Add, Values::of(Kind::Reverse));
    let mut louder = Values::of(Kind::Amplify);
    louder.values[0] = 6.0;
    configured(&mut steps, Configure::Step(0), louder.clone());
    assert_eq!(steps, vec![louder.clone(), Values::of(Kind::Reverse)]);
    move_step(&mut steps, 1, true);
    assert_eq!(steps[0].kind, Kind::Reverse);
    move_step(&mut steps, 1, false);
    move_step(&mut steps, 0, true);
    assert_eq!(steps[1], louder);
}

#[test]
fn the_summary_counts_written_and_failed_files() {
    let report = BatchReport {
        written: vec![PathBuf::from("a.mp3"), PathBuf::from("b.mp3")],
        failed: vec![(PathBuf::from("c.wav"), "bad".into())],
        cancelled: false,
    };
    assert_eq!(summary(&report), "2 files written, 1 failed");
    let one = BatchReport { written: vec![PathBuf::from("a.mp3")], cancelled: true, ..BatchReport::default() };
    assert_eq!(summary(&one), "1 file written, then cancelled");
    assert_eq!(progress_line(BatchProgress { file: 1, files: 5, fraction: 0.3 }), "File 2 of 5");
}

#[test]
fn latency_shows_what_was_measured_and_the_edited_total() {
    assert_eq!(latency(None), "Not measured yet");
    assert_eq!(latency(Some(12.34)), "12.3 ms");
    let report = LatencyReport { output_ms: Some(10.0), input_ms: Some(5.0), extra_ms: 20, total_ms: 35.0, last_take_ms: None };
    assert_eq!(total_ms(&report, -4.0), 11.0);
    assert_eq!(version(), format!("FM Studio {}", env!("CARGO_PKG_VERSION")));
}

fn runtime(s: State) -> rune::Runtime<State> {
    let mut rt = rune::Runtime::new(s, crate::view::view, (1280.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

#[test]
fn escape_closes_the_effect_dialog_over_the_batch_sheet_and_then_the_sheet() {
    let mut s = State::new();
    open_batch(&mut s);
    add_step(&mut s, Kind::Amplify);
    let mut rt = runtime(s);
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(1.0);
    assert!(rt.state.dialog.is_none());
    assert_eq!(rt.state.sheets.open, Some(Open::Batch));
    assert!(rt.state.sheets.batch.steps.is_empty());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(2.0);
    assert_eq!(rt.state.sheets.open, None);
}

#[test]
fn return_confirms_the_configured_step() {
    let mut s = State::new();
    open_batch(&mut s);
    add_step(&mut s, Kind::Amplify);
    if let Some(d) = &mut s.dialog {
        d.params[0].edit.replace_text("3");
    }
    let mut rt = runtime(s);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(1.0);
    assert!(rt.state.dialog.is_none());
    assert_eq!(rt.state.sheets.batch.steps.len(), 1);
    assert_eq!(rt.state.sheets.batch.steps[0].values[0], 3.0);
}

#[test]
fn a_step_without_settings_is_added_at_once() {
    let mut s = State::new();
    add_step(&mut s, Kind::Reverse);
    add_step(&mut s, Kind::NoiseReduction);
    assert!(s.dialog.is_none());
    assert_eq!(s.sheets.batch.steps, vec![Values::of(Kind::Reverse)]);
}

#[test]
fn the_typed_latency_counts_in_whole_clamped_milliseconds() {
    let mut extra = Sheets::default().extra;
    extra.edit.replace_text("25.4 ms");
    assert_eq!(typed_ms(&extra), 25);
    extra.edit.replace_text("-5000");
    assert_eq!(typed_ms(&extra), -1000);
    extra.edit.replace_text("soon");
    assert_eq!(typed_ms(&extra), 0);
}

fn simulated() -> (State, std::sync::mpsc::Receiver<()>) {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    let (tx, rx) = std::sync::mpsc::channel();
    let waker: rune::Waker = Arc::new(move || {
        let _ = tx.send(());
    });
    let _ = s.shared.waker.set(waker);
    (s, rx)
}

fn generated(s: &mut State, frames: usize) {
    let wave: Vec<f32> = (0..frames).map(|i| 0.25 * (i as f32 * 0.05).sin()).collect();
    s.load_generated("Tone.wav", Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![wave])))));
}

#[test]
fn an_export_runs_in_the_background_and_writes_the_whole_file() {
    let dir = temp_dir("export");
    let (mut s, rx) = simulated();
    generated(&mut s, 24_000);
    s.sheets.export.format = 2;
    open_export(&mut s);
    start_export(&mut s, dir.path().join("Tone.flac"));
    assert_eq!(s.sheets.open, None);
    while s.sheets.exporting.is_some() {
        rx.recv().expect("wake");
        poll(&mut s);
    }
    assert_eq!(s.error, None);
    let out = fm_studio_engine::load(&dir.path().join("Tone.flac")).expect("decodes");
    assert_eq!(out.data().frames(), 24_000);
    s.stop();
}

fn in_folder(s: &mut State, dir: &Path) {
    if let Some(d) = s.doc.as_mut() {
        d.path = dir.join("Tone.wav");
    }
}

fn wait_export(s: &mut State, rx: &std::sync::mpsc::Receiver<()>) {
    while s.sheets.exporting.is_some() {
        rx.recv().expect("wake");
        poll(s);
    }
}

#[test]
fn export_fills_the_file_name_and_the_files_folder() {
    let dir = temp_dir("target");
    let (mut s, _rx) = simulated();
    generated(&mut s, 480);
    in_folder(&mut s, dir.path());
    open_export(&mut s);
    assert_eq!(s.sheets.target.name.text, "Tone.wav");
    assert_eq!(s.sheets.target.location.text, dir.path().display().to_string());
}

#[test]
fn an_untitled_export_starts_in_the_documents_folder() {
    let (mut s, _rx) = simulated();
    generated(&mut s, 480);
    open_export(&mut s);
    assert_eq!(s.sheets.target.location.text, default_folder().display().to_string());
}

#[test]
fn a_range_export_names_the_range() {
    let (mut s, _rx) = simulated();
    generated(&mut s, 480);
    open_export_range(&mut s, Span::between(0, 100), "Intro".into());
    assert_eq!(s.sheets.target.name.text, "Tone Intro.wav");
}

#[test]
fn the_file_name_follows_the_format() {
    let (mut s, _rx) = simulated();
    generated(&mut s, 480);
    open_export(&mut s);
    set_format(&mut s, 1);
    assert_eq!(s.sheets.target.name.text, "Tone.mp3");
    s.sheets.target.name = TextEdit::new("Final mix");
    set_format(&mut s, 2);
    assert_eq!(s.sheets.target.name.text, "Final mix");
}

#[test]
fn export_needs_a_name_and_an_existing_folder() {
    let dir = temp_dir("target-errors");
    let (mut s, _rx) = simulated();
    generated(&mut s, 480);
    open_export(&mut s);
    s.sheets.target.name = TextEdit::new(" ");
    confirm_export(&mut s);
    assert_eq!(s.sheets.target.error.as_deref(), Some("Enter a file name"));
    s.sheets.target.name = TextEdit::new("Tone");
    let missing = dir.path().join("missing");
    s.sheets.target.location = TextEdit::new(missing.display().to_string());
    confirm_export(&mut s);
    assert_eq!(s.sheets.target.error, Some(format!("{} is not a folder", missing.display())));
    assert!(s.sheets.exporting.is_none() && s.sheets.open == Some(Open::Export));
}

#[test]
fn export_writes_the_typed_name_in_the_typed_folder_with_the_formats_extension() {
    let dir = temp_dir("target-export");
    let (mut s, rx) = simulated();
    generated(&mut s, 4_800);
    open_export(&mut s);
    set_format(&mut s, 2);
    s.sheets.target.name = TextEdit::new("Final");
    s.sheets.target.location = TextEdit::new(dir.path().display().to_string());
    confirm_export(&mut s);
    wait_export(&mut s, &rx);
    assert_eq!(s.error, None);
    assert!(dir.path().join("Final.flac").is_file());
    s.stop();
}

#[test]
fn a_dot_in_the_name_is_kept_and_an_audio_extension_follows_the_format() {
    let dir = temp_dir("target-dots");
    let mut target = Target { location: TextEdit::new(dir.path().display().to_string()), ..Target::default() };
    for (typed, want) in [("Show 12.10", "Show 12.10.mp3"), ("Show.WAV", "Show.mp3"), ("Show.mp3", "Show.mp3"), ("Show", "Show.mp3")] {
        target.name = TextEdit::new(typed);
        assert_eq!(target.path("mp3"), Ok(dir.path().join(want)), "{typed}");
    }
}

#[test]
fn an_existing_file_is_kept_unless_replacing_is_confirmed() {
    let dir = temp_dir("target-exists");
    let (mut s, _rx) = simulated();
    generated(&mut s, 480);
    in_folder(&mut s, dir.path());
    std::fs::write(dir.path().join("Tone.wav"), b"keep").expect("write");
    open_export(&mut s);
    confirm_export(&mut s);
    assert!(s.sheets.exporting.is_none());
    assert_eq!(std::fs::read(dir.path().join("Tone.wav")).expect("read"), b"keep");
}

#[test]
fn a_batch_run_reports_each_written_file() {
    let dir = temp_dir("batch");
    let (mut s, rx) = simulated();
    let input = dir.path().join("Take.wav");
    fm_studio_engine::save_wav(&tone(48_000, 12_000), WavFormat::Int16, &input).expect("input");
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).expect("out");
    open_batch(&mut s);
    s.sheets.batch.add_inputs([input, dir.path().join("Missing.wav")]);
    s.sheets.batch.folder = Some(out.clone());
    s.sheets.batch.steps.push(Values::of(Kind::Amplify));
    run_batch_sheet(&mut s);
    assert!(!s.sheets.batch.can_run());
    while s.sheets.batch.run.is_some() {
        rx.recv().expect("wake");
        poll(&mut s);
    }
    let report = s.sheets.batch.report.as_ref().expect("report");
    assert_eq!(report.written, vec![out.join("Take.wav")]);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(summary(report), "1 file written, 1 failed");
}

#[test]
fn export_needs_audio_to_export() {
    let (mut s, _rx) = simulated();
    open_export(&mut s);
    assert_eq!(s.sheets.open, None);
    generated(&mut s, 480);
    open_export(&mut s);
    assert_eq!(s.sheets.open, Some(Open::Export));
}

#[test]
fn fades_are_not_batch_steps() {
    let mut s = State::new();
    add_step(&mut s, Kind::FadeIn);
    add_step(&mut s, Kind::FadeOut);
    assert!(s.dialog.is_none() && s.sheets.batch.steps.is_empty());
    let menu = crate::sheet_view::effect_menu(true);
    assert!(menu.find("fade-in").is_none() && menu.find("fade-out").is_none());
    assert!(menu.find("amplify").is_some());
}

#[test]
fn export_waits_for_a_running_effect_and_for_files_being_added() {
    let (mut s, _rx) = simulated();
    generated(&mut s, 480);
    s.fx.running = Some("Amplify".into());
    assert!(!can_export(&s));
    s.fx.running = None;
    assert!(can_export(&s));
    s.set_mode(Mode::Multitrack);
    let mut session = Session::empty(48_000, 1);
    session.add_track("Voice");
    session.place(0, fm_studio_engine::Clip::whole(Arc::new(tone_peaks(480)), 0));
    s.multi.set_session(session, None);
    assert!(can_export(&s));
    s.multi.adding = 1;
    assert!(!can_export(&s));
    s.multi.adding = 0;
    s.fx.running = Some("Resample".into());
    assert!(!can_export(&s));
    s.stop();
}

fn tone_peaks(frames: usize) -> Peaks {
    let wave: Vec<f32> = (0..frames).map(|i| 0.25 * (i as f32 * 0.05).sin()).collect();
    Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![wave])))
}

#[test]
fn a_folder_without_audio_or_unreadable_says_so_in_the_sheet() {
    let dir = temp_dir("empty-folder");
    let mut b = Batch::default();
    b.add_folder(dir.path());
    assert_eq!(b.error, Some(format!("{} has no audio files", file_name(dir.path()))));
    b.add_folder(&dir.path().join("missing"));
    assert!(b.error.as_deref().is_some_and(|e| e.starts_with("The folder could not be read: ")), "{:?}", b.error);
    std::fs::write(dir.path().join("a.wav"), b"x").expect("write");
    b.add_folder(dir.path());
    assert_eq!((b.inputs.clone(), b.error.clone()), (vec![dir.path().join("a.wav")], None));
}

#[test]
fn batch_errors_show_inside_the_batch_sheet() {
    let mut s = State::new();
    open_batch(&mut s);
    s.sheets.batch.error = Some("The file dialog failed: gone".into());
    let rt = runtime(s);
    let sheet = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("batch-sheet")).expect("sheet").rect;
    let line = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("The file dialog failed: gone")).expect("error line");
    assert!(line.rect[1] >= sheet[1] && line.rect[1] + line.rect[3] <= sheet[1] + sheet[3]);
}

#[test]
fn the_batch_overwrite_checkbox_toggles_from_anywhere_on_its_line() {
    let mut s = State::new();
    open_batch(&mut s);
    let mut rt = runtime(s);
    let sheet = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("batch-sheet")).expect("sheet").rect;
    let check = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("batch-overwrite")).expect("checkbox").rect;
    let (x, y) = (sheet[0] + sheet[2] - 40.0, check[1] + check[3] * 0.5);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0);
    assert!(rt.state.sheets.batch.overwrite);
}

const BATCH_SETTINGS: [&str; 8] = [
    "batch-add-files",
    "batch-add-folder",
    "batch-add-effect",
    "format-1",
    "format-option-0",
    "loudness-1",
    "batch-folder",
    "batch-overwrite",
];

fn running() -> Running {
    Running { progress: Progress::new(), cancel: Arc::new(AtomicBool::new(false)), at: None, percent: 0, worker: None }
}

fn press(rt: &mut rune::Runtime<State>, key: &str) {
    let e = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).expect("element by key");
    let (x, y) = (e.rect[0] + e.rect[2] * 0.5, e.rect[1] + e.rect[3] * 0.5);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0);
}

#[test]
fn the_batch_settings_lock_while_a_run_goes() {
    let mut s = State::new();
    open_batch(&mut s);
    let mut rt = runtime(s);
    let inert = |rt: &rune::Runtime<State>, key: &str| {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key}")).inert
    };
    assert!(BATCH_SETTINGS.iter().all(|k| !inert(&rt, k)));
    rt.state.sheets.batch.run = Some(running());
    rt.frame(1.0);
    for key in BATCH_SETTINGS {
        assert!(inert(&rt, key), "{key} stays live during a run");
    }
    press(&mut rt, "batch-overwrite");
    press(&mut rt, "format-1");
    press(&mut rt, "loudness-1");
    let b = &rt.state.sheets.batch;
    assert_eq!((b.overwrite, b.output.format, b.output.loudness), (false, 0, 0));
    assert_eq!(rt.state.sheets.open, Some(Open::Batch));
    assert!(b.run.as_ref().is_some_and(|r| !r.cancel.load(Ordering::Relaxed)));
}

#[test]
fn files_picked_during_a_run_are_not_added() {
    let mut b = Batch { run: Some(running()), ..Batch::default() };
    b.add_inputs([PathBuf::from("a.wav")]);
    assert!(b.inputs.is_empty());
}

#[test]
fn a_narrow_status_bar_cuts_the_export_name_and_keeps_the_percentage() {
    let (mut s, _rx) = simulated();
    generated(&mut s, 480);
    let name = "A very long interview recording from the second day of the festival.flac".to_string();
    let progress = Progress::new();
    progress.fraction.store(37, Ordering::Relaxed);
    s.sheets.exporting = Some(Exporting { name, progress, cancel: Arc::new(AtomicBool::new(false)), shown: 37, worker: None });
    let mut rt = rune::Runtime::new(s, crate::view::view, (640.0, 360.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    let els = rt.elements();
    let percent = els.iter().find(|e| e.text.as_deref() == Some("37%")).expect("percentage");
    assert!(!percent.text_cut && percent.rect[0] + percent.rect[2] <= 640.0);
    let cancel = els.iter().find(|e| e.key.as_deref() == Some("cancel-export")).expect("cancel");
    assert!(cancel.rect[0] + cancel.rect[2] <= 640.0);
    rt.state.stop();
}

#[test]
fn leaving_names_the_running_work() {
    assert_eq!(leave_warning(false, false), None);
    assert_eq!(leave_warning(true, false), Some("An export is still running."));
    assert_eq!(leave_warning(false, true), Some("A batch is still running."));
    assert_eq!(leave_warning(true, true), Some("An export and a batch are still running."));
}

fn temp_files(dir: &Path) -> Vec<PathBuf> {
    walk(dir).into_iter().filter(|p| p.to_string_lossy().ends_with(".fm-studio-tmp")).collect()
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|r| r.filter_map(Result::ok).map(|e| e.path()).flat_map(|p| if p.is_dir() { walk(&p) } else { vec![p] }).collect())
        .unwrap_or_default()
}

#[test]
fn stopping_the_work_waits_for_the_workers_and_leaves_no_temp_files() {
    let dir = temp_dir("stop");
    let (mut s, _rx) = simulated();
    generated(&mut s, 48_000 * 60);
    let input = dir.path().join("Take.wav");
    fm_studio_engine::save_wav(&tone(48_000, 48_000 * 30), WavFormat::Int16, &input).expect("input");
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).expect("out");
    s.sheets.export.format = 2;
    start_export(&mut s, dir.path().join("Tone.flac"));
    open_batch(&mut s);
    s.sheets.batch.add_inputs([input]);
    s.sheets.batch.folder = Some(out);
    s.sheets.batch.steps.push(Values::of(Kind::Reverse));
    run_batch_sheet(&mut s);
    stop_work(&mut s);
    assert!(s.sheets.exporting.is_none() && s.sheets.batch.run.is_none());
    assert_eq!(temp_files(dir.path()), Vec::<PathBuf>::new());
    s.stop();
}

#[test]
fn an_export_range_exports_that_span_and_is_forgotten_when_the_sheet_closes() {
    let dir = temp_dir("range");
    let (mut s, rx) = simulated();
    generated(&mut s, 48_000);
    open_export_range(&mut s, Span::between(12_000, 36_000), "Intro".into());
    assert_eq!(s.sheets.open, Some(Open::Export));
    let rt = runtime(s);
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Intro, 0:00.500")));
    let mut s = rt.state;
    start_export(&mut s, dir.path().join("Tone Intro.wav"));
    assert_eq!((s.sheets.open, s.sheets.range.is_none()), (None, true));
    while s.sheets.exporting.is_some() {
        rx.recv().expect("wake");
        poll(&mut s);
    }
    assert_eq!(fm_studio_engine::load(&dir.path().join("Tone Intro.wav")).expect("decodes").data().frames(), 24_000);
    open_export_range(&mut s, Span::between(0, 4_800), "Short".into());
    cancel(&mut s);
    open_export(&mut s);
    assert_eq!(s.sheets.range, None);
    s.stop();
}

#[test]
fn an_export_range_needs_something_to_export() {
    let (mut s, _rx) = simulated();
    open_export_range(&mut s, Span::between(0, 4_800), "Intro".into());
    generated(&mut s, 48_000);
    open_export_range(&mut s, Span::between(4_800, 4_800), "Empty".into());
    assert_eq!(s.sheets.open, None);
}

#[test]
fn a_range_past_the_end_exports_up_to_the_end() {
    let (mut s, _rx) = simulated();
    generated(&mut s, 48_000);
    open_export_range(&mut s, Span::between(40_000, 90_000), "Outro".into());
    let (_, span, _, _) = subject(&s).expect("subject");
    assert_eq!(span, Span::between(40_000, 48_000));
}

#[test]
fn the_favorites_sheet_edits_its_own_steps_with_the_batch_step_editor() {
    let mut s = State::new();
    open_batch(&mut s);
    add_step(&mut s, Kind::Reverse);
    crate::favorites::open_new(&mut s, Vec::new());
    add_step(&mut s, Kind::Amplify);
    let mut rt = runtime(s);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(1.0);
    assert_eq!(rt.state.sheets.favorite.steps, vec![Values::of(Kind::Amplify)]);
    assert_eq!(rt.state.sheets.batch.steps, vec![Values::of(Kind::Reverse)]);
}

#[test]
fn with_no_file_every_step_with_settings_is_added_edited_and_saved_as_a_favorite() {
    let kinds: Vec<Kind> = crate::dialog::GROUPS
        .iter()
        .flat_map(|(_, kinds)| kinds.iter().copied())
        .filter(|k| is_batch_step(*k) && k.has_settings() && *k != Kind::NoiseReduction)
        .collect();
    let mut s = State::new();
    crate::favorites::open_new(&mut s, Vec::new());
    let mut rt = runtime(s);

    for kind in &kinds {
        add_step(&mut rt.state, *kind);
        rt.frame(1.0);
        press(&mut rt, "dialog-ok");
        assert!(rt.state.dialog.is_none(), "adding {kind:?}");
    }
    for (i, kind) in kinds.iter().enumerate() {
        edit_step(&mut rt.state, i);
        rt.frame(1.0);
        press(&mut rt, "dialog-ok");
        assert!(rt.state.dialog.is_none(), "editing {kind:?}");
    }
    press(&mut rt, "favorite-save");

    let saved: Vec<Kind> = rt.state.settings.favorites.iter().flat_map(|f| f.chain.steps.iter().map(|v| v.kind)).collect();
    assert_eq!(saved, kinds);
    assert_eq!(rt.state.sheets.open, None);
}

#[test]
fn cancel_shows_the_batch_is_stopping_at_once() {
    let mut s = State::new();
    open_batch(&mut s);
    s.sheets.batch.run = Some(running());
    let mut rt = runtime(s);
    press(&mut rt, "batch-cancel");
    let cancel = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("batch-cancel")).expect("cancel");
    assert_eq!((cancel.label.as_deref(), cancel.focusable), (Some("Stopping…"), false));
    assert_eq!(rt.state.sheets.open, Some(Open::Batch));
}

#[test]
fn a_cancelled_batch_chain_reports_the_cancel_not_a_failure() {
    let chain = Chain { steps: vec![Values::of(Kind::Hum); 2] };

    let result = run_chain(&chain, tone(48_000, 48_000), None, &AtomicBool::new(true));

    assert_eq!(result.err().map(|e| e.kind()), Some(io::ErrorKind::Interrupted));
}

#[test]
fn cancel_stops_a_batch_running_on_a_long_file() {
    let dir = temp_dir("cancel");
    let (mut s, rx) = simulated();
    let input = dir.path().join("Long.wav");
    fm_studio_engine::save_wav(&tone(48_000, 48_000 * 600), WavFormat::Int16, &input).expect("input");
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).expect("out");
    open_batch(&mut s);
    s.sheets.batch.add_inputs([input]);
    s.sheets.batch.folder = Some(out.clone());
    s.sheets.batch.steps = vec![Values::of(Kind::Hum); 4];
    run_batch_sheet(&mut s);
    while s.sheets.batch.run.as_ref().is_some_and(|r| r.at.is_none()) {
        rx.recv().expect("wake");
        poll(&mut s);
    }
    let cancelled = Instant::now();
    cancel(&mut s);
    while s.sheets.batch.run.is_some() {
        rx.recv().expect("wake");
        poll(&mut s);
    }
    let wait = cancelled.elapsed();
    println!("batch cancel at file start, 10 min mono 16-bit WAV, cancel during decode: stopped after {wait:?}");
    let report = s.sheets.batch.report.as_ref().expect("report");
    assert!(report.cancelled && report.written.is_empty());
    assert_eq!(std::fs::read_dir(&out).expect("out").count(), 0);
}

fn has_key(rt: &rune::Runtime<State>, key: &str) -> bool {
    rt.elements().into_iter().any(|e| e.key.as_deref() == Some(key))
}

fn preferences_with(hosts: Vec<AudioHost>) -> rune::Runtime<State> {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    open_preferences(&mut s);
    s.sheets.hosts = hosts;
    runtime(s)
}

#[test]
fn the_audio_system_picker_is_hidden_with_a_single_host() {
    let rt = preferences_with(vec![AudioHost::System]);
    assert!(has_key(&rt, "preferences-sheet"));
    assert!(!has_key(&rt, "audio-host"));
}

#[cfg(not(all(windows, feature = "asio")))]
#[test]
fn preferences_offer_only_the_system_host_without_asio_support() {
    let mut s = State::new();
    open_preferences(&mut s);
    assert_eq!(s.sheets.hosts, vec![AudioHost::System]);
}

#[test]
fn a_picked_audio_system_applies_on_ok_only() {
    let mut rt = preferences_with(vec![AudioHost::System, AudioHost::Asio]);
    let asio = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("audio-host-1")).map(|e| e.rect).expect("ASIO choice");
    let (x, y) = (asio[0] + asio[2] * 0.5, asio[1] + asio[3] * 0.5);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0);
    let s = &mut rt.state;
    assert_eq!(s.sheets.host, AudioHost::Asio);
    cancel(s);
    assert_eq!(s.audio_host(), AudioHost::System);

    open_preferences(s);
    s.sheets.host = AudioHost::Asio;
    confirm_preferences(s);
    assert_eq!((s.audio_host(), s.sheets.open), (AudioHost::Asio, None));
}

fn no_scans() -> crate::plugins::Plugins {
    crate::plugins::Plugins::new(Arc::new(|_: &Path| Err("not scanned in tests".to_string())))
}

#[test]
fn plugin_folder_edits_stage_in_the_sheet_and_apply_on_ok_only() {
    let mut s = State::new();
    s.plugins = no_scans();
    let added = temp_dir("plugin-folder");
    open_preferences(&mut s);

    s.sheets.add_plugin_folder(added.path().to_path_buf());
    s.sheets.add_plugin_folder(added.path().to_path_buf());
    assert_eq!(s.sheets.plugin_folders(), default_plugin_dirs().into_iter().chain([added.path().to_path_buf()]).collect::<Vec<_>>());
    cancel(&mut s);
    assert_eq!(s.settings.plugin_folders, None);

    open_preferences(&mut s);
    for _ in default_plugin_dirs() {
        s.sheets.remove_plugin_folder(0);
    }
    s.sheets.add_plugin_folder(added.path().to_path_buf());
    confirm_preferences(&mut s);
    assert_eq!(s.settings.plugin_folders(), vec![added.path().to_path_buf()]);
}

#[test]
fn restoring_the_default_folders_stores_no_folder_list() {
    let mut s = State::new();
    s.plugins = no_scans();
    let folder = temp_dir("plugin-folder-defaults");
    s.settings.plugin_folders = Some(vec![folder.path().to_path_buf()]);
    open_preferences(&mut s);

    s.sheets.default_plugin_folders();
    confirm_preferences(&mut s);

    assert_eq!((s.settings.plugin_folders.clone(), s.settings.plugin_folders()), (None, default_plugin_dirs()));
}

#[test]
fn removing_and_adding_back_a_default_folder_keeps_the_defaults() {
    let mut sheets = Sheets::default();
    let mut defaults = default_plugin_dirs();
    let Some(last) = defaults.pop() else { return };

    sheets.remove_plugin_folder(defaults.len());
    assert_eq!(sheets.folders, Some(defaults));
    sheets.add_plugin_folder(last);

    assert_eq!(sheets.folders, None);
}

#[test]
fn the_preferences_list_plugins_that_could_not_be_used_only_when_there_are_some() {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    s.plugins = no_scans();
    open_preferences(&mut s);
    let rt = runtime(s);
    assert!(has_key(&rt, "plugin-folders"));
    assert!(!has_key(&rt, "plugin-failures"));

    let mut s = rt.state;
    s.plugins.remember(crate::plugins::Entry {
        path: PathBuf::from("C:/VST3/Broken.vst3"),
        modified: 1,
        plugins: Vec::new(),
        failed: Some("it crashed while loading".into()),
    });
    let rt = runtime(s);

    assert!(has_key(&rt, "plugin-failed-0"));
    assert_eq!(rt.state.plugins.failures(), vec![("Broken".to_string(), "it crashed while loading".to_string())]);
}

fn export_sheet() -> rune::Runtime<State> {
    let mut s = State::new();
    s.sheets.open = Some(Open::Export);
    s.sheets.export.loudness = 1;
    runtime(s)
}

fn click(rt: &mut rune::Runtime<State>, key: &str, at: f64) {
    let (x, y) = rt.find(key).expect(key);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(at);
}

fn has(rt: &rune::Runtime<State>, key: &str) -> bool {
    rt.elements().into_iter().any(|e| e.key.as_deref() == Some(key))
}

#[test]
fn the_export_ceiling_uses_the_shared_slider_and_a_click_on_its_value_types() {
    let mut rt = export_sheet();
    assert!(has(&rt, "sheet-slider-1"));

    click(&mut rt, "sheet-value-1", 1.0);

    assert_eq!(rt.state.sheets.typing, Some(1));
    assert!(has(&rt, "sheet-value-edit-1"));
}

#[test]
fn return_in_a_typed_value_commits_it_and_leaves_the_sheet_open() {
    let mut rt = export_sheet();
    click(&mut rt, "sheet-value-1", 1.0);
    rt.update(|s, _| s.sheets.export.ceiling.edit.replace_text("-3"));

    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(2.0);

    assert_eq!(rt.state.sheets.export.ceiling.value, -3.0);
    assert_eq!(rt.state.sheets.typing, None);
    assert_eq!(rt.state.sheets.open, Some(Open::Export));
    assert!(rt.state.sheets.exporting.is_none());
}

#[test]
fn escape_in_a_typed_value_cancels_it_and_leaves_the_sheet_open() {
    let mut rt = export_sheet();
    let before = rt.state.sheets.export.ceiling.value;
    click(&mut rt, "sheet-value-1", 1.0);
    rt.update(|s, _| s.sheets.export.ceiling.edit.replace_text("-9"));

    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(2.0);

    assert_eq!(rt.state.sheets.export.ceiling.value, before);
    assert_eq!(rt.state.sheets.typing, None);
    assert_eq!(rt.state.sheets.open, Some(Open::Export));
}

fn scene_at(name: &str, size: (f32, f32)) -> rune::Runtime<State> {
    let mut s = State::new();
    let (_, setup) = crate::scenes::SCENES.iter().find(|(n, _)| *n == name).expect("scene");
    setup(&mut s);
    let mut rt = rune::Runtime::new(s, crate::view::view, size, rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn rect(rt: &rune::Runtime<State>, key: &str) -> [f32; 4] {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key}")).rect
}

#[test]
fn a_running_batch_keeps_its_progress_and_cancel_in_view_in_a_small_window() {
    for size in [(720.0, 560.0), (640.0, 360.0)] {
        let rt = scene_at("batch-running", size);
        let cancel = rect(&rt, "batch-cancel");
        assert!(cancel[1] >= 0.0 && cancel[1] + cancel[3] <= size.1, "{size:?}: {cancel:?}");
    }
}

#[test]
fn the_step_buttons_line_up_in_columns() {
    let rt = scene_at("batch", (1280.0, 760.0));
    let x = |key: &str| rect(&rt, key)[0];

    assert_eq!(x("batch-step-down-0"), x("batch-step-down-1"));
    assert_eq!(x("batch-step-up-1"), x("batch-step-up-2"));
    assert_eq!(x("batch-step-remove-0"), x("batch-step-remove-2"));
}

fn delay_samples(s: &mut State) -> String {
    let d = s.dialog.as_mut().expect("delay dialog");
    d.choose(2);
    d.params[0].set(500.0);
    d.params[0].display()
}

#[test]
fn a_batch_delay_step_counts_samples_at_the_first_input_rate_with_no_file_open() {
    let dir = temp_dir("batch-rate");
    let input = dir.path().join("Take.wav");
    fm_studio_engine::save_wav(&tone(44_100, 4_410), WavFormat::Int16, &input).expect("input");
    let mut s = State::new();
    open_batch(&mut s);
    s.sheets.batch.add_inputs([input]);

    add_step(&mut s, Kind::Delay);

    assert_eq!(delay_samples(&mut s), "22050");
}

#[test]
fn a_batch_delay_step_counts_samples_at_the_open_file_rate() {
    let mut s = State::new();
    let document = fm_studio_engine::Document::new(tone(96_000, 960));
    s.doc =
        Some(crate::app::Doc { id: 1, name: "a.wav".into(), path: PathBuf::from("a.wav"), document, format: None, markers_unread: false });
    open_batch(&mut s);
    s.sheets.batch.steps.push(Values::of(Kind::Delay));

    edit_step(&mut s, 0);

    assert_eq!(delay_samples(&mut s), "48000");
}

#[test]
fn a_favorite_fills_the_batch_effects_as_auditions_favorite_picker_does() {
    let mut s = State::new();
    open_batch(&mut s);
    add_step(&mut s, Kind::Reverse);
    let rt = runtime(s);
    assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("batch-favorite")));

    let mut s = rt.state;
    let steps = vec![Values::of(Kind::Invert), Values::of(Kind::Dc)];
    s.settings.favorites =
        vec![crate::settings::Favorite { name: "Voice".into(), chain: fm_studio_engine::Chain { steps: steps.clone() } }];
    let rt = runtime(s);
    assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("batch-favorite")));

    let mut s = rt.state;
    use_favorite(&mut s, 0);
    assert_eq!(s.sheets.batch.steps, steps);
    use_favorite(&mut s, 5);
    assert_eq!(s.sheets.batch.steps, steps);
}

#[test]
fn a_favorite_with_noise_reduction_needs_a_print_before_it_fills_the_batch() {
    let mut s = State::new();
    open_batch(&mut s);
    add_step(&mut s, Kind::Reverse);
    let chain = fm_studio_engine::Chain { steps: vec![Values::of(Kind::NoiseReduction)] };
    s.settings.favorites = vec![crate::settings::Favorite { name: "Clean".into(), chain }];

    use_favorite(&mut s, 0);

    assert_eq!(s.sheets.batch.steps, vec![Values::of(Kind::Reverse)]);
    assert_eq!(s.sheets.batch.error.as_deref(), Some(crate::favorites::NEEDS_PRINT));
}
