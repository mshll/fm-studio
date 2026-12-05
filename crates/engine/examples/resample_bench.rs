use fm_studio_engine::Resampler;
use std::f64::consts::TAU;
use std::time::Instant;

const FROM: u32 = 48_000;
const TO: u32 = 44_100;
const CHANNELS: usize = 2;
const SECONDS: usize = 60;
const BLOCK: usize = FROM as usize / 100;

fn main() -> std::io::Result<()> {
    let input: Vec<f32> = (0..FROM as usize * SECONDS)
        .flat_map(|i| {
            let t = i as f64 / f64::from(FROM);
            [(TAU * 1_000.0 * t).sin() as f32 * 0.5, (TAU * 440.0 * t).sin() as f32 * 0.25]
        })
        .collect();
    let mut resampler = Resampler::new(FROM, TO, CHANNELS)?;
    let mut out = Vec::with_capacity(2 * BLOCK * CHANNELS);
    let mut frames = 0u64;
    let began = Instant::now();
    for block in input.chunks(BLOCK * CHANNELS) {
        out.clear();
        resampler.process(block, &mut out);
        frames += (out.len() / CHANNELS) as u64;
    }
    out.clear();
    resampler.finish(&mut out);
    frames += (out.len() / CHANNELS) as u64;
    let elapsed = began.elapsed();
    println!(
        "{SECONDS} s stereo {FROM} -> {TO} Hz in {BLOCK}-frame blocks: {frames} frames out in {:.1} ms, {:.0}x real time",
        elapsed.as_secs_f64() * 1_000.0,
        SECONDS as f64 / elapsed.as_secs_f64()
    );
    Ok(())
}
