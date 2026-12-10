use fm_studio_engine::{DeReverb, DeReverbFocus, Effect, Planar};
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use std::f64::consts::{PI, TAU};
use std::path::Path;
use std::time::Instant;

const RATE: u32 = 48_000;
const SECONDS: f64 = 10.0;
const END_SILENCE: f64 = 1.5;
const RAMP_SECONDS: f64 = 0.01;
const TAIL_GUARD: f64 = 0.05;
const BLOCK: usize = 512;
const RUNS: usize = 5;
const SHADOW: f32 = 1.0 / 64.0;
const RT60S: [f32; 3] = [0.3, 0.6, 1.0];
const ANALYSIS: usize = 2_048;
const ANALYSIS_HOP: usize = 512;
const BAND_HZ: (f32, f32) = (100.0, 8_000.0);
const STEP_DB: f64 = 10.0;
const NOISE_DBFS: f64 = -50.0;
const NOISE_LEVELS_DBFS: [f64; 3] = [-60.0, -50.0, -40.0];
const LATE_SECONDS: f64 = 0.05;

struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    fn gauss(&mut self) -> f64 {
        let (u, v) = (1.0 - self.unit(), self.unit());
        (-2.0 * u.ln()).sqrt() * (TAU * v).cos()
    }
}

struct Resonator {
    a: f64,
    b: f64,
    c: f64,
    y1: f64,
    y2: f64,
}

impl Resonator {
    fn new(hz: f64, bandwidth: f64) -> Resonator {
        let t = 1.0 / f64::from(RATE);
        let c = -(-TAU * bandwidth * t).exp();
        let b = 2.0 * (-PI * bandwidth * t).exp() * (TAU * hz * t).cos();
        Resonator { a: 1.0 - b - c, b, c, y1: 0.0, y2: 0.0 }
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.a * x + self.b * self.y1 + self.c * self.y2;
        (self.y2, self.y1) = (self.y1, y);
        y
    }
}

#[derive(Clone, Copy)]
struct Syllable {
    start: usize,
    end: usize,
    voiced: bool,
}

fn vowel(rng: &mut Rng, len: usize) -> Vec<f64> {
    let (from, to) = (rng.range(100.0, 160.0), rng.range(100.0, 160.0));
    let harmonics = (4_000.0 / from.max(to)).floor();
    let mut formants = [
        Resonator::new(rng.range(300.0, 800.0), 80.0),
        Resonator::new(rng.range(900.0, 2_300.0), 100.0),
        Resonator::new(rng.range(2_400.0, 3_200.0), 150.0),
    ];
    let tilt = 1.0 - (-TAU * 300.0 / f64::from(RATE)).exp();
    let (mut phase, mut tilted) = (0.0f64, 0.0);
    (0..len)
        .map(|i| {
            phase = (phase + TAU * (from + (to - from) * i as f64 / len as f64) / f64::from(RATE)) % TAU;
            let den = (phase / 2.0).sin();
            let source = if den.abs() < 1e-9 { harmonics } else { (((harmonics + 0.5) * phase).sin() / den - 1.0) / 2.0 };
            tilted += (source - tilted) * tilt;
            formants.iter_mut().fold(tilted, |x, f| f.run(x))
        })
        .collect()
}

fn fricative(rng: &mut Rng, len: usize) -> Vec<f64> {
    let mut hiss = Resonator::new(rng.range(3_500.0, 5_500.0), 2_000.0);
    (0..len).map(|_| hiss.run(rng.gauss())).collect()
}

fn speech() -> (Vec<f32>, Vec<Syllable>) {
    let rate = f64::from(RATE);
    let mut rng = Rng(0x005e_ed0f_d1c7_10a5);
    let mut out = vec![0.0f32; (SECONDS * rate) as usize];
    let last = out.len() - (END_SILENCE * rate) as usize;
    let ramp = (RAMP_SECONDS * rate) as usize;
    let mut syllables = Vec::new();
    let mut at = (0.25 * rate) as usize;
    for i in 0.. {
        let hissed = i % 5 == 3;
        let seconds = match (hissed, i % 3 == 1) {
            (true, _) => rng.range(0.12, 0.25),
            (false, true) => rng.range(0.3, 0.6),
            (false, false) => rng.range(0.12, 0.3),
        };
        let len = (seconds * rate) as usize;
        if at + len > last {
            break;
        }
        let sound = if hissed { fricative(&mut rng, len) } else { vowel(&mut rng, len) };
        let target = if hissed { 0.03 } else { 0.1 * 10f64.powf(rng.range(-3.0, 3.0) / 20.0) };
        let rms = (sound.iter().map(|v| v * v).sum::<f64>() / len as f64).sqrt();
        for (i, v) in sound.iter().enumerate() {
            let edge = i.min(len - 1 - i);
            let fade = if edge < ramp { 0.5 - 0.5 * (PI * edge as f64 / ramp as f64).cos() } else { 1.0 };
            out[at + i] = (v / rms * target * fade) as f32;
        }
        syllables.push(Syllable { start: at, end: at + len, voiced: !hissed });
        at += len + (rng.range(0.25, 0.6) * rate) as usize;
    }
    (out, syllables)
}

fn stepped(dry: &[f32], syllables: &[Syllable]) -> Vec<f32> {
    let ramp = (RAMP_SECONDS * f64::from(RATE)) as usize;
    let depth = 1.0 - 10f64.powf(-STEP_DB / 20.0);
    let mut out = dry.to_vec();
    for s in syllables.iter().filter(|s| s.voiced) {
        let mid = (s.start + s.end) / 2;
        for (i, v) in out[mid..s.end].iter_mut().enumerate() {
            let t = (i as f64 / ramp as f64).min(1.0);
            *v *= (1.0 - depth * (0.5 - 0.5 * (PI * t).cos())) as f32;
        }
    }
    out
}

fn quiet_halves(syllables: &[Syllable]) -> Vec<(usize, usize)> {
    syllables.iter().filter(|s| s.voiced).map(|s| ((s.start + s.end) / 2, s.end)).collect()
}

fn pink(len: usize, dbfs: f64) -> Vec<f32> {
    let mut rng = Rng(0x0000_9e37_79b9_7f4a);
    let (mut b0, mut b1, mut b2) = (0.0f64, 0.0f64, 0.0f64);
    let raw: Vec<f64> = (0..len)
        .map(|_| {
            let w = rng.gauss();
            b0 = 0.99765 * b0 + w * 0.099_046_0;
            b1 = 0.963 * b1 + w * 0.296_516_4;
            b2 = 0.57 * b2 + w * 1.052_691_3;
            b0 + b1 + b2 + w * 0.1848
        })
        .collect();
    let rms = (raw.iter().map(|v| v * v).sum::<f64>() / len as f64).sqrt();
    let target = 10f64.powf(dbfs / 20.0);
    raw.iter().map(|v| (v / rms * target) as f32).collect()
}

fn late_only(h: &[f32]) -> Vec<f32> {
    let cut = (LATE_SECONDS * f64::from(RATE)).round() as usize;
    h.iter().enumerate().map(|(n, v)| if n < cut { 0.0 } else { *v }).collect()
}

fn shadowed(effect: DeReverb, wet: &[f32], parts: &[&[f32]]) -> (Vec<f32>, Vec<Vec<f32>>) {
    let inputs: Vec<Vec<f32>> = parts
        .iter()
        .flat_map(|part| [1.0, -1.0].map(|sign| wet.iter().zip(*part).map(|(x, d)| x + sign * SHADOW * d).collect::<Vec<f32>>()))
        .collect();
    let (out, _) = processed(effect, &inputs);
    let output = (0..wet.len()).map(|i| out.iter().map(|o| o[i]).sum::<f32>() / out.len() as f32).collect();
    let shadows = out.chunks(2).map(|pair| pair[0].iter().zip(&pair[1]).map(|(a, b)| (a - b) / (2.0 * SHADOW)).collect()).collect();
    (output, shadows)
}

fn change_db(after: &[f32], before: &[f32], windows: &[(usize, usize)]) -> f64 {
    10.0 * (energy(after, windows) / energy(before, windows)).log10()
}

fn report(dry: &[f32], syllables: &[Syllable]) {
    let quiet = quiet_halves(syllables);
    let direct: Vec<(usize, usize)> = syllables.iter().map(|s| (s.start, s.end)).collect();
    let step = stepped(dry, syllables);
    let tail = tails(syllables, dry.len());
    for (name, effect) in settings() {
        let (out, _) = processed(effect, std::slice::from_ref(&step));
        println!(
            "stepped dry input, {name}: quiet halves {:.2} dB, whole {:.2} dB",
            change_db(&out[0], &step, &quiet),
            change_db(&out[0], &step, &[(0, step.len())])
        );
    }
    let noise = pink(dry.len(), NOISE_DBFS);
    println!("report only, per RT60 and setting:");
    println!(
        "{:>6} {:>14} {:>13} {:>11} {:>12} {:>13}",
        "RT60 s", "setting", "step quiet dB", "noisy tail", "floor cut dB", "late under sp"
    );
    for (r, rt60) in RT60S.into_iter().enumerate() {
        let h = rir(rt60, 0x0dd_ba11 + r as u64);
        let wet = convolve(dry, &h);
        let step_wet = convolve(&step, &h);
        let late = convolve(dry, &late_only(&h));
        let noisy: Vec<f32> = wet.iter().zip(&noise).map(|(x, n)| x + n).collect();
        for (name, _) in settings() {
            let effect = || settings().into_iter().find(|(n, _)| *n == name).map(|(_, e)| e).expect("setting");
            let (_, step_shadow) = shadowed(effect(), &step_wet, &[&step]);
            let (noisy_out, noise_shadow) = shadowed(effect(), &noisy, &[&noise]);
            let (_, late_shadow) = shadowed(effect(), &wet, &[&late]);
            println!(
                "{rt60:>6.1} {name:>14} {:>13.2} {:>11.2} {:>12.2} {:>13.2}",
                change_db(&step_shadow[0], &step, &quiet),
                -change_db(&noisy_out, &noisy, &tail),
                -change_db(&noise_shadow[0], &noise, &tail),
                -change_db(&late_shadow[0], &late, &direct)
            );
        }
    }
}

fn decayed(syllables: &[Syllable], len: usize, rt60: f32) -> Vec<(usize, usize)> {
    let decay = (f64::from(rt60) * f64::from(RATE)).round() as usize;
    syllables
        .iter()
        .enumerate()
        .map(|(i, s)| (s.end + decay, syllables.get(i + 1).map_or(len, |n| n.start)))
        .filter(|(a, b)| a < b)
        .collect()
}

fn noise_floor(dry: &[f32], syllables: &[Syllable], out_dir: Option<&str>) {
    let tail = tails(syllables, dry.len());
    println!("steady room tone added, shadow-filtered over the tail windows (and after a 60 dB decay):");
    println!(
        "{:>6} {:>6} {:>14} {:>13} {:>13} {:>14} {:>9}",
        "RT60 s", "dBFS", "setting", "room tail dB", "room late dB", "reverb cut dB", "late ms"
    );
    for (r, rt60) in RT60S.into_iter().enumerate() {
        let wet = convolve(dry, &rir(rt60, 0x0dd_ba11 + r as u64));
        let late = decayed(syllables, dry.len(), rt60);
        let late_ms = late.iter().map(|(a, b)| b - a).sum::<usize>() as f64 * 1e3 / f64::from(RATE);
        for dbfs in NOISE_LEVELS_DBFS {
            let noise = pink(dry.len(), dbfs);
            let noisy: Vec<f32> = wet.iter().zip(&noise).map(|(x, n)| x + n).collect();
            for (name, effect) in settings() {
                let (output, shadows) = shadowed(effect, &noisy, &[&noise, &wet]);
                println!(
                    "{rt60:>6.1} {dbfs:>6.0} {name:>14} {:>13.2} {:>13.2} {:>14.2} {late_ms:>9.0}",
                    change_db(&shadows[0], &noise, &tail),
                    change_db(&shadows[0], &noise, &late),
                    -change_db(&shadows[1], &wet, &tail)
                );
                if let (Some(dir), 1.0, NOISE_DBFS, "dad 15.41 Low") = (out_dir, rt60, dbfs, name) {
                    write(&Path::new(dir).join("noisy_before.wav"), &noisy);
                    write(&Path::new(dir).join("noisy_after.wav"), &output);
                }
            }
        }
    }
}

fn rir(rt60: f32, seed: u64) -> Vec<f32> {
    let rate = f64::from(RATE);
    let rt60 = f64::from(rt60);
    let first = (0.0025 * rate).round() as usize;
    let len = (4.0 / 3.0 * rt60 * rate).ceil() as usize;
    let mut rng = Rng(seed);
    let mut h: Vec<f64> =
        (0..len).map(|n| if n < first { 0.0 } else { rng.gauss() * (-6.9078 * n as f64 / (rt60 * rate)).exp() }).collect();
    let energy: f64 = h.iter().map(|v| v * v).sum();
    let scale = (rt60 / 0.6 / energy).sqrt();
    h.iter_mut().for_each(|v| *v *= scale);
    h[0] = 1.0;
    h.iter().map(|v| *v as f32).collect()
}

fn convolve(x: &[f32], h: &[f32]) -> Vec<f32> {
    let n = (x.len() + h.len()).next_power_of_two();
    let mut planner = RealFftPlanner::<f64>::new();
    let (forward, inverse) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
    let spectrum = |v: &[f32]| {
        let mut time: Vec<f64> = v.iter().map(|s| f64::from(*s)).chain(std::iter::repeat(0.0)).take(n).collect();
        let mut out = forward.make_output_vec();
        forward.process(&mut time, &mut out).expect("forward");
        out
    };
    let mut product: Vec<Complex<f64>> = spectrum(x).iter().zip(&spectrum(h)).map(|(a, b)| a * b).collect();
    let mut time = inverse.make_output_vec();
    inverse.process(&mut product, &mut time).expect("inverse");
    time.iter().take(x.len()).map(|v| (v / n as f64) as f32).collect()
}

fn tails(syllables: &[Syllable], len: usize) -> Vec<(usize, usize)> {
    let guard = (TAIL_GUARD * f64::from(RATE)) as usize;
    syllables.iter().enumerate().map(|(i, s)| (s.end + guard, syllables.get(i + 1).map_or(len, |n| n.start))).collect()
}

fn energy(v: &[f32], windows: &[(usize, usize)]) -> f64 {
    windows.iter().flat_map(|&(a, b)| &v[a..b]).map(|s| f64::from(*s).powi(2)).sum()
}

fn kurtosis(v: &[f32], windows: &[(usize, usize)]) -> f64 {
    let forward = RealFftPlanner::<f32>::new().plan_fft_forward(ANALYSIS);
    let window: Vec<f32> = (0..ANALYSIS).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / ANALYSIS as f32).cos()).collect();
    let bin = |hz: f32| (hz * ANALYSIS as f32 / RATE as f32).round() as usize;
    let mut spectrum = forward.make_output_vec();
    let (mut sum, mut squares, mut count) = (0.0f64, 0.0f64, 0.0f64);
    for &(a, b) in windows {
        let mut at = a;
        while at + ANALYSIS <= b {
            let mut time: Vec<f32> = v[at..at + ANALYSIS].iter().zip(&window).map(|(s, w)| s * w).collect();
            forward.process(&mut time, &mut spectrum).expect("forward");
            for x in &spectrum[bin(BAND_HZ.0)..bin(BAND_HZ.1)] {
                let p = f64::from(x.norm_sqr());
                (sum, squares, count) = (sum + p, squares + p * p, count + 1.0);
            }
            at += ANALYSIS_HOP;
        }
    }
    squares * count / (sum * sum)
}

fn processed(mut effect: DeReverb, inputs: &[Vec<f32>]) -> (Vec<Vec<f32>>, Vec<Vec<f32>>) {
    let len = inputs[0].len();
    effect.prepare(RATE, inputs.len(), len as u64, BLOCK);
    let latency = effect.latency() as usize;
    let total = len + latency;
    let mut out = vec![vec![0.0; total]; inputs.len()];
    let mut block = Planar::new(inputs.len(), BLOCK);
    let mut masks = Vec::new();
    let mut at = 0;
    while at < total {
        let n = (total - at).min(BLOCK);
        block.set_frames(n);
        for (c, input) in inputs.iter().enumerate() {
            block.channel_mut(c).iter_mut().enumerate().for_each(|(i, v)| *v = input.get(at + i).copied().unwrap_or(0.0));
        }
        effect.process(at as u64, &mut block);
        for (c, o) in out.iter_mut().enumerate() {
            o[at..at + n].copy_from_slice(block.channel(c));
        }
        masks.push(effect.mask().to_vec());
        at += n;
    }
    (out.into_iter().map(|o| o[latency..].to_vec()).collect(), masks)
}

fn flux(masks: &[Vec<f32>], from: usize) -> f64 {
    let bin = |hz: f32| (hz * (masks[0].len() - 1) as f32 * 2.0 / RATE as f32).round() as usize;
    let (lo, hi) = (bin(BAND_HZ.0), bin(BAND_HZ.1));
    let (mut sum, mut count) = (0.0f64, 0.0f64);
    for pair in masks[(from / BLOCK).max(1) - 1..].windows(2) {
        for (before, after) in pair[0][lo..hi].iter().zip(&pair[1][lo..hi]) {
            sum += f64::from((20.0 * (after / before).log10()).abs());
            count += 1.0;
        }
    }
    sum / count
}

struct Row {
    tail_db: f64,
    direct_db: f64,
    kurtosis: f64,
    flux_db: f64,
    output: Vec<f32>,
}

fn measure(effect: DeReverb, dry: &[f32], wet: &[f32], syllables: &[Syllable]) -> Row {
    let plus = wet.iter().zip(dry).map(|(x, d)| x + SHADOW * d).collect();
    let minus = wet.iter().zip(dry).map(|(x, d)| x - SHADOW * d).collect();
    let (out, masks) = processed(effect, &[plus, minus]);
    let output: Vec<f32> = out[0].iter().zip(&out[1]).map(|(a, b)| (a + b) / 2.0).collect();
    let shadow: Vec<f32> = out[0].iter().zip(&out[1]).map(|(a, b)| (a - b) / (2.0 * SHADOW)).collect();
    let tail = tails(syllables, wet.len());
    let direct: Vec<(usize, usize)> = syllables.iter().map(|s| (s.start, s.end)).collect();
    Row {
        tail_db: 10.0 * (energy(wet, &tail) / energy(&output, &tail)).log10(),
        direct_db: 10.0 * (energy(&shadow, &direct) / energy(dry, &direct)).log10(),
        kurtosis: (kurtosis(&output, &tail) / kurtosis(wet, &tail)).ln(),
        flux_db: flux(&masks, syllables[0].start),
        output,
    }
}

fn dereverb(amount: f32, focus: DeReverbFocus) -> DeReverb {
    let mut d = DeReverb::default();
    d.amount = amount;
    d.focus = focus;
    d.auto_gain = false;
    d
}

fn settings() -> [(&'static str, DeReverb); 3] {
    [
        ("dad 15.41 Low", dereverb(15.41, DeReverbFocus::Low)),
        ("100 Low", dereverb(100.0, DeReverbFocus::Low)),
        ("100 None", dereverb(100.0, DeReverbFocus::None)),
    ]
}

fn per_block_us(input: &[Vec<f32>]) -> f64 {
    let frames = input[0].len();
    let best = (0..RUNS)
        .map(|_| {
            let mut effect = dereverb(15.41, DeReverbFocus::Low);
            effect.prepare(RATE, 2, frames as u64, BLOCK);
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

fn write(path: &Path, samples: &[f32]) {
    let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).expect("creates the wav");
    samples.iter().for_each(|s| w.write_sample(*s).expect("writes a sample"));
    w.finalize().expect("finalizes the wav");
}

fn main() {
    let out_dir = std::env::args().nth(1);
    if let Some(dir) = &out_dir {
        std::fs::create_dir_all(dir).expect("creates the output directory");
    }
    let (dry, syllables) = speech();
    let speech_seconds = syllables.iter().map(|s| s.end - s.start).sum::<usize>() as f64 / f64::from(RATE);
    println!("{} syllables, {speech_seconds:.2} s of speech in {SECONDS} s", syllables.len());
    println!("{:>6} {:>14} {:>9} {:>10} {:>7} {:>8}", "RT60 s", "setting", "tail dB", "direct dB", "ln K", "flux dB");
    let mut before = Vec::new();
    for (r, rt60) in RT60S.into_iter().enumerate() {
        let wet = convolve(&dry, &rir(rt60, 0x0dd_ba11 + r as u64));
        for (name, effect) in settings() {
            let row = measure(effect, &dry, &wet, &syllables);
            println!("{rt60:>6.1} {name:>14} {:>9.2} {:>10.2} {:>7.3} {:>8.3}", row.tail_db, row.direct_db, row.kurtosis, row.flux_db);
            let file = match name {
                "dad 15.41 Low" => "after.wav",
                "100 Low" => "after_100.wav",
                _ => continue,
            };
            if let (Some(dir), 1.0) = (&out_dir, rt60) {
                write(&Path::new(dir).join(file), &row.output);
            }
        }
        before = wet;
    }
    report(&dry, &syllables);
    noise_floor(&dry, &syllables, out_dir.as_deref());
    let (out, _) = processed(dereverb(15.41, DeReverbFocus::Low), std::slice::from_ref(&dry));
    let whole = [(0, dry.len())];
    println!("dry input at dad's settings: {:.2} dB", 10.0 * (energy(&out[0], &whole) / energy(&dry, &whole)).log10());
    let mut probe = DeReverb::default();
    probe.prepare(RATE, 2, 0, BLOCK);
    let latency = probe.latency();
    println!("latency: {latency} samples, {:.2} ms at {RATE} Hz", latency as f64 * 1e3 / f64::from(RATE));
    let us = per_block_us(&[before.clone(), before.clone()]);
    println!(
        "CPU: {us:.2} us per {BLOCK}-frame stereo block at {RATE} Hz ({:.2}% of block time)",
        100.0 * us / (BLOCK as f64 / f64::from(RATE) * 1e6)
    );
    if let Some(dir) = out_dir {
        write(&Path::new(&dir).join("before.wav"), &before);
        println!(
            "wrote before.wav (RT60 1.0 s), after.wav (dad's settings), after_100.wav (Amount 100, Low), noisy_before.wav and noisy_after.wav (-50 dBFS room tone, dad's settings) to {dir}"
        );
    }
}
