use super::*;
use crate::{
    AudioData, Clip, EffectKind, EffectSettings, NoisePrint, Peaks, PluginInfo, PluginSlot, PluginState, RackTarget, Renderer, Session,
    Slot, Span, Track,
};
use std::path::PathBuf;
use std::sync::Arc;

const RATE: u32 = 48_000;
const FRAMES: usize = 24_000;

fn signal(frames: usize, step: f32) -> Vec<f32> {
    (0..frames).map(|i| 0.6 * (i as f32 * step).sin() + 0.3 * (i as f32 * step * 0.21).sin()).collect()
}

fn source() -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, vec![signal(FRAMES, 0.031), signal(FRAMES, 0.017)]))))
}

fn two_tracks() -> Session {
    let peaks = source();
    let mut session = Session::empty(RATE, 2);
    for name in ["Voice", "Copy"] {
        let mut track = Track::new(name);
        track.clips.push(Clip::whole(peaks.clone(), 0));
        session.tracks.push(track);
    }
    session
}

fn tuned(kind: EffectKind, values: &[(usize, f32)]) -> EffectSettings {
    let mut s = EffectSettings::of(kind);
    for &(i, v) in values {
        s.values[i] = v;
    }
    s
}

fn noise_print(session: &Session) -> Arc<NoisePrint> {
    Arc::new(NoisePrint::capture(session, Span::between(3_000, 6_000)).expect("print"))
}

fn five_effects(session: &mut Session) {
    let voice = RackTarget::Track(0);
    let print = noise_print(session);
    session.insert_slot(voice, 9, tuned(EffectKind::Amplify, &[(0, 9.0)]), None);
    session.insert_slot(voice, 9, EffectSettings::of(EffectKind::Eq), None);
    session.insert_slot(voice, 9, EffectSettings::of(EffectKind::NoiseReduction), Some(print));
    session.insert_slot(voice, 9, tuned(EffectKind::Compressor, &[(0, -30.0)]), None);
    session.insert_slot(voice, 9, tuned(EffectKind::Limiter, &[(0, -6.0)]), None);
    let bypassed = session.rack(voice).map(|r| r.slots[1].id).unwrap_or_default();
    if let Some(slot) = session.slot_mut(voice, bypassed) {
        slot.bypass = true;
    }
}

fn solo(session: &Session, track: usize) -> Vec<f32> {
    let mut only = session.clone();
    for (i, t) in only.tracks.iter_mut().enumerate() {
        t.mute = i != track;
    }
    let mut out = vec![0.0; FRAMES * 2];
    Renderer::new(&only, 0, 2).expect("renders").render(&mut out);
    out
}

fn without_ids(rack: &Rack) -> Vec<Slot> {
    rack.slots.iter().map(|s| Slot { id: 0, ..s.clone() }).collect()
}

fn plugin() -> PluginSlot {
    let info = PluginInfo {
        path: PathBuf::from("C:/Gone/Missing Verb.vst3"),
        class_id: "ABCDEF0123456789ABCDEF0123456789".into(),
        name: "Missing Verb".into(),
        vendor: "Nobody".into(),
        version: "2.1".into(),
    };
    PluginSlot { info, state: PluginState { component: vec![0, 1, 2, 250, 251], controller: vec![7; 40] }, latency: 64 }
}

#[test]
fn a_rack_applied_from_a_preset_renders_sample_for_sample_like_the_source() {
    let mut session = two_tracks();
    session.insert_slot(RackTarget::Track(1), 0, tuned(EffectKind::Amplify, &[(0, -20.0)]), None);
    five_effects(&mut session);
    let source = session.rack(RackTarget::Track(0)).cloned().unwrap_or_default();

    let preset = read_rack_preset(&write_rack_preset(&source).expect("writes")).expect("reads");
    assert!(session.replace_rack(RackTarget::Track(1), preset));

    let (voice, copy) = (solo(&session, 0), solo(&session, 1));
    assert!(voice.iter().any(|v| v.abs() > 0.01));
    assert_eq!(voice, copy);
}

#[test]
fn the_file_keeps_order_power_values_print_and_plugin_state() {
    let mut session = two_tracks();
    five_effects(&mut session);
    session.insert_plugin(RackTarget::Track(0), 2, plugin());
    let source = session.rack(RackTarget::Track(0)).cloned().unwrap_or_default();

    let back = read_rack_preset(&write_rack_preset(&source).expect("writes")).expect("reads");

    assert_eq!(back, source);
}

#[test]
fn applied_slots_get_fresh_ids_in_the_stored_order() {
    let mut session = two_tracks();
    five_effects(&mut session);
    let source = session.rack(RackTarget::Track(0)).cloned().unwrap_or_default();
    session.insert_slot(RackTarget::Master, 0, EffectSettings::of(EffectKind::Invert), None);

    assert!(session.replace_rack(RackTarget::Master, source.clone()));

    let master = session.master_rack.clone();
    assert_eq!(without_ids(&master), without_ids(&source));
    let mut ids: Vec<u64> = session.slots().map(|(_, s)| s.id).collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count);
    assert!(master.slots.iter().all(|s| source.slots.iter().all(|o| o.id != s.id)));
}

#[test]
fn replaced_ids_are_never_given_again_even_when_the_counter_lags() {
    let mut session = two_tracks();
    five_effects(&mut session);
    let source = session.rack(RackTarget::Track(0)).cloned().unwrap_or_default();
    let old: Vec<u64> = source.slots.iter().map(|s| s.id).collect();
    session.last_slot_id = 0;

    assert!(session.replace_rack(RackTarget::Track(0), source));

    let new: Vec<u64> = session.tracks[0].rack.slots.iter().map(|s| s.id).collect();
    assert_eq!(new.len(), old.len());
    assert!(new.iter().all(|id| !old.contains(id)));
}

#[test]
fn a_rack_with_no_ids_left_is_refused_whole() {
    let mut session = two_tracks();
    five_effects(&mut session);
    let source = session.rack(RackTarget::Track(0)).cloned().unwrap_or_default();
    session.last_slot_id = crate::session_file::MAX_ID - 2;
    let before = session.tracks[0].rack.clone();

    assert!(!session.replace_rack(RackTarget::Track(0), source));
    assert_eq!(session.tracks[0].rack, before);
}

#[test]
fn a_missing_plugin_comes_back_as_its_plugin_slot() {
    let mut session = two_tracks();
    session.insert_plugin(RackTarget::Track(0), 0, plugin());
    let source = session.rack(RackTarget::Track(0)).cloned().unwrap_or_default();
    let preset = read_rack_preset(&write_rack_preset(&source).expect("writes")).expect("reads");

    assert!(session.replace_rack(RackTarget::Track(1), preset));

    let slot = session.rack(RackTarget::Track(1)).map(|r| r.slots[0].clone()).expect("slot");
    assert_eq!(slot.settings.kind, EffectKind::Plugin);
    assert_eq!(slot.plugin.as_deref(), Some(&plugin()));
}

#[test]
fn a_missing_rack_target_changes_nothing() {
    let mut session = two_tracks();

    assert!(!session.replace_rack(RackTarget::Track(5), Rack::default()));
    assert!(!session.replace_rack(RackTarget::Bus(0), Rack::default()));
}

#[test]
fn a_damaged_or_foreign_file_is_refused() {
    let mut session = two_tracks();
    session.insert_plugin(RackTarget::Track(0), 0, plugin());
    let written = write_rack_preset(&session.tracks[0].rack).expect("writes");
    let text = String::from_utf8(written).expect("utf-8");
    let damaged = text.replace("AAEC+vs=", "!!");
    let foreign = text.replace("fm-studio-rack-preset", "fm-studio-session");
    assert_ne!(damaged, text);

    for bytes in [damaged.as_bytes(), foreign.as_bytes(), b"not json"] {
        let error = read_rack_preset(bytes).expect_err("refused");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}

#[test]
fn the_file_keeps_the_rack_output_gain() {
    let mut session = two_tracks();
    five_effects(&mut session);
    let mut source = session.rack(RackTarget::Track(0)).cloned().unwrap_or_default();
    source.output_db = -3.0;

    let back = read_rack_preset(&write_rack_preset(&source).expect("writes")).expect("reads");

    assert_eq!(back.output_db, -3.0);
}

#[test]
fn a_rack_output_gain_out_of_range_is_refused() {
    let source = Rack { output_db: -3.0, ..Rack::default() };
    let text = String::from_utf8(write_rack_preset(&source).expect("writes")).expect("utf-8");

    let damaged = text.replace("-3.0", "900.0");

    assert!(damaged.contains("900.0"));
    assert!(read_rack_preset(damaged.as_bytes()).is_err());
}
