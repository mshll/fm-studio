use fm_studio_engine::{Effect, EffectKind, EffectSettings, Planar};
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

fn dad() -> EffectSettings {
    let mut s = EffectSettings::of(EffectKind::Mastering);
    s.values = vec![30.0, 0.0, 12.0, 617.0, 2.8, 0.9, 8_747.0, -1.1, 12.0, 25.0, 25.0, 60.0, 45.0, 0.0];
    s.choice = 1;
    s.bands_on[..3].copy_from_slice(&[false, true, true]);
    s
}

fn per_block_us(settings: &EffectSettings, rate: u32, input: &[Vec<f32>]) -> f64 {
    let frames = input[0].len();
    let best = (0..RUNS)
        .map(|_| {
            let mut effect = settings.mastering();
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
        let input: Vec<Vec<f32>> = (0..2).map(|c| channel(c + 1, frames, 0.5)).collect();
        let budget = BLOCK as f64 / f64::from(rate) * 1e6;
        for (name, settings) in [("dad's preset", dad()), ("Audition defaults", EffectSettings::of(EffectKind::Mastering))] {
            let us = per_block_us(&settings, rate, &input);
            println!("{rate} Hz {name:18} {us:8.2} us per {BLOCK}-frame stereo block ({:.2}% of block time)", 100.0 * us / budget);
        }
    }
}
