use fm_studio_engine::{CompressorSection, Dynamics, Effect, ExpanderSection, GateSection, LimiterSection, Planar};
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

fn dynamics(gate: bool, compressor: bool, expander: bool, limiter_db: Option<f32>) -> Dynamics {
    Dynamics::new(
        GateSection { on: gate, threshold_db: -50.0, attack_ms: 1.0, release_ms: 100.0, hold_ms: 1.0 },
        CompressorSection { on: compressor, threshold_db: -20.0, ratio: 4.0, attack_ms: 1.0, release_ms: 50.0, makeup_db: 0.0 },
        ExpanderSection { on: expander, threshold_db: -40.0, ratio: 2.0 },
        LimiterSection { on: limiter_db.is_some(), threshold_db: limiter_db.unwrap_or(0.0), release_ms: 50.0 },
    )
}

fn per_block_us(effect: &Dynamics, rate: u32, input: &[Vec<f32>]) -> f64 {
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
        let loud: Vec<Vec<f32>> = (0..2).map(|c| channel(c + 1, frames, 0.5)).collect();
        let silent: Vec<Vec<f32>> =
            loud.iter().map(|c| c.iter().take(rate as usize / 2).copied().chain(std::iter::repeat(0.0)).take(frames).collect()).collect();
        let budget = BLOCK as f64 / f64::from(rate) * 1e6;
        for (name, effect, input) in [
            ("limiter limiting", dynamics(false, false, false, Some(-20.0)), &loud),
            ("limiter idle", dynamics(false, false, false, Some(0.0)), &loud),
            ("all sections, limiting", dynamics(true, true, true, Some(-20.0)), &loud),
            ("all sections, then silence", dynamics(true, true, true, Some(-20.0)), &silent),
        ] {
            let us = per_block_us(&effect, rate, input);
            println!("{rate} Hz {name:28} {us:8.2} us per {BLOCK}-frame stereo block ({:.2}% of block time)", 100.0 * us / budget);
        }
    }
}
