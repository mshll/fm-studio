use super::*;
use crate::{AudioData, Clip, Fade, FadeShape, Peaks, Track};
use std::f32::consts::FRAC_1_SQRT_2;
use std::sync::Arc;

fn source(samples: Vec<f32>) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![samples]))))
}

#[test]
fn a_mono_clip_plays_on_both_channels_at_its_position() {
    let mut track = Track::new("a");
    track.clips.push(Clip::whole(source(vec![1.0, 2.0, 3.0]), 2));
    let session = Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 1) };
    let mut out = vec![9.0; 12];

    render(&session, 0, &mut out, 2);

    assert_eq!(out, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 0.0, 0.0]);
}

#[test]
fn tracks_sum_with_gain_and_mute_silences() {
    let mut a = Track::new("a");
    a.clips.push(Clip::whole(source(vec![1.0; 4]), 0));
    a.gain = 0.5;
    let mut b = Track::new("b");
    b.clips.push(Clip::whole(source(vec![0.25; 4]), 0));
    let mut c = Track::new("c");
    c.clips.push(Clip::whole(source(vec![7.0; 4]), 0));
    c.mute = true;
    let session = Session { tracks: vec![a, b, c], master: 1.0, ..Session::empty(48_000, 1) };
    let mut out = vec![0.0; 4];

    render(&session, 1, &mut out, 1);

    assert_eq!(out, vec![0.75, 0.75, 0.75, 0.0]);
}

#[test]
fn a_trimmed_clip_reads_from_its_offset() {
    let mut track = Track::new("a");
    track.clips.push(Clip { source: Some(source(vec![1.0, 2.0, 3.0, 4.0, 5.0])), offset: 2, len: 2, ..Clip::silence(0, 0) });
    let session = Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 1) };
    let mut out = vec![0.0; 3];

    render(&session, 0, &mut out, 1);

    assert_eq!(out, vec![3.0, 4.0, 0.0]);
}

fn multi(channels: Vec<Vec<f32>>) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, channels))))
}

fn one_clip(source: Arc<Peaks>, channels: usize) -> Session {
    let mut track = Track::new("a");
    track.clips.push(Clip::whole(source, 0));
    Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, channels) }
}

#[test]
fn render_all_duplicates_mono_into_every_output_channel() {
    let session = one_clip(source(vec![1.0, 2.0]), 1);
    let mut out = vec![0.0; 6];

    render_all(&session, 0, &mut out, 3);

    assert_eq!(out, vec![1.0, 1.0, 1.0, 2.0, 2.0, 2.0]);
}

#[test]
fn render_all_takes_the_left_channel_of_stereo_into_mono() {
    let session = one_clip(multi(vec![vec![1.0, 2.0], vec![-1.0, -2.0]]), 2);
    let mut out = vec![0.0; 2];

    render_all(&session, 0, &mut out, 1);

    assert_eq!(out, vec![1.0, 2.0]);
}

#[test]
fn render_all_maps_six_channels_one_to_one() {
    let channels: Vec<Vec<f32>> = (0..6).map(|c| vec![c as f32, 10.0 + c as f32]).collect();
    let session = one_clip(multi(channels), 6);
    let mut out = vec![0.0; 12];

    render_all(&session, 0, &mut out, 6);

    assert_eq!(out, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0]);
}

#[test]
fn render_all_applies_gain_and_skips_muted_tracks_and_silence() {
    let mut a = Track::new("a");
    a.clips.push(Clip::silence(1, 0));
    a.clips.push(Clip::whole(source(vec![1.0; 2]), 1));
    a.gain = 0.5;
    let mut b = Track::new("b");
    b.clips.push(Clip::whole(source(vec![7.0; 3]), 0));
    b.mute = true;
    let session = Session { tracks: vec![a, b], master: 1.0, ..Session::empty(48_000, 1) };
    let mut out = vec![9.0; 8];

    render_all(&session, 0, &mut out, 2);

    assert_eq!(out, vec![0.0, 0.0, 0.5, 0.5, 0.5, 0.5, 0.0, 0.0]);
}

fn stereo_session(tracks: Vec<Track>) -> Session {
    Session { tracks, master: 1.0, ..Session::empty(48_000, 2) }
}

fn multitrack(tracks: Vec<Track>) -> Session {
    Session { tracks, master: 1.0, ..Session::multitrack(48_000, 2) }
}

fn panned(pan: f32) -> Session {
    let mut track = Track::new("a");
    track.clips.push(Clip::whole(source(vec![1.0]), 0));
    track.gain = 0.5;
    track.pan = pan;
    stereo_session(vec![track])
}

fn rendered(session: &Session, frames: usize, channels: usize) -> Vec<f32> {
    let mut out = vec![9.0; frames * channels];
    render(session, 0, &mut out, channels);
    out
}

#[test]
fn pan_follows_the_balance_law() {
    assert_eq!(rendered(&panned(-1.0), 1, 2), vec![0.5, 0.0]);
    assert_eq!(rendered(&panned(0.0), 1, 2), vec![0.5, 0.5]);
    assert_eq!(rendered(&panned(0.5), 1, 2), vec![0.25, 0.5]);
    assert_eq!(rendered(&panned(1.0), 1, 2), vec![0.0, 0.5]);
}

#[test]
fn a_mono_session_ignores_pan() {
    let mut session = panned(-1.0);
    session.channels = 1;

    assert_eq!(rendered(&session, 1, 2), vec![0.5, 0.5]);
}

fn flat(value: f32) -> Track {
    let mut track = Track::new("t");
    track.clips.push(Clip::whole(source(vec![value; 2]), 0));
    track
}

#[test]
fn solo_silences_every_track_that_is_not_soloed() {
    let mut b = flat(0.25);
    b.solo = true;
    let mut c = flat(0.125);
    c.solo = true;
    let session = stereo_session(vec![flat(1.0), b, c]);

    assert_eq!(rendered(&session, 1, 2), vec![0.375, 0.375]);
}

#[test]
fn mute_wins_over_solo() {
    let mut a = flat(1.0);
    a.solo = true;
    a.mute = true;
    let session = stereo_session(vec![a, flat(0.25)]);

    assert_eq!(rendered(&session, 1, 2), vec![0.0, 0.0]);
    assert!(!session.audible(0));
    assert!(!session.audible(1));
}

#[test]
fn master_scales_the_sum_of_tracks() {
    let mut session = stereo_session(vec![flat(1.0), flat(0.5)]);
    session.master = 0.5;

    assert_eq!(rendered(&session, 2, 2), vec![0.75; 4]);
}

fn faded(len: usize, fade_in: Fade, fade_out: Fade) -> Vec<f32> {
    let mut clip = Clip::whole(source(vec![1.0; len]), 0);
    clip.fade_in = fade_in;
    clip.fade_out = fade_out;
    let mut track = Track::new("a");
    track.clips.push(clip);
    let mut out = vec![9.0; len];
    render(&Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 1) }, 0, &mut out, 1);
    out
}

fn fade(len: u64, shape: FadeShape) -> Fade {
    Fade { len, shape, skip: 0 }
}

fn assert_close(got: Vec<f32>, want: &[f32]) {
    assert_eq!(got.len(), want.len());
    assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{got:?} != {want:?}");
}

#[test]
fn a_linear_fade_in_covers_the_first_frames() {
    assert_eq!(faded(6, fade(5, FadeShape::Linear), Fade::NONE), vec![0.0, 0.25, 0.5, 0.75, 1.0, 1.0]);
}

#[test]
fn a_linear_fade_out_covers_the_last_frames() {
    assert_eq!(faded(6, Fade::NONE, fade(5, FadeShape::Linear)), vec![1.0, 1.0, 0.75, 0.5, 0.25, 0.0]);
}

#[test]
fn logarithmic_and_s_curve_fades_follow_their_formulas() {
    assert_close(faded(3, fade(3, FadeShape::Logarithmic), Fade::NONE), &[0.0, 0.740_363, 1.0]);
    assert_close(faded(3, Fade::NONE, fade(3, FadeShape::Logarithmic)), &[1.0, 0.740_363, 0.0]);
    assert_close(faded(3, fade(3, FadeShape::SCurve), Fade::NONE), &[0.0, 0.5, 1.0]);
    assert_close(faded(3, Fade::NONE, fade(3, FadeShape::SCurve)), &[1.0, 0.5, 0.0]);
}

#[test]
fn overlapping_fades_multiply_and_keep_their_full_curve() {
    assert_close(faded(3, fade(3, FadeShape::Linear), fade(30, FadeShape::Linear)), &[0.0, 0.5 / 29.0, 0.0]);
}

#[test]
fn skipped_fade_frames_lie_outside_the_clip() {
    let fade_in = Fade { len: 5, shape: FadeShape::Linear, skip: 2 };
    let fade_out = Fade { len: 5, shape: FadeShape::Linear, skip: 3 };
    assert_eq!(faded(4, fade_in, Fade::NONE), vec![0.5, 0.75, 1.0, 1.0]);
    assert_eq!(faded(4, Fade::NONE, fade_out), vec![1.0, 1.0, 1.0, 0.75]);
}

#[test]
fn clip_gain_scales_the_clip_with_its_fade() {
    let mut track = Track::new("a");
    let mut clip = Clip::whole(source(vec![1.0; 4]), 0);
    clip.gain = 0.5;
    clip.fade_in = fade(2, FadeShape::Linear);
    track.clips.push(clip);
    let mut out = vec![9.0; 4];

    render(&Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 1) }, 0, &mut out, 1);

    assert_close(out, &[0.0, 0.5, 0.5, 0.5]);
}

#[test]
fn a_split_keeps_clip_gain() {
    let mut track = Track::new("a");
    track.clips.push(Clip { gain: 0.25, ..Clip::whole(source(vec![1.0; 4]), 0) });
    let mut session = Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 1) };
    session.place(0, Clip::silence(1, 1));
    let mut out = vec![9.0; 4];

    render(&session, 0, &mut out, 1);

    assert_eq!(out, vec![0.25, 0.0, 0.25, 0.25]);
}

#[test]
fn a_volume_envelope_ramps_linearly_per_sample_in_source_positions() {
    let mut clip = Clip { offset: 10, len: 8, ..Clip::whole(source(vec![1.0; 20]), 2) };
    clip.volume.insert(12, 0.0);
    clip.volume.insert(16, 2.0);
    let mut track = Track::new("a");
    track.clips.push(clip);
    let mut out = vec![9.0; 10];

    render(&Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 1) }, 0, &mut out, 1);

    assert_eq!(out, vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.5, 2.0, 2.0]);
}

#[test]
fn a_pan_envelope_moves_a_clip_between_channels() {
    let mut clip = Clip::whole(source(vec![1.0; 5]), 0);
    clip.pan.insert(0, -1.0);
    clip.pan.insert(4, 1.0);
    let mut track = Track::new("a");
    track.clips.push(clip);
    let mut out = vec![9.0; 10];

    render(&stereo_session(vec![track]), 0, &mut out, 2);

    assert_eq!(out, vec![1.0, 0.0, 1.0, 0.5, 1.0, 1.0, 0.5, 1.0, 0.0, 1.0]);
}

#[test]
fn a_mono_session_ignores_a_pan_envelope() {
    let mut clip = Clip::whole(source(vec![1.0; 2]), 0);
    clip.pan.insert(0, -1.0);
    let mut track = Track::new("a");
    track.clips.push(clip);
    let mut out = vec![9.0; 4];

    render(&Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 1) }, 0, &mut out, 2);

    assert_eq!(out, vec![1.0; 4]);
}

#[test]
fn a_volume_envelope_is_clamped_to_its_maximum_gain() {
    let mut clip = Clip::whole(source(vec![1.0; 2]), 0);
    clip.volume.insert(0, 100.0);
    let mut track = Track::new("a");
    track.clips.push(clip);
    let mut out = vec![9.0; 2];

    render(&Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 1) }, 0, &mut out, 1);

    assert_eq!(out, vec![max_envelope_gain(); 2]);
}

#[test]
fn a_renderer_without_racks_matches_render_all_in_consecutive_blocks() {
    let mut a = Track::new("a");
    let mut clip = Clip::whole(source((0..30_000).map(|i| (i as f32 * 0.01).sin()).collect()), 7);
    clip.volume.insert(100, 0.2);
    clip.volume.insert(20_000, 1.3);
    clip.pan.insert(5_000, -0.4);
    a.clips.push(clip);
    a.pan = 0.3;
    let mut b = Track::new("b");
    b.clips.push(Clip::whole(source(vec![0.25; 9_000]), 3_000));
    b.mute = true;
    let session = Session { tracks: vec![a, b], master: 0.8, ..Session::empty(48_000, 2) };
    let mut want = vec![0.0; 30_000 * 2];
    render_all(&session, 11, &mut want, 2);

    let mut got = vec![0.0; 30_000 * 2];
    let mut renderer = Renderer::new(&session, 11, 2).expect("renders");
    for chunk in got.chunks_mut(997 * 2) {
        renderer.render(chunk);
    }

    assert_eq!(got, want);
}

#[test]
fn a_bypassed_plugin_is_not_loaded_and_renders_as_a_delay_of_its_stored_latency() {
    let tone: Vec<f32> = (0..2_000).map(|i| ((i * 7919) % 2003) as f32 / 2003.0 - 0.5).collect();
    let dry = one_clip(multi(vec![tone.clone(), tone]), 2);
    let info = crate::PluginInfo {
        path: "Gone.vst3".into(),
        class_id: "00".into(),
        name: "Gone".into(),
        vendor: String::new(),
        version: String::new(),
    };
    let mut session = dry.clone();
    let plugin = crate::PluginSlot { info, state: crate::PluginState::default(), latency: 300 };
    let id = session.insert_plugin(crate::RackTarget::Track(0), 0, plugin).expect("slot");
    session.slot_mut(crate::RackTarget::Track(0), id).expect("slot").bypass = true;
    let mut impulse = vec![0.0; 1_000 * 2];
    impulse[..2].fill(1.0);

    let mut racks = offline_racks(&session, 2).expect("a bypassed plugin is not loaded");
    racks.tracks[0].process(&mut impulse, 2);

    assert_eq!(racks.tracks[0].latency(), 300);
    assert_eq!(impulse.iter().position(|v| *v != 0.0), Some(600));
    assert_eq!(impulse.iter().filter(|v| **v != 0.0).count(), 2);
    let mut rendered = vec![0.0; 2_000 * 2];
    Renderer::new(&session, 0, 2).expect("renders").render(&mut rendered);
    let mut plain = vec![0.0; 2_000 * 2];
    render_all(&dry, 0, &mut plain, 2);
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&rendered), bits(&plain));
}

#[test]
fn an_exported_plugin_slot_that_is_on_plays_wet_when_its_stored_state_has_its_bypass_on() {
    let dir = crate::plugin::tests::Dir::new("mix-bypassed-state");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let tone: Vec<f32> = (0..2_000).map(|i| ((i * 7919) % 2003) as f32 / 2003.0 - 0.5).collect();
    let dry = one_clip(multi(vec![tone.clone(), tone]), 2);
    let plugged = |component: Vec<u8>| {
        let info = crate::PluginInfo {
            path: bundle.clone(),
            class_id: crate::plugin::test_plugin::CLASS_ID.into(),
            name: "FM Studio Test Filter".into(),
            vendor: String::new(),
            version: String::new(),
        };
        let state = crate::PluginState { component, controller: Vec::new() };
        let mut session = dry.clone();
        session.insert_plugin(crate::RackTarget::Track(0), 0, crate::PluginSlot { info, state, latency: 0 }).expect("slot");
        let mut out = vec![0.0; 2_000 * 2];
        Renderer::new(&session, 0, 2).expect("renders").render(&mut out);
        out
    };
    let amount = 0.25f64.to_le_bytes();

    let stored_off = [amount.as_slice(), &[0; 4]].concat();
    let stored_on = [amount.as_slice(), &[0; 4], &[1]].concat();

    let mut plain = vec![0.0; 2_000 * 2];
    render_all(&dry, 0, &mut plain, 2);
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    let wet = plugged(stored_off);
    assert_ne!(bits(&wet), bits(&plain));
    assert_eq!(bits(&plugged(stored_on)), bits(&wet));
}

fn routed(track: Track, bus: crate::Bus) -> Session {
    Session { buses: vec![bus], ..multitrack(vec![track]) }
}

fn mixed(session: &Session, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; frames * 2];
    Renderer::new(session, 0, 2).unwrap().render(&mut out);
    out
}

fn send(level: f32, pre_fader: bool) -> crate::BusSend {
    crate::BusSend { bus: 0, level, pan: 0.0, pre_fader }
}

#[test]
fn a_track_routed_to_a_bus_takes_the_bus_fader_and_pan() {
    let mut track = flat(0.5);
    track.output = crate::Route::Bus(0);
    let mut bus = crate::Bus::new("Bus");
    bus.gain = 0.5;
    bus.pan = 1.0;

    let out = mixed(&routed(track, bus), 2);
    assert!(close(&out, &[0.0, 0.25, 0.0, 0.25]), "{out:?}");
}

#[test]
fn a_muted_bus_silences_what_it_receives() {
    let mut track = flat(0.5);
    track.output = crate::Route::Bus(0);
    let mut bus = crate::Bus::new("Bus");
    bus.mute = true;

    assert_eq!(mixed(&routed(track, bus), 2), vec![0.0; 4]);
}

fn close(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
}

#[test]
fn under_the_constant_power_law_a_post_fader_send_follows_the_track_fader_but_not_its_pan() {
    let mut track = flat(0.5);
    track.gain = 0.5;
    track.pan = -1.0;
    track.sends.push(send(0.5, false));
    let send = 0.125 * FRAC_1_SQRT_2;

    let out = mixed(&routed(track, crate::Bus::new("Bus")), 1);
    assert!(close(&out, &[0.25 + send, send]), "{out:?}");
}

#[test]
fn under_the_constant_power_law_a_muted_track_keeps_feeding_its_pre_fader_send() {
    let mut track = flat(0.5);
    track.mute = true;
    track.sends.push(send(1.0, true));

    let out = mixed(&routed(track, crate::Bus::new("Bus")), 2);
    assert!(close(&out, &[FRAC_1_SQRT_2; 4]), "{out:?}");
}

#[test]
fn under_the_constant_power_law_a_muted_track_feeds_no_post_fader_send() {
    let mut track = flat(0.5);
    track.mute = true;
    track.sends.push(send(1.0, false));

    assert_eq!(mixed(&routed(track, crate::Bus::new("Bus")), 2), vec![0.0; 4]);
}

#[test]
fn under_the_constant_power_law_a_track_silenced_by_another_solo_keeps_only_its_pre_fader_send() {
    let mut music = flat(0.5);
    music.sends.push(send(1.0, true));
    music.sends.push(crate::BusSend { bus: 1, ..send(1.0, false) });
    let mut voice = flat(0.0);
    voice.solo = true;
    let mut session = routed(music, crate::Bus::new("Pre"));
    session.buses.push(crate::Bus::new("Post"));
    session.tracks.push(voice);

    let out = mixed(&session, 1);
    assert!(close(&out, &[FRAC_1_SQRT_2; 2]), "{out:?}");
}

#[test]
fn soloing_a_track_keeps_the_bus_it_sends_to() {
    let mut voice = flat(0.5);
    voice.solo = true;
    voice.gain = 0.0;
    voice.sends.push(send(1.0, true));
    let mut session = routed(voice, crate::Bus::new("Bus"));
    session.tracks.push(flat(0.25));

    let out = mixed(&session, 1);
    assert!(close(&out, &[FRAC_1_SQRT_2; 2]), "{out:?}");
}

#[test]
fn a_bus_rack_processes_the_bus_sum() {
    let mut track = flat(0.25);
    track.output = crate::Route::Bus(0);
    let mut session = routed(track, crate::Bus::new("Bus"));
    let mut amplify = crate::EffectSettings::of(crate::EffectKind::Amplify);
    amplify.values[..2].fill(crate::gain_to_db(2.0));
    session.insert_slot(crate::RackTarget::Bus(0), 0, amplify, None).unwrap();

    let out = mixed(&session, 2);

    assert!(out.iter().all(|v| (v - 0.5 * FRAC_1_SQRT_2).abs() < 1e-5), "{out:?}");
}

fn impulse_track() -> Track {
    let mut samples = vec![0.0; 2_000];
    samples[100] = 0.1;
    let mut track = Track::new("t");
    track.clips.push(Clip::whole(source(samples), 0));
    track
}

fn peak_at(out: &[f32]) -> usize {
    out.chunks(2).enumerate().max_by(|a, b| a.1[0].abs().total_cmp(&b.1[0].abs())).unwrap().0
}

#[test]
fn a_bus_rack_with_latency_stays_aligned_like_a_track_rack() {
    let limiter = crate::EffectSettings::of(crate::EffectKind::Limiter);
    let mut on_track = multitrack(vec![impulse_track()]);
    on_track.insert_slot(crate::RackTarget::Track(0), 0, limiter.clone(), None).unwrap();
    let mut track = impulse_track();
    track.output = crate::Route::Bus(0);
    let mut on_bus = routed(track, crate::Bus::new("Bus"));
    on_bus.insert_slot(crate::RackTarget::Bus(0), 0, limiter, None).unwrap();

    let (a, b) = (peak_at(&mixed(&on_track, 2_000)), peak_at(&mixed(&on_bus, 2_000)));

    assert_eq!(a, b, "impulse at frame {a} with the limiter on the track, {b} with it on the bus");
}

#[test]
fn a_send_through_a_latent_bus_lines_up_with_the_dry_track() {
    let mut track = impulse_track();
    track.sends.push(send(1.0, true));
    let mut session = routed(track, crate::Bus::new("Bus"));
    session.insert_slot(crate::RackTarget::Bus(0), 0, crate::EffectSettings::of(crate::EffectKind::Limiter), None).unwrap();

    let out = mixed(&session, 2_000);
    let hot: Vec<usize> = out.chunks(2).enumerate().filter(|(_, f)| f[0].abs() > 0.01).map(|(i, _)| i).collect();

    assert_eq!(hot, vec![100], "dry and wet copies at frames {hot:?}");
}

#[test]
fn a_bus_plays_on_a_six_channel_device_like_the_player_builds_it() {
    let mut track = flat(0.5);
    track.output = crate::Route::Bus(0);
    let session = routed(track, crate::Bus::new("Bus"));
    let (device, block) = (6, 64);
    let racks = crate::rack::Racks::new(&session, device.min(2), device, block, &mut |_| None);
    let mut mixer = Mixer::new(racks, device, device.min(2), block);
    let mut out = vec![0.0; block * device];

    mixer.render(
        1,
        &mut |_, layer| {
            layer.fill(0.5);
            true
        },
        &routing(&session),
        1.0,
        &mut out,
    );

    assert!(close(&out[..2], &[0.5 * FRAC_1_SQRT_2; 2]), "{:?}", &out[..2]);
}

#[test]
fn export_keeps_the_last_frame_of_a_bus_routed_clip() {
    let mut samples = vec![0.0; 2_000];
    samples[1_999] = 0.1;
    let mut track = Track::new("t");
    track.clips.push(Clip::whole(source(samples), 0));
    track.output = crate::Route::Bus(0);
    let mut session = routed(track, crate::Bus::new("Bus"));
    session.insert_slot(crate::RackTarget::Bus(0), 0, crate::EffectSettings::of(crate::EffectKind::Limiter), None).unwrap();

    let out = mixed(&session, 2_000);

    assert!(out.iter().any(|v| v.abs() > 0.01), "the last frame never reached the output");
}

fn assert_db(out: &[f32], want: [f32; 2]) {
    let got = [crate::gain_to_db(out[0]), crate::gain_to_db(out[1])];
    let near = |g: f32, w: f32| (g == w) || (g - w).abs() < 0.01;
    assert!(near(got[0], want[0]) && near(got[1], want[1]), "got {got:?} dB, want {want:?} dB");
}

#[test]
fn the_constant_power_law_matches_audition_track_pans() {
    for (pan, want) in [(0.0, [-3.01, -3.01]), (-0.5, [-0.97, -6.99]), (-1.0, [0.0, f32::NEG_INFINITY])] {
        let mut track = flat(1.0);
        track.pan = pan;

        assert_db(&mixed(&multitrack(vec![track]), 1), want);
    }
}

#[test]
fn under_the_constant_power_law_a_pre_fader_send_plays_6_db_above_a_post_fader_send() {
    for (pre_fader, pan, want) in
        [(true, 0.0, [3.01, 3.01]), (true, -1.0, [6.02, f32::NEG_INFINITY]), (false, -1.0, [0.0, f32::NEG_INFINITY])]
    {
        let mut track = flat(1.0);
        track.output = crate::Route::Bus(1);
        track.sends.push(crate::BusSend { pan, ..send(1.0, pre_fader) });
        let mut session = routed(track, crate::Bus::new("Send"));
        session.buses.push(crate::Bus { mute: true, ..crate::Bus::new("Silent") });

        assert_db(&mixed(&session, 1), want);
    }
}

#[test]
fn under_the_constant_power_law_a_hard_panned_bus_gains_3_db() {
    let mut track = flat(1.0);
    track.output = crate::Route::Bus(0);
    let mut bus = crate::Bus::new("Bus");
    bus.pan = -1.0;

    assert_db(&mixed(&routed(track, bus), 1), [0.0, f32::NEG_INFINITY]);
}

fn limiter(lookahead_ms: f32) -> crate::EffectSettings {
    let mut settings = crate::EffectSettings::of(crate::EffectKind::Limiter);
    settings.values[2] = lookahead_ms;
    settings
}

fn impulse_at(frame: usize) -> Track {
    let mut samples = vec![0.0; 4_000];
    samples[frame] = 0.1;
    let mut track = Track::new("t");
    track.clips.push(Clip::whole(source(samples), 0));
    track
}

fn hot_frames(out: &[f32]) -> Vec<usize> {
    out.chunks(2).enumerate().filter(|(_, f)| f[0].abs() > 0.01).map(|(i, _)| i).collect()
}

fn latent_routing() -> Session {
    use crate::RackTarget::{Bus, Master, Track as On};
    let mut voice = impulse_at(100);
    voice.sends.push(send(1.0, true));
    let mut music = impulse_at(300);
    music.sends.push(crate::BusSend { bus: 1, level: 1.0, pan: 0.0, pre_fader: false });
    let mut session = Session { buses: vec![crate::Bus::new("Reverb"), crate::Bus::new("Dry")], ..multitrack(vec![voice, music]) };
    session.insert_slot(On(0), 0, limiter(1.0), None).unwrap();
    session.insert_slot(On(1), 0, limiter(8.0), None).unwrap();
    session.insert_slot(Bus(0), 0, limiter(3.0), None).unwrap();
    session.insert_slot(Master, 0, limiter(4.0), None).unwrap();
    session
}

#[test]
fn impulses_through_tracks_sends_buses_and_master_with_different_latencies_arrive_on_their_own_frame() {
    let session = latent_routing();

    let hot = hot_frames(&mixed(&session, 4_000));

    assert_eq!(hot, vec![100, 300], "copies at frames {hot:?}");
}

struct Witness(Arc<std::sync::Mutex<std::collections::HashSet<std::thread::ThreadId>>>);

impl RackEffect for Witness {
    fn prepare(&mut self, _rate: u32, _channels: usize, _max_block: usize) {}

    fn latency(&self) -> u64 {
        0
    }

    fn set(&mut self, _settings: &EffectSettings) {}

    fn reset(&mut self) {}

    fn process(&mut self, _block: &mut Planar) {
        self.0.lock().expect("witness").insert(std::thread::current().id());
    }
}

fn warming_threads(preroll: usize) -> std::collections::HashSet<std::thread::ThreadId> {
    let threads = Arc::new(std::sync::Mutex::new(std::collections::HashSet::new()));
    let mut session = stereo_session((0..4).map(|_| flat(0.5)).collect());
    let info = crate::PluginInfo {
        path: "Witness.vst3".into(),
        class_id: "00".into(),
        name: "Witness".into(),
        vendor: String::new(),
        version: String::new(),
    };
    for t in 0..4 {
        let plugin = crate::PluginSlot { info: info.clone(), state: crate::PluginState::default(), latency: 0 };
        session.insert_plugin(crate::RackTarget::Track(t), 0, plugin).expect("slot");
    }
    session.insert_slot(crate::RackTarget::Master, 0, crate::EffectSettings::of(crate::EffectKind::DeReverb), None).expect("slot");
    let racks = Racks::new(&session, 2, 2, 512, &mut |_| Some(Box::new(Witness(threads.clone()))));
    let mut mixer = Mixer::new(racks, 2, 2, 512);

    let mut pulls: Vec<_> = (0..4)
        .map(|_| {
            |layer: &mut [f32]| {
                layer.fill(0.5);
                true
            }
        })
        .collect();
    mixer.warm_up(&mut pulls, &routing(&session), preroll);

    let seen = threads.lock().expect("witness");
    seen.clone()
}

#[test]
fn a_pre_roll_warms_the_track_racks_of_a_multi_track_session_on_several_threads() {
    assert!(warming_threads(4_800).len() >= 2);
    assert_eq!(warming_threads(0), std::collections::HashSet::from([std::thread::current().id()]));
}
