use super::*;
use crate::{ExportFormat, WavFormat};
use std::f64::consts::TAU;

fn dir(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-batch-{name}-")).tempdir().expect("temp dir")
}

fn write_wav(path: &Path, hz: f64) {
    let spec = hound::WavSpec { channels: 2, sample_rate: 44_100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..30_000 {
        let v = ((TAU * hz * f64::from(i) / 44_100.0).sin() * 12_000.0) as i16;
        w.write_sample(v).unwrap();
        w.write_sample(-v).unwrap();
    }
    w.finalize().unwrap();
}

fn inputs(dir: &Path) -> Vec<PathBuf> {
    ["a", "b", "c"]
        .iter()
        .zip([220.0, 440.0, 880.0])
        .map(|(name, hz)| {
            let path = dir.join(format!("{name}.wav"));
            write_wav(&path, hz);
            path
        })
        .collect()
}

fn settings(inputs: Vec<PathBuf>, out_dir: &Path, format: ExportFormat) -> BatchSettings {
    let export = ExportSettings { format, loudness: None };
    BatchSettings { inputs, out_dir: out_dir.to_path_buf(), export, overwrite: false }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn run(settings: &BatchSettings) -> BatchReport {
    run_batch(settings, &mut Ok, &mut |_| {}, &AtomicBool::new(false))
}

#[test]
fn three_files_make_three_outputs_and_leave_the_inputs_untouched() {
    let root = dir("three");
    let (input_dir, out_dir) = (root.path().join("in"), root.path().join("out"));
    std::fs::create_dir_all(&input_dir).unwrap();
    std::fs::create_dir_all(&out_dir).unwrap();
    let inputs = inputs(&input_dir);
    let before: Vec<Vec<u8>> = inputs.iter().map(|p| std::fs::read(p).unwrap()).collect();
    let mut seen = Vec::new();

    let report = run_batch(
        &settings(inputs.clone(), &out_dir, ExportFormat::Flac { bits: 16 }),
        &mut Ok,
        &mut |p| seen.push(p),
        &AtomicBool::new(false),
    );

    let after: Vec<Vec<u8>> = inputs.iter().map(|p| std::fs::read(p).unwrap()).collect();
    assert_eq!(after, before);
    assert_eq!(names(&out_dir), ["a.flac", "b.flac", "c.flac"]);
    assert_eq!(report.written, ["a", "b", "c"].map(|n| out_dir.join(format!("{n}.flac"))));
    assert!(report.failed.is_empty() && !report.cancelled);
    for path in &report.written {
        assert_eq!(load(path).unwrap().data().frames(), 30_000);
    }
    assert!(seen.windows(2).all(|w| w[0].fraction <= w[1].fraction && w[0].file <= w[1].file));
    assert_eq!(seen.last().map(|p| (p.file, p.files, p.fraction)), Some((2, 3, 1.0)));
}

#[test]
fn an_existing_name_gets_a_number_and_stays_untouched() {
    let root = dir("collision");
    let inputs = inputs(root.path());
    std::fs::write(root.path().join("a.flac"), b"keep").unwrap();
    std::fs::write(root.path().join("a 2.flac"), b"keep too").unwrap();

    let report = run(&settings(inputs[..1].to_vec(), root.path(), ExportFormat::Flac { bits: 24 }));

    assert_eq!(report.written, [root.path().join("a 3.flac")]);
    assert_eq!(std::fs::read(root.path().join("a.flac")).unwrap(), b"keep");
    assert_eq!(std::fs::read(root.path().join("a 2.flac")).unwrap(), b"keep too");
}

#[test]
fn an_input_in_the_output_folder_is_never_overwritten_by_default() {
    let root = dir("same-folder");
    let inputs = inputs(root.path());
    let before = std::fs::read(&inputs[0]).unwrap();

    let report = run(&settings(inputs[..1].to_vec(), root.path(), ExportFormat::Wav(WavFormat::Int24)));

    assert_eq!(report.written, [root.path().join("a 2.wav")]);
    assert_eq!(std::fs::read(&inputs[0]).unwrap(), before);
}

#[test]
fn overwrite_replaces_an_input_through_a_temporary_file() {
    let root = dir("overwrite");
    let inputs = inputs(root.path());
    let mut settings = settings(inputs[..1].to_vec(), root.path(), ExportFormat::Wav(WavFormat::Float32));
    settings.overwrite = true;

    let report = run(&settings);

    assert_eq!(report.written, [inputs[0].clone()]);
    assert_eq!(crate::wav_format(&inputs[0]), Some(WavFormat::Float32));
    assert_eq!(names(root.path()), ["a.wav", "b.wav", "c.wav"]);
}

#[test]
fn one_failing_file_is_reported_and_the_rest_still_run() {
    let root = dir("failure");
    let (input_dir, out_dir) = (root.path().join("in"), root.path().join("out"));
    std::fs::create_dir_all(&input_dir).unwrap();
    std::fs::create_dir_all(&out_dir).unwrap();
    let mut inputs = inputs(&input_dir);
    std::fs::write(input_dir.join("text.wav"), "not audio").unwrap();
    inputs.insert(1, input_dir.join("text.wav"));
    let mut calls = 0;

    let report = run_batch(
        &settings(inputs.clone(), &out_dir, ExportFormat::Vorbis { quality: 4.0 }),
        &mut |s| {
            calls += 1;
            if calls == 2 { Err(io::Error::other("effect failed")) } else { Ok(s) }
        },
        &mut |_| {},
        &AtomicBool::new(false),
    );

    let failed: Vec<&PathBuf> = report.failed.iter().map(|(p, _)| p).collect();
    assert_eq!(failed, [&inputs[1], &inputs[2]]);
    assert_eq!(report.failed[1].1, "effect failed");
    assert_eq!(names(&out_dir), ["a.ogg", "c.ogg"]);
}

#[test]
fn cancelling_stops_the_run_and_leaves_no_partial_output() {
    let root = dir("cancel");
    let (input_dir, out_dir) = (root.path().join("in"), root.path().join("out"));
    std::fs::create_dir_all(&input_dir).unwrap();
    std::fs::create_dir_all(&out_dir).unwrap();
    let cancel = AtomicBool::new(false);

    let report = run_batch(
        &settings(inputs(&input_dir), &out_dir, ExportFormat::Mp3(crate::Mp3Mode::Cbr(320))),
        &mut Ok,
        &mut |p| {
            if p.file == 1 && p.fraction > 0.4 {
                cancel.store(true, Ordering::Relaxed);
            }
        },
        &cancel,
    );

    assert!(report.cancelled);
    assert_eq!(report.written, [out_dir.join("a.mp3")]);
    assert!(report.failed.is_empty());
    assert_eq!(names(&out_dir), ["a.mp3"]);
}

#[test]
fn a_process_that_stops_for_cancel_ends_the_run_without_a_failure() {
    let root = dir("cancel-process");
    let (input_dir, out_dir) = (root.path().join("in"), root.path().join("out"));
    std::fs::create_dir_all(&input_dir).unwrap();
    std::fs::create_dir_all(&out_dir).unwrap();
    let cancel = AtomicBool::new(false);
    let mut calls = 0;

    let report = run_batch(
        &settings(inputs(&input_dir), &out_dir, ExportFormat::Wav(WavFormat::Int16)),
        &mut |session| {
            calls += 1;
            if calls == 2 {
                cancel.store(true, Ordering::Relaxed);
                return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
            }
            Ok(session)
        },
        &mut |_| {},
        &cancel,
    );

    assert!(report.cancelled);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(report.written, [out_dir.join("a.wav")]);
    assert_eq!(names(&out_dir), ["a.wav"]);
}

#[test]
fn batch_output_names_the_file_after_the_input_stem() {
    let root = dir("names");
    std::fs::write(root.path().join("take.mp3"), b"x").unwrap();

    assert_eq!(batch_output(Path::new("/in/take.wav"), root.path(), "mp3", false), root.path().join("take 2.mp3"));
    assert_eq!(batch_output(Path::new("/in/take.wav"), root.path(), "mp3", true), root.path().join("take.mp3"));
    assert_eq!(batch_output(Path::new("/in/take.wav"), root.path(), "flac", false), root.path().join("take.flac"));
}

fn overwriting(inputs: Vec<PathBuf>, out_dir: &Path) -> BatchSettings {
    BatchSettings { overwrite: true, ..settings(inputs, out_dir, ExportFormat::Wav(WavFormat::Int16)) }
}

#[test]
fn overwrite_never_replaces_another_input_before_it_is_read() {
    let root = dir("overwrite-other-input");
    let (a, b) = (root.path().join("a"), root.path().join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    write_wav(&b.join("x.wav"), 440.0);
    write_wav(&a.join("x.wav"), 1_000.0);
    let (from_b, from_a) = (std::fs::read(b.join("x.wav")).unwrap(), std::fs::read(a.join("x.wav")).unwrap());

    let report = run(&overwriting(vec![b.join("x.wav"), a.join("x.wav")], &a));

    assert_eq!(report.written, [a.join("x 2.wav"), a.join("x.wav")]);
    assert!(report.failed.is_empty());
    assert_eq!(std::fs::read(a.join("x 2.wav")).unwrap(), from_b);
    assert_eq!(std::fs::read(a.join("x.wav")).unwrap(), from_a);
    assert_eq!(std::fs::read(b.join("x.wav")).unwrap(), from_b);
}

#[test]
fn overwrite_never_lets_two_outputs_of_a_run_share_a_name() {
    let root = dir("overwrite-same-stem");
    let (a, b, c) = (root.path().join("a"), root.path().join("b"), root.path().join("c"));
    for d in [&a, &b, &c] {
        std::fs::create_dir_all(d).unwrap();
    }
    write_wav(&a.join("x.wav"), 1_000.0);
    write_wav(&b.join("x.wav"), 440.0);
    std::fs::write(c.join("x.wav"), b"stale").unwrap();

    let report = run(&overwriting(vec![a.join("x.wav"), b.join("x.wav")], &c));

    assert_eq!(report.written, [c.join("x.wav"), c.join("x 2.wav")]);
    assert_eq!(std::fs::read(c.join("x.wav")).unwrap(), std::fs::read(a.join("x.wav")).unwrap());
    assert_eq!(std::fs::read(c.join("x 2.wav")).unwrap(), std::fs::read(b.join("x.wav")).unwrap());
}
