use super::*;
use crate::{AudioData, Peaks, Player, Pull, Renderer, Span, render_all};
use std::sync::atomic::AtomicBool;

const RATE: u32 = 48_000;
const FRAMES: usize = 24_000;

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
        EffectKind::Amplify => s.values = vec![-4.5],
        EffectKind::Compressor => s.values = vec![-24.0, 6.0, 2.0, 80.0, 3.0],
        EffectKind::Limiter => s.values = vec![-6.0, 3.0, 7.0, 40.0],
        EffectKind::NoiseReduction => s.values = vec![18.0, 60.0],
        EffectKind::Hum => s.values = vec![8.0, 20.0],
        EffectKind::Eq => {
            s.values = vec![120.0, 4.0, 0.707, 300.0, -3.0, 1.0, 1_200.0, 6.0, 2.0, 5_000.0, 0.0, 1.0, 9_000.0, -5.0, 0.707];
            s.bands_on[1] = false;
        }
        _ => {}
    }
    s
}

fn with_rack(session: &Session, target: RackTarget, slot: EffectSettings, print: Option<Arc<NoisePrint>>) -> Session {
    let mut s = session.clone();
    s.insert_slot(target, 0, slot, print).expect("slot");
    s
}

fn offline(session: &Session, settings: &EffectSettings, print: Option<Arc<NoisePrint>>) -> Vec<f32> {
    let (applied, _) =
        settings.apply(session, Span::between(0, session.frames()), print, &AtomicBool::new(false)).expect("apply");
    let mut out = vec![0.0; FRAMES * 2];
    render_all(&applied, 0, &mut out, 2);
    out
}

fn ready(pull: &Pull) {
    while !pull.ready() {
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
    let slot = |kind, print| Slot { id: 1, settings: EffectSettings::of(kind), bypass: false, print, plugin: None };
    let built = |s: &Slot, rate| build(s, rate, 2, 512).map(|e| e.latency());

    assert_eq!(built(&slot(EffectKind::Reverse, None), RATE), None);
    assert_eq!(built(&slot(EffectKind::NoiseReduction, None), RATE), None);
    assert_eq!(built(&slot(EffectKind::NoiseReduction, Some(print(&session))), 44_100), None);
    assert_eq!(built(&slot(EffectKind::NoiseReduction, Some(print(&session))), RATE), Some(2_048));
    assert_eq!(built(&slot(EffectKind::Limiter, None), RATE), Some(240));
}

#[test]
fn a_limiter_look_ahead_change_moves_its_latency_without_a_rebuild() {
    let mut s = settings(EffectKind::Limiter);
    let mut effect = build(&Slot { id: 1, settings: s.clone(), bypass: false, print: None, plugin: None }, RATE, 2, 512).expect("limiter");

    s.values[2] = 20.0;
    effect.set(&s);

    assert_eq!(effect.latency(), 960);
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
    s.master_rack.slots.push(Slot { id: u64::MAX, settings: settings(EffectKind::Amplify), bypass: false, print: None, plugin: None });

    assert_eq!(s.insert_slot(RackTarget::Track(0), 0, settings(EffectKind::Amplify), None), None);
    assert!(s.tracks[0].rack.slots.is_empty());
}

fn plugin_slot(latency: u64) -> PluginSlot {
    let info = PluginInfo {
        path: "Gone.vst3".into(),
        class_id: "00".into(),
        name: "Gone".into(),
        vendor: String::new(),
        version: String::new(),
    };
    PluginSlot { info, state: PluginState::default(), latency }
}

#[test]
fn a_plugin_slot_lists_with_the_others_and_adds_its_latency_unless_bypassed() {
    let mut session = stereo();
    let amp = session.insert_slot(RackTarget::Track(0), 0, settings(EffectKind::Amplify), None).expect("slot");
    let plugin = session.insert_plugin(RackTarget::Master, 0, plugin_slot(300)).expect("plugin");

    let listed: Vec<(RackTarget, u64)> = session.slots().map(|(t, s)| (t, s.id)).collect();

    assert_eq!(listed, vec![(RackTarget::Track(0), amp), (RackTarget::Master, plugin)]);
    assert_eq!(session.master_rack.slots[0].settings, EffectSettings::of(EffectKind::Plugin));
    assert_eq!(session.warm_up_frames(), 300);
    session.slot_mut(RackTarget::Master, plugin).expect("slot").bypass = true;
    assert_eq!(session.warm_up_frames(), 0);
}

#[test]
fn a_plugin_slot_cannot_be_built_without_a_loaded_instance() {
    let mut session = stereo();
    session.insert_plugin(RackTarget::Master, 0, plugin_slot(0)).expect("plugin");

    assert!(build(&session.master_rack.slots[0], RATE, 2, 512).is_none());
}

#[test]
fn insert_slot_refuses_a_plugin_kind_without_plugin_data() {
    let mut session = stereo();

    let id = session.insert_slot(RackTarget::Master, 0, EffectSettings::of(EffectKind::Plugin), None);

    assert_eq!(id, None);
    assert!(session.master_rack.slots.is_empty());
}
