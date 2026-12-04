use super::*;
use crate::{AudioData, Peaks, Span, load};
use std::sync::Arc;

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("takes-wav-{name}-{}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn edited_stereo() -> Session {
    let frames = 100_000;
    let left: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.013).sin() * 0.9).collect();
    let right: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.007).cos() * 0.6 - 0.01).collect();
    let source = Arc::new(Peaks::build(Arc::new(AudioData { rate: 44_100, channels: vec![left, right] })));
    let mut session = Session::single(source, "a");
    let clipboard = session.cut(Span::between(10_001, 20_003));
    session.paste(Span::at(70_000), &clipboard).unwrap();
    session.silence(Span::between(500, 900));
    session
}

fn expected(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize * session.channels];
    render_all(session, 0, &mut out, session.channels);
    out
}

fn decoded(path: &Path) -> Vec<f32> {
    let data = load(path).unwrap();
    (0..data.frames()).flat_map(|i| data.channels.iter().map(move |c| c[i])).collect()
}

fn assert_round_trip(format: WavFormat, tolerance: f32) {
    let session = edited_stereo();
    let path = dir(&format!("{format:?}")).join("out.wav");

    save_wav(&session, format, &path).unwrap();

    let want = expected(&session);
    let got = decoded(&path);
    assert_eq!(got.len(), want.len());
    let worst = want.iter().zip(&got).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst <= tolerance, "{format:?} off by {worst}");
    assert_eq!(wav_format(&path), Some(format));
    assert_eq!(load(&path).unwrap().rate, 44_100);
}

#[test]
fn float32_round_trips_exactly() {
    assert_round_trip(WavFormat::Float32, 0.0);
}

#[test]
fn int24_round_trips_within_one_lsb() {
    assert_round_trip(WavFormat::Int24, 1.0 / 8_388_608.0);
}

#[test]
fn int32_round_trips_within_one_lsb() {
    assert_round_trip(WavFormat::Int32, 1.0 / 2_147_483_648.0);
}

#[test]
fn int16_round_trips_within_one_and_a_half_lsb() {
    assert_round_trip(WavFormat::Int16, 1.5 / 32_768.0);
}

fn write_int(path: &Path, bits: u16, samples: &[i32]) {
    let spec = hound::WavSpec { channels: 1, sample_rate: 48_000, bits_per_sample: bits, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for &s in samples {
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
}

fn read_i16(path: &Path) -> Vec<i16> {
    hound::WavReader::open(path).unwrap().samples::<i16>().map(Result::unwrap).collect()
}

#[test]
fn an_unedited_16_bit_file_saves_sample_identical() {
    let dir = dir("identity");
    let original = dir.join("in.wav");
    let samples: Vec<i32> = (0..70_000).map(|i| ((i * 7919) % 65_536) - 32_768).collect();
    write_int(&original, 16, &samples);
    let source = Arc::new(Peaks::build(Arc::new(load(&original).unwrap())));
    let path = dir.join("out.wav");

    save_wav(&Session::single(source, "in"), WavFormat::Int16, &path).unwrap();

    assert_eq!(read_i16(&path), read_i16(&original));
}

#[test]
fn wav_format_reads_the_header() {
    let dir = dir("format");
    let eight = dir.join("eight.wav");
    write_int(&eight, 8, &[0, 1, -1]);
    let text = dir.join("text.wav");
    std::fs::write(&text, "not audio").unwrap();

    assert_eq!(wav_format(&eight), Some(WavFormat::Int16));
    assert_eq!(wav_format(&text), None);
    assert_eq!(wav_format(&dir.join("missing.wav")), None);
}

#[test]
fn saving_into_a_missing_folder_fails_and_writes_nothing() {
    let dir = dir("missing");
    let path = dir.join("nope").join("out.wav");

    assert!(save_wav(&edited_stereo(), WavFormat::Int24, &path).is_err());
    assert!(!path.exists());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
}

#[test]
fn a_failed_save_leaves_the_original_intact() {
    let dir = dir("intact");
    let path = dir.join("song.wav");
    std::fs::write(&path, b"original bytes").unwrap();
    std::fs::create_dir(dir.join(".song.wav.takes-tmp")).unwrap();

    assert!(save_wav(&edited_stereo(), WavFormat::Int24, &path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"original bytes");
}

#[test]
fn a_successful_save_replaces_the_file_and_leaves_no_temp_file() {
    let dir = dir("replace");
    let path = dir.join("song.wav");
    std::fs::write(&path, b"original bytes").unwrap();

    save_wav(&edited_stereo(), WavFormat::Float32, &path).unwrap();

    assert_eq!(decoded(&path), expected(&edited_stereo()));
    let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, vec!["song.wav"]);
}
