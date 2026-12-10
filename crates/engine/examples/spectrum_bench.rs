use fm_studio_engine::{PeakBuilder, SampleWriter, Session, Spectrogram};
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

const RATE: u32 = 48_000;
const COLUMNS: usize = 2560;
const WARM_RUNS: usize = 20;
const SCROLL_STEPS: usize = 50;

fn ms(f: impl FnOnce()) -> f64 {
    let t = Instant::now();
    f();
    t.elapsed().as_secs_f64() * 1e3
}

fn median(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

fn build() -> std::io::Result<Session> {
    let frames = RATE as usize * 3600;
    let mut writer = SampleWriter::new(RATE, 2)?;
    let mut peaks = PeakBuilder::new(2);
    let block = RATE as usize;
    let mut left = vec![0.0; block];
    let mut right = vec![0.0; block];
    for start in (0..frames).step_by(block) {
        for (i, (l, r)) in left.iter_mut().zip(&mut right).enumerate() {
            let t = (start + i) as f64 / f64::from(RATE);
            let sweep = 100.0 * (t / 3600.0 * 7.0).exp2();
            *l = (0.5 * (std::f64::consts::TAU * sweep * t).sin()) as f32;
            *r = (0.3 * (std::f64::consts::TAU * 1000.0 * t).sin()) as f32;
        }
        writer.write_planar(&[&left, &right])?;
        peaks.push_planar(&[&left, &right]);
    }
    let data = Arc::new(writer.finish()?);
    Ok(Session::single(Arc::new(peaks.finish(data)), "bench"))
}

fn main() -> std::io::Result<()> {
    let t = Instant::now();
    let session = Arc::new(build()?);
    let frames = session.frames() as f64;
    println!("built 1 h stereo 48 kHz disk-backed session in {:.1} s", t.elapsed().as_secs_f64());

    let mut spectrogram = Spectrogram::new(64 << 20);
    let whole = frames / COLUMNS as f64;
    let cold = ms(|| {
        black_box(spectrogram.columns(&session, 0.0, whole, COLUMNS));
    });
    let warm = median(
        (0..WARM_RUNS)
            .map(|_| {
                ms(|| {
                    black_box(spectrogram.columns(&session, 0.0, whole, COLUMNS));
                })
            })
            .collect(),
    );
    println!("whole file   fpc {whole:>9.2}  cold {cold:>8.1} ms  warm {warm:>6.2} ms  cache {} bytes", spectrogram.cache_bytes());

    let mut spectrogram = Spectrogram::new(64 << 20);
    let second = f64::from(RATE) / COLUMNS as f64;
    let mid = frames / 2.0;
    let cold = ms(|| {
        black_box(spectrogram.columns(&session, mid, second, COLUMNS));
    });
    let warm = median(
        (0..WARM_RUNS)
            .map(|_| {
                ms(|| {
                    black_box(spectrogram.columns(&session, mid, second, COLUMNS));
                })
            })
            .collect(),
    );
    println!("1 s / 2560   fpc {second:>9.2}  cold {cold:>8.1} ms  warm {warm:>6.2} ms  cache {} bytes", spectrogram.cache_bytes());

    let mut spectrogram = Spectrogram::new(64 << 20);
    let fpc = 1024.0;
    let first = ms(|| {
        black_box(spectrogram.columns(&session, mid, fpc, COLUMNS));
    });
    let steps: Vec<f64> = (1..=SCROLL_STEPS)
        .map(|k| {
            let start = mid + (k * 100) as f64 * fpc;
            ms(|| {
                black_box(spectrogram.columns(&session, start, fpc, COLUMNS));
            })
        })
        .collect();
    let max = steps.iter().copied().fold(0.0, f64::max);
    println!(
        "scroll 100px fpc {fpc:>9.2}  first {first:>7.1} ms  {SCROLL_STEPS} steps median {:>6.2} ms  max {max:>6.2} ms  cache {} bytes",
        median(steps),
        spectrogram.cache_bytes()
    );
    Ok(())
}
