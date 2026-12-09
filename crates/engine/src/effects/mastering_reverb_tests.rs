use super::*;
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use std::f64::consts::TAU;

const RATE: u32 = 48_000;
const BLOCK: usize = 1_024;
const TAIL_MS: f32 = 50.0;
const PINK_SECONDS: f32 = 8.0;
const RESPONSE_HZ: [f64; 8] = [30.0, 60.0, 100.0, 200.0, 617.0, 1_000.0, 2_000.0, 6_000.0];
const RESPONSE_25: [f32; 8] = [0.30, -1.27, -0.47, -0.13, -0.60, -0.18, 0.15, -0.83];
const SIXTH_HZ: [f64; 16] =
    [63.0, 125.0, 250.0, 500.0, 700.0, 1_000.0, 1_400.0, 2_000.0, 2_800.0, 3_000.0, 4_000.0, 5_000.0, 5_900.0, 6_400.0, 8_000.0, 12_000.0];
const PINK_50: [f32; 16] = [-0.16, -0.35, -0.50, -0.35, -0.30, -0.60, -0.45, -0.50, -0.47, -0.45, -0.50, -0.30, -0.25, -0.25, -0.50, -0.70];
const PINK_100: [f32; 16] = [5.90, 2.95, 1.45, 1.70, 2.62, 0.75, 2.12, 1.10, 1.88, 2.05, 2.05, 2.90, 3.80, 4.00, 1.75, -1.30];
const SEGMENT: usize = 16_384;
const MEASURED: [(f32, f32, f32, f32); 5] = [
    (10.0, -35.6, 0.59, 0.94),
    (25.0, -26.5, 0.68, 0.69),
    (50.0, -17.7, 0.88, 0.49),
    (75.0, -10.9, 1.30, -0.23),
    (100.0, -4.65, 2.16, -0.48),
];

fn reverb(amount: f32, rate: u32, channels: usize) -> MasteringReverb {
    let mut r = MasteringReverb::new();
    r.set(amount);
    r.prepare(rate, channels);
    r
}

fn run(r: &mut MasteringReverb, input: &[Vec<f32>]) -> Vec<Vec<f32>> {
    let frames = input[0].len();
    let mut out = input.to_vec();
    let mut planar = Planar::new(input.len(), BLOCK);
    for at in (0..frames).step_by(BLOCK) {
        let n = (frames - at).min(BLOCK);
        planar.set_frames(n);
        for (c, wave) in input.iter().enumerate() {
            planar.channel_mut(c).copy_from_slice(&wave[at..at + n]);
        }
        r.process(&mut planar);
        for (c, wave) in out.iter_mut().enumerate() {
            wave[at..at + n].copy_from_slice(planar.channel(c));
        }
    }
    out
}

fn impulse(amount: f32, seconds: f32) -> Vec<Vec<f32>> {
    let mut wave = vec![0.0; (seconds * RATE as f32) as usize];
    wave[0] = 1.0;
    run(&mut reverb(amount, RATE, 2), &[wave.clone(), wave])
}

fn energy(l: &[f32], r: &[f32]) -> Vec<f64> {
    l.iter().zip(r).map(|(&a, &b)| 0.5 * (f64::from(a).powi(2) + f64::from(b).powi(2))).collect()
}

fn db(v: f64) -> f32 {
    (10.0 * v.log10()) as f32
}

fn onset_ms(e: &[f64]) -> f32 {
    let peak = e.iter().copied().fold(0.0, f64::max);
    e.iter().position(|&v| v > peak * 1e-4).unwrap_or(0) as f32 * 1000.0 / RATE as f32
}

fn t30(e: &[f64]) -> f32 {
    let total: f64 = e.iter().sum();
    let below = |db_below: f64| {
        let mut left = total;
        e.iter().position(|v| {
            left -= v;
            10.0 * (left / total).log10() < db_below
        })
    };
    let (start, end) = (below(-5.0).unwrap_or(0), below(-35.0).unwrap_or(e.len()));
    (end - start) as f32 / RATE as f32 * 2.0
}

fn correlation(l: &[f32], r: &[f32]) -> f32 {
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(&x, &y)| f64::from(x) * f64::from(y)).sum::<f64>();
    (dot(l, r) / (dot(l, l) * dot(r, r)).sqrt()) as f32
}

fn pink(rms_db: f32) -> Vec<f32> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut uniform = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let mut b = [0.0f64; 7];
    let wave: Vec<f64> = (0..(PINK_SECONDS * RATE as f32) as usize)
        .map(|_| {
            let white = (-2.0 * uniform().ln()).sqrt() * (TAU * uniform()).cos();
            b[0] = 0.99886 * b[0] + white * 0.0555179;
            b[1] = 0.99332 * b[1] + white * 0.0750759;
            b[2] = 0.96900 * b[2] + white * 0.1538520;
            b[3] = 0.86650 * b[3] + white * 0.3104856;
            b[4] = 0.55000 * b[4] + white * 0.5329522;
            b[5] = -0.7616 * b[5] - white * 0.0168980;
            let pink = b[..6].iter().sum::<f64>() + b[6] + white * 0.5362;
            b[6] = white * 0.115926;
            pink
        })
        .collect();
    let scale = 10f64.powf(f64::from(rms_db) / 20.0) / (wave.iter().map(|v| v * v).sum::<f64>() / wave.len() as f64).sqrt();
    wave.iter().map(|v| (v * scale) as f32).collect()
}

fn rms_db(waves: &[Vec<f32>]) -> f32 {
    db(waves.iter().flatten().map(|&v| f64::from(v).powi(2)).sum::<f64>() / waves.iter().map(Vec::len).sum::<usize>() as f64)
}

#[test]
fn the_impulse_response_matches_auditions_reverb_amounts() {
    let tail = (TAIL_MS * RATE as f32 / 1000.0) as usize;
    let mut worst = [0.0f32; 4];
    for (amount, tail_db, rt, corr) in MEASURED {
        let out = impulse(amount, 2.0 * rt + 1.5);
        let direct = 1.0 - 0.0015 * amount;
        assert_eq!([out[0][0], out[1][0]], [direct; 2], "direct at {amount}");
        let (l, r) = (&out[0][1..], &out[1][1..]);
        let e = energy(l, r);
        let got = (onset_ms(&e), db(e[tail - 1..].iter().sum()), t30(&e[tail - 1..]), correlation(&l[tail - 1..], &r[tail - 1..]));
        println!(
            "Amount {amount}: onset {:.2} ms (23.25), tail {:.2} dB ({tail_db}), T30 {:.3} s ({rt}), correlation {:+.2} ({corr:+})",
            got.0, got.1, got.2, got.3
        );
        let errors = [(got.0 - 23.25).abs(), (got.1 - tail_db).abs(), (got.2 / rt - 1.0).abs(), (got.3 - corr).abs()];
        worst = std::array::from_fn(|k| worst[k].max(errors[k]));
    }
    let [onset, level, rt, corr] = worst;
    println!("largest errors: onset {onset:.2} ms, tail {level:.2} dB, T30 {:.1} %, correlation {corr:.2}", rt * 100.0);
    assert!(worst[0] <= 1.0 && worst[1] <= 1.5 && worst[2] <= 0.15 && worst[3] <= 0.15, "{worst:?}");
}

#[test]
fn amount_25_lowers_pink_noise_as_audition_measured() {
    let input = vec![pink(-23.0); 2];
    let got = rms_db(&run(&mut reverb(25.0, RATE, 2), &input)) - rms_db(&input);
    println!("pink -23 at Amount 25: {got:+.2} dB (Audition -0.32)");
    assert!((got + 0.32).abs() <= 0.2, "{got:+.2} dB");
}

#[test]
fn amount_zero_leaves_the_block_untouched() {
    let input: Vec<Vec<f32>> = (0..2).map(|c| pink(-10.0 - c as f32).into_iter().take(5_000).collect()).collect();
    let mut r = reverb(60.0, RATE, 2);
    run(&mut r, &input);
    r.set(0.0);
    let out = run(&mut r, &input);
    assert!(out.iter().flatten().zip(input.iter().flatten()).all(|(a, b)| a.to_bits() == b.to_bits()));
}

#[test]
fn mono_and_surround_blocks_keep_their_extra_channels_dry() {
    let wave: Vec<f32> = pink(-20.0).into_iter().take(10_000).collect();
    let mono = run(&mut reverb(50.0, 44_100, 1), std::slice::from_ref(&wave));
    assert!(mono[0].iter().all(|v| v.is_finite()));
    let out = run(&mut reverb(50.0, 44_100, 4), &vec![wave.clone(); 4]);
    for extra in &out[2..] {
        assert!(extra.iter().zip(&wave).all(|(o, x)| *o == 0.925 * x));
    }
}

#[test]
fn non_finite_input_leaves_the_state_finite() {
    let mut r = reverb(100.0, RATE, 2);
    let mut wild = vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30];
    wild.resize(4_000, 0.0);
    let out = run(&mut r, &[wild.clone(), wild]);
    assert!(out.iter().flatten().all(|v| v.is_finite()));
}


fn band_response_db(h: &[f32]) -> Vec<f32> {
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(h.len());
    let mut buffer: Vec<f64> = h.iter().map(|&v| f64::from(v)).collect();
    let mut spectrum = fft.make_output_vec();
    fft.process(&mut buffer, &mut spectrum).expect("fft");
    let step = f64::from(RATE) / h.len() as f64;
    RESPONSE_HZ
        .iter()
        .map(|hz| {
            let bins = ((hz - 3.0) / step).ceil() as usize..=((hz + 3.0) / step).floor() as usize;
            let count = bins.clone().count() as f64;
            let mean = spectrum[bins].iter().sum::<Complex<f64>>() / count;
            (20.0 * mean.norm().log10()) as f32
        })
        .collect()
}

#[test]
fn amount_25_shapes_the_response_as_audition_measured() {
    let got = band_response_db(&impulse(25.0, 3.0).remove(0));
    let mut worst = 0.0f32;
    for ((hz, got), want) in RESPONSE_HZ.iter().zip(&got).zip(RESPONSE_25) {
        println!("Amount 25, {hz} Hz: {got:+.2} dB (Audition {want:+.2})");
        worst = worst.max((got - want).abs());
    }
    println!("largest response error {worst:.2} dB");
    assert!(worst <= 0.5, "largest response error {worst:.2} dB");
}

fn sixth_octave_power(wave: &[f32]) -> Vec<f64> {
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(SEGMENT);
    let window: Vec<f64> = (0..SEGMENT).map(|i| 0.5 - 0.5 * (TAU * i as f64 / SEGMENT as f64).cos()).collect();
    let mut power = vec![0.0; SEGMENT / 2 + 1];
    for at in (0..=wave.len() - SEGMENT).step_by(SEGMENT / 2) {
        let mut buffer: Vec<f64> = wave[at..at + SEGMENT].iter().zip(&window).map(|(v, w)| f64::from(*v) * w).collect();
        let mut spectrum = fft.make_output_vec();
        fft.process(&mut buffer, &mut spectrum).expect("fft");
        power.iter_mut().zip(&spectrum).for_each(|(p, s)| *p += s.norm_sqr());
    }
    let step = f64::from(RATE) / SEGMENT as f64;
    SIXTH_HZ
        .iter()
        .map(|hz| {
            let bins = (hz * 2f64.powf(-1.0 / 12.0) / step).ceil() as usize..=(hz * 2f64.powf(1.0 / 12.0) / step).floor() as usize;
            let count = bins.clone().count() as f64;
            power[bins].iter().sum::<f64>() / count
        })
        .collect()
}

#[test]
fn pink_noise_takes_auditions_reverb_colour() {
    let mut dry = pink(-23.0);
    dry.resize(dry.len() + 3 * RATE as usize, 0.0);
    let before = sixth_octave_power(&dry);
    for (amount, want, tolerance) in [(50.0, PINK_50, 0.3), (100.0, PINK_100, 1.4)] {
        let wet = run(&mut reverb(amount, RATE, 2), &[dry.clone(), dry.clone()]).remove(0);
        let mut worst = 0.0f32;
        for ((hz, (after, before)), want) in SIXTH_HZ.iter().zip(sixth_octave_power(&wet).iter().zip(&before)).zip(want) {
            let got = db(after / before);
            println!("Amount {amount}, {hz} Hz: {got:+.2} dB (Audition {want:+.2})");
            worst = worst.max((got - want).abs());
        }
        println!("Amount {amount}: largest colour error {worst:.2} dB");
        assert!(worst <= tolerance, "Amount {amount}: largest colour error {worst:.2} dB");
    }
}

