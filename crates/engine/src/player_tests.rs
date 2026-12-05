use super::*;
use crate::{AudioData, Fade, FadeShape, Peaks, Track, render};

const CHANNELS: usize = 2;
const STEP: usize = 512;

fn source(channels: Vec<Vec<f32>>) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, channels))))
}

fn session() -> Session {
    let tone: Vec<f32> = (0..6_000).map(|i| ((i * 7919) % 2003) as f32 / 2003.0 - 0.5).collect();
    let right: Vec<f32> = tone.iter().map(|v| v * -0.5).collect();
    let mut a = Track::new("a");
    let mut clip = Clip::whole(source(vec![tone.clone(), right]), 100);
    clip.fade_in = Fade { len: 700, shape: FadeShape::SCurve };
    clip.fade_out = Fade { len: 1_300, shape: FadeShape::Logarithmic };
    a.clips.push(clip);
    a.gain = 0.8;
    a.pan = -0.3;
    let mut b = Track::new("b");
    b.clips.push(Clip::whole(source(vec![tone[..2_500].to_vec()]), 3_000));
    b.pan = 0.6;
    let mut muted = Track::new("c");
    muted.clips.push(Clip::whole(source(vec![vec![0.9; 9_000]]), 0));
    muted.mute = true;
    Session { rate: 48_000, channels: 2, tracks: vec![a, b, muted], master: 0.7 }
}

fn await_ready(pull: &Pull) {
    while !pull.ready() {
        std::thread::yield_now();
    }
}

fn offline(session: &Session, at: u64) -> Vec<f32> {
    let mut out = vec![0.0; STEP * CHANNELS];
    render(session, at, &mut out, CHANNELS);
    out
}

fn pulled(pull: &mut Pull) -> Vec<f32> {
    await_ready(pull);
    let mut out = vec![9.0; STEP * CHANNELS];
    pull.fill(&mut out);
    out
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

#[test]
fn playback_equals_the_offline_render_sample_for_sample() {
    let session = Arc::new(session());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play(37);

    let mut at = 37;
    while at < session.frames() + STEP as u64 {
        assert_eq!(bits(&pulled(&mut pull)), bits(&offline(&session, at)), "block at {at}");
        at += STEP as u64;
    }
    assert!(!player.is_playing());
    assert_eq!(player.underruns(), 0);
}

#[test]
fn a_gain_change_applies_to_the_next_block_without_a_refill() {
    let session = Arc::new(session());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play(0);
    pulled(&mut pull);
    let mut louder = Session::clone(&session);
    louder.tracks[0].gain = 0.25;
    louder.tracks[1].mute = true;
    let louder = Arc::new(louder);

    player.set_session(louder.clone());
    let mut out = vec![9.0; STEP * CHANNELS];
    pull.fill(&mut out);

    assert_eq!(bits(&out), bits(&offline(&louder, STEP as u64)));
    assert_eq!(player.generation, 1);
}

#[test]
fn a_clip_change_while_playing_refills_from_the_current_position() {
    let session = Arc::new(session());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play(2_000);
    pulled(&mut pull);
    pulled(&mut pull);
    let mut moved = Session::clone(&session);
    moved.tracks[1].clips[0].at = 2_500;
    let moved = Arc::new(moved);

    player.set_session(moved.clone());

    assert_eq!(player.position(), 3_024);
    assert_eq!(bits(&pulled(&mut pull)), bits(&offline(&moved, 3_024)));
    assert_eq!(player.generation, 2);
}

#[test]
fn the_meter_reports_the_master_peak_since_the_last_read() {
    let mut track = Track::new("a");
    track.clips.push(Clip::whole(source(vec![vec![0.5, -0.75, 0.25], vec![0.1, 0.2, -0.4]]), 0));
    let session = Arc::new(Session { rate: 48_000, channels: 2, tracks: vec![track], master: 0.5 });
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session);
    player.play(0);

    pulled(&mut pull);

    assert_eq!(player.meter(), [0.375, 0.2]);
    assert_eq!(player.meter(), [0.0, 0.0]);
}

#[test]
fn stop_silences_the_output_and_holds_the_position() {
    let session = Arc::new(session());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session);
    player.play(100);
    pulled(&mut pull);

    player.stop();

    assert_eq!(pulled(&mut pull), vec![0.0; STEP * CHANNELS]);
    assert_eq!(player.position(), 100 + STEP as u64);
    assert!(!player.is_playing());
}

fn hand_fed(frames: &[f32]) -> (Callback, rtrb::Producer<f32>) {
    let shared = Arc::new(Shared::default());
    let (mut params_tx, params_rx) = rtrb::RingBuffer::new(4);
    let (mut feeds_tx, feeds) = rtrb::RingBuffer::new(4);
    let (used_params, _used_params_rx) = rtrb::RingBuffer::new(4);
    let (used_feeds, _used_feeds_rx) = rtrb::RingBuffer::new(4);
    let (mut ring, consumer) = rtrb::RingBuffer::new(64);
    ring.push_entire_slice(frames).unwrap();
    let mut track = Track::new("a");
    track.clips.push(Clip::silence(1_000, 0));
    let session = Session { rate: 48_000, channels: 1, tracks: vec![track], master: 1.0 };
    params_tx.push(Box::new(Params::of(&session))).map_err(|_| "params").unwrap();
    let feed = Feed { generation: 1, from: 0, rings: vec![consumer], owed: vec![0] };
    feeds_tx.push(Box::new(feed)).map_err(|_| "feed").unwrap();
    shared.state.store(state(1, true), Ordering::Release);
    (Callback::new(1, shared, params_rx, feeds, (used_params, used_feeds)), ring)
}

#[test]
fn an_underrun_plays_silence_and_keeps_the_track_in_time() {
    let (mut callback, mut ring) = hand_fed(&[1.0, 2.0]);
    let mut out = [9.0f32; 4];

    callback.fill(&mut out);
    assert_eq!(out, [1.0, 2.0, 0.0, 0.0]);
    assert_eq!(callback.shared.underruns.load(Ordering::Relaxed), 1);

    ring.push_entire_slice(&[3.0, 4.0, 5.0, 6.0, 7.0, 8.0]).unwrap();
    callback.fill(&mut out);
    assert_eq!(out, [5.0, 6.0, 7.0, 8.0]);
    assert_eq!(callback.shared.underruns.load(Ordering::Relaxed), 1);
}
