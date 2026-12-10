use super::*;
use crate::EffectKind;
use std::f32::consts::SQRT_2;
use std::f64::consts::TAU;

const RATE: u32 = 48_000;
const IMPULSE: f32 = 0.5;
const BLOCK: usize = 4_096;
const BANDS: [f32; 8] = [125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0];
const DAD_BINS_DB: [f32; 18] =
    [-51.0, -46.0, -39.0, -31.0, -27.0, -25.0, -28.0, -27.0, -27.0, -27.0, -30.0, -29.0, -27.0, -29.0, -28.0, -29.0, -30.0, -28.0];

fn dad() -> ReverbParams {
    ReverbParams {
        low_cut_hz: 300.0,
        high_cut_hz: 4_000.0,
        room_size: 60.25,
        width: 85.0,
        diffusion: 70.0,
        damping: 100.0,
        decay_ms: 6_992.6,
        early: 20.0,
        early_delay: 0.5,
        dry: 60.0,
        wet: 40.0,
    }
}

fn wet(p: ReverbParams) -> ReverbParams {
    ReverbParams { dry: 0.0, wet: 100.0, ..p }
}

fn dads(change: impl Fn(&mut ReverbParams)) -> ReverbParams {
    let mut p = wet(dad());
    change(&mut p);
    p
}

fn clean(decay_ms: f32) -> ReverbParams {
    ReverbParams { low_cut_hz: 20.0, high_cut_hz: 20_000.0, damping: 0.0, early: 0.0, decay_ms, room_size: 60.0, ..wet(dad()) }
}

fn run(effect: &mut Reverb, input: &[Vec<f32>], block: usize) -> Vec<Vec<f32>> {
    let frames = input[0].len();
    let mut out = input.to_vec();
    let mut planar = Planar::new(input.len(), block);
    let mut at = 0;
    while at < frames {
        let n = (frames - at).min(block);
        planar.set_frames(n);
        for (c, samples) in input.iter().enumerate() {
            planar.channel_mut(c).copy_from_slice(&samples[at..at + n]);
        }
        effect.process(at as u64, &mut planar);
        for (c, samples) in out.iter_mut().enumerate() {
            samples[at..at + n].copy_from_slice(planar.channel(c));
        }
        at += n;
    }
    out
}

fn impulse_at(p: ReverbParams, rate: u32, seconds: f32) -> Vec<Vec<f32>> {
    let frames = (seconds * rate as f32) as usize;
    let mut impulse = vec![0.0; frames];
    impulse[0] = IMPULSE;
    let mut effect = Reverb::new(p);
    effect.prepare(rate, 2, frames as u64, BLOCK);
    run(&mut effect, &[impulse.clone(), impulse], BLOCK)
}

fn response(p: ReverbParams) -> Vec<Vec<f32>> {
    impulse_at(p, RATE, (1.6 * p.rt() + 1.0).max(3.0))
}

fn sum_sq(v: &[f32]) -> f64 {
    v.iter().map(|&x| f64::from(x).powi(2)).sum()
}

fn db(ratio: f64) -> f32 {
    (10.0 * ratio.log10()) as f32
}

fn energy_db(h: &[f32]) -> f32 {
    db(sum_sq(h) / f64::from(IMPULSE * IMPULSE))
}

fn stereo_energy_db(h: &[Vec<f32>]) -> f32 {
    db((sum_sq(&h[0]) + sum_sq(&h[1])) / 2.0 / f64::from(IMPULSE * IMPULSE))
}

fn early_share(h: &[f32], rate: u32) -> f32 {
    (sum_sq(&h[..frames(80.0, rate)]) / sum_sq(h)) as f32
}

fn bins_db(h: &[f32]) -> Vec<f32> {
    h[..frames(200.0, RATE)].chunks(frames(10.0, RATE)).map(|c| db(sum_sq(c) / f64::from(IMPULSE * IMPULSE) + 1e-30)).collect()
}

fn schroeder_index(h: &[f32], db_below: f64) -> usize {
    let total = sum_sq(h);
    let mut left = total;
    for (i, &v) in h.iter().enumerate() {
        if 10.0 * (left / total).log10() < db_below {
            return i;
        }
        left -= f64::from(v).powi(2);
    }
    h.len()
}

fn onset(h: &[f32]) -> usize {
    let peak = h.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    h.iter().position(|v| v.abs() > peak * 10f32.powf(-40.0 / 20.0)).unwrap_or(0)
}

fn t30(h: &[f32], rate: u32) -> f32 {
    let h = &h[onset(h)..];
    (schroeder_index(h, -35.0) - schroeder_index(h, -5.0)) as f32 / rate as f32 * 2.0
}

#[derive(Clone, Copy)]
struct Complex(f64, f64);

impl Complex {
    fn add(self, o: Complex) -> Complex {
        Complex(self.0 + o.0, self.1 + o.1)
    }
    fn sub(self, o: Complex) -> Complex {
        Complex(self.0 - o.0, self.1 - o.1)
    }
    fn mul(self, o: Complex) -> Complex {
        Complex(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }
    fn div(self, o: Complex) -> Complex {
        let d = o.0 * o.0 + o.1 * o.1;
        Complex((self.0 * o.0 + self.1 * o.1) / d, (self.1 * o.0 - self.0 * o.1) / d)
    }
    fn sqrt(self) -> Complex {
        let r = self.0.hypot(self.1).sqrt();
        let a = self.1.atan2(self.0) / 2.0;
        Complex(r * a.cos(), r * a.sin())
    }
    fn abs(self) -> f64 {
        self.0.hypot(self.1)
    }
}

fn band(signal: Vec<f64>, rate: u32, centre: f32, order: usize, top_hz: f64) -> Vec<f64> {
    let fs = f64::from(rate);
    let warp = |f: f64| 2.0 * fs * (std::f64::consts::PI * f / fs).tan();
    let (low, high) = (warp(f64::from(centre / SQRT_2)), warp(f64::from(centre * SQRT_2).min(top_hz)));
    let (w0, width) = ((low * high).sqrt(), high - low);
    let k = Complex(2.0 * fs, 0.0);
    let poles: Vec<Complex> = (1..=order)
        .flat_map(|i| {
            let angle = std::f64::consts::PI * (0.5 + (2 * i - 1) as f64 / (2 * order) as f64);
            let pb = Complex(angle.cos() * width, angle.sin() * width);
            let root = pb.mul(pb).sub(Complex(4.0 * w0 * w0, 0.0)).sqrt();
            [pb.add(root), pb.sub(root)].map(|s| Complex(s.0 / 2.0, s.1 / 2.0)).map(|s| k.add(s).div(k.sub(s)))
        })
        .collect();
    let mut real: Vec<f64> = poles.iter().filter(|z| z.1.abs() < 1e-9).map(|z| z.0).collect();
    real.sort_by(f64::total_cmp);
    let denominators: Vec<[f64; 2]> = poles
        .iter()
        .filter(|z| z.1 >= 1e-9)
        .map(|p| [-2.0 * p.0, p.0 * p.0 + p.1 * p.1])
        .chain(real.chunks(2).map(|r| [-(r[0] + r[1]), r[0] * r[1]]))
        .collect();
    let at = 2.0 * (w0 / (2.0 * fs)).atan();
    let z1 = Complex(at.cos(), -at.sin());
    let gain = denominators.iter().fold(1.0, |g, a| {
        let num = Complex(1.0, 0.0).sub(z1.mul(z1));
        let den = Complex(1.0, 0.0).add(Complex(a[0], 0.0).mul(z1)).add(Complex(a[1], 0.0).mul(z1.mul(z1)));
        g * num.abs() / den.abs()
    });
    let mut sections: Vec<([f64; 2], [f64; 2])> = denominators.iter().map(|&a| (a, [0.0, 0.0])).collect();
    signal
        .into_iter()
        .map(|v| {
            let mut x = v / gain;
            for (a, z) in &mut sections {
                let y = x + z[0];
                z[0] = z[1] - a[0] * y;
                z[1] = -x - a[1] * y;
                x = y;
            }
            x
        })
        .collect()
}

fn band_rt(h: &[f32], centre: f32) -> f32 {
    let filtered = band(h.iter().map(|&v| f64::from(v)).collect(), RATE, centre, 4, 23_500f64.min(0.49 * f64::from(RATE)));
    let filtered: Vec<f32> = filtered.into_iter().map(|v| v as f32).collect();
    (schroeder_index(&filtered, -25.0) - schroeder_index(&filtered, -5.0)) as f32 / RATE as f32 * 3.0
}

fn octave_t30(h: &[f32], rate: u32, centre: f32) -> f32 {
    let top = 0.475 * f64::from(rate);
    let pass = |signal: Vec<f64>| {
        let mut out = band(signal, rate, centre, 3, top);
        out.reverse();
        out
    };
    let filtered: Vec<f32> = pass(pass(h.iter().map(|&v| f64::from(v)).collect())).into_iter().map(|v| v as f32).collect();
    let (from, at_35, at_25) = (schroeder_index(&filtered, -5.0), schroeder_index(&filtered, -35.0), schroeder_index(&filtered, -25.0));
    if at_35 < filtered.len() { (at_35 - from) as f32 / rate as f32 * 2.0 } else { (at_25 - from) as f32 / rate as f32 * 3.0 }
}

fn timing(h: &[f32], rate: u32) -> (f32, f32) {
    let first = &h[..frames(300.0, rate)];
    let peak = first.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    let strong = first.iter().position(|v| v.abs() > peak * 10f32.powf(-12.0 / 20.0)).unwrap_or(0);
    let ms = |at: usize| at as f32 * 1000.0 / rate as f32;
    (ms(onset(h)), ms(strong))
}

fn correlation(l: &[f32], r: &[f32]) -> f32 {
    let mean = |v: &[f32]| v.iter().map(|&x| f64::from(x)).sum::<f64>() / v.len() as f64;
    let (ml, mr) = (mean(l), mean(r));
    let dot =
        |a: &[f32], ma: f64, b: &[f32], mb: f64| a.iter().zip(b).map(|(x, y)| (f64::from(*x) - ma) * (f64::from(*y) - mb)).sum::<f64>();
    (dot(l, ml, r, mr) / (dot(l, ml, l, ml) * dot(r, mr, r, mr)).sqrt()) as f32
}

fn magnitude(signal: &[f32], rate: u32, freq: f32) -> f64 {
    let w = TAU * f64::from(freq) / f64::from(rate);
    let (re, im) = signal.iter().enumerate().fold((0.0, 0.0), |(re, im), (n, &v)| {
        let phase = w * n as f64;
        (re + f64::from(v) * phase.cos(), im - f64::from(v) * phase.sin())
    });
    re.hypot(im)
}

fn compare(row: &str, ours: f32, audition: f32) -> f32 {
    println!("reverb vs audition: {row} ours {ours:.3} audition {audition:.3}");
    ours
}

fn assert_rt(row: &str, ours: f32, audition: f32) {
    assert_within(row, ours, audition, 0.1);
}

fn assert_within(row: &str, ours: f32, audition: f32, fraction: f32) {
    compare(row, ours, audition);
    assert!((ours / audition - 1.0).abs() <= fraction, "{row}: {ours} s against {audition} s");
}

fn assert_near(row: &str, ours: f32, audition: f32, tolerance: f32) {
    compare(row, ours, audition);
    assert!((ours - audition).abs() <= tolerance, "{row}: {ours} against {audition}");
}

#[test]
fn dry_and_wet_are_linear_amplitude_gains() {
    for (dry, want) in [(100.0, 1.0), (50.0, 0.5), (60.0, 0.6)] {
        let ir = impulse_at(ReverbParams { dry, ..dad() }, RATE, 0.01);
        compare(&format!("direct sample at dry {dry}"), ir[0][0] / IMPULSE, want);
        assert!((ir[0][0] / IMPULSE - want).abs() <= 1e-6, "dry {dry}: {}", ir[0][0]);
    }
    let full = energy_db(&response(wet(dad()))[0]);
    let half = energy_db(&response(ReverbParams { wet: 50.0, ..wet(dad()) })[0]);
    assert_near("wet 50 against wet 100 dB", half - full, -6.02, 0.1);
    let mut stored = response(dad()).swap_remove(0);
    stored[0] = 0.0;
    assert_near("dad's preset wet energy dB", energy_db(&stored), -19.93, 1.0);
}

#[test]
fn the_dry_path_is_the_input_unfiltered_and_undelayed() {
    let frames = 4_800;
    let input: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.37).sin() * 0.5 + if i % 97 == 0 { 0.4 } else { 0.0 }).collect();
    let mut effect = Reverb::new(ReverbParams { wet: 0.0, dry: 100.0, ..dad() });
    effect.prepare(RATE, 2, frames as u64, BLOCK);

    let out = run(&mut effect, &[input.clone(), input.clone()], BLOCK);

    assert_eq!(out[0], input);
    assert_eq!(out[1], input);
}

#[test]
fn decay_sets_the_clean_reverb_time_and_energy() {
    let rows = [
        (500.0, 0.34, -14.66, [0.46, 0.34, 0.34, 0.34, 0.34, 0.34, 0.35, 0.35]),
        (1_000.0, 0.52, -13.73, [0.53, 0.49, 0.52, 0.53, 0.51, 0.50, 0.52, 0.51]),
        (2_000.0, 0.85, -12.28, [0.85, 0.79, 0.81, 0.84, 0.85, 0.84, 0.84, 0.84]),
        (4_000.0, 1.84, -9.6, [1.79, 1.76, 1.78, 1.76, 1.81, 1.82, 1.81, 1.82]),
        (10_000.0, 12.28, -1.82, [12.25, 12.24, 12.16, 12.28, 12.18, 12.19, 12.17, 12.17]),
    ];
    for (decay, want_rt, want_db, bands) in rows {
        let h = response(clean(decay)).swap_remove(0);
        assert_near(&format!("clean decay {decay} wet energy dB"), energy_db(&h), want_db, 1.0);
        assert_rt(&format!("clean decay {decay} T30"), t30(&h, RATE), want_rt);
        for (centre, want) in BANDS.into_iter().zip(bands).filter(|&(c, _)| decay > 500.0 || c > 125.0) {
            assert_rt(&format!("clean decay {decay} band {centre}"), band_rt(&h, centre), want);
        }
    }
}

#[test]
fn room_size_moves_the_reverb_time_and_level() {
    let small = response(ReverbParams { room_size: 10.0, ..clean(2_000.0) }).swap_remove(0);
    assert_rt("clean decay 2000 size 10 T30", t30(&small, RATE), 0.72);
    assert_near("clean decay 2000 size 10 wet energy dB", energy_db(&small), -11.37, 1.0);
    for (size, band_125, energy) in [(10.0, 7.81, -11.36), (90.0, 4.84, -14.43)] {
        let h = response(dads(|p| p.room_size = size)).swap_remove(0);
        assert_rt(&format!("dad's preset size {size} band 125"), band_rt(&h, 125.0), band_125);
        assert_near(&format!("dad's preset size {size} wet energy dB"), energy_db(&h), energy, 1.0);
    }
    assert_rt("dad's preset size 10 T30", t30(&response(dads(|p| p.room_size = 10.0))[0], RATE), 6.26);
    assert_rt("dad's preset T30", t30(&response(wet(dad()))[0], RATE), 7.70);
}

#[test]
fn damping_shortens_the_highs_and_keeps_their_level() {
    let h = response(ReverbParams { damping: 100.0, ..clean(2_000.0) }).swap_remove(0);
    assert_near("clean decay 2000 damping 100 wet energy dB", energy_db(&h), -14.22, 1.0);
    for (centre, want) in
        [(125.0, 0.84), (500.0, 0.77), (1_000.0, 0.82), (2_000.0, 0.74), (4_000.0, 0.58), (8_000.0, 0.39), (16_000.0, 0.26)]
    {
        assert_rt(&format!("clean decay 2000 damping 100 band {centre}"), band_rt(&h, centre), want);
    }
    let h = response(wet(dad())).swap_remove(0);
    for (centre, want) in BANDS.into_iter().zip([9.25, 9.11, 8.74, 6.93, 4.48, 2.17, 0.93, 0.53]) {
        assert_rt(&format!("dad's preset band {centre}"), band_rt(&h, centre), want);
    }
}

#[test]
fn the_cuts_filter_the_wet_like_auditions() {
    let open = ReverbParams { low_cut_hz: 20.0, high_cut_hz: 20_000.0, ..wet(dad()) };
    let (cut, open) = (impulse_at(wet(dad()), RATE, 14.0), impulse_at(open, RATE, 14.0));
    let ratio = |freq: f32| {
        let ours: f64 = (0..2).map(|c| magnitude(&cut[c], RATE, freq) / magnitude(&open[c], RATE, freq)).sum::<f64>() / 2.0;
        20.0 * ours.log10() as f32
    };
    let reference = ratio(1_000.0);
    for (freq, want) in [
        (50.0, -30.6),
        (100.0, -18.7),
        (150.0, -12.0),
        (200.0, -7.8),
        (300.0, -2.8),
        (400.0, -0.9),
        (2_000.0, -0.3),
        (3_000.0, -1.1),
        (4_000.0, -2.9),
        (5_000.0, -5.4),
        (6_000.0, -8.1),
        (8_000.0, -13.3),
        (10_000.0, -18.1),
    ] {
        assert_near(&format!("cuts 300/4000 at {freq} Hz dB"), ratio(freq) - reference, want, 0.5);
    }
}

#[test]
fn early_reflections_raise_the_level_without_moving_the_decay() {
    let base = t30(&response(dads(|p| p.early = 0.0))[0], RATE);
    for (early, want) in [(0.0, -13.64), (20.0, -11.97), (100.0, -1.2)] {
        let h = response(dads(|p| p.early = early)).swap_remove(0);
        assert_near(&format!("dad's preset early {early} wet energy dB"), energy_db(&h), want, 1.0);
        let moved = t30(&h, RATE) / base - 1.0;
        println!("early {early}: T30 change {moved:.4}");
        assert!(moved.abs() <= 0.1, "early {early}: T30 moved {moved}");
    }
}

#[test]
fn dads_settings_at_short_decays_keep_auditions_level() {
    for (decay, want) in [(500.0, -20.07), (2_000.0, -18.13)] {
        let h = response(dads(|p| p.decay_ms = decay)).swap_remove(0);
        assert_near(&format!("dad's preset decay {decay} wet energy dB"), energy_db(&h), want, 1.0);
    }
}

#[test]
fn the_early_share_of_energy_follows_auditions() {
    let rows: [(&str, ReverbParams, f32); 14] = [
        ("clean decay 500", clean(500.0), 0.67),
        ("clean decay 2000", clean(2_000.0), 0.399),
        ("clean decay 10000", clean(10_000.0), 0.036),
        ("clean decay 2000 damping 100", ReverbParams { damping: 100.0, ..clean(2_000.0) }, 0.618),
        ("clean decay 2000 size 10", ReverbParams { room_size: 10.0, ..clean(2_000.0) }, 0.466),
        ("dad's preset", wet(dad()), 0.104),
        ("size 10", dads(|p| p.room_size = 10.0), 0.141),
        ("size 90", dads(|p| p.room_size = 90.0), 0.058),
        ("early delay 0", dads(|p| p.early_delay = 0.0), 0.139),
        ("early delay 1", dads(|p| p.early_delay = 1.0), 0.012),
        ("early 0", dads(|p| p.early = 0.0), 0.110),
        ("early 100", dads(|p| p.early = 100.0), 0.059),
        ("decay 500", dads(|p| p.decay_ms = 500.0), 0.657),
        ("decay 2000", dads(|p| p.decay_ms = 2_000.0), 0.424),
    ];
    for (name, p, want) in rows {
        assert_near(&format!("{name} ER80/E"), early_share(&response(p)[0], RATE), want, 0.06);
    }
}

#[test]
fn dads_early_build_up_follows_auditions_10_ms_bins() {
    let bins = bins_db(&response(wet(dad()))[0]);
    for (i, want) in DAD_BINS_DB.into_iter().enumerate() {
        assert_near(&format!("dad's preset bin {} ms dB", 20 + 10 * i), bins[i + 2], want, 3.0);
    }
}

#[test]
fn size_and_early_delay_place_the_onset_and_the_strong_part() {
    for (size, onset) in [(60.25, 27.9), (10.0, 17.9), (90.0, 41.7)] {
        let (got, _) = timing(&response(dads(|p| p.room_size = size))[0], RATE);
        assert_near(&format!("onset ms at size {size}"), got, onset, 2.0);
    }
    for (size, early_delay, strong, tolerance) in
        [(60.25, 0.5, 50.3, 2.0), (60.25, 0.0, 42.8, 2.0), (60.25, 1.0, 72.6, 2.0), (10.0, 0.5, 36.7, 4.0), (90.0, 0.5, 64.1, 2.0)]
    {
        let (_, got) = timing(&response(dads(|p| (p.room_size, p.early_delay) = (size, early_delay)))[0], RATE);
        assert_near(&format!("strong ms at size {size} early delay {early_delay}"), got, strong, tolerance);
    }
}

#[test]
fn early_delay_leaves_the_decay_and_energy_alone() {
    let base = response(wet(dad())).swap_remove(0);
    for early_delay in [0.0, 1.0] {
        let moved = response(dads(|p| p.early_delay = early_delay)).swap_remove(0);
        let (rt_change, energy_change) = (t30(&moved, RATE) / t30(&base, RATE) - 1.0, energy_db(&moved) - energy_db(&base));
        println!("early delay {early_delay}: T30 change {rt_change:.4}, energy change {energy_change:.3} dB");
        assert!(rt_change.abs() < 0.02 && energy_change.abs() < 0.2);
    }
}

fn mid_side_db(ir: &[Vec<f32>]) -> (f32, f32) {
    let (m, s): (Vec<f32>, Vec<f32>) = ir[0].iter().zip(&ir[1]).map(|(l, r)| ((l + r) / 2.0, (l - r) / 2.0)).unzip();
    (db(sum_sq(&m)), db(sum_sq(&s)))
}

#[test]
fn width_scales_the_side_and_keeps_the_mid() {
    let narrow = response(dads(|p| p.width = 0.0));
    assert!(narrow[0].iter().zip(&narrow[1]).all(|(l, r)| (l - r).abs() <= 1e-6));
    let wide = response(dads(|p| p.width = 100.0));
    let ((m0, _), (m1, s1)) = (mid_side_db(&narrow), mid_side_db(&wide));
    assert_near("width 100 against width 0 mid level dB", m1 - m0, 0.0, 0.5);
    assert_near("width 100 side against mid level dB", s1 - m1, 0.06, 0.5);
    let second = frames(1_000.0, RATE);
    assert_near("width 100 correlation", correlation(&wide[0], &wide[1]), -0.005, 0.05);
    for (row, p, want) in
        [("dad's preset", wet(dad()), 0.15), ("clean decay 500", clean(500.0), 0.15), ("clean decay 2000", clean(2_000.0), 0.16)]
    {
        let h = response(p);
        assert_near(&format!("{row} width 85 correlation over 1 s"), correlation(&h[0][..second], &h[1][..second]), want, 0.05);
    }
}

#[test]
fn a_narrowed_reverb_puts_the_same_wet_on_both_channels() {
    let frames = 48_000;
    let input: Vec<f32> = (0..frames).map(|i| if i < 2_000 { (i as f32 * 0.21).sin() } else { 0.0 }).collect();
    let mut effect = Reverb::new(wet(dad())).narrowed(1);
    effect.prepare(RATE, 2, frames as u64, BLOCK);

    let out = run(&mut effect, &[input.clone(), input], BLOCK);

    assert_eq!(out[0], out[1]);
    assert!(out[0].iter().any(|v| v.abs() > 1e-3));
}

#[test]
fn at_44_1_khz_the_decay_and_timing_hold() {
    let rate = 44_100;
    assert_rt("44.1 kHz clean decay 2000 T30", t30(&impulse_at(clean(2_000.0), rate, 3.0)[0], rate), 0.85);
    let (onset, strong) = timing(&impulse_at(wet(dad()), rate, 0.5)[0], rate);
    assert_near("44.1 kHz onset ms", onset, 27.9, 2.0);
    assert_near("44.1 kHz strong ms", strong, 50.3, 2.0);
}

#[test]
fn diffusion_lowers_the_wet_and_leaves_the_decay() {
    for (diffusion, energy, onset_ms) in
        [(0.0, -8.47, 32.9), (25.0, -9.68, 27.9), (50.0, -11.06, 27.9), (75.0, -12.64, 27.9), (100.0, -14.44, 27.9)]
    {
        let h = response(ReverbParams { diffusion, ..clean(2_000.0) });
        assert_near(&format!("clean decay 2000 diffusion {diffusion} wet energy dB"), stereo_energy_db(&h), energy, 0.5);
        assert_rt(&format!("clean decay 2000 diffusion {diffusion} T30"), t30(&h[0], RATE), 0.85);
        assert_near(&format!("clean decay 2000 diffusion {diffusion} onset ms"), timing(&h[0], RATE).0, onset_ms, 2.0);
    }
    for (diffusion, energy) in [(0.0, -10.88), (100.0, -16.83)] {
        let h = response(ReverbParams { diffusion, ..clean(500.0) });
        assert_near(&format!("clean decay 500 diffusion {diffusion} wet energy dB"), stereo_energy_db(&h), energy, 0.5);
        assert_rt(&format!("clean decay 500 diffusion {diffusion} T30"), t30(&h[0], RATE), 0.34);
    }
    let base = t30(&response(wet(dad()))[0], RATE);
    for diffusion in [0.0, 100.0] {
        let moved = t30(&response(dads(|p| p.diffusion = diffusion))[0], RATE) / base - 1.0;
        println!("dad's preset diffusion {diffusion}: T30 change {moved:.4}");
        assert!(moved.abs() <= 0.1, "dad's preset diffusion {diffusion}: T30 moved {moved}");
    }
}

#[test]
fn short_decays_keep_auditions_longer_125_hz_band() {
    for (row, p, want, fraction) in [
        ("clean decay 500", clean(500.0), 0.42, 0.15),
        ("clean decay 1000", clean(1_000.0), 0.54, 0.1),
        ("dad's preset decay 500", dads(|p| p.decay_ms = 500.0), 0.43, 0.15),
    ] {
        assert_within(&format!("{row} octave 125 T30"), octave_t30(&response(p)[0], RATE, 125.0), want, fraction);
    }
}

#[test]
fn room_size_lengthens_a_clean_room_and_shortens_dads_large_rooms() {
    let rows = [
        (1.0, 0.72, -11.19, 16.8),
        (10.0, 0.72, -11.39, 17.9),
        (25.0, 0.75, -11.64, 20.0),
        (40.0, 0.78, -11.93, 22.7),
        (60.0, 0.85, -12.28, 27.8),
        (75.0, 0.93, -12.60, 33.3),
        (90.0, 1.06, -12.94, 41.7),
        (100.0, 1.18, -13.14, 50.0),
    ];
    for (room_size, rt, energy, onset_ms) in rows {
        let h = response(ReverbParams { room_size, ..clean(2_000.0) });
        assert_rt(&format!("clean decay 2000 size {room_size} T30"), t30(&h[0], RATE), rt);
        assert_near(&format!("clean decay 2000 size {room_size} wet energy dB"), stereo_energy_db(&h), energy, 1.0);
        assert_near(&format!("clean decay 2000 size {room_size} onset ms"), timing(&h[0], RATE).0, onset_ms, 2.0);
    }
    for (room_size, rt, band_125) in [(25.0, 6.98, 8.95), (75.0, 5.23, 6.30)] {
        let h = response(dads(|p| p.room_size = room_size)).swap_remove(0);
        assert_rt(&format!("dad's preset size {room_size} T30"), t30(&h, RATE), rt);
        assert_rt(&format!("dad's preset size {room_size} octave 125 T30"), octave_t30(&h, RATE, 125.0), band_125);
    }
}

#[test]
fn at_44_1_khz_damping_shortens_the_highs_like_auditions() {
    let rate = 44_100;
    let h = impulse_at(wet(dad()), rate, 14.0).swap_remove(0);
    for (centre, want) in [(125.0, 9.51), (1_000.0, 6.76), (2_000.0, 4.16), (4_000.0, 1.88), (8_000.0, 0.78)] {
        assert_within(&format!("44.1 kHz dad's preset octave {centre} T30"), octave_t30(&h, rate, centre), want, 0.05);
    }
}

fn great_hall() -> ReverbParams {
    dads(|p| (p.room_size, p.decay_ms) = (70.0, 6_000.0))
}

fn impulse_for(p: ReverbParams, rate: u32) -> Vec<f32> {
    impulse_at(p, rate, 1.6 * p.rt() + 1.0).swap_remove(0)
}

#[test]
fn dad_and_great_hall_octave_decays_match_auditions_at_both_rates() {
    let rows: [(&str, ReverbParams, u32, [f32; 7]); 4] = [
        ("dad's preset", wet(dad()), 44_100, [9.45, 9.22, 8.55, 6.76, 4.20, 1.87, 0.76]),
        ("Great Hall", great_hall(), 44_100, [4.01, 4.06, 4.01, 3.50, 2.66, 1.55, 0.75]),
        ("dad's preset", wet(dad()), 48_000, [9.48, 9.35, 8.78, 7.12, 4.60, 2.14, 0.87]),
        ("Great Hall", great_hall(), 48_000, [4.06, 4.00, 3.94, 3.60, 2.80, 1.70, 0.82]),
    ];
    for (name, p, rate, want) in rows {
        let h = impulse_for(p, rate);
        for (centre, want) in BANDS.into_iter().zip(want) {
            assert_within(&format!("{rate} Hz {name} octave {centre} T30"), octave_t30(&h, rate, centre), want, 0.07);
        }
    }
}

#[test]
fn the_size_and_decay_table_matches_auditions_grid() {
    let rows = [
        (10.0, 2_000.0, 0.0, 0.734, None),
        (100.0, 8_000.0, 0.0, 6.999, None),
        (25.0, 5_000.0, 100.0, 3.263, Some(1.117)),
        (50.0, 6_993.0, 100.0, 9.525, Some(1.713)),
        (70.0, 6_000.0, 100.0, 3.479, Some(1.484)),
    ];
    for (room_size, decay_ms, damping, rt, band_4k) in rows {
        let row = format!("44.1 kHz clean size {room_size} decay {decay_ms} damping {damping}");
        let h = impulse_for(ReverbParams { room_size, damping, ..clean(decay_ms) }, 44_100);
        assert_rt(&format!("{row} T30"), t30(&h, 44_100), rt);
        if let Some(want) = band_4k {
            assert_within(&format!("{row} octave 4000 T30"), octave_t30(&h, 44_100, 4_000.0), want, 0.08);
        }
    }
}

#[test]
fn partial_damping_shortens_dads_4_khz_band_like_auditions() {
    for (damping, want) in [(25.0, 6.066), (75.0, 2.819)] {
        let h = impulse_for(dads(|p| p.damping = damping), 44_100);
        assert_within(&format!("44.1 kHz dad's preset damping {damping} octave 4000 T30"), octave_t30(&h, 44_100, 4_000.0), want, 0.08);
    }
}

#[test]
fn the_reverb_adds_no_latency() {
    let mut effect = Reverb::new(dad());
    effect.prepare(RATE, 2, 0, BLOCK);

    assert_eq!(effect.latency(), 0);
    assert_eq!(effect.preroll(RATE), 0);
}

fn burst(frames: usize) -> Vec<Vec<f32>> {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let left: Vec<f32> = (0..frames)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            if i < frames / 4 { (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5 } else { 0.0 }
        })
        .collect();
    let right = left.iter().map(|v| -0.5 * v).collect();
    vec![left, right]
}

fn settings(p: ReverbParams) -> EffectSettings {
    let mut s = EffectSettings::of(EffectKind::Reverb);
    s.values = p.values().to_vec();
    s
}

#[test]
fn output_does_not_depend_on_the_block_size() {
    let input = burst(60_000);
    let outputs: Vec<Vec<Vec<f32>>> = [480, 1_000, 4_096]
        .into_iter()
        .map(|block| {
            let mut effect = Reverb::new(dad());
            effect.prepare_live(RATE, 2, block);
            run(&mut effect, &input, block)
        })
        .collect();

    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(outputs[0], outputs[2]);
}

#[test]
fn a_clear_reproduces_the_first_run() {
    let input = burst(30_000);
    let mut effect = Reverb::new(dad());
    effect.prepare_live(RATE, 2, 512);

    let first = run(&mut effect, &input, 512);
    effect.clear();
    let second = run(&mut effect, &input, 512);

    assert_eq!(first, second);
}

#[test]
fn retuning_every_setting_and_processing_does_not_allocate() {
    let mut effect = Reverb::new(dad());
    effect.prepare_live(RATE, 2, 512);
    let variants: Vec<EffectSettings> = (0..11)
        .map(|i| {
            let mut v = dad().values();
            v[i] = if i == 6 { 10_000.0 } else { v[i] * 0.5 + 1.0 };
            settings(ReverbParams::from_values(|k| v[k]))
        })
        .collect();
    let mut block = Planar::new(2, 512);
    block.channel_mut(0)[0] = 1.0;

    let before = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);
    for s in &variants {
        effect.retune(s, RATE);
        effect.process(0, &mut block);
    }
    effect.clear();
    let after = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);

    assert_eq!(after, before);
}

#[test]
fn an_inf_or_nan_input_leaves_the_output_finite() {
    let mut input = burst(48_000);
    input[0][100] = f32::INFINITY;
    input[1][200] = f32::NAN;
    let mut effect = Reverb::new(dad());
    effect.prepare(RATE, 2, 48_000, BLOCK);

    let out = run(&mut effect, &input, BLOCK);

    assert!(out.iter().flatten().all(|v| v.is_finite()));
    assert!(out[0][40_000..].iter().any(|v| v.abs() > 1e-6));
}

#[test]
fn a_full_scale_float_input_leaves_the_output_finite() {
    let mut input = burst(48_000);
    input[0][100] = f32::MAX;
    input[1][100] = f32::MAX;
    let mut effect = Reverb::new(dad());
    effect.prepare(RATE, 2, 48_000, BLOCK);

    let out = run(&mut effect, &input, BLOCK);

    assert!(out[0][1_000..].iter().chain(&out[1][1_000..]).all(|v| v.is_finite()));
}
