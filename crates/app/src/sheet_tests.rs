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
    assert_eq!(mp3.option(), Some(("Bitrate", vec!["320 kbps", "V0", "V2", "V4"], 2)));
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
    let first = recipe.apply(session.clone()).expect("first");
    let second = recipe.apply(session.clone()).expect("second");
    assert_eq!(first.frames(), session.frames());
    assert!((peak(&first) - peak(&session) + 6.0).abs() < 0.05);
    assert!((peak(&second) - peak(&first)).abs() < 1e-6);
}

#[test]
fn noise_reduction_refuses_a_file_at_another_rate_than_the_print() {
    let print = NoisePrint::capture(&tone(44_100, 44_100), Span::between(0, 44_100)).expect("print");
    let recipe = Recipe { steps: vec![Values::of(Kind::NoiseReduction)], print: Some(Arc::new(print)) };
    let e = recipe.apply(tone(48_000, 48_000)).err().expect("refused");
    assert_eq!(e.to_string(), "the noise print is 44100 Hz and this file is 48000 Hz");
    let without = Recipe { steps: vec![Values::of(Kind::NoiseReduction)], print: None };
    assert!(without.apply(tone(48_000, 48_000)).is_err());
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
fn return_in_preferences_saves_the_typed_latency() {
    let mut s = State::new();
    open_preferences(&mut s);
    s.sheets.extra.edit.replace_text("25");
    let mut rt = runtime(s);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(1.0);
    assert_eq!(rt.state.sheets.open, None);
    assert_eq!(rt.state.latency_report().extra_ms, 25);
    rt.state.set_latency_ms(0);
}

#[test]
fn export_needs_audio_to_export() {
    let mut s = State::new();
    open_export(&mut s);
    assert_eq!(s.sheets.open, None);
    s.load_generated("A.wav", Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.0; 480]])))));
    open_export(&mut s);
    assert_eq!(s.sheets.open, Some(Open::Export));
}
