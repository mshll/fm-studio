use super::*;
use std::f64::consts::TAU;

const RATE: u32 = 48_000;
const BLOCK: usize = 4_096;
const STEP: usize = 19_200;
const SECOND: usize = RATE as usize;

fn dad() -> DynamicsProcessingParams {
    let mut points = [(0.0, 0.0); MAX_POINTS];
    points[..3].copy_from_slice(&[(-100.0, -100.0), (-25.0, -25.0), (0.0, -25.0)]);
    DynamicsProcessingParams {
        detector_attack_ms: 15.0776,
        detector_release_ms: 83.893,
        gain_attack_ms: 0.5,
        gain_release_ms: 90.026,
        lookahead_ms: 3.0,
        input_gain_db: 0.0,
        output_gain_db: 0.0,
        low_cut_hz: 20.0,
        high_cut_hz: 24_000.0,
        link: false,
        rms: true,
        spline: false,
        noise_gating: false,
        makeup_db: 0.0,
        count: 3,
        points,
    }
}

fn dads(change: impl Fn(&mut DynamicsProcessingParams)) -> DynamicsProcessingParams {
    let mut p = dad();
    change(&mut p);
    p
}

fn with_points(p: &mut DynamicsProcessingParams, points: &[(f32, f32)]) {
    p.points = [(0.0, 0.0); MAX_POINTS];
    p.points[..points.len()].copy_from_slice(points);
    p.count = points.len();
}

fn run(p: DynamicsProcessingParams, input: &[Vec<f32>]) -> Vec<Vec<f32>> {
    run_at(RATE, p, input)
}

fn run_at(rate: u32, p: DynamicsProcessingParams, input: &[Vec<f32>]) -> Vec<Vec<f32>> {
    let mut effect = DynamicsProcessing::new(p);
    effect.prepare(rate, input.len(), 0, BLOCK);
    let latency = effect.latency() as usize;
    let total = input[0].len() + latency;
    let mut out = vec![Vec::with_capacity(total); input.len()];
    let mut block = Planar::new(input.len(), BLOCK);
    let mut at = 0;
    while at < total {
        let n = (total - at).min(BLOCK);
        block.set_frames(n);
        for (c, x) in input.iter().enumerate() {
            for (k, v) in block.channel_mut(c).iter_mut().enumerate() {
                *v = x.get(at + k).copied().unwrap_or(0.0);
            }
        }
        effect.process(at as u64, &mut block);
        for (c, o) in out.iter_mut().enumerate() {
            o.extend_from_slice(block.channel(c));
        }
        at += n;
    }
    out.iter_mut().for_each(|o| drop(o.drain(..latency)));
    out
}

fn mono(p: DynamicsProcessingParams, input: &[f32]) -> Vec<f32> {
    run(p, &[input.to_vec()]).remove(0)
}

fn tone(freq: f64, i: usize) -> f32 {
    (TAU * freq * i as f64 / f64::from(RATE)).sin() as f32
}

fn sine(i: usize) -> f32 {
    tone(1_000.0, i)
}

fn square(i: usize) -> f32 {
    if i % 48 < 24 { 1.0 } else { -1.0 }
}

fn peak(v: &[f32]) -> f32 {
    v.iter().fold(0.0, |m: f32, x| m.max(x.abs()))
}

fn db(ratio: f32) -> f32 {
    20.0 * ratio.log10()
}

fn levels(spans: &[(f32, usize)], wave: fn(usize) -> f32) -> Vec<f32> {
    spans.iter().flat_map(|&(level, n)| std::iter::repeat_n(db_to_gain(level), n)).enumerate().map(|(i, a)| a * wave(i)).collect()
}

fn stairs(p: DynamicsProcessingParams, wave: fn(usize) -> f32) -> Vec<(i32, f32)> {
    let steps: Vec<i32> = (-60..=0).collect();
    let input = levels(&steps.iter().map(|&l| (l as f32, STEP)).collect::<Vec<_>>(), wave);
    let output = mono(p, &input);
    steps
        .into_iter()
        .enumerate()
        .map(|(k, level)| {
            let s = k * STEP + STEP / 2..(k + 1) * STEP - 200;
            (level, db(peak(&output[s.clone()]) / peak(&input[s])))
        })
        .collect()
}

fn gain_at(stairs: &[(i32, f32)], level: i32) -> f32 {
    stairs.iter().find(|s| s.0 == level).expect("level").1
}

fn assert_held(name: &str, stairs: &[(i32, f32)], from: i32, held: f32) {
    let worst = stairs
        .iter()
        .filter(|s| (from..=-2).contains(&s.0))
        .map(|&(l, g)| l as f32 + g)
        .fold(held, |w, h| if (h - held).abs() > (w - held).abs() { h } else { w });
    println!("{name}: held at {worst:.2} at worst (Audition {held:.2}, error {:.2})", worst - held);
    assert!((worst - held).abs() <= 0.3, "{name}: held at {worst:.2}, want {held:.2}");
}

fn assert_unity_below(name: &str, stairs: &[(i32, f32)], below: i32) {
    let worst = stairs.iter().filter(|s| s.0 < below).map(|s| s.1.abs()).fold(0.0, f32::max);
    println!("{name}: |gain| below {below} at most {worst:.3} (Audition 0.00)");
    assert!(worst <= 0.3, "{name}: gain {worst:.2} below {below}");
}

#[test]
fn dads_preset_holds_a_sine_at_its_rms_reading_and_leaves_quieter_steps_alone() {
    let got = stairs(dad(), sine);

    assert_held("RMS sine", &got, -24, -24.31);
    assert_unity_below("RMS sine", &got, -26);
}

#[test]
fn dads_preset_holds_a_square_at_its_rms_reading() {
    assert_held("RMS square", &stairs(dad(), square), -24, -26.23);
}

#[test]
fn peak_mode_holds_a_sine_and_a_square_near_the_curve() {
    let peak = dads(|p| p.rms = false);

    assert_held("peak sine", &stairs(peak, sine), -24, -24.73);
    assert_held("peak square", &stairs(peak, square), -24, -25.01);
}

#[test]
fn a_lower_curve_point_moves_where_reduction_starts() {
    let low = |rms| {
        dads(|p| {
            with_points(p, &[(-100.0, -100.0), (-50.0, -50.0), (0.0, -50.0)]);
            p.rms = rms;
        })
    };

    assert_held("RMS sine, point at -50", &stairs(low(true), sine), -48, -49.31);
    assert_held("peak sine, point at -50", &stairs(low(false), sine), -48, -49.73);
}

#[test]
fn a_square_at_full_scale_is_held_not_muted() {
    let got = gain_at(&stairs(dad(), square), 0);

    println!("RMS square at 0 dBFS: held at {got:.2} (Audition mutes; model -26.23)");
    assert!((got + 26.23).abs() <= 0.3, "{got:.2}");
}

fn assert_offset(name: &str, base: &[(i32, f32)], changed: &[(i32, f32)], levels: impl Fn(i32) -> bool, offset: f32) {
    let worst = base
        .iter()
        .zip(changed)
        .filter(|(b, _)| levels(b.0))
        .map(|(b, c)| c.1 - b.1)
        .fold(offset, |w, d| if (d - offset).abs() > (w - offset).abs() { d } else { w });
    println!("{name}: {worst:+.2} dB at worst (Audition {offset:+.2}, error {:.2})", worst - offset);
    assert!((worst - offset).abs() <= 0.1, "{name}: {worst:.2}");
}

#[test]
fn output_gain_and_make_up_lift_every_step_by_their_amount() {
    let base = stairs(dad(), sine);

    assert_offset("output gain +6", &base, &stairs(dads(|p| p.output_gain_db = 6.0), sine), |_| true, 6.0);
    assert_offset("make-up 10", &base, &stairs(dads(|p| p.makeup_db = 10.0), sine), |_| true, 10.0);
}

#[test]
fn input_gain_drives_the_curve_and_the_output_both() {
    let boosted = stairs(dads(|p| p.input_gain_db = 6.0), sine);
    assert_offset("input gain +6 below threshold", &stairs(dad(), sine), &boosted, |l| l <= -34, 12.0);

    let two_to_one = |input_gain_db| {
        dads(|p| {
            with_points(p, &[(-100.0, -100.0), (-40.0, -40.0), (0.0, -20.0)]);
            (p.rms, p.input_gain_db) = (false, input_gain_db);
        })
    };
    let (plain, cut) = (stairs(two_to_one(0.0), sine), stairs(two_to_one(-6.0), sine));
    let shifted: Vec<(i32, f32)> = cut.iter().filter(|s| s.0 >= -54).map(|&(l, g)| (l - 6, g + 12.0)).collect();
    let matched: Vec<(i32, f32)> = plain.iter().filter(|s| s.0 <= -6).copied().collect();
    assert_offset("2:1, input -6 at 6 dB higher input", &matched, &shifted, |_| true, 0.0);
    assert_offset("2:1, input -6 below threshold", &plain, &cut, |l| l <= -42, -12.0);
}

fn step_input() -> Vec<f32> {
    levels(&[(-40.0, 2 * SECOND), (-10.0, 2 * SECOND), (-40.0, 4 * SECOND)], sine)
}

fn trace(input: &[f32], output: &[f32], step: usize, ms: f32) -> f32 {
    let from = (step as f32 + ms * 48.0).round() as usize;
    db(peak(&output[from..from + 24]) / peak(&input[from..from + 24]))
}

#[test]
fn the_gain_starts_moving_one_look_ahead_before_a_step() {
    let input = step_input();
    let output = mono(dad(), &input);

    let onset = (0..input.len()).find(|&i| input[i].abs() > 1e-4 && (output[i] / input[i] - 1.0).abs() > 1e-5).expect("onset");

    let early = (2 * SECOND - onset) as f32 / 48.0;
    println!("look-ahead: gain moves {early:.2} ms before the step (Audition 3.00)");
    assert!((early - 3.0).abs() <= 0.2, "{early:.2} ms");
}

#[test]
fn an_attack_follows_audition_after_a_step_up() {
    let input = step_input();
    let output = mono(dad(), &input);
    let want = [
        (-3.0, -0.18),
        (-2.0, -2.14),
        (-1.0, -4.05),
        (0.0, -5.79),
        (1.0, -7.35),
        (2.0, -8.71),
        (3.0, -9.87),
        (5.0, -11.62),
        (8.0, -13.12),
        (12.0, -13.93),
        (20.0, -14.26),
    ];

    for (ms, audition) in want {
        let got = trace(&input, &output, 2 * SECOND, ms);
        println!("attack at {ms:+} ms: {got:.2} dB (Audition {audition:.2}, error {:.2})", got - audition);
        assert!((got - audition).abs() <= 1.0, "{ms} ms: {got:.2}");
    }
}

#[test]
fn a_release_follows_audition_after_a_step_down() {
    let input = step_input();
    let output = mono(dad(), &input);
    let want = [(0.0, 13.88), (5.0, 11.44), (10.0, 7.75), (20.0, 3.62), (40.0, 1.05), (60.0, 0.34), (80.0, 0.11), (100.0, 0.04)];

    for (ms, audition) in want {
        let got = -trace(&input, &output, 4 * SECOND, ms);
        println!("release at {ms} ms: {got:.2} dB left (Audition {audition:.2}, error {:.2})", got - audition);
        assert!((got - audition).abs() <= 1.0, "{ms} ms: {got:.2}");
    }
}

fn pink(frames: usize, rms_db: f32) -> Vec<f32> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut uniform = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    };
    let mut b = [0.0f64; 7];
    let wave: Vec<f64> = (0..frames)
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
    let scale = f64::from(db_to_gain(rms_db)) / rms(&wave);
    wave.into_iter().map(|v| (v * scale) as f32).collect()
}

fn rms(v: &[f64]) -> f64 {
    (v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64).sqrt()
}

fn rms_db(v: &[f32]) -> f32 {
    db(rms(&v.iter().map(|&x| f64::from(x)).collect::<Vec<_>>()) as f32)
}

#[test]
fn pink_noise_loses_what_audition_took_from_it() {
    let input = pink(6 * SECOND, -20.0);
    let output = mono(dad(), &input);

    let got = rms_db(&output[SECOND..]) - rms_db(&input[SECOND..]);

    println!("pink -20 dBFS RMS: {got:.2} dB (Audition -10.45, error {:.2})", got + 10.45);
    assert!((got + 10.45).abs() <= 0.5, "{got:.2}");
}

#[test]
fn linked_channels_follow_the_louder_one() {
    let input = [levels(&[(-10.0, SECOND)], sine), levels(&[(-30.0, SECOND)], sine)];
    let held = |link| {
        let output = run(dads(|p| p.link = link), &input);
        let s = SECOND / 2..SECOND - 200;
        [0, 1].map(|c| db(peak(&output[c][s.clone()]) / peak(&input[c][s.clone()])))
    };

    for (link, want) in [(false, [-14.30, 0.0]), (true, [-14.30, -14.30])] {
        let got = held(link);
        println!("link {link}: L {:.2}, R {:.2} (Audition L {:.2}, R {:.2})", got[0], got[1], want[0], want[1]);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 0.3), "link {link}: {got:?}");
    }
}

const RATE_TOLERANCE_DB: f32 = 0.1;

fn held_at(rate: u32, freq: f64) -> f32 {
    let second = rate as usize;
    let input: Vec<f32> = (0..second).map(|i| db_to_gain(-10.0) * (TAU * freq * i as f64 / f64::from(rate)).sin() as f32).collect();
    let output = run_at(rate, dad(), std::slice::from_ref(&input)).remove(0);
    let s = second / 2..second * 19 / 20;
    rms_db(&output[s.clone()]) - rms_db(&input[s])
}

#[test]
fn the_rms_detector_reads_a_sine_higher_as_the_rate_rises_as_audition_does() {
    let audition = [
        (1_000.0, [(44_100, -14.23), (48_000, -14.30), (96_000, -14.97)]),
        (5_000.0, [(44_100, -13.47), (48_000, -13.49), (96_000, -13.71)]),
    ];
    for (freq, rates) in audition {
        let at_48 = held_at(48_000, freq);
        for (rate, want) in rates {
            let got = held_at(rate, freq);
            let (shift, want_shift) = (got - at_48, want - rates[1].1);
            println!("{freq} Hz at {rate} Hz: {got:.2} dB, {shift:+.2} re 48 kHz (Audition {want:.2}, {want_shift:+.2})");
            assert!((shift - want_shift).abs() <= RATE_TOLERANCE_DB, "{freq} Hz at {rate} Hz: shift {shift:+.2}, want {want_shift:+.2}");
            assert!((got - want).abs() <= 0.3, "{freq} Hz at {rate} Hz: {got:.2}, want {want:.2}");
        }
    }
}

fn tone_gain(input: &[f32], output: &[f32], freq: f64) -> f32 {
    let s = SECOND..SECOND + 48_000;
    let amplitude = |v: &[f32]| {
        let (re, im) = v[s.clone()].iter().enumerate().fold((0.0, 0.0), |(re, im), (k, &x)| {
            let phase = TAU * freq * (s.start + k) as f64 / f64::from(RATE);
            (re + f64::from(x) * phase.cos(), im + f64::from(x) * phase.sin())
        });
        re.hypot(im)
    };
    db((amplitude(output) / amplitude(input)) as f32)
}

#[test]
fn a_low_cut_processes_only_the_band_above_it() {
    let split = dads(|p| p.low_cut_hz = 1_000.0);
    let mix = |high_db: f32, low_db: f32| -> Vec<f32> {
        let (high, low) = (db_to_gain(high_db), db_to_gain(low_db));
        (0..2 * SECOND).map(|i| high * tone(5_000.0, i) + low * tone(100.0, i)).collect()
    };
    let cases = [((-10.0, -40.0), (-13.49, 0.5), (0.0, 0.1)), ((-40.0, -10.0), (0.0, 0.1), (0.0, 0.1))];

    for ((high_db, low_db), (want_high, high_tolerance), (want_low, low_tolerance)) in cases {
        let input = mix(high_db, low_db);
        let output = mono(split, &input);
        let (high, low) = (tone_gain(&input, &output, 5_000.0), tone_gain(&input, &output, 100.0));
        println!(
            "5 kHz at {high_db}, 100 Hz at {low_db}: 5 kHz {high:.2} (Audition {want_high:.2}), 100 Hz {low:.2} (Audition {want_low:.2})"
        );
        assert!((high - want_high).abs() <= high_tolerance, "5 kHz {high:.2}");
        assert!((low - want_low).abs() <= low_tolerance, "100 Hz {low:.2}");
    }
}

#[test]
fn the_band_edge_passes_half_at_the_cutoff_and_is_symmetric_in_hz() {
    let mut effect = DynamicsProcessing::new(dads(|p| p.low_cut_hz = 1_000.0));
    effect.prepare(RATE, 1, 0, BLOCK);
    let band = |freq: f64| {
        let (re, im) = effect.taps.iter().enumerate().fold((0.0, 0.0), |(re, im), (k, &t)| {
            let phase = TAU * freq * k as f64 / f64::from(RATE);
            (re + f64::from(t) * phase.cos(), im - f64::from(t) * phase.sin())
        });
        re.hypot(im)
    };

    assert_eq!(effect.taps.len(), 145);
    for (freq, audition) in [(609.0, 0.10), (1_000.0, 0.50), (1_488.0, 0.94)] {
        let got = band(freq);
        println!("band at {freq} Hz: {got:.3} (Audition {audition:.2})");
        assert!((got - audition).abs() <= 0.03, "{freq} Hz: {got:.3}");
    }
}

#[test]
fn spline_curves_follow_audition_between_the_points() {
    let spline = dads(|p| {
        with_points(p, &[(-100.0, -100.0), (-50.0, -50.0), (-30.0, -40.0), (-10.0, -20.0), (0.0, -15.0)]);
        (p.rms, p.spline) = (false, true);
    });
    let got = stairs(spline, sine);
    let want = [(-58, -1.26), (-50, -2.48), (-38, -5.76), (-30, -8.26), (-22, -9.67), (-14, -10.48), (-6, -12.21)];

    for (level, audition) in want {
        let gain = gain_at(&got, level);
        println!("spline at {level} dBFS: {gain:.2} dB (Audition {audition:.2}, error {:.2})", gain - audition);
        assert!((gain - audition).abs() <= 0.3, "{level}: {gain:.2}");
    }
}

#[test]
fn defaults_pass_the_input_delayed_by_the_latency_bit_for_bit() {
    let input: Vec<f32> = (0..SECOND).map(|i| 0.5 * tone(440.0, i) * tone(3.0, i)).collect();
    let mut effect = DynamicsProcessing::new(DynamicsProcessingParams::default());
    effect.prepare(RATE, 1, 0, BLOCK);

    let output = mono(DynamicsProcessingParams::default(), &input);

    assert_eq!(effect.latency(), 144 + 72);
    assert_eq!(output.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), input.iter().map(|v| v.to_bits()).collect::<Vec<_>>());
}

#[test]
fn no_look_ahead_leaves_only_the_band_split_latency() {
    let mut effect = DynamicsProcessing::new(dads(|p| p.lookahead_ms = 0.0));
    effect.prepare(RATE, 2, 0, BLOCK);

    assert_eq!(effect.latency(), 72);
}

#[test]
fn a_retuned_look_ahead_is_held_to_the_prepared_capacity() {
    let mut effect = DynamicsProcessing::new(dad());
    effect.prepare(RATE, 2, 0, BLOCK);
    let mut settings = EffectSettings::of(crate::EffectKind::DynamicsProcessing);
    settings.values[4] = 10.0;

    effect.retune(&settings, RATE);

    assert_eq!(effect.latency(), 144 + 72);
}

#[test]
fn non_finite_input_is_heard_as_silence() {
    let mut input = levels(&[(-10.0, SECOND / 4)], sine);
    input[1_000] = f32::NAN;
    input[2_000] = f32::INFINITY;

    let output = mono(dad(), &input);

    assert!(output.iter().all(|v| v.is_finite()));
    assert_eq!((output[1_000], output[2_000]), (0.0, 0.0));
}

#[test]
fn a_linear_curve_interpolates_between_its_points() {
    let curve = Curve::new(&[(-100.0, -100.0), (-40.0, -40.0), (0.0, -20.0)], false);

    assert!((curve.out_db(-40.0) + 40.0).abs() < 1e-5);
    assert!((curve.out_db(-20.0) + 30.0).abs() < 1e-5);
    assert!((curve.out_db(-70.0) + 70.0).abs() < 1e-5);
}

#[test]
fn a_curve_keeps_slope_one_below_its_first_point_and_flat_above_its_last() {
    let curve = Curve::new(&[(-60.0, -50.0), (-20.0, -20.0), (-10.0, -15.0)], false);

    assert!((curve.out_db(-80.0) + 70.0).abs() < 1e-5);
    assert!((curve.out_db(-5.0) + 15.0).abs() < 1e-5);
    assert!((curve.out_db(10.0) + 15.0).abs() < 1e-5);
}

#[test]
fn a_spline_passes_its_end_points_and_stays_within_its_control_points() {
    let points = [(-100.0, -100.0), (-50.0, -50.0), (-30.0, -40.0), (-10.0, -20.0), (0.0, -15.0)];
    let curve = Curve::new(&points, true);

    assert!((curve.out_db(-100.0) + 100.0).abs() < 1e-3);
    assert!((curve.out_db(0.0) + 15.0).abs() < 1e-3);
    assert!((curve.out_db(-30.0) - (-50.0 + 4.0 * -40.0 - 20.0) / 6.0).abs() < 1e-2);
    for x in (-100..=0).map(|x| x as f32) {
        let y = curve.out_db(x);
        assert!((-100.0..=-15.0).contains(&y), "{x}: {y}");
    }
}

#[test]
fn values_round_trip_through_the_params() {
    let p = dads(|p| (p.link, p.noise_gating, p.spline) = (true, true, true));

    assert_eq!(DynamicsProcessingParams::from_values(|i| p.values()[i]), p);
}

#[test]
fn a_low_cut_at_or_above_nyquist_leaves_no_band() {
    let mut effect = DynamicsProcessing::new(dads(|p| p.low_cut_hz = 20_000.0));

    effect.prepare(32_000, 1, 0, BLOCK);

    assert!(effect.split == Split::Silent);
}

#[test]
fn points_out_of_input_order_are_sorted() {
    let mut values = dad().values().to_vec();
    values[FIRST_POINT + 2..FIRST_POINT + 6].copy_from_slice(&[0.0, -25.0, -25.0, -25.0]);

    let p = DynamicsProcessingParams::from_values(|i| values[i]);

    assert_eq!(p.curve_points(), dad().curve_points());
}
