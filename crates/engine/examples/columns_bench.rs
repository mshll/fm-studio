use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;
use fm_studio_engine::{AudioData, Peaks, Session, Span};

const RATE: u32 = 48_000;
const COLUMNS: usize = 2560;
const RUNS: usize = 200;

fn median_us(mut f: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[RUNS / 2]
}

fn report(label: &str, peaks: &Peaks, session: &Session) {
    let frames = session.frames() as f64;
    for fpp in [67_500.0, 4096.0, 300.0, 10.0] {
        let start = ((frames - fpp * COLUMNS as f64) / 2.0).max(0.0);
        let old = median_us(|| {
            black_box(peaks.columns(0, start, fpp, COLUMNS));
        });
        let new = median_us(|| {
            black_box(session.columns(0, start, fpp, COLUMNS));
        });
        println!("{label:>12}  fpp {fpp:>7}  Peaks::columns {old:>8.1} us  Session::columns {new:>8.1} us");
    }
}

fn main() {
    let frames = RATE as usize * 3600;
    let left: Vec<f32> = (0..frames).map(|i| ((i as f32) * 0.0287).sin() * 0.8).collect();
    let right: Vec<f32> = left.iter().map(|v| -v).collect();
    let peaks = Arc::new(Peaks::build(Arc::new(AudioData { rate: RATE, channels: vec![left, right] })));
    let mut session = Session::single(peaks.clone(), "bench");
    report("unedited", &peaks, &session);
    for k in 0..500u64 {
        let at = (k * 7_919_993 + 1_234) % (session.frames() - 2_000);
        session.delete(Span::between(at, at + 997));
    }
    println!("clips after deletes: {}", session.tracks[0].clips.len());
    report("500 deletes", &peaks, &session);
}
