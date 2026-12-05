use super::*;
use crate::{AudioData, Origin, Peaks};
use std::f64::consts::TAU;

fn sine(rate: u32, freq: f64, frames: usize, channels: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let v = (TAU * freq * i as f64 / f64::from(rate)).sin() as f32 * 0.5;
            std::iter::repeat_n(v, channels)
        })
        .collect()
}

fn run(from: u32, to: u32, input: &[f32], channels: usize, block: usize) -> Vec<f32> {
    let mut r = Resampler::new(from, to, channels).unwrap();
    let mut out = Vec::new();
    for chunk in input.chunks(block * channels) {
        r.process(chunk, &mut out);
    }
    r.finish(&mut out);
    out
}

#[test]
fn output_length_is_the_rounded_ratio_for_any_block_size() {
    for (from, to, frames) in [(48_000, 44_100, 48_000), (44_100, 48_000, 12_345), (96_000, 48_000, 1_001), (48_000, 44_100, 7)] {
        let input = sine(from, 440.0, frames, 2);
        for block in [1, 480, 1024, 5000] {
            let out = run(from, to, &input, 2, block);
            assert_eq!((out.len() / 2) as u64, Resampler::output_frames(from, to, frames as u64), "{from}->{to} {frames} block {block}");
        }
    }
}

#[test]
fn a_sine_keeps_its_phase_and_level() {
    let (from, to, freq) = (48_000, 44_100, 1_000.0);
    let out = run(from, to, &sine(from, freq, 48_000, 1), 1, 480);
    let expected = sine(to, freq, out.len(), 1);
    let worst = out[256..out.len() - 256].iter().zip(&expected[256..]).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-3, "worst error {worst}");
}

#[test]
fn whole_source_resample_keeps_origin_and_same_rate_is_free() {
    let data = AudioData::from_vecs(48_000, vec![sine(48_000, 440.0, 4_800, 1); 2]);
    let data = AudioData { origin: Origin::at(std::env::temp_dir()), ..data };
    let peaks = Arc::new(Peaks::build(Arc::new(data)));
    let same = resample(&peaks, 48_000).unwrap();
    assert!(Arc::ptr_eq(&same, &peaks));
    let down = resample(&peaks, 44_100).unwrap();
    assert_eq!(down.data().rate, 44_100);
    assert_eq!(down.data().frames(), 4_410);
    assert_eq!(down.data().channels.len(), 2);
    assert_eq!(down.data().origin.path(), Some(std::env::temp_dir()));
}
