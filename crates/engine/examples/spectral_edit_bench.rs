use fm_studio_engine::{AudioData, Band, Peaks, Session, Span, render_all, spectral_delete, spectral_heal};
use realfft::RealFftPlanner;
use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Instant;

const RATE: u32 = 48_000;
const FRAMES: usize = 96_000;

fn tone(hz: f64, amp: f64) -> Vec<f32> {
    (0..FRAMES).map(|i| (amp * (TAU * hz * i as f64 / f64::from(RATE)).sin()) as f32).collect()
}

fn noise(amp: f32, seed: u32) -> Vec<f32> {
    let mut state = seed;
    (0..FRAMES)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            amp * ((state >> 8) as f32 / (1u32 << 23) as f32 - 1.0)
        })
        .collect()
}

fn click(at: usize) -> Vec<f32> {
    let mut v = vec![0.0; FRAMES];
    for (i, s) in v[at..at + 48].iter_mut().enumerate() {
        let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
        *s = sign * 0.8 * (1.0 - i as f32 / 48.0);
    }
    v
}

fn sum(parts: &[&[f32]]) -> Vec<f32> {
    (0..FRAMES).map(|i| parts.iter().map(|p| p[i]).sum()).collect()
}

fn session(samples: Vec<f32>) -> Session {
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, vec![samples])))), "bench")
}

fn samples(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize];
    render_all(session, 0, &mut out, 1);
    out
}

fn rms(v: &[f32]) -> f64 {
    (v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
}

fn db(ratio: f64) -> f64 {
    20.0 * ratio.max(1e-30).log10()
}

fn diff(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x - y).collect()
}

fn band_power(v: &[f32], low: f64, high: f64) -> (f64, f64) {
    let n = v.len();
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(n);
    let mut input: Vec<f64> = v.iter().enumerate().map(|(i, x)| f64::from(*x) * (0.5 - 0.5 * (TAU * i as f64 / n as f64).cos())).collect();
    let mut spectrum = fft.make_output_vec();
    fft.process(&mut input, &mut spectrum).expect("fft");
    let bin_hz = f64::from(RATE) / n as f64;
    spectrum.iter().enumerate().fold((0.0, 0.0), |(inside, outside), (k, x)| {
        if (low..=high).contains(&(k as f64 * bin_hz)) { (inside + x.norm_sqr(), outside) } else { (inside, outside + x.norm_sqr()) }
    })
}

fn untouched(x: &[f32], y: &[f32], span: Span) -> bool {
    let (a, b) = (span.start as usize, span.end as usize);
    x[..a] == y[..a] && x[b..] == y[b..]
}

fn main() -> std::io::Result<()> {
    let bed = sum(&[&tone(1_000.0, 0.25), &tone(5_000.0, 0.25), &noise(0.05, 7)]);
    let input = session(bed.clone());
    let span = Span::between(24_000, 48_000);
    let (low, high) = (4_000.0, 6_000.0);
    let (out, _) = spectral_delete(&input, span, Band { low_hz: low, high_hz: high })?;
    let y = samples(&out);
    let change = diff(&y[24_000..48_000], &bed[24_000..48_000]);
    let (inside, outside) = band_power(&change, low, high);
    println!("delete 4-6 kHz box, 0.5 s: samples outside the box time bit-identical: {}", untouched(&bed, &y, span));
    println!("delete 4-6 kHz box, 0.5 s: change outside 4-6 kHz re change inside: {:.1} dB", 10.0 * (outside / inside).log10());

    let hum = sum(&[&tone(55.0, 0.25), &tone(1_000.0, 0.25), &noise(0.05, 4)]);
    let (low, high) = (50.0, 60.0);
    let (out, _) = spectral_delete(&session(hum.clone()), span, Band { low_hz: low, high_hz: high })?;
    let y = samples(&out);
    let change = diff(&y[24_000..48_000], &hum[24_000..48_000]);
    let (inside, outside) = band_power(&change, low, high);
    let (near, _) = band_power(&change, low - 47.0, high + 47.0);
    println!("delete 50-60 Hz box, 0.5 s: change outside 50-60 Hz re inside: {:.1} dB", 10.0 * (outside / inside).log10());
    println!(
        "delete 50-60 Hz box, 0.5 s: change beyond 3-107 Hz re inside: {:.1} dB",
        10.0 * ((outside - (near - inside)) / inside).log10()
    );

    for (name, clean) in [
        ("tone bed (440 Hz + 2.5 kHz)", sum(&[&tone(440.0, 0.3), &tone(2_500.0, 0.1)])),
        ("noise bed (-26 dBFS rms)", noise(0.1, 3)),
        ("speech-band bed (tones + noise)", sum(&[&tone(220.0, 0.2), &tone(1_300.0, 0.05), &noise(0.02, 9)])),
    ] {
        let clicked = sum(&[&clean, &click(48_000)]);
        let span = Span::between(47_760, 48_288);
        let (out, _) = spectral_heal(&session(clicked.clone()), span, Band::FULL)?;
        let y = samples(&out);
        let boxed = 47_760..48_288;
        let residual =
            db(rms(&diff(&y[boxed.clone()], &clean[boxed.clone()])) / rms(&diff(&clicked[boxed.clone()], &clean[boxed.clone()])));
        let level = db(rms(&y[boxed.clone()]) / rms(&clean[boxed]));
        println!(
            "heal 11 ms full-band box over a 1 ms click, {name}: residual re click {residual:.1} dB, level re clean {level:+.2} dB, outside untouched: {}",
            untouched(&clicked, &y, span)
        );
    }

    let long = session(noise(0.1, 5).repeat(16));
    for seconds in [1u64, 10, 30] {
        let span = Span::between(1_000, 1_000 + seconds * u64::from(RATE));
        let t = Instant::now();
        spectral_heal(&long, span, Band { low_hz: 2_000.0, high_hz: 8_000.0 })?;
        let heal = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        spectral_delete(&long, span, Band { low_hz: 2_000.0, high_hz: 8_000.0 })?;
        let delete = t.elapsed().as_secs_f64() * 1e3;
        println!("{seconds} s mono box at 48 kHz: heal {heal:.0} ms, delete {delete:.0} ms");
    }
    Ok(())
}
