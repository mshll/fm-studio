use super::*;
use crate::{AudioData, Clip, Peaks, Span, Track, load, render_all};
use std::sync::Arc;

fn dir(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-wav-{name}-")).tempdir().expect("temp dir")
}

fn edited_stereo() -> Session {
    let frames = 100_000;
    let left: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.013).sin() * 0.9).collect();
    let right: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.007).cos() * 0.6 - 0.01).collect();
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(44_100, vec![left, right]))));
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
    let peaks = load(path).unwrap();
    let data = peaks.data();
    (0..data.frames()).flat_map(|i| data.channels.iter().map(move |c| c[i])).collect()
}

fn assert_round_trip(format: WavFormat, tolerance: f32) {
    let session = edited_stereo();
    let dir = dir(&format!("{format:?}"));
    let path = dir.path().join("out.wav");

    save_wav(&session, format, &path).unwrap();

    let want = expected(&session);
    let got = decoded(&path);
    assert_eq!(got.len(), want.len());
    let worst = want.iter().zip(&got).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst <= tolerance, "{format:?} off by {worst}");
    assert_eq!(wav_format(&path), Some(format));
    assert_eq!(load(&path).unwrap().data().rate, 44_100);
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
    let original = dir.path().join("in.wav");
    let samples: Vec<i32> = (0..70_000).map(|i| ((i * 7919) % 65_536) - 32_768).collect();
    write_int(&original, 16, &samples);
    let source = Arc::new(load(&original).unwrap());
    let path = dir.path().join("out.wav");

    save_wav(&Session::single(source, "in"), WavFormat::Int16, &path).unwrap();

    assert_eq!(read_i16(&path), read_i16(&original));
}

#[test]
fn wav_format_reads_the_header() {
    let dir = dir("format");
    let eight = dir.path().join("eight.wav");
    write_int(&eight, 8, &[0, 1, -1]);
    let text = dir.path().join("text.wav");
    std::fs::write(&text, "not audio").unwrap();

    assert_eq!(wav_format(&eight), Some(WavFormat::Int16));
    assert_eq!(wav_format(&text), None);
    assert_eq!(wav_format(&dir.path().join("missing.wav")), None);
}

#[test]
fn saving_into_a_missing_folder_fails_and_writes_nothing() {
    let dir = dir("missing");
    let path = dir.path().join("nope").join("out.wav");

    assert!(save_wav(&edited_stereo(), WavFormat::Int24, &path).is_err());
    assert!(!path.exists());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_failed_save_leaves_the_original_intact() {
    let dir = dir("intact");
    let path = dir.path().join("song.wav");
    std::fs::write(&path, b"original bytes").unwrap();
    std::fs::create_dir(dir.path().join(".song.wav.fm-studio-tmp")).unwrap();

    assert!(save_wav(&edited_stereo(), WavFormat::Int24, &path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"original bytes");
}

#[test]
fn a_successful_save_replaces_the_file_and_leaves_no_temp_file() {
    let dir = dir("replace");
    let path = dir.path().join("song.wav");
    std::fs::write(&path, b"original bytes").unwrap();

    save_wav(&edited_stereo(), WavFormat::Float32, &path).unwrap();

    assert_eq!(decoded(&path), expected(&edited_stereo()));
    let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, vec!["song.wav"]);
}

#[test]
fn int16_dither_spreads_off_grid_samples_but_leaves_grid_samples_alone() {
    let mut dither = Dither(0x2545_F491_4F6C_DD1D);
    let v = 0.3 / 32_768.0;
    let errors: Vec<f64> = (0..10_000).map(|_| f64::from(dither.quantise16(v)) - f64::from(v) * 32_768.0).collect();

    assert!(errors.iter().any(|e| e.abs() > 0.5));
    assert!(errors.iter().all(|e| e.abs() <= 1.5));
    assert!((errors.iter().sum::<f64>() / errors.len() as f64).abs() < 0.05);
    assert!((0..1_000).all(|_| dither.quantise16(-1234.0 / 32_768.0) == -1234));
}

#[test]
fn a_mix_over_full_scale_clamps_in_every_integer_format() {
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.9, -0.9, 0.2]]))));
    let mut session = Session::single(source, "loud");
    session.tracks[0].gain = 2.0;
    let dir = dir("clamp");
    for (format, max) in [(WavFormat::Int16, 32_767), (WavFormat::Int24, 8_388_607), (WavFormat::Int32, i32::MAX)] {
        let path = dir.path().join(format!("{format:?}.wav"));
        save_wav(&session, format, &path).unwrap();

        let samples: Vec<i32> = hound::WavReader::open(&path).unwrap().samples::<i32>().map(Result::unwrap).collect();
        assert_eq!(samples[..2], [max, -max - 1], "{format:?}");
    }
}

#[test]
fn a_session_too_long_for_wav_fails_before_writing_anything() {
    let mut track = Track::new("long");
    track.clips.push(Clip::silence(1 << 31, 0));
    let session = Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 2) };
    let dir = dir("too-long");
    let path = dir.path().join("out.wav");

    let err = save_wav(&session, WavFormat::Int16, &path).unwrap_err();

    assert_eq!(err.to_string(), "too long for a WAV file (4 GB limit)");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_span_saves_only_that_range_of_the_mix() {
    let session = edited_stereo();
    let dir = dir("span");
    let path = dir.path().join("part.wav");

    save_wav_span(&session, Span::between(65_000, 1_000), WavFormat::Float32, &path).unwrap();

    let mut want = vec![0.0; 64_000 * 2];
    render_all(&session, 1_000, &mut want, 2);
    assert_eq!(decoded(&path), want);
}

fn silent(frames: u64, channels: usize) -> Session {
    let mut track = Track::new("a");
    track.clips.push(Clip::silence(frames, 0));
    Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, channels) }
}

#[test]
fn a_header_wav_cannot_hold_is_refused_before_writing() {
    let dir = dir("many-channels");
    let path = dir.path().join("out.wav");

    for channels in [0, 32_768, 70_000] {
        let err = save_wav(&silent(4, channels), WavFormat::Int16, &path).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{channels} channels");
    }
    let no_rate = Session { rate: 0, ..silent(4, 2) };
    assert_eq!(save_wav(&no_rate, WavFormat::Int16, &path).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_size_past_u64_is_too_long_instead_of_overflowing() {
    let dir = dir("overflow");

    let err = save_wav(&silent(u64::MAX / 4, 8), WavFormat::Int32, &dir.path().join("out.wav")).unwrap_err();

    assert_eq!(err.to_string(), "too long for a WAV file (4 GB limit)");
}

#[test]
fn the_widest_wav_saves_with_a_block_sized_buffer() {
    let dir = dir("wide");
    let path = dir.path().join("out.wav");

    save_wav(&silent(3, 32_767), WavFormat::Int16, &path).unwrap();

    let reader = hound::WavReader::open(&path).unwrap();
    assert_eq!((reader.spec().channels, reader.duration()), (32_767, 3));
}
