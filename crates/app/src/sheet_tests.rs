use super::*;
use fm_studio_engine::{AudioData, Peaks};

fn tone(rate: u32, frames: usize) -> Session {
    let wave: Vec<f32> = (0..frames).map(|i| 0.25 * (i as f32 * 0.05).sin()).collect();
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(rate, vec![wave])))), "Tone")
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-sheet-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn the_option_lists_name_every_format_and_its_choices() {
    assert_eq!(FORMATS, ["WAV", "MP3", "FLAC", "OGG Vorbis"]);
    let o = Output::default();
    assert_eq!(o.option(), Some(("Bit depth", vec!["16-bit", "24-bit", "32-bit float"], 1)));
    let mp3 = Output { format: 1, ..Output::default() };
    assert_eq!(mp3.option(), Some(("Quality", vec!["320 kbps", "V0", "V2", "V4"], 2)));
    let flac = Output { format: 2, ..Output::default() };
    assert_eq!(flac.option(), Some(("Bit depth", vec!["16-bit", "24-bit"], 1)));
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
    assert_eq!(export_name(Mode::Waveform, "Interview.wav", "mp3"), "Interview.mp3");
    assert_eq!(export_name(Mode::Multitrack, "Show.fmsession", "flac"), "Show Mixdown.flac");
    assert_eq!(with_extension(PathBuf::from("a/Show"), "mp3"), PathBuf::from("a/Show.mp3"));
    assert_eq!(with_extension(PathBuf::from("a/Show.MP3"), "mp3"), PathBuf::from("a/Show.MP3"));
    assert_eq!(with_extension(PathBuf::from("a/Show.wav"), "ogg"), PathBuf::from("a/Show.ogg"));
}

#[test]
fn a_folder_adds_its_audio_files_only_and_not_its_subfolders() {
    let dir = temp_dir("folder");
    for name in ["b.mp3", "a.WAV", "notes.txt"] {
        std::fs::write(dir.join(name), b"x").expect("write");
    }
    std::fs::create_dir_all(dir.join("inner")).expect("inner");
    std::fs::write(dir.join("inner").join("c.wav"), b"x").expect("write");
    assert_eq!(audio_files(&dir).expect("read"), vec![dir.join("a.WAV"), dir.join("b.mp3")]);
    let _ = std::fs::remove_dir_all(&dir);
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
    let mut b = Batch::default();
    b.configured(Configure::Add, Values::of(Kind::Amplify));
    b.configured(Configure::Add, Values::of(Kind::Reverse));
    let mut louder = Values::of(Kind::Amplify);
    louder.values[0] = 6.0;
    b.configured(Configure::Step(0), louder.clone());
    assert_eq!(b.steps, vec![louder.clone(), Values::of(Kind::Reverse)]);
    b.move_step(1, true);
    assert_eq!(b.steps[0].kind, Kind::Reverse);
    b.move_step(1, false);
    b.move_step(0, true);
    assert_eq!(b.steps[1], louder);
}

#[test]
fn a_recipe_runs_its_steps_in_order_on_each_file() {
    let mut amplify = Values::of(Kind::Amplify);
    amplify.values[0] = -6.0;
    let recipe = Recipe { steps: vec![amplify, Values::of(Kind::Reverse)], print: None };
    let session = tone(48_000, 48_000);
    let peak = |s: &Session| fm_studio_engine::peak_db(s, Span::between(0, s.frames()));
    let first = recipe.apply(session.clone(), &AtomicBool::new(false)).expect("first");
    let second = recipe.apply(session.clone(), &AtomicBool::new(false)).expect("second");
    assert_eq!(first.frames(), session.frames());
    assert!((peak(&first) - peak(&session) + 6.0).abs() < 0.05);
    assert!((peak(&second) - peak(&first)).abs() < 1e-6);
}

#[test]
fn a_cancelled_recipe_stops_before_its_next_step() {
    let recipe = Recipe { steps: vec![Values::of(Kind::Reverse)], print: None };
    let e = recipe.apply(tone(48_000, 4_800), &AtomicBool::new(true)).err().expect("stopped");
    assert_eq!(e.kind(), io::ErrorKind::Interrupted);
}

#[test]
fn noise_reduction_refuses_a_file_at_another_rate_than_the_print() {
    let print = NoisePrint::capture(&tone(44_100, 44_100), Span::between(0, 44_100)).expect("print");
    let recipe = Recipe { steps: vec![Values::of(Kind::NoiseReduction)], print: Some(Arc::new(print)) };
    let e = recipe.apply(tone(48_000, 48_000), &AtomicBool::new(false)).err().expect("refused");
    assert_eq!(e.to_string(), "the noise print is 44100 Hz and this file is 48000 Hz");
    let matching = NoisePrint::capture(&tone(48_000, 48_000), Span::between(0, 48_000)).expect("print");
    let recipe = Recipe { steps: vec![Values::of(Kind::NoiseReduction)], print: Some(Arc::new(matching)) };
    assert_eq!(recipe.apply(tone(48_000, 48_000), &AtomicBool::new(false)).expect("reduced").frames(), 48_000);
    let without = Recipe { steps: vec![Values::of(Kind::NoiseReduction)], print: None };
    assert!(without.apply(tone(48_000, 48_000), &AtomicBool::new(false)).is_err());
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
    start_export(&mut s, dir.join("Tone.flac"));
    assert_eq!(s.sheets.open, None);
    while s.sheets.exporting.is_some() {
        rx.recv().expect("wake");
        poll(&mut s);
    }
    assert_eq!(s.error, None);
    let out = fm_studio_engine::load(&dir.join("Tone.flac")).expect("decodes");
    assert_eq!(out.data().frames(), 24_000);
    s.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_batch_run_reports_each_written_file() {
    let dir = temp_dir("batch");
    let (mut s, rx) = simulated();
    let input = dir.join("Take.wav");
    fm_studio_engine::save_wav(&tone(48_000, 12_000), WavFormat::Int16, &input).expect("input");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).expect("out");
    open_batch(&mut s);
    s.sheets.batch.add_inputs([input, dir.join("Missing.wav")]);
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
    let _ = std::fs::remove_dir_all(&dir);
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
    b.add_folder(&dir);
    assert_eq!(b.error, Some(format!("{} has no audio files", file_name(&dir))));
    b.add_folder(&dir.join("missing"));
    assert!(b.error.as_deref().is_some_and(|e| e.starts_with("The folder could not be read: ")), "{:?}", b.error);
    std::fs::write(dir.join("a.wav"), b"x").expect("write");
    b.add_folder(&dir);
    assert_eq!((b.inputs.clone(), b.error.clone()), (vec![dir.join("a.wav")], None));
    let _ = std::fs::remove_dir_all(&dir);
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

const BATCH_SETTINGS: [&str; 8] =
    ["batch-add-files", "batch-add-folder", "batch-add-effect", "format-1", "format-option-0", "loudness-1", "batch-folder", "batch-overwrite"];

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
    let input = dir.join("Take.wav");
    fm_studio_engine::save_wav(&tone(48_000, 48_000 * 30), WavFormat::Int16, &input).expect("input");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).expect("out");
    s.sheets.export.format = 2;
    start_export(&mut s, dir.join("Tone.flac"));
    open_batch(&mut s);
    s.sheets.batch.add_inputs([input]);
    s.sheets.batch.folder = Some(out);
    s.sheets.batch.steps.push(Values::of(Kind::Reverse));
    run_batch_sheet(&mut s);
    stop_work(&mut s);
    assert!(s.sheets.exporting.is_none() && s.sheets.batch.run.is_none());
    assert_eq!(temp_files(&dir), Vec::<PathBuf>::new());
    s.stop();
    let _ = std::fs::remove_dir_all(&dir);
}
