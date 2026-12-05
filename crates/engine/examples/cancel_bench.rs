use fm_studio_engine::{
    AudioData, Chain, EffectKind, EffectSettings, NoisePrint, Peaks, Session, Span, WavFormat, load, resample, save_wav,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const MINUTES: usize = 10;
const CANCEL_AT: [f64; 5] = [0.05, 0.25, 0.5, 0.75, 0.95];

fn channel(seed: u64, frames: usize) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let noise = (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            let voice = if (i / RATE as usize).is_multiple_of(4) { 0.0 } else { 0.4 * (i as f32 * 0.031).sin() };
            voice + 0.02 * noise
        })
        .collect()
}

fn steps() -> Vec<(&'static str, EffectSettings)> {
    let mut loudness = EffectSettings::of(EffectKind::Normalize);
    loudness.choice = 1;
    EffectKind::ALL
        .into_iter()
        .filter(|k| !matches!(k, EffectKind::CapturePrint | EffectKind::Silence))
        .map(|k| (k.name(), EffectSettings::of(k)))
        .chain(std::iter::once(("Normalize (loudness)", loudness)))
        .collect()
}

fn run(session: &Session, step: &EffectSettings, print: &Arc<NoisePrint>, cancel_after: Option<Duration>) -> Duration {
    let chain = Chain { steps: vec![step.clone()] };
    let span = Span::between(0, session.frames());
    let cancel = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let result = chain.apply(session.clone(), span, Some(print.clone()), &cancel);
            (Instant::now(), result.map(drop))
        });
        let started = Instant::now();
        let Some(after) = cancel_after else {
            let (done, result) = worker.join().expect("worker");
            result.expect("uncancelled run");
            return done - started;
        };
        std::thread::sleep(after);
        let cancelled = Instant::now();
        cancel.store(true, Ordering::Relaxed);
        let (done, _) = worker.join().expect("worker");
        done.saturating_duration_since(cancelled)
    })
}

fn main() {
    let frames = RATE as usize * 60 * MINUTES;
    let path = std::env::temp_dir().join(format!("fm-studio-cancel-bench-{}.wav", std::process::id()));
    let generated = AudioData::from_vecs(RATE, vec![channel(1, frames), channel(2, frames)]);
    save_wav(&Session::single(Arc::new(Peaks::build(Arc::new(generated))), "bench"), WavFormat::Int16, &path)
        .expect("write wav");

    let started = Instant::now();
    let loaded = Arc::new(load(&path).expect("load"));
    let decode = started.elapsed();
    let started = Instant::now();
    drop(resample(&loaded, 44_100).expect("resample"));
    let resampled = started.elapsed();
    std::fs::remove_file(&path).expect("remove wav");

    let session = Session::single(loaded, "bench");
    let print = Arc::new(NoisePrint::capture(&session, Span::between(0, u64::from(RATE))).expect("print"));
    println!("{MINUTES} min stereo {RATE} Hz 16-bit WAV");
    println!("uncancellable: load (decode) {:.2} s, resample to 44.1 kHz {:.2} s", decode.as_secs_f64(), resampled.as_secs_f64());
    println!();
    println!("{:<24} {:>10} {:>16}", "step", "full run", "worst cancel wait");
    for (name, step) in steps() {
        let full = run(&session, &step, &print, None);
        let worst = CANCEL_AT
            .iter()
            .map(|f| run(&session, &step, &print, Some(full.mul_f64(*f))))
            .max()
            .unwrap_or_default();
        println!("{name:<24} {:>8.2} s {:>13.1} ms", full.as_secs_f64(), worst.as_secs_f64() * 1e3);
    }
}
