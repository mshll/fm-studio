use fm_studio_engine::{AudioData, Clip, Duck, Peaks, Session, Track, auto_duck, duck_regions};
use std::f64::consts::TAU;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

const RATE: u32 = 48_000;
const SECONDS: usize = 600;
const RUNS: usize = 5;

fn voice(seed: u32) -> Vec<f32> {
    let mut noise = seed;
    (0..RATE as usize * SECONDS)
        .map(|i| {
            let t = i as f64 / f64::from(RATE);
            let talking = t % 7.0 < 4.5;
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let level = if talking { 0.3 * (TAU * 3.1 * t).sin().abs() } else { 0.001 };
            (level * (f64::from(noise) / f64::from(u32::MAX) - 0.5)) as f32
        })
        .collect()
}

fn music(detune: f64) -> Vec<f32> {
    (0..RATE as usize * SECONDS)
        .map(|i| {
            let t = i as f64 / f64::from(RATE);
            (0.2 * (TAU * 220.0 * detune * t).sin() + 0.1 * (TAU * 330.0 * t).sin()) as f32
        })
        .collect()
}

fn track(name: &str, channels: Vec<Vec<f32>>, pieces: u64) -> Track {
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, channels))));
    let frames = source.data().frames() as u64;
    let len = frames / pieces;
    let clips =
        (0..pieces).map(|i| Clip { offset: i * len, len, at: i * len, ..Clip::whole(source.clone(), 0) }).collect();
    Track { clips, ..Track::new(name) }
}

fn main() {
    let mut session = Session::empty(RATE, 2);
    session.tracks.push(track("Music", vec![music(1.0), music(1.003)], 20));
    session.tracks.push(track("Voice", vec![voice(0x2545_F491), voice(0x9E37_79B9)], 10));
    let duck = Duck::default();
    let mut regions_ms = Vec::with_capacity(RUNS);
    let mut total_ms = Vec::with_capacity(RUNS);
    let mut found = 0;
    for _ in 0..RUNS {
        let t = Instant::now();
        found = black_box(duck_regions(&session, 1, &duck)).len();
        regions_ms.push(t.elapsed().as_secs_f64() * 1e3);
        let t = Instant::now();
        black_box(auto_duck(&session, 0, 1, &duck));
        total_ms.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    println!("{SECONDS} s stereo {RATE} Hz voice + music, {found} regions, median of {RUNS} runs");
    println!("duck_regions  {:>8.1} ms", median(&mut regions_ms));
    let total = median(&mut total_ms);
    println!("auto_duck     {total:>8.1} ms  ({:.1} ms per minute of audio)", total * 60.0 / SECONDS as f64);
}
