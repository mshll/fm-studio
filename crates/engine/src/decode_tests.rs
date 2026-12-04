use super::*;

fn write_wav(path: &Path, rate: u32, channels: &[Vec<f32>]) {
    let spec = hound::WavSpec {
        channels: channels.len() as u16,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..channels[0].len() {
        for ch in channels {
            w.write_sample(ch[i]).unwrap();
        }
    }
    w.finalize().unwrap();
}

#[test]
fn loads_a_stereo_float_wav_sample_exact() {
    let dir = std::env::temp_dir().join("fm-studio-decode-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("stereo.wav");
    let left: Vec<f32> = (0..10_000).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
    let right: Vec<f32> = left.iter().map(|v| -v).collect();
    write_wav(&path, 44_100, &[left.clone(), right.clone()]);

    let data = load(&path).unwrap();

    assert_eq!(data.rate, 44_100);
    assert_eq!(data.channels, vec![left, right]);
}

#[test]
fn a_missing_file_is_an_io_error() {
    let err = load(Path::new("definitely-not-here.wav")).unwrap_err();
    assert!(matches!(err, LoadError::Io(_)));
}
