use fm_studio_engine::{Effect, EffectKind, EffectSettings, Eq, Planar};
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const SECONDS: usize = 60;
const BLOCK: usize = 4096;
const RUNS: usize = 7;

fn channel(seed: u64, frames: usize) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let noise = (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            0.5 * (i as f32 * 0.029).sin() + 0.05 * noise
        })
        .collect()
}

fn every_band_on() -> Eq {
    let mut eq = Eq::default();
    for band in &mut eq.bands {
        band.enabled = true;
        band.slope = 60.0;
        if !band.kind.is_pass() {
            band.gain_db = 2.0;
        }
    }
    eq
}

fn voice() -> Eq {
    let mut eq = Eq::default();
    for (band, freq, gain) in [(0, 70.0, 0.0), (1, 120.0, -2.0), (3, 250.0, -3.0), (5, 3_000.0, 2.5), (7, 9_000.0, 3.0)] {
        eq.bands[band].freq = freq;
        eq.bands[band].gain_db = gain;
        eq.bands[band].enabled = true;
    }
    eq.bands[0].slope = 24.0;
    eq
}

fn best(eq: &Eq, input: &[Vec<f32>]) -> Duration {
    let frames = input[0].len();
    (0..RUNS)
        .map(|_| {
            let mut eq = eq.clone();
            eq.prepare(RATE, 2, frames as u64, BLOCK);
            let mut block = Planar::new(2, BLOCK);
            let started = Instant::now();
            let mut at = 0;
            while at < frames {
                let n = (frames - at).min(BLOCK);
                block.set_frames(n);
                for (c, samples) in input.iter().enumerate() {
                    block.channel_mut(c).copy_from_slice(&samples[at..at + n]);
                }
                eq.process(at as u64, &mut block);
                at += n;
            }
            started.elapsed()
        })
        .min()
        .unwrap_or_default()
}

fn main() {
    let frames = RATE as usize * SECONDS;
    let input = [channel(1, frames), channel(2, frames)];
    println!("One stereo EQ over {SECONDS} s at {RATE} Hz, {BLOCK}-frame blocks, best of {RUNS}");
    for (label, eq) in [
        ("default settings", EffectSettings::of(EffectKind::Eq).eq()),
        ("voice: HP 24 dB/oct, 4 bands", voice()),
        ("every band on, HP/LP 60 dB/oct", every_band_on()),
    ] {
        let took = best(&eq, &input);
        let speed = SECONDS as f64 / took.as_secs_f64();
        println!("{label:<32} {:>8.1} ms {speed:>8.0}x real time", took.as_secs_f64() * 1e3);
    }
}
