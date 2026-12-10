use super::*;
use crate::effects::{apply, compressor_latency};
use crate::{AudioData, Peaks, Session, Span, gain_to_db, render_all};
use std::sync::Arc;

const RATE: u32 = 48_000;
const FREQ: f32 = 1_000.0;

fn compressor() -> Compressor {
    Compressor { threshold_db: -20.0, ratio: 4.0, ..Compressor::default() }
}

fn limiter() -> Limiter {
    Limiter { ceiling_db: -1.0, lookahead_ms: 5.0, release_ms: 50.0, ..Limiter::default() }
}

fn session(wave: Vec<f32>) -> Session {
    let data = AudioData::from_vecs(RATE, vec![wave.clone(), wave]);
    Session::single(Arc::new(Peaks::build(Arc::new(data))), "test")
}

fn tone(frames: usize, peak_db: impl Fn(usize) -> f32) -> Session {
    session((0..frames).map(|i| db_to_gain(peak_db(i)) * (std::f32::consts::TAU * FREQ * i as f32 / RATE as f32).sin()).collect())
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize * session.channels];
    render_all(session, 0, &mut out, session.channels);
    out
}

fn peak_db(samples: &[f32]) -> f32 {
    gain_to_db(samples.iter().fold(0.0, |m, v| m.max(v.abs())))
}

fn frames(out: &[f32], from: usize, to: usize) -> &[f32] {
    &out[from * 2..to * 2]
}

fn processed(input: &Session, effect: &mut dyn Effect) -> Vec<f32> {
    rendered(&apply(input, Span::at(0), effect).unwrap().0)
}

fn settled_peak_db(effect: &mut dyn Effect, input_db: f32) -> f32 {
    let out = processed(&tone(RATE as usize * 2, |_| input_db), effect);
    peak_db(frames(&out, RATE as usize * 3 / 2, RATE as usize * 2))
}

#[test]
fn a_compressor_reduces_a_steady_tone_above_threshold_by_the_ratio() {
    let measured = settled_peak_db(&mut compressor(), -8.0);
    assert!((measured + 17.0).abs() < 0.5, "{measured} dBFS");
}

#[test]
fn a_compressor_passes_a_tone_below_threshold() {
    let measured = settled_peak_db(&mut compressor(), -26.0);
    assert!((measured + 26.0).abs() < 0.1, "{measured} dBFS");
}

#[test]
fn makeup_gain_raises_the_compressed_output() {
    let plain = settled_peak_db(&mut compressor(), -8.0);
    let boosted = settled_peak_db(&mut Compressor { makeup_db: 3.0, ..compressor() }, -8.0);
    assert!((boosted - plain - 3.0).abs() < 0.1, "{plain} -> {boosted} dBFS");
}

#[test]
fn a_compressor_attack_settles_within_five_time_constants() {
    let step = RATE as usize;
    let cycle = (RATE as f32 / FREQ) as usize;
    let attack = RATE as usize * 10 / 1_000;
    let out = processed(&tone(RATE as usize * 3, |i| if i < step { -40.0 } else { -8.0 }), &mut compressor());
    let gain_at = |from: usize| peak_db(frames(&out, from, from + cycle)) + 8.0;

    let settled = gain_at(RATE as usize * 3 - cycle);
    let early = gain_at(step);
    let later = gain_at(step + 5 * attack);

    assert!(early - settled > 1.0, "first cycle {early} dB, settled {settled} dB");
    assert!((later - settled).abs() < 1.0, "after 5 attack constants {later} dB, settled {settled} dB");
}

fn noise(frames: usize, peak_db: f32, seed: u32) -> Vec<f32> {
    let mut state = seed;
    let raw: Vec<f32> = (0..frames)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1u32 << 23) as f32 - 1.0
        })
        .collect();
    let peak = raw.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    raw.iter().map(|v| v / peak * db_to_gain(peak_db)).collect()
}

#[test]
fn a_limiter_keeps_every_sample_under_the_ceiling() {
    let left = noise(RATE as usize, -3.0, 1);
    let right = noise(RATE as usize, -3.0, 2);
    let data = AudioData::from_vecs(RATE, vec![left, right]);
    let input = Session::single(Arc::new(Peaks::build(Arc::new(data))), "noise");

    let out = processed(&input, &mut Limiter { input_gain_db: 12.0, ..limiter() });

    let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak <= db_to_gain(-1.0) * 1.0001, "{peak}");
}

#[test]
fn a_limiter_passes_a_signal_under_the_ceiling_time_aligned() {
    let input = session(noise(RATE as usize, -10.0, 3));

    let out = processed(&input, &mut limiter());

    let error = out.iter().zip(rendered(&input)).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(error < 1e-5, "{error}");
}

#[test]
fn a_limiter_reports_its_lookahead_as_latency() {
    let mut limiter = limiter();

    limiter.prepare(RATE, 2, 0, 4_096);

    assert_eq!(limiter.latency(), 240);
}

#[test]
fn a_compressor_reports_its_look_ahead_as_latency() {
    let mut compressor = compressor();

    compressor.prepare(RATE, 2, 0, 4_096);

    assert_eq!((compressor.latency(), compressor_latency(RATE)), (48, 48));
}

#[test]
fn the_lookahead_minimum_covers_a_long_rising_run() {
    let len = Lookahead::new(&limiter(), RATE, 1).len();
    let mut gate = Gate::new(len, len);
    let needs: Vec<f32> = (0..len * 3).map(|i| 0.1 + i as f32 * 1e-4).collect();

    for (n, &need) in needs.iter().enumerate() {
        let minimum = gate.minimum(need, len);
        gate.frame += 1;
        let want = needs[n.saturating_sub(len)..=n].iter().fold(1.0f32, |m, v| m.min(*v));
        assert_eq!(minimum, want, "frame {n}");
    }
}

#[test]
fn compressor_on_a_selection_matches_the_whole_file_result() {
    let input = tone(RATE as usize * 2, |_| -6.0);
    let (start, end) = (RATE as usize, RATE as usize + 4_800);

    let whole = processed(&input, &mut compressor());
    let part = rendered(&apply(&input, Span::between(start as u64, end as u64), &mut compressor()).unwrap().0);

    let diff = frames(&whole, start, end).iter().zip(frames(&part, start, end)).fold(0f32, |m, (a, b)| m.max((a - b).abs()));
    println!("compressor selection vs whole file: max diff {diff}");
    assert!(diff < 1e-3, "{diff}");
}

#[test]
fn an_unlinked_limiter_leaves_a_quiet_channel_untouched() {
    let wave = |db: f32| (0..RATE as usize).map(move |i| db_to_gain(db) * (std::f32::consts::TAU * FREQ * i as f32 / RATE as f32).sin());
    let data = AudioData::from_vecs(RATE, vec![wave(0.0).collect(), wave(-20.0).collect()]);
    let input = Session::single(Arc::new(Peaks::build(Arc::new(data))), "link");
    let settled = |link| {
        let out = processed(&input, &mut Limiter { ceiling_db: -10.0, link, ..limiter() });
        let tail = frames(&out, RATE as usize / 2, RATE as usize);
        [0, 1].map(|c| peak_db(&tail.iter().skip(c).step_by(2).copied().collect::<Vec<_>>()))
    };

    let ([linked_l, linked_r], [unlinked_l, unlinked_r]) = (settled(true), settled(false));

    assert!((linked_l + 10.0).abs() < 0.01 && (linked_r + 30.0).abs() < 0.01, "linked: {linked_l} / {linked_r}");
    assert!((unlinked_l + 10.0).abs() < 0.01 && (unlinked_r + 20.0).abs() < 0.01, "unlinked: {unlinked_l} / {unlinked_r}");
}

const BLOCK: usize = 512;

fn sine(frames: usize, peak_db: f32) -> Vec<f32> {
    (0..frames).map(|i| db_to_gain(peak_db) * (std::f32::consts::TAU * FREQ * i as f32 / RATE as f32).sin()).collect()
}

fn limiter_settings(ceiling_db: f32, link: bool, true_peak: bool) -> EffectSettings {
    let mut s = EffectSettings::of(crate::EffectKind::Limiter);
    s.values[0] = ceiling_db;
    s.values[4] = f32::from(u8::from(link));
    s.choice = usize::from(true_peak);
    s
}

fn live(settings: &EffectSettings) -> Limiter {
    let mut limiter = settings.limiter();
    limiter.prepare_live(RATE, 2, BLOCK);
    limiter
}

fn run_live(limiter: &mut Limiter, input: &[Vec<f32>], changes: &[(usize, EffectSettings)]) -> Vec<Vec<f32>> {
    let mut out = vec![Vec::new(); input.len()];
    let mut block = Planar::new(input.len(), BLOCK);
    for (n, at) in (0..input[0].len()).step_by(BLOCK).enumerate() {
        if let Some((_, settings)) = changes.iter().find(|(b, _)| *b == n) {
            limiter.retune(settings, RATE);
        }
        let len = (input[0].len() - at).min(BLOCK);
        block.set_frames(len);
        for (c, ch) in input.iter().enumerate() {
            block.channel_mut(c).copy_from_slice(&ch[at..at + len]);
        }
        limiter.process(0, &mut block);
        for (c, ch) in out.iter_mut().enumerate() {
            ch.extend_from_slice(block.channel(c));
        }
    }
    out
}

fn max_step(v: &[Vec<f32>], frames: std::ops::Range<usize>) -> f32 {
    v.iter().flat_map(|ch| frames.clone().map(|i| (ch[i] - ch[i - 1]).abs())).fold(0.0, f32::max)
}

fn quietest_ms(v: &[Vec<f32>], frames: std::ops::Range<usize>) -> f32 {
    let ms = RATE as usize / 1_000;
    frames
        .step_by(ms)
        .map(|at| v.iter().map(|ch| ch[at..at + ms].iter().fold(0.0, |m: f32, s| m.max(s.abs()))).fold(0.0, f32::max))
        .fold(1.0, f32::min)
}

#[test]
fn a_live_link_toggle_keeps_the_audio_and_steps_no_more_than_steady_limiting() {
    let input = vec![sine(RATE as usize, 0.0), sine(RATE as usize, -4.0)];
    let (unlink, relink) = (40, 80);
    let changes = [(unlink, limiter_settings(-6.0, false, false)), (relink, limiter_settings(-6.0, true, false))];
    for true_peak in [false, true] {
        let changes = changes.clone().map(|(b, mut s)| {
            s.choice = usize::from(true_peak);
            (b, s)
        });
        let start = limiter_settings(-6.0, true, true_peak);
        let steady = |link| run_live(&mut live(&limiter_settings(-6.0, link, true_peak)), &input, &[]);
        let (linked, unlinked) = (steady(true), steady(false));

        let got = run_live(&mut live(&start), &input, &changes);

        let after = 2 * RATE as usize / 100;
        for at in [unlink * BLOCK, relink * BLOCK] {
            let window = at..at + after;
            let bound = max_step(&linked, window.clone()).max(max_step(&unlinked, window.clone()));
            let (step, quietest) = (max_step(&got, window.clone()), quietest_ms(&got, window));
            println!("true peak {true_peak}, toggle at {at}: max step {step:e} (steady {bound:e}), quietest ms peak {quietest}");
            assert!(step <= bound * 1.05, "toggle at {at}: step {step} > {bound}");
            assert!(quietest > 0.25, "toggle at {at}: a millisecond peaks at {quietest}");
        }
        let peak = got.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak <= db_to_gain(-6.0) * 1.0001, "{peak}");
    }
}

#[test]
fn a_live_ceiling_decrease_keeps_every_later_sample_under_the_new_ceiling() {
    let input = vec![sine(RATE as usize / 2, 0.0), sine(RATE as usize / 2, -2.0)];
    let at = 20;
    for (link, true_peak) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut limiter = live(&limiter_settings(-0.1, link, true_peak));

        let got = run_live(&mut limiter, &input, &[(at, limiter_settings(-6.0, link, true_peak))]);

        let over = got.iter().flat_map(|ch| &ch[at * BLOCK..]).fold(0.0f32, |m, v| m.max(v.abs()));
        println!("link {link}, true peak {true_peak}: peak after the decrease {:.2} dBFS", gain_to_db(over));
        assert!(over <= db_to_gain(-6.0) * 1.0001, "link {link}, true peak {true_peak}: {} dBFS", gain_to_db(over));
    }
}

#[test]
fn a_live_ceiling_decrease_leaves_audio_under_the_new_ceiling_untouched() {
    let input = vec![sine(RATE as usize / 2, -12.0), sine(RATE as usize / 2, -14.0)];
    let settings = |ceiling| limiter_settings(ceiling, true, false);
    let want = run_live(&mut live(&settings(-0.1)), &input, &[]);

    let got = run_live(&mut live(&settings(-0.1)), &input, &[(20, settings(-6.0))]);

    let diff = got.iter().flatten().zip(want.iter().flatten()).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(diff < 1e-6, "{diff}");
}

#[test]
fn live_link_and_ceiling_changes_do_not_allocate() {
    let changes = [limiter_settings(-6.0, false, false), limiter_settings(-12.0, true, false), limiter_settings(-1.0, true, false)];
    let mut limiter = live(&changes[2]);
    let mut block = Planar::new(2, BLOCK);
    block.channel_mut(0).fill(0.9);

    let before = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);
    for i in 0..30 {
        limiter.retune(&changes[i % 3], RATE);
        limiter.process(0, &mut block);
    }
    let after = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);

    assert_eq!(after, before);
}

#[test]
fn a_live_link_toggle_during_release_keeps_the_release() {
    let burst = RATE as usize / 20;
    let wave: Vec<f32> = sine(RATE as usize / 2, 0.0).into_iter().enumerate().map(|(i, v)| if i < burst { v } else { v * 0.1 }).collect();
    let input = vec![wave.clone(), wave];
    let toggle = (burst + RATE as usize / 40) / BLOCK;
    let want = run_live(&mut live(&limiter_settings(-6.0, true, false)), &input, &[]);

    let got = run_live(&mut live(&limiter_settings(-6.0, true, false)), &input, &[(toggle, limiter_settings(-6.0, false, false))]);

    let diff = got.iter().flatten().zip(want.iter().flatten()).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    println!("equal channels, toggle during release: max difference from no toggle {diff:e}");
    assert!(diff < 1e-4, "{diff}");
}

fn ms_peaks(v: &[f32], frames: std::ops::Range<usize>) -> Vec<f32> {
    let ms = RATE as usize / 1_000;
    frames.step_by(ms).map(|at| v[at..at + ms].iter().fold(0.0, |m: f32, s| m.max(s.abs()))).collect()
}

#[test]
fn relinking_during_a_release_with_unequal_channels_moves_smoothly_onto_the_linked_gain() {
    let burst = RATE as usize / 20;
    let fall = |db: f32| sine(RATE as usize / 2, db).into_iter().enumerate().map(|(i, v)| if i < burst { v } else { v * 0.1 }).collect();
    let input: Vec<Vec<f32>> = vec![fall(0.0), fall(-4.0)];
    let relink = (burst + RATE as usize / 100) / BLOCK;
    let steady = |link| run_live(&mut live(&limiter_settings(-6.0, link, false)), &input, &[]);
    let (linked, unlinked) = (steady(true), steady(false));

    let got = run_live(&mut live(&limiter_settings(-6.0, false, false)), &input, &[(relink, limiter_settings(-6.0, true, false))]);

    let at = relink * BLOCK;
    let window = at..at + 2 * RATE as usize / 100;
    let bound = max_step(&linked, window.clone()).max(max_step(&unlinked, window.clone()));
    let step = max_step(&got, window.clone());
    let quiet = 1;
    let (low, high, now) =
        (ms_peaks(&linked[quiet], window.clone()), ms_peaks(&unlinked[quiet], window.clone()), ms_peaks(&got[quiet], window));
    let gap = low.iter().zip(&high).map(|(l, h)| h - l).fold(0.0f32, f32::max);
    let outside = now.iter().zip(low.iter().zip(&high)).map(|(n, (l, h))| (l - n).max(n - h)).fold(f32::MIN, f32::max);
    let tail = RATE as usize * 2 / 5..RATE as usize / 2;
    let settled = got.iter().zip(&linked).flat_map(|(g, l)| tail.clone().map(move |i| (g[i] - l[i]).abs())).fold(0.0f32, f32::max);
    let faded = at + RATE as usize / 50..at + RATE as usize / 25;
    let joined = faded.clone().map(|i| (got[quiet][i] - linked[quiet][i]).abs()).fold(0.0f32, f32::max);
    let apart = faded.map(|i| (unlinked[quiet][i] - linked[quiet][i]).abs()).fold(0.0f32, f32::max);
    println!("after the fade: quiet channel {joined:e} from linked, unlinked {apart:e} from linked");
    let peak = got.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
    println!(
        "relink at {at}: max step {step:e} (steady {bound:e}), quiet channel unlinked-linked gap {gap:e}, outside it by {outside:e}, tail diff {settled:e}, peak {:.2} dBFS",
        gain_to_db(peak)
    );
    assert!(step <= bound * 1.05, "{step} > {bound}");
    assert!(gap > 0.01, "{gap}");
    assert!(apart > 0.01 && joined < apart / 100.0, "joined {joined}, apart {apart}");
    assert!(outside < 1e-3, "{outside}");
    assert!(settled < 1e-4, "{settled}");
    assert!(peak <= db_to_gain(-6.0) * 1.0001, "{peak}");
}
