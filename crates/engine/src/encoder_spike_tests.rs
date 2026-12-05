use crate::load;
use flacenc::component::BitRepr;
use flacenc::error::Verify;
use std::f64::consts::TAU;
use std::num::{NonZeroU8, NonZeroU32};
use std::path::PathBuf;

const RATE: u32 = 48_000;
const FRAMES: usize = 48_000;
const FLAC_FRAMES: usize = 45_056;

fn sine() -> Vec<f32> {
    (0..FRAMES).flat_map(|i| [(TAU * 440.0 * i as f64 / f64::from(RATE)).sin() as f32 * 0.5; 2]).collect()
}

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("fm-studio-spike-{}-{name}", std::process::id()))
}

fn decoded(path: &PathBuf) -> (u32, usize) {
    let peaks = load(path).unwrap();
    let out = (peaks.data().rate, peaks.data().frames());
    drop(peaks);
    std::fs::remove_file(path).unwrap();
    out
}

#[test]
fn mp3_round_trips() {
    let mut enc = rusty_mp3::Mp3Encoder::new(rusty_mp3::Mp3EncoderConfig { bitrate_kbps: 192, vbr_quality: None });
    enc.push_pcm_f32(&sine(), 2, RATE).unwrap();
    enc.finish();
    let mut bytes = Vec::new();
    while let Ok(packet) = enc.next_packet() {
        bytes.extend_from_slice(&packet);
    }
    let path = temp("a.mp3");
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(decoded(&path), (RATE, FRAMES));
}

#[test]
fn flac_round_trips() {
    let samples: Vec<i32> = sine()[..FLAC_FRAMES * 2].iter().map(|v| (v * 32_767.0).round() as i32).collect();
    let config = flacenc::config::Encoder::default().into_verified().unwrap();
    let source = flacenc::source::MemSource::from_samples(&samples, 2, 16, RATE as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size).unwrap();
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).unwrap();
    let path = temp("a.flac");
    std::fs::write(&path, sink.as_slice()).unwrap();
    assert_eq!(decoded(&path), (RATE, FLAC_FRAMES));
}

#[test]
fn vorbis_round_trips() {
    let planar: Vec<Vec<f32>> = (0..2).map(|c| sine().iter().skip(c).step_by(2).copied().collect()).collect();
    let mut bytes = Vec::new();
    let mut enc =
        vorbis_rs::VorbisEncoderBuilder::new(NonZeroU32::new(RATE).unwrap(), NonZeroU8::new(2).unwrap(), &mut bytes)
            .unwrap()
            .build()
            .unwrap();
    for start in (0..FRAMES).step_by(1024) {
        let end = (start + 1024).min(FRAMES);
        enc.encode_audio_block([&planar[0][start..end], &planar[1][start..end]]).unwrap();
    }
    enc.finish().unwrap();
    let path = temp("a.ogg");
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(decoded(&path), (RATE, FRAMES));
}
