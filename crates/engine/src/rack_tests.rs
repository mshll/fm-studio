use super::*;
use crate::{AudioData, Peaks, Player, Pull, Renderer, Span, render_all};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const FRAMES: usize = 24_000;
const PRIME_LIMIT: Duration = Duration::from_secs(20);

fn signal(seed: u64, frames: usize) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let noise = (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            let swell = if (i / 3_000) % 2 == 0 { 0.9 } else { 0.05 };
            swell * (0.6 * (i as f32 * 0.031).sin() + 0.3 * (i as f32 * 0.0065).sin()) + 0.02 * noise
        })
        .collect()
}

fn stereo() -> Session {
    let data = AudioData::from_vecs(RATE, vec![signal(0x2545_f491_4f6c_dd1d, FRAMES), signal(0x9e37_79b9_7f4a_7c15, FRAMES)]);
    Session::single(Arc::new(Peaks::build(Arc::new(data))), "a")
}

fn print(session: &Session) -> Arc<NoisePrint> {
    Arc::new(NoisePrint::capture(session, Span::between(3_000, 6_000)).expect("print"))
}

fn settings(kind: EffectKind) -> EffectSettings {
    let mut s = EffectSettings::of(kind);
    match kind {
        EffectKind::Amplify => s.values = vec![-4.5, -4.5, 1.0],
        EffectKind::Compressor => s.values = vec![-24.0, 6.0, 2.0, 80.0, 3.0],
        EffectKind::Limiter => s.values = vec![-6.0, 3.0, 7.0, 40.0],
        EffectKind::Dynamics => {
            s.values = vec![-40.0, 1.0, 100.0, 1.0, -24.0, 4.0, 2.0, 80.0, 3.0, -30.0, 2.0, -6.0, 50.0];
            s.bands_on[..4].copy_from_slice(&[true; 4]);
        }
        EffectKind::DynamicsProcessing => s.values = music_under_voice(),
        EffectKind::Multiband => s.values = fhd(),
        EffectKind::NoiseReduction => s.values = vec![18.0, 60.0],
        EffectKind::Hum => s.values = vec![8.0, 20.0],
        EffectKind::DeEsser => s.values = vec![-40.0, 500.0, 7_500.0, 0.0],
        EffectKind::Delay => s.values = vec![-120.0, 0.0, 40.0, 80.0, 1.0, 60.0],
        EffectKind::Reverb => s.values = vec![300.0, 4_000.0, 60.25, 85.0, 70.0, 100.0, 6_992.6, 20.0, 0.5, 60.0, 40.0],
        EffectKind::Eq => {
            for (i, v) in [(0, 60.0), (1, 12.0), (4, 4.0), (10, 6.0), (11, 4.0), (13, -3.0), (22, -5.0), (27, -1.5)] {
                s.values[i] = v;
            }
            s.bands_on[0] = true;
            s.bands_on[2] = false;
        }
        EffectKind::Mastering => {
            s.values = vec![30.0, 0.0, 12.0, 617.0, 2.8, 0.9, 8_747.0, -1.1, 12.0, 25.0, 25.0, 60.0, 45.0, 0.0];
            s.choice = 1;
            s.bands_on[..3].copy_from_slice(&[false, true, true]);
        }
        _ => {}
    }
    s
}

fn music_under_voice() -> Vec<f32> {
    let head = [15.0776, 83.893, 0.5, 90.026, 3.0, 0.0, 0.0, 150.0, 20_000.0, 1.0, 1.0, 0.0, 0.0, 0.0, 3.0];
    let points = [-100.0, -100.0, -25.0, -25.0, 0.0, -25.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    [&head[..], &points].concat()
}

fn fhd() -> Vec<f32> {
    vec![
        0.0, 120.0, 2_000.0, 10_000.0, -22.0, 2.3, 2.0, 100.0, 0.0, -22.0, 2.6, 3.0, 100.0, 0.0, -22.0, 2.6, 2.5, 100.0, 0.0, -30.0, 3.0,
        3.0, 100.0, 0.0, -6.0, -1.0, 2.0, 500.0, 1.0,
    ]
}

fn with_rack(session: &Session, target: RackTarget, slot: EffectSettings, print: Option<Arc<NoisePrint>>) -> Session {
    let mut s = session.clone();
    s.insert_slot(target, 0, slot, print).expect("slot");
    s
}

fn offline(session: &Session, settings: &EffectSettings, print: Option<Arc<NoisePrint>>) -> Vec<f32> {
    let (applied, _) = settings.apply(session, Span::between(0, session.frames()), print, &AtomicBool::new(false)).expect("apply");
    let mut out = vec![0.0; FRAMES * 2];
    render_all(&applied, 0, &mut out, 2);
    out
}

fn ready(pull: &Pull) {
    let start = Instant::now();
    while !pull.ready() {
        assert!(start.elapsed() < PRIME_LIMIT, "the player never primed");
        std::thread::yield_now();
    }
}

fn played(session: Session, from: u64, block: usize, frames: usize) -> Vec<f32> {
    let (mut player, mut pull) = Player::manual(RATE, 2);
    player.set_session(Arc::new(session));
    player.play(from);
    let mut out = vec![0.0; frames.next_multiple_of(block) * 2];
    for chunk in out.chunks_mut(block * 2) {
        ready(&pull);
        pull.fill(chunk);
    }
    out.truncate(frames * 2);
    out
}

fn max_error(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

#[test]
fn every_live_kind_plays_like_its_offline_effect() {
    let session = stereo();
    let print = print(&session);
    let mut dry = vec![0.0; FRAMES * 2];
    render_all(&session, 0, &mut dry, 2);
    for kind in EffectKind::ALL.into_iter().filter(|k| k.is_live() && *k != EffectKind::Plugin) {
        let s = settings(kind);
        let want = offline(&session, &s, Some(print.clone()));
        assert!(max_error(&want, &dry) > 1e-3, "{} leaves the signal unchanged", kind.name());
        for block in [480, 1_000] {
            let racked = with_rack(&session, RackTarget::Track(0), s.clone(), Some(print.clone()));
            let error = max_error(&played(racked, 0, block, FRAMES), &want);
            println!("{} at {block}-frame blocks: max error {error:e}", kind.name());
            assert!(error <= 1e-5, "{} at {block}-frame blocks: max error {error}", kind.name());
        }
    }
}

#[test]
fn a_racked_deesser_plays_like_its_offline_render_in_every_mode() {
    let session = stereo();
    for (choice, only) in [(0, 0.0), (1, 0.0), (1, 1.0)] {
        let mut s = settings(EffectKind::DeEsser);
        (s.choice, s.values[3]) = (choice, only);
        let want = offline(&session, &s, None);

        let got = played(with_rack(&session, RackTarget::Track(0), s, None), 0, 480, FRAMES);

        let error = max_error(&got, &want);
        assert!(error <= 1e-5, "mode {choice}, sibilance only {only}: max error {error}");
    }
}

#[test]
fn a_racked_mastering_plays_like_its_offline_render_with_every_stage_moved() {
    let session = stereo();
    for (choice, widener, output) in [(0, -100.0, -3.0), (2, 100.0, 2.0)] {
        let mut s = settings(EffectKind::Mastering);
        s.values[0..3].copy_from_slice(&[120.0, 4.0, 2.0]);
        (s.choice, s.values[11], s.values[12], s.values[13], s.bands_on[0]) = (choice, widener, 100.0, output, true);
        let want = offline(&session, &s, None);

        let got = played(with_rack(&session, RackTarget::Track(0), s, None), 0, 480, FRAMES);

        let error = max_error(&got, &want);
        assert!(error <= 1e-5, "exciter mode {choice}, widener {widener}: max error {error}");
    }
}

#[test]
fn the_master_rack_plays_like_its_offline_effect() {
    let session = stereo();
    let s = settings(EffectKind::Limiter);
    let want = offline(&session, &s, None);

    let got = played(with_rack(&session, RackTarget::Master, s, None), 0, 1_000, FRAMES);

    assert!(max_error(&got, &want) <= 1e-5);
}

#[test]
fn a_bypassed_slot_passes_audio_through_unchanged() {
    let session = stereo();
    let mut racked = with_rack(&session, RackTarget::Track(0), settings(EffectKind::Limiter), None);
    racked.tracks[0].rack.slots[0].bypass = true;
    let bits = |v: Vec<f32>| v.into_iter().map(f32::to_bits).collect::<Vec<_>>();

    let got = played(racked.clone(), 0, 480, FRAMES);

    assert_eq!(bits(got), bits(played(session.clone(), 0, 480, FRAMES)));
    let mut rendered = vec![0.0; FRAMES * 2];
    Renderer::new(&racked, 0, 2).expect("renders").render(&mut rendered);
    let mut plain = vec![0.0; FRAMES * 2];
    render_all(&session, 0, &mut plain, 2);
    assert_eq!(bits(rendered), bits(plain));
}

#[test]
fn a_seek_resets_rack_state_and_realigns_latency() {
    let mut slow = settings(EffectKind::Compressor);
    slow.values = vec![-40.0, 20.0, 1.0, 3_000.0, 0.0];
    let mut racked = with_rack(&stereo(), RackTarget::Track(0), slow, None);
    racked.insert_slot(RackTarget::Master, 0, settings(EffectKind::Limiter), None).expect("slot");
    let (mut player, mut pull) = Player::manual(RATE, 2);
    player.set_session(Arc::new(racked.clone()));
    player.play(0);
    let mut out = vec![0.0; 1_000 * 2];
    for _ in 0..2 {
        ready(&pull);
        pull.fill(&mut out);
    }

    player.play(15_200);
    ready(&pull);
    pull.fill(&mut out);

    let mut fresh = vec![0.0; 1_000 * 2];
    Renderer::new(&racked, 15_200, 2).expect("renders").render(&mut fresh);
    assert_eq!(out, fresh);
}

#[test]
fn only_live_kinds_with_what_they_need_build() {
    let session = stereo();
    let slot =
        |kind, print| Slot { id: 1, settings: EffectSettings::of(kind), bypass: false, print, plugin: None, imported: None, preset: None };
    let built = |s: &Slot, rate| build(s, rate, 2, 2, 512).map(|e| e.latency());

    assert_eq!(built(&slot(EffectKind::Reverse, None), RATE), None);
    assert_eq!(built(&slot(EffectKind::NoiseReduction, None), RATE), None);
    assert_eq!(built(&slot(EffectKind::NoiseReduction, Some(print(&session))), 44_100), None);
    assert_eq!(built(&slot(EffectKind::NoiseReduction, Some(print(&session))), RATE), Some(2_048));
    assert_eq!(built(&slot(EffectKind::Limiter, None), RATE), Some(336));
    assert_eq!(built(&slot(EffectKind::Delay, None), RATE), Some(0));
    assert_eq!(built(&slot(EffectKind::Multiband, None), RATE), Some(194));
}

#[test]
fn every_live_kind_reports_the_latency_it_builds_with() {
    let session = stereo();
    let print = print(&session);
    let mut early = settings(EffectKind::Delay);
    early.values[3] = -1.0;
    let attack = |ms| {
        let mut s = settings(EffectKind::Multiband);
        s.values[26] = ms;
        s
    };
    let kinds = EffectKind::ALL.into_iter().filter(|k| k.is_live() && *k != EffectKind::Plugin);
    let mut true_peak = settings(EffectKind::Limiter);
    true_peak.choice = 1;
    for s in kinds.map(settings).chain([early, attack(0.0), attack(20.0), true_peak]) {
        let slot = Slot { id: 1, settings: s, bypass: false, print: Some(print.clone()), plugin: None, imported: None, preset: None };
        let effect = build(&slot, RATE, 2, 2, 512).expect("builds");
        assert_eq!(effect.latency(), latency(&slot, RATE), "{:?}", slot.settings.values);
    }
}

#[test]
fn a_dynamics_processing_slot_reports_its_look_ahead_plus_its_band_split() {
    let slot = Slot {
        id: 1,
        settings: settings(EffectKind::DynamicsProcessing),
        bypass: false,
        print: None,
        plugin: None,
        imported: None,
        preset: None,
    };

    let effect = build(&slot, RATE, 2, 2, 512).expect("dynamics processing");

    assert_eq!(latency(&slot, RATE), 144 + 72);
    assert_eq!(effect.latency(), latency(&slot, RATE));
}

#[test]
fn a_delay_time_crossing_zero_rebuilds_the_rack_and_other_changes_do_not() {
    let mut session = stereo();
    session.buses.push(crate::Bus::new("Reverb"));
    let with_left = |ms: f32| {
        let mut s = EffectSettings::of(EffectKind::Delay);
        s.values = vec![ms, 0.0, 64.1, 205.1, 0.0, 50.6];
        with_rack(&session, RackTarget::Bus(0), s, None)
    };

    let (out_of_time, later, early, earlier) = (with_left(500.0), with_left(300.0), with_left(-20.0), with_left(-300.0));

    assert_eq!(out_of_time.rack_latencies(), vec![0, 0, 0]);
    assert_eq!(early.rack_latencies(), vec![0, 24_000, 0]);
    assert!(same_structure(&out_of_time, &later));
    assert!(same_structure(&early, &earlier));
    assert!(!same_structure(&out_of_time, &early));
}

#[test]
fn a_racked_delay_renders_its_taps_at_their_times_with_the_latency_hidden() {
    let at = 30_000;
    let mut impulse = vec![0.0; 3 * FRAMES];
    impulse[at] = 1.0;
    let data = AudioData::from_vecs(RATE, vec![impulse.clone(), impulse]);
    let session = Session::single(Arc::new(Peaks::build(Arc::new(data))), "impulse");
    let mut s = EffectSettings::of(EffectKind::Delay);
    s.values = vec![-120.0, 0.0, 25.0, 205.08, 1.0, 50.6];
    let racked = with_rack(&session, RackTarget::Track(0), s, None);
    let render = |session: &Session| {
        let mut out = vec![0.0; 3 * FRAMES * 2];
        Renderer::new(session, 0, 2).expect("renders").render(&mut out);
        out
    };
    let dry = render(&session);
    let out = render(&racked);

    let taps = |c: usize| -> Vec<(usize, f32)> {
        (0..3 * FRAMES).filter(|i| out[i * 2 + c].abs() > 1e-6).map(|i| (i, out[i * 2 + c] / dry[at * 2 + c])).collect()
    };
    let close = |got: Vec<(usize, f32)>, want: [(usize, f32); 2]| {
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got.iter().zip(want).all(|((i, g), (j, w))| i == &j && (g - w).abs() < 1e-4), "{got:?}");
    };
    close(taps(0), [(at - 5_760, 0.25), (at, 0.75)]);
    close(taps(1), [(at, 0.494), (at + 9_844, -0.506)]);
}

#[test]
fn a_limiter_look_ahead_change_moves_its_latency_without_a_rebuild() {
    let mut s = settings(EffectKind::Limiter);
    let mut effect = build(
        &Slot { id: 1, settings: s.clone(), bypass: false, print: None, plugin: None, imported: None, preset: None },
        RATE,
        2,
        2,
        512,
    )
    .expect("limiter");

    s.values[2] = 20.0;
    effect.set(&s);

    assert_eq!(effect.latency(), 960);
}

#[test]
fn switching_a_limiter_to_true_peak_moves_its_latency_without_a_rebuild() {
    let mut s = settings(EffectKind::Limiter);
    let mut effect = build(
        &Slot { id: 1, settings: s.clone(), bypass: false, print: None, plugin: None, imported: None, preset: None },
        RATE,
        2,
        2,
        512,
    )
    .expect("limiter");
    let peak = effect.latency();

    s.choice = 1;
    effect.set(&s);

    assert_eq!(effect.latency(), peak + 8);
    assert_eq!(
        effect.latency(),
        latency(&Slot { id: 1, settings: s, bypass: false, print: None, plugin: None, imported: None, preset: None }, RATE)
    );
}

#[test]
fn a_multiband_limiter_attack_change_keeps_the_latency_the_rack_reports() {
    let slot = |settings| Slot { id: 1, settings, bypass: false, print: None, plugin: None, imported: None, preset: None };
    let mut s = settings(EffectKind::Multiband);
    let mut effect = build(&slot(s.clone()), RATE, 2, 2, 512).expect("multiband");

    s.values[26] = 12.0;
    effect.set(&s);

    assert_eq!(effect.latency(), latency(&slot(s), RATE));
    assert_eq!(effect.latency(), 194);
}

#[test]
fn a_removed_slot_id_is_not_given_to_the_next_slot() {
    let mut s = stereo();
    s.insert_slot(RackTarget::Track(0), 0, settings(EffectKind::Amplify), None).expect("slot");
    let newest = s.insert_slot(RackTarget::Track(0), 1, settings(EffectKind::Limiter), None).expect("slot");
    s.remove_slot(RackTarget::Track(0), newest);

    let next = s.insert_slot(RackTarget::Track(0), 1, settings(EffectKind::Limiter), None);

    assert_eq!(next, Some(newest + 1));
}

#[test]
fn a_slot_with_the_largest_id_does_not_overflow_the_next_id() {
    let mut s = stereo();
    s.master_rack.slots.push(Slot {
        id: u64::MAX,
        settings: settings(EffectKind::Amplify),
        bypass: false,
        print: None,
        plugin: None,
        imported: None,
        preset: None,
    });

    assert_eq!(s.insert_slot(RackTarget::Track(0), 0, settings(EffectKind::Amplify), None), None);
    assert!(s.tracks[0].rack.slots.is_empty());
}

fn three_slots() -> (Session, [u64; 3]) {
    let mut s = stereo();
    let ids = [EffectKind::Amplify, EffectKind::Limiter, EffectKind::Eq]
        .map(|kind| s.insert_slot(RackTarget::Track(0), usize::MAX, settings(kind), None).expect("slot"));
    (s, ids)
}

fn ordered(session: &Session) -> Vec<u64> {
    session.tracks[0].rack.slots.iter().map(|s| s.id).collect()
}

#[test]
fn moving_a_slot_past_the_end_of_its_rack_puts_it_last() {
    let (mut s, [a, b, c]) = three_slots();

    s.move_slot(RackTarget::Track(0), a, 7);

    assert_eq!(ordered(&s), vec![b, c, a]);
}

#[test]
fn moving_the_last_slot_to_0_puts_it_first() {
    let (mut s, [a, b, c]) = three_slots();

    s.move_slot(RackTarget::Track(0), c, 0);

    assert_eq!(ordered(&s), vec![c, a, b]);
}

#[test]
fn moving_a_slot_id_the_rack_does_not_hold_changes_nothing() {
    let (mut s, [a, b, c]) = three_slots();

    s.move_slot(RackTarget::Track(0), c + 1, 0);
    s.move_slot(RackTarget::Master, c, 0);

    assert_eq!(ordered(&s), vec![a, b, c]);
    assert!(s.master_rack.slots.is_empty());
}

#[test]
fn moving_a_slot_in_a_rack_that_does_not_exist_changes_nothing() {
    let (mut s, [a, b, c]) = three_slots();

    s.move_slot(RackTarget::Track(1), c, 0);
    s.move_slot(RackTarget::Bus(0), c, 0);

    assert_eq!(ordered(&s), vec![a, b, c]);
    assert!(s.master_rack.slots.is_empty());
}

fn plugin_slot(latency: u64) -> PluginSlot {
    let info =
        PluginInfo { path: "Gone.vst3".into(), class_id: "00".into(), name: "Gone".into(), vendor: String::new(), version: String::new() };
    PluginSlot { info, state: PluginState::default(), latency }
}

#[test]
fn a_plugin_slot_lists_with_the_others_and_adds_its_latency_bypassed_or_not() {
    let mut session = stereo();
    let amp = session.insert_slot(RackTarget::Track(0), 0, settings(EffectKind::Amplify), None).expect("slot");
    let plugin = session.insert_plugin(RackTarget::Master, 0, plugin_slot(300)).expect("plugin");

    let listed: Vec<(RackTarget, u64)> = session.slots().map(|(t, s)| (t, s.id)).collect();

    assert_eq!(listed, vec![(RackTarget::Track(0), amp), (RackTarget::Master, plugin)]);
    assert_eq!(session.master_rack.slots[0].settings, EffectSettings::of(EffectKind::Plugin));
    assert_eq!(session.warm_up_frames(), 300);
    session.slot_mut(RackTarget::Master, plugin).expect("slot").bypass = true;
    assert_eq!(session.warm_up_frames(), 300);
}

#[test]
fn a_plugin_slot_cannot_be_built_without_a_loaded_instance() {
    let mut session = stereo();
    session.insert_plugin(RackTarget::Master, 0, plugin_slot(0)).expect("plugin");

    assert!(build(&session.master_rack.slots[0], RATE, 2, 2, 512).is_none());
}

#[test]
fn insert_slot_refuses_a_plugin_kind_without_plugin_data() {
    let mut session = stereo();

    let id = session.insert_slot(RackTarget::Master, 0, EffectSettings::of(EffectKind::Plugin), None);

    assert_eq!(id, None);
    assert!(session.master_rack.slots.is_empty());
}

fn one_slot(settings: EffectSettings, bypass: bool) -> Rack {
    Rack { slots: vec![Slot { id: 1, settings, bypass, print: None, plugin: None, imported: None, preset: None }], ..Rack::default() }
}

fn live(rack: &Rack) -> LiveRack {
    LiveRack::new(rack, RATE, 2, 2, 512, &mut |_| None)
}

fn bypassed(rack: &Rack, bypass: bool) -> Vec<SlotState> {
    rack.slots.iter().map(|s| SlotState { id: s.id, settings: s.settings.clone(), bypass, version: 0 }).collect()
}

fn interleaved(left: &[f32], right: &[f32]) -> Vec<f32> {
    left.iter().zip(right).flat_map(|(l, r)| [*l, *r]).collect()
}

fn processed(rack: &mut LiveRack, input: &[f32]) -> Vec<f32> {
    let mut out = input.to_vec();
    rack.process(&mut out, 2);
    out
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

#[test]
fn a_bypassed_slot_outputs_its_input_delayed_by_the_slot_latency_bit_for_bit() {
    let input = interleaved(&signal(0x2545_f491_4f6c_dd1d, FRAMES), &signal(0x9e37_79b9_7f4a_7c15, FRAMES));
    for (kind, latency) in [(EffectKind::Amplify, 0), (EffectKind::Limiter, 336)] {
        let mut rack = live(&one_slot(settings(kind), true));

        let got = processed(&mut rack, &input);

        let mut want = vec![0.0; latency * 2];
        want.extend_from_slice(&input[..input.len() - latency * 2]);
        assert_eq!(rack.latency(), latency as u64, "{}", kind.name());
        assert_eq!(bits(&got), bits(&want), "{}", kind.name());
    }
}

fn max_step(v: &[f32], frames: std::ops::RangeInclusive<usize>) -> f32 {
    frames.flat_map(|i| [(v[2 * i] - v[2 * i - 2]).abs(), (v[2 * i + 1] - v[2 * i - 1]).abs()]).fold(0.0, f32::max)
}

#[test]
fn toggling_bypass_crossfades_over_10_ms_with_no_step_above_the_larger_of_the_dry_and_wet_steps() {
    let fade = RATE as usize / 100;
    let dry = tone();
    let mut quieter = settings(EffectKind::Amplify);
    quieter.values = vec![-12.0, -12.0, 1.0];
    let rack = one_slot(quieter, false);
    let wet = processed(&mut live(&rack), &dry);
    let (off, on) = (4_812, 12_012);
    let mut toggled = live(&rack);

    let mut got = dry.clone();
    toggled.process(&mut got[..off * 2], 2);
    toggled.update(&bypassed(&rack, true), 1.0);
    toggled.process(&mut got[off * 2..on * 2], 2);
    toggled.update(&bypassed(&rack, false), 1.0);
    toggled.process(&mut got[on * 2..], 2);

    for (at, from, to) in [(off, &wet, &dry), (on, &dry, &wet)] {
        let window = at..=at + fade;
        let bound = max_step(&dry, window.clone()).max(max_step(&wet, window.clone()));
        let step = max_step(&got, window);
        let instant = (to[at * 2] - from[at * 2 - 2]).abs();
        println!("toggle at {at}: max step {step:e}, bound {bound:e}, an instant switch {instant:e}");
        assert!(step <= bound, "toggle at {at}: max step {step} exceeds the larger dry or wet step {bound}");
        assert!(instant > bound, "toggle at {at}: the test signal does not tell a fade from a switch");
    }
    assert_eq!(bits(&got[..off * 2]), bits(&wet[..off * 2]));
    assert_eq!(bits(&got[(off + fade) * 2..on * 2]), bits(&dry[(off + fade) * 2..on * 2]));
    assert_eq!(bits(&got[(on + fade) * 2..]), bits(&wet[(on + fade) * 2..]));
}

struct Switch {
    bypassed: bool,
    flips: Arc<AtomicUsize>,
}

impl RackEffect for Switch {
    fn prepare(&mut self, _rate: u32, _channels: usize, _max_block: usize) {}

    fn latency(&self) -> u64 {
        0
    }

    fn set(&mut self, _settings: &EffectSettings) {}

    fn reset(&mut self) {}

    fn process(&mut self, block: &mut Planar) {
        let gain = if self.bypassed { 1_000.0 } else { 0.5 };
        for c in 0..block.channels() {
            block.channel_mut(c).iter_mut().for_each(|v| *v *= gain);
        }
    }

    fn has_bypass(&self) -> bool {
        true
    }

    fn set_bypass(&mut self, bypassed: bool) {
        if bypassed != self.bypassed {
            self.flips.fetch_add(1, Ordering::Relaxed);
        }
        self.bypassed = bypassed;
    }
}

#[test]
fn an_effect_with_its_own_bypass_switches_it_only_while_the_slot_outputs_fully_dry() {
    let input = interleaved(&signal(0x2545_f491_4f6c_dd1d, FRAMES), &signal(0x9e37_79b9_7f4a_7c15, FRAMES));
    let rack = one_slot(EffectSettings::of(EffectKind::Plugin), false);
    let flips = Arc::new(AtomicUsize::new(0));
    let switch = Switch { bypassed: false, flips: flips.clone() };
    let mut effect: Option<Box<dyn RackEffect>> = Some(Box::new(switch));
    let mut switched = LiveRack::new(&rack, RATE, 2, 2, 512, &mut |_| effect.take());
    let chunk = 3_000;

    let mut got = input.clone();
    for (i, block) in got.chunks_mut(chunk * 2).enumerate() {
        switched.update(&bypassed(&rack, i % 2 == 0), 1.0);
        switched.process(block, 2);
    }

    assert_eq!(flips.load(Ordering::Relaxed), FRAMES / chunk);
    assert!(got.iter().all(|v| v.abs() < 1.0), "the effect's own bypass was heard");
    for (i, (got, input)) in got.chunks(chunk * 2).zip(input.chunks(chunk * 2)).enumerate() {
        let settled = (RATE as usize / 50 + RATE as usize / 100 + 512) * 2;
        let want: Vec<f32> = input[settled..].iter().map(|v| if i % 2 == 0 { *v } else { v * 0.5 }).collect();
        assert_eq!(bits(&got[settled..]), bits(&want), "chunk {i}");
    }
}

fn filter(bundle: &std::path::Path) -> Box<dyn RackEffect> {
    let loaded = crate::Plugin::load(bundle, crate::plugin::test_plugin::CLASS_ID, crate::ProcessMode::Offline, RATE, 2, 512);
    let (processor, _) = loaded.expect("the test plugin loads").split();
    Box::new(Fitted::new(processor, 2, 512))
}

fn plugged(rack: &Rack, effect: Box<dyn RackEffect>) -> LiveRack {
    let mut effect = Some(effect);
    LiveRack::new(rack, RATE, 2, 2, 512, &mut |_| effect.take())
}

fn tone() -> Vec<f32> {
    let tone: Vec<f32> = (0..FRAMES).map(|i| 0.5 * (std::f32::consts::TAU * 1_000.0 * i as f32 / RATE as f32).sin()).collect();
    interleaved(&tone, &tone)
}

#[test]
fn toggling_a_plugin_slot_stays_click_free_where_switching_its_bypass_parameter_clicks() {
    let dir = crate::plugin::tests::Dir::new("rack-click");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (fade, hold) = (RATE as usize / 100, RATE as usize / 50);
    let dry = tone();
    let rack = one_slot(EffectSettings::of(EffectKind::Plugin), false);
    let wet = processed(&mut plugged(&rack, filter(&bundle)), &dry);
    let (off, on) = (4_800, 12_000);
    let mut toggled = plugged(&rack, filter(&bundle));
    let mut direct = filter(&bundle);

    let mut got = dry.clone();
    toggled.process(&mut got[..off * 2], 2);
    toggled.update(&bypassed(&rack, true), 1.0);
    toggled.process(&mut got[off * 2..on * 2], 2);
    toggled.update(&bypassed(&rack, false), 1.0);
    toggled.process(&mut got[on * 2..], 2);
    let mut switched = dry.clone();
    let mut planar = Planar::new(2, 480);
    for (i, block) in switched.chunks_mut(480 * 2).enumerate() {
        direct.set_bypass((off..on).contains(&(i * 480)));
        planar.load(block, 2);
        direct.process(&mut planar);
        planar.store(block, 2);
    }

    for (at, window) in [(off, off..=off + fade + 512), (on, on..=on + hold + fade)] {
        let bound = max_step(&dry, window.clone()).max(max_step(&wet, window.clone()));
        let step = max_step(&got, window.clone());
        let parameter = max_step(&switched, window);
        println!("toggle at {at}: max step {step:e}, bound {bound:e}, the bypass parameter {parameter:e}");
        assert!(step <= bound, "toggle at {at}: max step {step} exceeds the larger dry or wet step {bound}");
        assert!(parameter > bound, "toggle at {at}: switching the bypass parameter stays within {bound}");
    }
    assert_eq!(bits(&got[..off * 2]), bits(&wet[..off * 2]));
    assert_eq!(bits(&got[(off + fade) * 2..on * 2]), bits(&dry[(off + fade) * 2..on * 2]));
    assert_eq!(bits(&got[on * 2..(on + hold) * 2]), bits(&dry[on * 2..(on + hold) * 2]));
    assert_eq!(bits(&got[(on + hold + fade) * 2..]), bits(&wet[(on + hold + fade) * 2..]));
}

#[test]
fn a_state_saved_with_the_plugin_bypassed_plays_wet_once_restored_with_power_on() {
    let dir = crate::plugin::tests::Dir::new("rack-restore");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let dry = tone();
    let on = one_slot(EffectSettings::of(EffectKind::Plugin), false);
    let wet = processed(&mut plugged(&on, filter(&bundle)), &dry);
    let loaded = crate::Plugin::load(&bundle, crate::plugin::test_plugin::CLASS_ID, crate::ProcessMode::Offline, RATE, 2, 512);
    let (processor, mut control) = loaded.expect("the test plugin loads").split();
    let off = one_slot(EffectSettings::of(EffectKind::Plugin), true);
    let mut rack = plugged(&off, Box::new(Fitted::new(processor, 2, 512)));
    let (saved, restored) = (4_800, 12_000);

    let mut got = dry.clone();
    rack.process(&mut got[..saved * 2], 2);
    let state = control.state().expect("the state reads");
    rack.update(&bypassed(&on, false), 1.0);
    rack.process(&mut got[saved * 2..restored * 2], 2);
    control.set_state(&state).expect("the state restores");
    rack.process(&mut got[restored * 2..], 2);

    assert_eq!(state.component.last(), Some(&1), "the saved state holds the plugin's bypass");
    assert_eq!(bits(&got[restored * 2..]), bits(&wet[restored * 2..]));
}

#[test]
fn processing_toggling_retuning_and_resetting_a_rack_does_not_allocate() {
    let mut rack = one_slot(settings(EffectKind::Limiter), false);
    rack.slots.push(Slot {
        id: 2,
        settings: settings(EffectKind::Amplify),
        bypass: true,
        print: None,
        plugin: None,
        imported: None,
        preset: None,
    });
    rack.slots.push(Slot {
        id: 3,
        settings: settings(EffectKind::Multiband),
        bypass: false,
        print: None,
        plugin: None,
        imported: None,
        preset: None,
    });
    rack.slots.push(Slot {
        id: 4,
        settings: settings(EffectKind::Mastering),
        bypass: false,
        print: None,
        plugin: None,
        imported: None,
        preset: None,
    });
    rack.slots.push(Slot {
        id: 5,
        settings: settings(EffectKind::DynamicsProcessing),
        bypass: false,
        print: None,
        plugin: None,
        imported: None,
        preset: None,
    });
    rack.slots.push(Slot { id: 6, settings: dad_dereverb(), bypass: false, print: None, plugin: None, imported: None, preset: None });
    let mut live = live(&rack);
    let (mut off, mut on) = (bypassed(&rack, true), bypassed(&rack, false));
    on[2].settings.values[1] = 300.0;
    on[2].settings.bands_on[1] = false;
    on[2].settings.bands_on[8] = false;
    (off[2].version, on[2].version) = (1, 2);
    (on[3].settings.values[1], on[3].settings.values[12]) = (4.0, 80.0);
    on[3].settings.bands_on[0] = true;
    on[3].settings.choice = 2;
    (off[3].version, on[3].version) = (1, 2);
    (on[4].settings.values[7], on[4].settings.values[11]) = (1_000.0, 1.0);
    (off[4].version, on[4].version) = (1, 2);
    (on[5].settings.values[0], on[5].settings.values[2], on[5].settings.choice) = (100.0, 1.0, 4);
    (off[5].version, on[5].version) = (1, 2);
    let mut block = interleaved(&signal(1, 512), &signal(2, 512));

    let before = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);
    for i in 0..20 {
        live.update(if i % 3 == 0 { &off } else { &on }, 1.0);
        live.process(&mut block, 2);
    }
    live.reset();
    let after = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);

    assert_eq!(after, before);
}

#[test]
fn a_reset_jumps_a_bypass_toggle_to_its_end() {
    let input = interleaved(&signal(0x2545_f491_4f6c_dd1d, FRAMES), &signal(0x9e37_79b9_7f4a_7c15, FRAMES));
    let rack = one_slot(settings(EffectKind::Limiter), false);
    let mut toggled = live(&rack);
    processed(&mut toggled, &input);
    toggled.update(&bypassed(&rack, true), 1.0);

    toggled.reset();
    let got = processed(&mut toggled, &input);

    let mut want = vec![0.0; 336 * 2];
    want.extend_from_slice(&input[..input.len() - 336 * 2]);
    assert_eq!(bits(&got), bits(&want));
}

fn switch_rack(bypass: bool) -> (Rack, LiveRack, Arc<AtomicUsize>) {
    let rack = one_slot(EffectSettings::of(EffectKind::Plugin), bypass);
    let flips = Arc::new(AtomicUsize::new(0));
    let live = plugged(&rack, Box::new(Switch { bypassed: false, flips: flips.clone() }));
    (rack, live, flips)
}

fn noise() -> Vec<f32> {
    interleaved(&signal(0x2545_f491_4f6c_dd1d, FRAMES), &signal(0x9e37_79b9_7f4a_7c15, FRAMES))
}

fn halved(input: &[f32]) -> Vec<f32> {
    input.iter().map(|v| v * 0.5).collect()
}

#[test]
fn power_back_on_mid_fade_never_switches_an_effect_with_its_own_bypass() {
    let fade = RATE as usize / 100;
    let input = noise();
    let (rack, mut live, flips) = switch_rack(false);
    let (off, on) = (1_000, 1_000 + fade / 2);

    let mut got = input.clone();
    live.process(&mut got[..off * 2], 2);
    live.update(&bypassed(&rack, true), 1.0);
    live.process(&mut got[off * 2..on * 2], 2);
    live.update(&bypassed(&rack, false), 1.0);
    live.process(&mut got[on * 2..], 2);

    assert_eq!(flips.load(Ordering::Relaxed), 0);
    assert!(got.iter().all(|v| v.abs() < 1.0), "the effect's own bypass was heard");
    assert_eq!(bits(&got[(off + fade) * 2..]), bits(&halved(&input[(off + fade) * 2..])));
}

#[test]
fn power_off_during_the_hold_keeps_the_slot_dry_and_the_effect_unheard() {
    let input = noise();
    let (rack, mut live, flips) = switch_rack(true);
    let (on, off) = (1_000, 1_400);

    let mut got = input.clone();
    live.process(&mut got[..on * 2], 2);
    live.update(&bypassed(&rack, false), 1.0);
    live.process(&mut got[on * 2..off * 2], 2);
    live.update(&bypassed(&rack, true), 1.0);
    live.process(&mut got[off * 2..], 2);

    assert_eq!(flips.load(Ordering::Relaxed), 3);
    assert_eq!(bits(&got), bits(&input));
}

#[test]
fn rapid_toggles_never_let_an_effect_with_its_own_bypass_be_heard() {
    let (fade, hold) = (RATE as usize / 100, RATE as usize / 50);
    let input = noise();
    let (rack, mut live, flips) = switch_rack(false);

    let mut got = input.clone();
    let (mut at, mut i) = (0, 0);
    while at < FRAMES / 2 {
        let end = (at + (i * 397) % 1_100 + 1).min(FRAMES / 2);
        live.update(&bypassed(&rack, i % 2 == 0), 1.0);
        live.process(&mut got[at * 2..end * 2], 2);
        (at, i) = (end, i + 1);
    }
    live.update(&bypassed(&rack, false), 1.0);
    live.process(&mut got[at * 2..], 2);

    assert!(flips.load(Ordering::Relaxed) > 1);
    assert!(got.iter().all(|v| v.abs() < 1.0), "the effect's own bypass was heard");
    let settled = (at + hold + fade) * 2;
    assert_eq!(bits(&got[settled..]), bits(&halved(&input[settled..])));
}

#[test]
fn a_reset_mid_fade_or_mid_hold_lands_an_effect_with_its_own_bypass_at_its_end() {
    let input = noise();
    for (from, to) in [(false, true), (true, false)] {
        let (rack, mut live, _) = switch_rack(from);
        let (toggle, reset) = (1_000, 1_200);
        let mut got = input.clone();
        live.process(&mut got[..toggle * 2], 2);
        live.update(&bypassed(&rack, to), 1.0);
        live.process(&mut got[toggle * 2..reset * 2], 2);

        live.reset();
        live.process(&mut got[reset * 2..], 2);

        let want = if to { input[reset * 2..].to_vec() } else { halved(&input[reset * 2..]) };
        assert_eq!(bits(&got[reset * 2..]), bits(&want), "power {} mid-change", if to { "off" } else { "on" });
    }
}

fn imported_between(imported: bool) -> Session {
    let mut session = stereo();
    let target = RackTarget::Track(0);
    session.insert_slot(target, 0, settings(EffectKind::Amplify), None).unwrap();
    if imported {
        for bypass in [false, true] {
            let kept = ImportedEffect { name: "DeEsser".into(), preset: String::new(), component: "<component/>".into() };
            let id = session.insert_imported(target, usize::MAX, kept).unwrap();
            session.slot_mut(target, id).unwrap().bypass = bypass;
        }
    }
    session.insert_slot(target, usize::MAX, settings(EffectKind::Eq), None).unwrap();
    session
}

#[test]
fn imported_slots_pass_audio_through_live_and_in_export() {
    let exported = |session: &Session| {
        let mut out = vec![0.0; FRAMES * 2];
        Renderer::new(session, 0, 2).expect("renders").render(&mut out);
        out
    };
    let (with, without) = (imported_between(true), imported_between(false));

    assert_eq!(bits(&exported(&with)), bits(&exported(&without)));
    assert_eq!(bits(&played(with, 0, 480, FRAMES)), bits(&played(without, 0, 480, FRAMES)));
}

fn limited(target: RackTarget) -> Session {
    let mut session = stereo();
    if target == RackTarget::Bus(0) {
        session.buses.push(crate::Bus::new("Bus"));
        session.tracks[0].output = crate::Route::Bus(0);
    }
    session.insert_slot(target, 0, settings(EffectKind::Limiter), None).unwrap();
    session
}

#[test]
fn a_latent_bus_plays_in_step_with_the_same_effect_on_its_track() {
    let (on_track, on_bus) = (limited(RackTarget::Track(0)), limited(RackTarget::Bus(0)));

    assert_eq!(on_bus.warm_up_frames(), on_track.warm_up_frames());
    let error = max_error(&played(on_track, 0, 480, FRAMES), &played(on_bus, 0, 480, FRAMES));
    assert!(error < 1e-6, "{error}");
}

#[test]
fn a_mono_session_plays_its_delay_with_the_left_settings_on_both_channels() {
    let data = AudioData::from_vecs(RATE, vec![signal(0x2545_f491_4f6c_dd1d, FRAMES)]);
    let mono = Session::single(Arc::new(Peaks::build(Arc::new(data))), "mono");
    let mut s = EffectSettings::of(EffectKind::Delay);
    s.values = vec![-120.0, 0.0, 40.0, 80.0, 1.0, 60.0];
    let racked = with_rack(&mono, RackTarget::Track(0), s, None);
    let mut want = vec![0.0; FRAMES];
    Renderer::new(&racked, 0, 1).expect("renders").render(&mut want);

    let got = played(racked, 0, 480, FRAMES);

    let (left, right): (Vec<f32>, Vec<f32>) = got.as_chunks::<2>().0.iter().map(|[l, r]| (*l, *r)).unzip();
    assert_eq!(bits(&left), bits(&right));
    assert!(max_error(&left, &want) <= 1e-6, "{}", max_error(&left, &want));
}

fn doubled() -> Session {
    let mut session = stereo();
    let clips = session.tracks[0].clips.clone();
    session.tracks.push(crate::Track { clips, ..crate::Track::new("b") });
    session
}

#[test]
fn a_racked_compressor_is_delay_compensated_against_a_dry_track() {
    let dry = doubled();
    let mut unity = settings(EffectKind::Compressor);
    unity.values = vec![-24.0, 1.0, 2.0, 80.0, 0.0];
    let racked = with_rack(&dry, RackTarget::Track(0), unity, None);
    let exported = |session: &Session| {
        let mut out = vec![0.0; FRAMES * 2];
        Renderer::new(session, 0, 2).expect("renders").render(&mut out);
        out
    };

    let want = exported(&dry);
    let (live, rendered) = (max_error(&played(racked.clone(), 0, 480, FRAMES), &want), max_error(&exported(&racked), &want));

    assert!(max_error(&want, &vec![0.0; FRAMES * 2]) > 0.5);
    assert!(live <= 1e-5, "played: {live}");
    assert!(rendered <= 1e-5, "rendered: {rendered}");
}

#[test]
fn a_racked_multiband_plays_like_its_offline_render_and_is_delay_compensated_against_a_dry_track() {
    let single = stereo();
    let processed = offline(&single, &settings(EffectKind::Multiband), None);
    let (left, right): (Vec<f32>, Vec<f32>) = processed.as_chunks::<2>().0.iter().map(|[l, r]| (*l, *r)).unzip();
    let mut want = doubled();
    let rendered = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, vec![left, right]))));
    want.tracks[0].clips = Session::single(rendered, "fhd").tracks[0].clips.clone();
    let racked = with_rack(&doubled(), RackTarget::Track(0), settings(EffectKind::Multiband), None);
    let exported = |session: &Session| {
        let mut out = vec![0.0; FRAMES * 2];
        Renderer::new(session, 0, 2).expect("renders").render(&mut out);
        out
    };

    let want = exported(&want);
    let (live, rendered) = (max_error(&played(racked.clone(), 0, 480, FRAMES), &want), max_error(&exported(&racked), &want));

    assert!(max_error(&want, &exported(&doubled())) > 1e-2);
    assert!(live <= 1e-5, "played: {live}");
    assert!(rendered <= 1e-5, "rendered: {rendered}");
}

#[test]
fn a_racked_reverb_rings_past_its_clip_until_the_session_ends() {
    let burst: Vec<f32> = signal(0x2545_f491_4f6c_dd1d, 2_400);
    let data = AudioData::from_vecs(RATE, vec![burst.clone(), burst]);
    let mut session = Session::single(Arc::new(Peaks::build(Arc::new(data))), "burst");
    let silence = AudioData::from_vecs(RATE, vec![vec![0.0; FRAMES]; 2]);
    let mut quiet = crate::Track::new("silence");
    quiet.clips.push(crate::Clip::whole(Arc::new(Peaks::build(Arc::new(silence))), 0));
    session.tracks.push(quiet);
    let racked = with_rack(&session, RackTarget::Track(0), settings(EffectKind::Reverb), None);
    let mut want = vec![0.0; FRAMES * 2];
    Renderer::new(&racked, 0, 2).expect("renders").render(&mut want);

    let got = played(racked, 0, 480, FRAMES);

    let tail = want[(FRAMES - 2_400) * 2..].iter().fold(0.0f32, |a, v| a.max(v.abs()));
    assert!(tail > 1e-3, "the tail stops before the session ends: {tail}");
    assert!(max_error(&got, &want) <= 1e-5, "{}", max_error(&got, &want));
}

fn dad_dereverb() -> EffectSettings {
    let mut s = EffectSettings::of(EffectKind::DeReverb);
    s.values = vec![15.41, 0.0, 0.0];
    s.choice = 1;
    s
}

#[test]
fn a_racked_dereverb_plays_like_its_offline_render_and_is_delay_compensated_against_a_dry_track() {
    let single = stereo();
    let processed = offline(&single, &dad_dereverb(), None);
    let (left, right): (Vec<f32>, Vec<f32>) = processed.as_chunks::<2>().0.iter().map(|[l, r]| (*l, *r)).unzip();
    let mut want = doubled();
    let rendered = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, vec![left, right]))));
    want.tracks[0].clips = Session::single(rendered, "dereverb").tracks[0].clips.clone();
    let racked = with_rack(&doubled(), RackTarget::Track(0), dad_dereverb(), None);
    let exported = |session: &Session| {
        let mut out = vec![0.0; FRAMES * 2];
        Renderer::new(session, 0, 2).expect("renders").render(&mut out);
        out
    };

    let want = exported(&want);
    let (live, rendered) = (max_error(&played(racked.clone(), 0, 480, FRAMES), &want), max_error(&exported(&racked), &want));

    assert!(max_error(&want, &exported(&doubled())) > 1e-2);
    assert!(live <= 1e-5, "played: {live}");
    assert!(rendered <= 1e-5, "rendered: {rendered}");
}

const PREROLL: u64 = 3 * RATE as u64;

#[test]
fn a_session_without_a_dereverb_does_not_pre_roll_even_with_latent_effects() {
    let mut latent = stereo();
    for kind in [EffectKind::Limiter, EffectKind::Multiband, EffectKind::Mastering] {
        latent.insert_slot(RackTarget::Track(0), 0, settings(kind), None).expect("slot");
    }
    latent.insert_slot(RackTarget::Master, 0, settings(EffectKind::Compressor), None).expect("slot");

    assert_eq!(stereo().preroll_frames(), 0);
    assert!(latent.warm_up_frames() > 0);
    assert_eq!(latent.preroll_frames(), 0);
}

#[test]
fn a_track_dereverb_pre_rolls_3_s_also_while_bypassed() {
    let mut session = with_rack(&stereo(), RackTarget::Track(0), dad_dereverb(), None);
    assert_eq!(session.preroll_frames(), PREROLL);

    session.tracks[0].rack.slots[0].bypass = true;
    assert_eq!(session.preroll_frames(), PREROLL);
}

#[test]
fn a_track_and_a_master_dereverb_pre_roll_at_most_5_s() {
    let session = with_rack(&with_rack(&stereo(), RackTarget::Track(0), dad_dereverb(), None), RackTarget::Master, dad_dereverb(), None);

    assert_eq!(session.preroll_frames(), 5 * RATE as u64);
}

fn eight_seconds(offset: u64, target: RackTarget) -> Session {
    let frames = 8 * RATE as usize;
    let data = AudioData::from_vecs(RATE, vec![signal(0x2545_f491_4f6c_dd1d, frames), signal(0x9e37_79b9_7f4a_7c15, frames)]);
    let mut session = Session::single(Arc::new(Peaks::build(Arc::new(data))), "a");
    let clip = &mut session.tracks[0].clips[0];
    (clip.offset, clip.len) = (offset, clip.len - offset);
    with_rack(&session, target, dad_dereverb(), None)
}

fn rendered_after(session: &Session, start: u64, skip: u64) -> Vec<f32> {
    let mut renderer = Renderer::new(session, start, 2).expect("renders");
    renderer.render(&mut vec![0.0; skip as usize * 2]);
    let mut out = vec![0.0; FRAMES * 2];
    renderer.render(&mut out);
    out
}

#[test]
fn a_render_from_mid_session_with_a_dereverb_plays_on_from_3_s_earlier() {
    let at = 5 * RATE as u64;
    for target in [RackTarget::Track(0), RackTarget::Master] {
        let continuous = rendered_after(&eight_seconds(at - PREROLL, target), 0, PREROLL);

        assert_eq!(bits(&rendered_after(&eight_seconds(0, target), at, 0)), bits(&continuous), "{target:?}");
    }
}

#[test]
fn a_render_less_than_3_s_into_a_dereverb_session_plays_on_from_its_start() {
    let at = u64::from(RATE);
    for target in [RackTarget::Track(0), RackTarget::Master] {
        let session = eight_seconds(0, target);

        assert_eq!(bits(&rendered_after(&session, at, 0)), bits(&rendered_after(&session, 0, at)), "{target:?}");
    }
}

fn four_tracks(offset: u64) -> Session {
    let frames = 8 * RATE as usize;
    let mut session = Session { buses: vec![crate::Bus::new("Room")], ..Session::empty(RATE, 2) };
    for (t, seed) in
        [0x2545_f491_4f6c_dd1d_u64, 0x9e37_79b9_7f4a_7c15, 0x3c6e_f372_fe94_f82b, 0xa54f_f53a_5f1d_36f1].into_iter().enumerate()
    {
        let data = AudioData::from_vecs(RATE, vec![signal(seed, frames), signal(seed.rotate_left(17), frames)]);
        let mut clip = crate::Clip::whole(Arc::new(Peaks::build(Arc::new(data))), 0);
        (clip.offset, clip.len) = (offset, clip.len - offset);
        let mut track = crate::Track::new("t");
        track.clips.push(clip);
        session.tracks.push(track);
        if t < 3 {
            session.insert_slot(RackTarget::Track(t), 0, dad_dereverb(), None).expect("slot");
        }
    }
    session.tracks[1].output = crate::Route::Bus(0);
    session.tracks[2].sends.push(crate::BusSend { bus: 0, level: 0.5, pan: 0.0, pre_fader: true });
    session.insert_slot(RackTarget::Bus(0), 0, settings(EffectKind::Limiter), None).expect("slot");
    session.insert_slot(RackTarget::Master, 0, dad_dereverb(), None).expect("slot");
    session
}

#[test]
fn a_render_from_mid_session_with_dereverbs_on_several_tracks_and_the_master_plays_on_from_5_s_earlier() {
    let (at, preroll) = (6 * RATE as u64, 5 * RATE as u64);
    let session = four_tracks(0);

    let continuous = rendered_after(&four_tracks(at - preroll), 0, preroll);

    assert_eq!(session.preroll_frames(), preroll);
    assert_eq!(bits(&rendered_after(&session, at, 0)), bits(&continuous));
}

fn exported(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; FRAMES * 2];
    Renderer::new(session, 0, 2).expect("renders").render(&mut out);
    out
}

#[test]
fn a_rack_output_gain_scales_an_empty_rack_the_same_live_and_rendered() {
    let dry = stereo();
    let want: Vec<f32> = exported(&dry).iter().map(|v| v * db_to_gain(-3.0)).collect();
    for target in [RackTarget::Track(0), RackTarget::Master] {
        let mut racked = dry.clone();
        racked.rack_mut(target).expect("rack").output_db = -3.0;

        let (live, rendered) = (max_error(&played(racked.clone(), 0, 480, FRAMES), &want), max_error(&exported(&racked), &want));

        assert!(live <= 1e-5, "{target:?} played: {live}");
        assert!(rendered <= 1e-5, "{target:?} rendered: {rendered}");
    }
}

#[test]
fn a_live_rack_output_change_ramps_over_one_fade() {
    let mut rack = live(&Rack::default());
    let fade = (RATE / 100) as usize;
    let input = vec![1.0; 4 * fade * 2];
    let mut out = input.clone();
    rack.process(&mut out[..2 * fade], 2);
    assert!(out[..2 * fade].iter().all(|&v| v == 1.0));

    rack.update(&[], db_to_gain(-6.0));
    rack.process(&mut out[2 * fade..], 2);

    let left: Vec<f32> = out[2 * fade..].iter().step_by(2).copied().collect();
    assert!(left.windows(2).all(|w| w[1] <= w[0] && w[0] - w[1] <= 0.5 / fade as f32 + 1e-6), "{:?}", &left[..4]);
    assert!((left[fade - 1] - db_to_gain(-6.0)).abs() <= 1e-6, "{}", left[fade - 1]);
    assert!(left[fade..].iter().all(|&v| v == db_to_gain(-6.0)));
}

#[test]
fn changing_a_rack_output_while_playing_keeps_the_rack_and_reaches_the_new_gain() {
    let dry = stereo();
    let (mut player, mut pull) = Player::manual(RATE, 2);
    player.set_session(Arc::new(dry.clone()));
    player.play(0);
    let block = 480;
    let mut out = vec![0.0; FRAMES * 2];
    let half = FRAMES / 2 / block * block * 2;
    for chunk in out[..half].chunks_mut(block * 2) {
        ready(&pull);
        pull.fill(chunk);
    }
    let mut quieter = dry.clone();
    quieter.tracks[0].rack.output_db = -6.0;
    player.set_session(Arc::new(quieter));
    for chunk in out[half..].chunks_mut(block * 2) {
        ready(&pull);
        pull.fill(chunk);
    }

    let want = exported(&dry);
    let tail = half + 2 * block * 2;
    let scaled: Vec<f32> = want[tail..].iter().map(|v| v * db_to_gain(-6.0)).collect();
    assert!(max_error(&out[..half], &want[..half]) <= 1e-5);
    assert!(max_error(&out[tail..], &scaled) <= 1e-5, "{}", max_error(&out[tail..], &scaled));
}
