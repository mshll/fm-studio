use fm_studio_engine::{Compressor, Effect, Limiter, Planar};
use std::time::Instant;

const SECONDS: usize = 20;
const BLOCK: usize = 512;
const RUNS: usize = 5;

fn channel(seed: u64, frames: usize, amplitude: f32) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let noise = (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            amplitude * (0.9 * (i as f32 * 0.029).sin() + 0.1 * noise)
        })
        .collect()
}

fn block_times_us(effect: &dyn Fn() -> Box<dyn Effect>, rate: u32, input: &[Vec<f32>]) -> Vec<f64> {
    let frames = input[0].len();
    let mut best = vec![f64::MAX; frames.div_ceil(BLOCK)];
    for _ in 0..RUNS {
        let mut effect = effect();
        effect.prepare(rate, 2, frames as u64, BLOCK);
        let mut block = Planar::new(2, BLOCK);
        for (n, at) in (0..frames).step_by(BLOCK).enumerate() {
            let len = (frames - at).min(BLOCK);
            block.set_frames(len);
            for (c, samples) in input.iter().enumerate() {
                block.channel_mut(c).copy_from_slice(&samples[at..at + len]);
            }
            let started = Instant::now();
            effect.process(at as u64, &mut block);
            best[n] = best[n].min(started.elapsed().as_secs_f64() * 1e6);
        }
    }
    best
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

fn main() {
    for rate in [48_000, 96_000] {
        let frames = SECONDS * rate as usize;
        let loud: Vec<Vec<f32>> = (0..2).map(|c| channel(c + 1, frames, 1.0)).collect();
        let budget = BLOCK as f64 / f64::from(rate) * 1e6;
        for (link, true_peak) in [(true, false), (false, false), (true, true), (false, true)] {
            let make = move || -> Box<dyn Effect> {
                let mut limiter = Limiter::default();
                (limiter.ceiling_db, limiter.link, limiter.true_peak) = (-6.0, link, true_peak);
                Box::new(limiter)
            };
            let us = mean(&block_times_us(&make, rate, &loud));
            println!(
                "{rate} Hz Hard Limiter link {link:5} true peak {true_peak:5} {us:7.2} us per {BLOCK}-frame stereo block ({:.2}%)",
                100.0 * us / budget
            );
        }
        let burst = rate as usize / 2;
        let silent: Vec<Vec<f32>> =
            loud.iter().map(|c| c[..burst].iter().copied().chain(std::iter::repeat(0.0)).take(frames).collect()).collect();
        for release_ms in [10.0, 100.0, 1_000.0] {
            let make = move || -> Box<dyn Effect> {
                let mut compressor = Compressor::default();
                (compressor.threshold_db, compressor.ratio, compressor.attack_ms, compressor.release_ms) = (-30.0, 8.0, 1.0, release_ms);
                Box::new(compressor)
            };
            let times = block_times_us(&make, rate, &silent);
            let signal = mean(&times[..burst / BLOCK]);
            let second = rate as usize / BLOCK;
            let slowest = times[burst.div_ceil(BLOCK) + 1..].windows(second).map(mean).fold(0.0, f64::max);
            println!(
                "{rate} Hz Compressor release {release_ms:6} ms: signal {signal:.2} us, slowest second of digital silence after the burst {slowest:.2} us (ratio {:.2})",
                slowest / signal
            );
        }
    }
}
