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

    let peaks = load(&path).unwrap();

    let data = peaks.data();
    assert_eq!(data.rate, 44_100);
    assert_eq!(&data.channels[0][..], &left[..]);
    assert_eq!(&data.channels[1][..], &right[..]);
    assert_eq!(data.origin.path(), Some(path.clone()));
}

#[test]
fn load_builds_the_same_peaks_as_a_whole_file_build() {
    let dir = std::env::temp_dir().join(format!("fm-studio-decode-peaks-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mono.wav");
    let samples: Vec<f32> = (0..20_001).map(|i| ((i * 7919) % 2003) as f32 / 2003.0 - 0.5).collect();
    write_wav(&path, 48_000, std::slice::from_ref(&samples));

    let peaks = load(&path).unwrap();

    let whole = Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![samples])));
    assert_eq!(peaks.columns(0, 0.0, 300.0, 70), whole.columns(0, 0.0, 300.0, 70));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_missing_file_is_an_io_error() {
    assert!(matches!(load(Path::new("definitely-not-here.wav")), Err(LoadError::Io(_))));
}

#[test]
fn a_packet_with_extra_channels_keeps_only_the_first_ones() {
    let mut planes = vec![vec![1.0, 2.0], vec![3.0, 4.0], vec![5.0, 6.0]];

    fit(&mut planes, 2);

    assert_eq!(planes, vec![vec![1.0, 2.0], vec![3.0, 4.0]]);
}

#[test]
fn a_packet_with_missing_channels_fills_them_with_silence() {
    let mut planes = vec![vec![1.0, 2.0, 3.0]];

    fit(&mut planes, 3);

    assert_eq!(planes, vec![vec![1.0, 2.0, 3.0], vec![0.0; 3], vec![0.0; 3]]);
}

#[test]
fn sample_rate_reads_the_rate_without_decoding() {
    let dir = std::env::temp_dir().join(format!("fm-rate-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("44k.wav");
    write_wav(&path, 44_100, &[vec![0.0; 10]]);

    assert_eq!(sample_rate(&path).ok(), Some(44_100));
    assert!(matches!(sample_rate(&dir.join("missing.wav")), Err(LoadError::Io(_))));
    std::fs::remove_dir_all(&dir).unwrap();
}
