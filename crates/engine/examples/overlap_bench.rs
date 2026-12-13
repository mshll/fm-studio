use fm_studio_engine::{AudioData, Clip, Duck, Mixdown, Peaks, Renderer, Session, Track, duck_regions, render_all};
use std::f64::consts::TAU;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

const RATE: u32 = 48_000;
const SECONDS: u64 = 600;
const BLOCK: usize = 1024;
const SAMPLED_BLOCKS: u64 = 200;
const RUNS: usize = 3;

fn source() -> Arc<Peaks> {
    let mut noise = 0x2545_F491_u32;
    let samples = (0..RATE as usize * SECONDS as usize)
        .map(|i| {
            let t = i as f64 / f64::from(RATE);
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let level = if t % 7.0 < 4.5 { 0.3 * (TAU * 3.1 * t).sin().abs() } else { 0.001 };
            (level * (f64::from(noise) / f64::from(u32::MAX) - 0.5)) as f32
        })
        .collect();
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, vec![samples]))))
}

fn end_to_end(source: &Arc<Peaks>, count: u64, split: bool) -> Session {
    let len = RATE as u64 * SECONDS / count;
    let offset = |i: u64| if split { i * len } else { (i * 7_919 % count) * len };
    let clips = (0..count).map(|i| Clip { offset: offset(i), len, at: i * len, ..Clip::whole(source.clone(), 0) }).collect();
    session(clips)
}

fn stacked(source: &Arc<Peaks>, count: u64, depth: u64) -> Session {
    let step = RATE as u64 * SECONDS / (count + depth);
    let clips =
        (0..count).map(|i| Clip { offset: i * step / 2, len: depth * step, at: i * step, ..Clip::whole(source.clone(), 0) }).collect();
    session(clips)
}

fn session(clips: Vec<Clip>) -> Session {
    let mut s = Session::empty(RATE, 1);
    s.tracks.push(Track { clips, ..Track::new("t") });
    s
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn block_us(s: &Session, prepared: bool) -> f64 {
    let frames = s.frames();
    let mut out = vec![0.0; BLOCK];
    median(
        (0..RUNS)
            .map(|_| {
                let t = Instant::now();
                let mix = Mixdown::new(s);
                for k in 0..SAMPLED_BLOCKS {
                    let at = frames * k / SAMPLED_BLOCKS;
                    if prepared {
                        mix.render_all(at, &mut out, 1)
                    } else {
                        render_all(s, at, &mut out, 1)
                    }
                    black_box(&out);
                }
                t.elapsed().as_secs_f64() * 1e6 / SAMPLED_BLOCKS as f64
            })
            .collect(),
    )
}

fn overlaps_us(s: &Session) -> f64 {
    median(
        (0..RUNS)
            .map(|_| {
                let t = Instant::now();
                for _ in 0..20 {
                    black_box(s.tracks[0].overlaps());
                }
                t.elapsed().as_secs_f64() * 1e6 / 20.0
            })
            .collect(),
    )
}

fn duck_ms(s: &Session) -> f64 {
    median(
        (0..RUNS)
            .map(|_| {
                let t = Instant::now();
                black_box(duck_regions(s, 0, &Duck::default()));
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect(),
    )
}

fn export_ms(s: &Session) -> f64 {
    let frames = s.frames() as usize;
    let mut out = vec![0.0; RATE as usize];
    median(
        (0..RUNS)
            .map(|_| {
                let t = Instant::now();
                let mut renderer = Renderer::new(s, 0, 1).expect("renderer");
                for _ in 0..frames.div_ceil(out.len()) {
                    renderer.render(&mut out);
                    black_box(&out);
                }
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect(),
    )
}

fn main() {
    let source = source();
    println!("{SECONDS} s mono {RATE} Hz, one track, median of {RUNS} runs; block = mean of {SAMPLED_BLOCKS} {BLOCK}-frame blocks");
    println!("{:<28} {:>11} {:>13} {:>13} {:>10} {:>14}", "case", "block us", "one-shot us", "duck ms", "export ms", "overlaps() us");
    let cases: Vec<(String, Session)> = vec![
        ("200 end to end, split".into(), end_to_end(&source, 200, true)),
        ("1000 end to end, split".into(), end_to_end(&source, 1000, true)),
        ("1000 end to end, separate".into(), end_to_end(&source, 1000, false)),
        ("200 stacked 20 deep".into(), stacked(&source, 200, 20)),
    ];
    for (name, s) in &cases {
        let row = (block_us(s, true), block_us(s, false), duck_ms(s), export_ms(s), overlaps_us(s));
        println!("{name:<28} {:>11.1} {:>13.1} {:>13.1} {:>10.1} {:>14.1}", row.0, row.1, row.2, row.3, row.4);
    }
}
