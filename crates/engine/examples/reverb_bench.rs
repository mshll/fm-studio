use fm_studio_engine::{Effect, Planar, Reverb, ReverbParams};
use std::time::Instant;

const SECONDS: usize = 20;
const BLOCK: usize = 512;
const RUNS: usize = 5;

fn channel(seed: u64, frames: usize, amplitude: f32) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            amplitude * ((state >> 40) as f32 / (1u64 << 24) as f32 - 0.5)
        })
        .collect()
}

fn dad() -> ReverbParams {
    ReverbParams {
        low_cut_hz: 300.0,
        high_cut_hz: 4_000.0,
        room_size: 60.25,
        width: 85.0,
        diffusion: 70.0,
        damping: 100.0,
        decay_ms: 6_992.6,
        early: 20.0,
        early_delay: 0.5,
        dry: 60.0,
        wet: 40.0,
    }
}

fn per_block_us(rate: u32, input: &[Vec<f32>]) -> f64 {
    let frames = input[0].len();
    let best = (0..RUNS)
        .map(|_| {
            let mut effect = Reverb::new(dad());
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
    for rate in [44_100, 48_000, 96_000] {
        let frames = SECONDS * rate as usize;
        let loud: Vec<Vec<f32>> = (0..2).map(|c| channel(c + 1, frames, 0.5)).collect();
        let silent: Vec<Vec<f32>> =
            loud.iter().map(|c| c.iter().take(rate as usize / 2).copied().chain(std::iter::repeat(0.0)).take(frames).collect()).collect();
        let budget = BLOCK as f64 / f64::from(rate) * 1e6;
        for (name, input) in [("dad's preset, steady noise", &loud), ("dad's preset, then silence", &silent)] {
            let us = per_block_us(rate, input);
            println!("{rate} Hz {name:28} {us:8.2} us per {BLOCK}-frame stereo block ({:.2}% of block time)", 100.0 * us / budget);
        }
    }
}
