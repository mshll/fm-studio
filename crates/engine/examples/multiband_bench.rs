use fm_studio_engine::{Effect, Multiband, MultibandBand, MultibandLimiter, Planar, db_to_gain};
use std::time::Instant;

const SECONDS: usize = 20;
const BLOCK: usize = 512;
const RUNS: usize = 5;
const RMS_DB: f32 = -13.0;

fn pink(seed: u64, frames: usize) -> Vec<f32> {
    let mut state = seed;
    let mut b = [0.0f32; 3];
    let raw: Vec<f32> = (0..frames)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let white = (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            b = [0.99765 * b[0] + white * 0.099_046, 0.963 * b[1] + white * 0.296_516_4, 0.57 * b[2] + white * 1.052_691_3];
            b.iter().sum::<f32>() + white * 0.1848
        })
        .collect();
    let rms = (raw.iter().map(|v| f64::from(v * v)).sum::<f64>() / frames as f64).sqrt() as f32;
    raw.iter().map(|v| v * db_to_gain(RMS_DB) / rms).collect()
}

fn fhd() -> Multiband {
    let band = |threshold_db, ratio, attack_ms| MultibandBand {
        on: true,
        solo: false,
        threshold_db,
        ratio,
        attack_ms,
        release_ms: 100.0,
        gain_db: 0.0,
    };
    Multiband::new(
        [120.0, 2_000.0, 10_000.0],
        [band(-22.0, 2.3, 2.0), band(-22.0, 2.6, 3.0), band(-22.0, 2.6, 2.5), band(-30.0, 3.0, 3.0)],
        0.0,
        MultibandLimiter { on: true, threshold_db: -6.0, margin_db: -1.0, attack_ms: 2.0, release_ms: 500.0, brickwall: true },
    )
}

fn per_block_us(effect: &Multiband, rate: u32, input: &[Vec<f32>]) -> f64 {
    let frames = input[0].len();
    let best = (0..RUNS)
        .map(|_| {
            let mut effect = effect.clone();
            effect.prepare(rate, 2, frames as u64, BLOCK);
            let mut block = Planar::new(2, BLOCK);
            let started = Instant::now();
            let mut at = 0;
            while at < frames {
                let n = (frames - at).min(BLOCK);
                block.set_frames(n);
                for (c, samples) in input.iter().enumerate() {
                    block.channel_mut(c).copy_from_slice(&samples[at..at + n]);
                }
                effect.process(at as u64, &mut block);
                at += n;
            }
            started.elapsed()
        })
        .min()
        .unwrap_or_default();
    best.as_secs_f64() * 1e6 / frames.div_ceil(BLOCK) as f64
}

fn main() {
    for rate in [48_000, 96_000] {
        let frames = SECONDS * rate as usize;
        let input: Vec<Vec<f32>> = (0..2).map(|c| pink(c + 1, frames)).collect();
        let budget = BLOCK as f64 / f64::from(rate) * 1e6;
        let us = per_block_us(&fhd(), rate, &input);
        println!(
            "{rate} Hz FHD on pink noise at {RMS_DB} dBFS RMS {us:8.2} us per {BLOCK}-frame stereo block ({:.2}% of block time)",
            100.0 * us / budget
        );
    }
}
