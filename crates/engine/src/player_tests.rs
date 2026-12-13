use super::*;
use crate::{AudioData, Fade, FadeShape, Peaks, Track, render};
use std::fs;
use std::path::Path;
use std::sync::Weak;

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
    clip.fade_in = Fade { len: 700, shape: FadeShape::SCurve, skip: 0 };
    clip.fade_out = Fade { len: 1_300, shape: FadeShape::Logarithmic, skip: 0 };
    a.clips.push(clip);
    a.gain = 0.8;
    a.pan = -0.3;
    let mut b = Track::new("b");
    b.clips.push(Clip::whole(source(vec![tone[..2_500].to_vec()]), 3_000));
    b.pan = 0.6;
    let mut muted = Track::new("c");
    muted.clips.push(Clip::whole(source(vec![vec![0.9; 9_000]]), 0));
    muted.mute = true;
    Session { tracks: vec![a, b, muted], master: 0.7, ..Session::empty(48_000, 2) }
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

fn layered() -> Session {
    let tone = |n: usize, k: usize| (0..n).map(|i| ((i * k) % 1_999) as f32 / 1_999.0 - 0.5).collect::<Vec<f32>>();
    let mut s = Session::empty(48_000, 2);
    let a = s.add_track("a");
    s.add_clip(a, Clip::whole(source(vec![tone(3_000, 7_919), tone(3_000, 104_729)]), 100));
    let mut crossing = Clip::whole(source(vec![tone(3_000, 3_571)]), 2_000);
    crossing.fade_in.shape = FadeShape::SCurve;
    crossing.fade_out = Fade { len: 900, shape: FadeShape::Logarithmic, skip: 0 };
    s.add_clip(a, crossing);
    s.add_clip(a, Clip::whole(source(vec![tone(100, 211)]), 2_600));
    let b = s.add_track("b");
    s.add_clip(b, Clip::whole(source(vec![tone(4_000, 997)]), 0));
    let mut covering = Clip::whole(source(vec![tone(1_000, 6_007)]), 1_500);
    covering.set_crossfade(false);
    s.add_clip(b, covering);
    s.tracks[b].pan = 0.4;
    s
}

#[test]
fn layered_clips_play_exactly_like_their_offline_render_and_export() {
    let session = Arc::new(layered());
    assert_eq!(session.tracks[0].crossfades().len(), 1);
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play(37);

    let mut at = 37;
    let mut played = Vec::new();
    while at < session.frames() + STEP as u64 {
        let block = pulled(&mut pull);
        assert_eq!(bits(&block), bits(&offline(&session, at)), "block at {at}");
        played.extend(block);
        at += STEP as u64;
    }
    let mut exported = vec![0.0; played.len()];
    crate::Renderer::new(&session, 37, CHANNELS).expect("renders").render(&mut exported);
    assert_eq!(bits(&exported), bits(&played));

    let span = Span { start: 1_950, end: 2_750 };
    player.play_span(2_500, span, true);
    assert_eq!(bits(&pulled(&mut pull)), bits(&spanned(&session, span, 2_500, true)));
    assert_eq!(bits(&pulled(&mut pull)), bits(&spanned(&session, span, 2_212, true)));
    assert_eq!(player.underruns(), 0);
}

fn spanned(session: &Session, span: Span, mut at: u64, looping: bool) -> Vec<f32> {
    let mut out = vec![0.0; STEP * CHANNELS];
    let mut done = 0;
    while done < STEP {
        let n = usize::try_from(span.end - at).unwrap().min(STEP - done);
        render(session, at, &mut out[done * CHANNELS..(done + n) * CHANNELS], CHANNELS);
        done += n;
        if !looping {
            break;
        }
        at = span.start;
    }
    out
}

const SPAN: Span = Span { start: 1_000, end: 1_700 };

#[test]
fn a_span_plays_up_to_its_end_then_silence_and_stops() {
    let session = Arc::new(session());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play_span(1_100, SPAN, false);

    assert_eq!(bits(&pulled(&mut pull)), bits(&offline(&session, 1_100)));
    assert_eq!(bits(&pulled(&mut pull)), bits(&spanned(&session, SPAN, 1_612, false)));
    assert!(!player.is_playing());
    assert_eq!(player.position(), 1_700);
    assert_eq!(pulled(&mut pull), vec![0.0; STEP * CHANNELS]);
}

#[test]
fn a_span_plays_its_look_ahead_like_the_export_of_the_span() {
    use crate::{EffectKind, EffectSettings, RackTarget, Renderer};
    let wave: Vec<f32> = (0..9_600).map(|i| if (4_150..4_160).contains(&i) { 0.95 } else { 0.1 * (i as f32 * 0.05).sin() }).collect();
    let mut track = Track::new("a");
    track.clips.push(Clip::whole(source(vec![wave.clone(), wave]), 0));
    let mut session = Session { tracks: vec![track], ..Session::empty(48_000, 2) };
    let mut limiter = EffectSettings::of(EffectKind::Limiter);
    limiter.values = vec![-6.0, 3.0, 7.0, 40.0];
    session.insert_slot(RackTarget::Master, 0, limiter, None).expect("limiter");
    let session = Arc::new(session);
    let span = Span { start: 0, end: 4_000 };
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play_span(0, span, false);
    let mut played = Vec::new();
    while played.len() < 4_000 * CHANNELS {
        played.extend(pulled(&mut pull));
    }
    played.truncate(4_000 * CHANNELS);
    let mut exported = vec![0.0; 4_000 * CHANNELS];
    Renderer::new(&session, 0, CHANNELS).expect("renders").render(&mut exported);

    let worst = played.iter().zip(&exported).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-5, "playback and export differ by {worst} before the span end");
}

#[test]
fn a_span_that_runs_past_the_session_end_stops_at_the_session_end() {
    let session = Arc::new(session());
    let frames = session.frames();
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play_span(frames - 100, Span { start: 0, end: frames + 5_000 }, false);

    assert_eq!(bits(&pulled(&mut pull)), bits(&offline(&session, frames - 100)));
    assert!(!player.is_playing());
}

#[test]
fn a_span_into_silence_plays_on_past_the_session_end_and_stops_at_the_span_end() {
    let session = Arc::new(session());
    let frames = session.frames();
    let span = Span { start: frames - 100, end: frames + 700 };
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play_span_into_silence(span.start, span, false);

    assert_eq!(bits(&pulled(&mut pull)), bits(&offline(&session, span.start)));
    assert_eq!((player.is_playing(), player.position()), (true, frames + 412));
    assert_eq!(pulled(&mut pull), vec![0.0; STEP * CHANNELS]);
    assert_eq!((player.is_playing(), player.position()), (false, span.end));
}

#[test]
fn a_looping_span_into_silence_wraps_at_the_span_end() {
    let session = Arc::new(session());
    let frames = session.frames();
    let span = Span { start: frames + 1_000, end: frames + 1_300 };
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session);
    player.play_span_into_silence(span.start, span, true);

    assert_eq!(pulled(&mut pull), vec![0.0; STEP * CHANNELS]);
    assert_eq!((player.is_playing(), player.position()), (true, span.start + 212));
}

#[test]
fn a_looping_span_wraps_sample_contiguously_and_the_position_wraps_too() {
    let session = Arc::new(session());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play_span(1_000, SPAN, true);

    assert_eq!(bits(&pulled(&mut pull)), bits(&offline(&session, 1_000)));
    assert_eq!(bits(&pulled(&mut pull)), bits(&spanned(&session, SPAN, 1_512, true)));
    assert_eq!(player.position(), 1_324);
    assert_eq!(bits(&pulled(&mut pull)), bits(&spanned(&session, SPAN, 1_324, true)));
    assert_eq!(player.position(), 1_136);
    assert!(player.is_playing());
    assert_eq!(player.underruns(), 0);
}

#[test]
fn a_span_shorter_than_a_block_wraps_several_times_within_the_block() {
    let session = Arc::new(session());
    let short = Span { start: 1_000, end: 1_200 };
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play_span(1_150, short, true);

    assert_eq!(bits(&pulled(&mut pull)), bits(&spanned(&session, short, 1_150, true)));
    assert_eq!(player.position(), 1_062);
}

#[test]
fn the_span_and_loop_survive_a_clip_edit_while_playing() {
    let session = Arc::new(session());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play_span(1_000, SPAN, true);
    pulled(&mut pull);
    let mut moved = Session::clone(&session);
    moved.tracks[1].clips[0].at = 1_200;
    let moved = Arc::new(moved);

    player.set_session(moved.clone());

    assert_eq!(player.generation, 2);
    assert_eq!(bits(&pulled(&mut pull)), bits(&spanned(&moved, SPAN, 1_512, true)));
    assert_eq!(player.position(), 1_324);
    assert!(player.is_playing());
}

#[test]
fn a_loop_past_the_session_end_wraps_at_the_session_end() {
    let session = Arc::new(session());
    let frames = session.frames();
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play_span(frames - 200, Span { start: 1_000, end: frames + 5_000 }, true);

    assert_eq!(bits(&pulled(&mut pull)), bits(&spanned(&session, Span { start: 1_000, end: frames }, frames - 200, true)));
    assert_eq!(player.position(), 1_312);
    assert!(player.is_playing());
}

#[test]
fn turning_the_loop_on_after_a_plain_play_wraps_at_the_session_end() {
    let session = Arc::new(session());
    let frames = session.frames();
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play(frames - 200);
    player.set_looping(true);

    assert_eq!(bits(&pulled(&mut pull)), bits(&spanned(&session, Span { start: 0, end: frames }, frames - 200, true)));
    assert_eq!(player.position(), 312);
    assert!(player.is_playing());
}

#[test]
fn turning_the_loop_off_while_playing_stops_at_the_span_end() {
    let session = Arc::new(session());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play_span(1_000, SPAN, true);
    pulled(&mut pull);
    pulled(&mut pull);

    player.set_looping(false);

    assert_eq!(bits(&pulled(&mut pull)), bits(&spanned(&session, SPAN, 1_324, false)));
    assert!(!player.is_playing());
    assert_eq!(player.position(), 1_700);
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
fn restacking_or_turning_off_a_crossfade_while_playing_refills() {
    let session = Arc::new(layered());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play(1_900);
    pulled(&mut pull);
    let mut sent_back = Session::clone(&session);
    sent_back.restack(0, 2, false);
    let mut hard = Session::clone(&sent_back);
    hard.tracks[0].clips[1].set_crossfade(false);

    for (next, at) in [(sent_back, 2_412), (hard, 2_924)] {
        let next = Arc::new(next);
        player.set_session(next.clone());
        assert_eq!(bits(&pulled(&mut pull)), bits(&offline(&next, at)), "at {at}");
    }
}

#[test]
fn the_meter_reports_the_master_peak_since_the_last_read() {
    let mut track = Track::new("a");
    track.clips.push(Clip::whole(source(vec![vec![0.5, -0.75, 0.25], vec![0.1, 0.2, -0.4]]), 0));
    let session = Arc::new(Session { tracks: vec![track], master: 0.5, ..Session::empty(48_000, 2) });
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

fn hand_fed(frames: &[f32], rack: crate::Rack) -> (Callback, rtrb::Producer<f32>) {
    let shared = Arc::new(Shared::default());
    let (mut params_tx, params_rx) = rtrb::RingBuffer::new(4);
    let (mut feeds_tx, feeds) = rtrb::RingBuffer::new(4);
    let (used_params, _used_params_rx) = rtrb::RingBuffer::new(4);
    let (used_feeds, _used_feeds_rx) = rtrb::RingBuffer::new(4);
    let (mut ring, consumer) = rtrb::RingBuffer::new(frames.len().max(64));
    ring.push_entire_slice(frames).unwrap();
    let mut track = Track::new("a");
    track.clips.push(Clip::silence(1_000, 0));
    track.rack = rack;
    let session = Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 1) };
    params_tx.push(Box::new(Params::of(&session, 1))).map_err(|_| "params").unwrap();
    let racks = Racks::new(&session, 1, 1, MAX_BLOCK, &mut |_| None);
    let feed = Feed { generation: 1, rings: vec![consumer], owed: vec![0], bounds: Bounds::WHOLE, racks: Some(racks) };
    feeds_tx.push(Box::new(feed)).map_err(|_| "feed").unwrap();
    shared.state.store(state(0, 1, true), Ordering::Release);
    (Callback::new((48_000, 1), shared, params_rx, feeds, (used_params, used_feeds)), ring)
}

#[test]
fn an_underrun_plays_silence_and_keeps_the_track_in_time() {
    let (mut callback, mut ring) = hand_fed(&[1.0, 2.0], crate::Rack::default());
    let mut out = [9.0f32; 4];

    callback.fill(&mut out);
    assert_eq!(out, [1.0, 2.0, 0.0, 0.0]);
    assert_eq!(callback.shared.underruns.load(Ordering::Relaxed), 1);

    ring.push_entire_slice(&[3.0, 4.0, 5.0, 6.0, 7.0, 8.0]).unwrap();
    callback.fill(&mut out);
    assert_eq!(out, [5.0, 6.0, 7.0, 8.0]);
    assert_eq!(callback.shared.underruns.load(Ordering::Relaxed), 1);
}

#[test]
fn the_callback_plays_a_latent_feed_without_pulling_a_pre_roll() {
    let limiter = Slot { id: 1, settings: limiter(-1.0, 0.0), bypass: false, print: None, plugin: None, imported: None, preset: None };
    let (mut callback, _ring) = hand_fed(&[0.25; 4_096], crate::Rack { slots: vec![limiter], ..crate::Rack::default() });
    let mut out = [9.0f32; 512];

    callback.fill(&mut out);

    assert!(callback.mixer.racks.tracks[0].latency() > 0);
    assert_eq!(callback.feed.as_ref().expect("feed").rings[0].slots(), 4_096 - 512);
    assert_eq!(callback.shared.underruns.load(Ordering::Relaxed), 0);
}

#[test]
fn parameters_for_the_next_feed_wait_for_that_feed() {
    let session = Arc::new(session());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play(0);
    pulled(&mut pull);
    let mut unmuted = Session::clone(&session);
    unmuted.tracks[2].mute = false;

    player.params.push(Box::new(Params::of(&unmuted, player.generation + 1))).map_err(|_| "params").unwrap();
    let mut out = vec![9.0; STEP * CHANNELS];
    pull.fill(&mut out);

    assert_eq!(bits(&out), bits(&offline(&session, STEP as u64)));
}

#[test]
fn a_render_that_raced_a_seek_does_not_move_the_position_back() {
    let session = Arc::new(session());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session);
    player.play(0);
    pulled(&mut pull);
    let stale = pull.callback.shared.state.load(Ordering::Acquire);

    player.play(5_000);
    pull.callback.render_at(stale, STEP * CHANNELS);

    assert_eq!(player.position(), 5_000);
    assert!(player.is_playing());
}

fn await_released(session: &Weak<Session>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while session.strong_count() > 0 {
        assert!(Instant::now() < deadline, "the stopped session is still held");
        std::thread::yield_now();
    }
}

#[test]
fn stop_releases_the_last_played_session() {
    let session = Arc::new(session());
    let held = Arc::downgrade(&session);
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session);
    player.play(0);
    pulled(&mut pull);

    player.stop();
    player.set_session(Arc::new(Session::empty(48_000, 2)));

    await_released(&held);
}

fn streamer(channels: usize) -> (Streamer, rtrb::Consumer<Box<Feed>>) {
    let (feeds, feeds_rx) = rtrb::RingBuffer::new(4);
    let (_used_params_tx, used_params) = rtrb::RingBuffer::new(4);
    let (_used_feeds_tx, used_feeds) = rtrb::RingBuffer::new(4);
    let (_jobs_tx, jobs) = mpsc::channel();
    let shared = Arc::new(Shared::default());
    (Streamer { jobs, feeds, used_params, used_feeds, shared, channels }, feeds_rx)
}

fn primed_frames(streamer: &mut Streamer, feeds: &mut rtrb::Consumer<Box<Feed>>, session: Session, from: u64, preroll: u64) -> usize {
    let job = Job {
        generation: 1,
        session: Arc::new(session),
        from,
        bounds: Bounds::WHOLE,
        latency: 0,
        preroll,
        plugins: Vec::new(),
        slots: Vec::new(),
    };
    let mut buf = vec![0.0; BLOCK * streamer.channels];
    let _source = streamer.start(job, &mut buf);
    let feed = feeds.pop().map_err(|_| "feed").unwrap();
    feed.rings.iter().map(rtrb::Consumer::slots).min().unwrap() / streamer.channels
}

#[test]
fn a_new_feed_holds_at_least_8192_frames_per_track() {
    let (mut streamer, mut feeds) = streamer(CHANNELS);

    assert_eq!(primed_frames(&mut streamer, &mut feeds, session(), 0, 0), 8_192);
}

#[test]
fn a_device_asking_for_more_than_8192_frames_gets_them_primed() {
    let (mut streamer, mut feeds) = streamer(CHANNELS);
    streamer.shared.demand.store(20_000, Ordering::Relaxed);

    assert!(primed_frames(&mut streamer, &mut feeds, session(), 0, 0) >= 20_000);
}

#[test]
fn a_stream_error_is_counted_for_the_streamer_to_report() {
    let shared = Shared::default();

    stream_failed(&shared);

    assert_eq!(shared.stream_errors.load(Ordering::Relaxed), 1);
}

#[test]
fn a_stopped_player_is_ready_even_with_a_drained_ring() {
    let (mut callback, _ring) = hand_fed(&[1.0, 2.0], crate::Rack::default());
    callback.fill(&mut [0.0f32; 4]);
    callback.shared.state.fetch_and(!1, Ordering::AcqRel);

    assert!(Pull { callback }.ready());
}

#[test]
fn output_latency_is_unknown_until_a_device_callback_reports_it() {
    let (player, _pull) = Player::manual(48_000, CHANNELS);
    assert_eq!(player.output_latency(), None);

    player.shared.latency.note(cpal::StreamInstant::from_millis(32), cpal::StreamInstant::from_millis(12));
    assert_eq!(player.output_latency(), Some(Duration::from_millis(20)));
}

fn amplified(session: &Session, db: f32) -> Session {
    let mut s = session.clone();
    let mut amplify = crate::EffectSettings::of(crate::EffectKind::Amplify);
    amplify.values[..2].fill(db);
    match s.tracks[0].rack.slots.first_mut() {
        Some(slot) => slot.settings = amplify,
        None => {
            s.insert_slot(crate::RackTarget::Track(0), 0, amplify, None).expect("slot");
        }
    }
    s
}

#[test]
fn a_rack_setting_change_retunes_the_next_block_without_a_rebuild() {
    let session = amplified(&session(), 0.0);
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.play(0);
    pulled(&mut pull);
    let built = pull.callback.mixer.racks.tracks.as_ptr();
    let quieter = Arc::new(amplified(&session, -12.0));

    player.set_session(quieter.clone());
    let mut out = vec![9.0; STEP * CHANNELS];
    pull.fill(&mut out);

    let mut want = vec![0.0; STEP * CHANNELS];
    let mut renderer = crate::Renderer::new(&quieter, STEP as u64, CHANNELS).expect("renders");
    renderer.render(&mut want);
    assert_eq!(bits(&out), bits(&want));
    assert_eq!(pull.callback.mixer.racks.tracks.as_ptr(), built);
    assert_eq!(player.generation, 1);
}

#[test]
fn callback_stats_count_every_fill_and_take_resets_them() {
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session()));
    player.play(0);
    for _ in 0..3 {
        pulled(&mut pull);
    }

    let stats = player.take_callback_stats();

    assert_eq!(stats.callbacks, 3);
    assert!(stats.max >= stats.mean && stats.mean > Duration::ZERO);
    assert_eq!(player.callback_stats(), CallbackStats::default());
}

fn limited(session: &Session, bypass: bool) -> Session {
    let mut s = session.clone();
    let mut limiter = crate::EffectSettings::of(crate::EffectKind::Limiter);
    limiter.values = vec![-12.0, 6.0, 5.0, 50.0];
    s.insert_slot(crate::RackTarget::Track(0), 0, limiter, None).expect("slot");
    s.tracks[0].rack.slots[0].bypass = bypass;
    s
}

#[test]
fn a_rack_structure_or_latency_change_while_playing_refills_aligned() {
    let session = session();
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.play(0);
    pulled(&mut pull);

    let mut longer = limited(&session, false);
    longer.tracks[0].rack.slots[0].settings.values[2] = 15.0;
    for (generation, next) in [(2, limited(&session, false)), (3, longer), (4, session.clone())] {
        let next = Arc::new(next);
        player.set_session(next.clone());
        let at = player.position();
        let mut want = vec![0.0; STEP * CHANNELS];
        crate::Renderer::new(&next, at, CHANNELS).expect("renders").render(&mut want);

        assert_eq!(bits(&pulled(&mut pull)), bits(&want), "generation {generation}");
        assert_eq!(player.generation, generation);
    }
    assert_eq!(player.underruns(), 0);
}

fn rendered_at(session: &Session, at: u64) -> Vec<f32> {
    let mut out = vec![0.0; STEP * CHANNELS];
    crate::Renderer::new(session, at, CHANNELS).expect("renders").render(&mut out);
    out
}

fn ids(session: &Session, target: crate::RackTarget) -> Vec<u64> {
    session.rack(target).expect("rack").slots.iter().map(|s| s.id).collect()
}

fn live_ids(pull: &Pull, target: crate::RackTarget) -> Vec<u64> {
    let racks = &pull.callback.mixer.racks;
    match target {
        crate::RackTarget::Track(t) => racks.tracks[t].slot_ids(),
        crate::RackTarget::Bus(b) => racks.buses[b].rack.slot_ids(),
        crate::RackTarget::Master => racks.master.slot_ids(),
    }
}

fn limiter(ceiling_db: f32, input_db: f32) -> crate::EffectSettings {
    let mut limiter = crate::EffectSettings::of(crate::EffectKind::Limiter);
    limiter.values = vec![ceiling_db, input_db, 5.0, 50.0];
    limiter
}

fn reordered_while_playing(target: crate::RackTarget, second: crate::EffectSettings) {
    let mut session = session();
    let first = session.insert_slot(target, 0, limiter(-12.0, 6.0), None).expect("slot");
    session.insert_slot(target, 1, second, None).expect("slot");
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.play(1_000);
    pulled(&mut pull);
    let mut reordered = session.clone();
    reordered.move_slot(target, first, 1);
    let reordered = Arc::new(reordered);

    player.set_session(reordered.clone());
    let at = player.position();
    let want = rendered_at(&reordered, at);

    assert_eq!(bits(&pulled(&mut pull)), bits(&want), "{target:?}");
    assert_ne!(bits(&want), bits(&rendered_at(&session, at)), "{target:?}");
    assert_eq!(live_ids(&pull, target), ids(&reordered, target));
    assert_eq!(player.generation, 2, "{target:?}");
    assert_eq!(player.underruns(), 0, "{target:?}");
}

#[test]
fn reordering_rack_slots_while_playing_refills_with_the_new_order() {
    let mut amplify = crate::EffectSettings::of(crate::EffectKind::Amplify);
    amplify.values[..2].fill(12.0);
    for target in [crate::RackTarget::Track(0), crate::RackTarget::Master] {
        reordered_while_playing(target, amplify.clone());
    }
}

#[test]
fn reordering_two_slots_of_one_kind_and_latency_while_playing_refills_with_the_new_order() {
    reordered_while_playing(crate::RackTarget::Track(0), limiter(-1.0, 12.0));
}

#[test]
fn a_feed_is_primed_with_the_rack_warm_up_on_top() {
    let (mut streamer, mut feeds) = streamer(CHANNELS);
    let job = Job {
        generation: 1,
        session: Arc::new(session()),
        from: 0,
        bounds: Bounds::WHOLE,
        latency: 3_000,
        preroll: 0,
        plugins: Vec::new(),
        slots: Vec::new(),
    };
    let mut buf = vec![0.0; BLOCK * CHANNELS];
    let _source = streamer.start(job, &mut buf);
    let feed = feeds.pop().map_err(|_| "feed").unwrap();

    assert!(feed.rings.iter().map(rtrb::Consumer::slots).min().unwrap() / CHANNELS >= 8_192 + 3_000);
}

fn looped_tone(clips: &[(u64, u64, u64)]) -> Session {
    let tone: Vec<f32> = (0..6_000).map(|i| ((i * 7919) % 2003) as f32 / 2003.0 - 0.5).collect();
    let src = source(vec![tone.clone(), tone]);
    let mut track = Track::new("a");
    for &(offset, len, at) in clips {
        track.clips.push(Clip { offset, len, at, ..Clip::whole(src.clone(), 0) });
    }
    limited(&Session { tracks: vec![track], ..Session::empty(48_000, 2) }, false)
}

#[test]
fn a_loop_wrap_keeps_the_rack_running_as_if_the_span_were_played_back_to_back() {
    let session = Arc::new(looped_tone(&[(0, 6_000, 0)]));
    let len = SPAN.len();
    let unrolled = looped_tone(&(0..4).map(|k| (SPAN.start, len, k * len)).collect::<Vec<_>>());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session);
    player.play_span(SPAN.start, SPAN, true);

    let mut want = vec![0.0; 4 * STEP * CHANNELS];
    crate::Renderer::new(&unrolled, 0, CHANNELS).expect("renders").render(&mut want);
    for (i, want) in want.chunks(STEP * CHANNELS).enumerate() {
        assert_eq!(bits(&pulled(&mut pull)), bits(want), "block {i}");
    }
    assert_eq!(player.generation, 1);
    assert_eq!(player.underruns(), 0);
}

#[test]
fn toggling_a_slot_bypass_while_playing_neither_rebuilds_nor_refills() {
    let dry = session();
    let on = limited(&dry, false);
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(on.clone()));
    player.play(0);
    pulled(&mut pull);
    let built = pull.callback.mixer.racks.tracks.as_ptr();

    player.set_session(Arc::new(limited(&dry, true)));
    pulled(&mut pull);
    let at = player.position();
    let off = pulled(&mut pull);
    player.set_session(Arc::new(on));
    pulled(&mut pull);

    assert_eq!(bits(&off), bits(&offline(&dry, at)));
    assert_eq!(pull.callback.mixer.racks.tracks.as_ptr(), built);
    assert_eq!(player.generation, 1);
}

#[test]
fn a_full_parameter_ring_keeps_the_old_session_playing_until_the_next_update() {
    let session = Arc::new(session());
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.play(0);
    pulled(&mut pull);
    while player.params.push(Box::new(Params::of(&session, player.generation))).is_ok() {}
    let mut edited = limited(&session, false);
    edited.tracks[0].gain = 0.25;
    edited.tracks[1].clips[0].at = 200;
    let edited = Arc::new(edited);

    player.set_session(edited.clone());

    assert_eq!(bits(&pulled(&mut pull)), bits(&offline(&session, STEP as u64)));
    assert_eq!(player.generation, 1);

    player.set_session(edited.clone());
    let at = player.position();
    let mut want = vec![0.0; STEP * CHANNELS];
    crate::Renderer::new(&edited, at, CHANNELS).expect("renders").render(&mut want);

    assert_eq!(bits(&pulled(&mut pull)), bits(&want));
    assert_eq!(player.generation, 2);
}

struct Dir(tempfile::TempDir);

impl Dir {
    fn new(name: &str) -> Dir {
        Dir(tempfile::Builder::new().prefix(&format!("fm-studio-player-{name}-")).tempdir().expect("temp dir"))
    }
}

const PLUGGED_FRAMES: usize = 20_000;
const PLUGGED_BLOCK: usize = 480;

fn amount(value: f64) -> crate::PluginState {
    crate::PluginState { component: value.to_le_bytes().to_vec(), controller: Vec::new() }
}

fn test_plugin(bundle: &Path, state: crate::PluginState) -> PluginSlot {
    let info = PluginInfo {
        path: bundle.to_path_buf(),
        class_id: crate::plugin::test_plugin::CLASS_ID.into(),
        name: "FM Studio Test Filter".into(),
        vendor: "FM Studio".into(),
        version: String::new(),
    };
    PluginSlot { info, state, latency: 0 }
}

fn noise(seed: u32, frames: usize) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32 - 0.5
        })
        .collect()
}

fn plugged(channels: usize, target: crate::RackTarget, plugin: PluginSlot) -> (Session, u64) {
    let clip = Clip::whole(source(vec![noise(7, PLUGGED_FRAMES), noise(11, PLUGGED_FRAMES)]), 0);
    let mut track = Track::new("a");
    track.clips.push(clip);
    let mut session = Session { tracks: vec![track], ..Session::empty(48_000, channels) };
    let id = session.insert_plugin(target, 0, plugin).expect("plugin slot");
    (session, id)
}

fn played_through(player: &mut Player, pull: &mut Pull, session: &Session) -> Vec<f32> {
    player.set_session(Arc::new(session.clone()));
    player.play(0);
    let mut out = vec![0.0; PLUGGED_FRAMES * CHANNELS];
    for chunk in out.chunks_mut(PLUGGED_BLOCK * CHANNELS) {
        await_ready(pull);
        pull.fill(chunk);
    }
    out
}

fn played_plugged(session: &Session) -> Vec<f32> {
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    let out = played_through(&mut player, &mut pull, session);
    assert!(matches!(player.take_plugin_events()[..], [PluginEvent::Loaded { latency: 0, .. }]));
    out
}

fn rendered(session: &Session, channels: usize) -> Vec<f32> {
    let mut out = vec![0.0; PLUGGED_FRAMES * channels];
    crate::Renderer::new(session, 0, channels).expect("renders").render(&mut out);
    out
}

#[test]
fn a_track_plugin_plays_exactly_like_its_offline_render() {
    let dir = Dir::new("track");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, _) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let mut dry = session.clone();
    dry.tracks[0].rack.slots.clear();

    let live = played_plugged(&session);

    assert_eq!(bits(&live), bits(&rendered(&session, CHANNELS)));
    assert_ne!(bits(&live), bits(&rendered(&dry, CHANNELS)));
}

#[test]
fn a_master_plugin_plays_exactly_like_its_export() {
    let dir = Dir::new("master");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, _) = plugged(2, crate::RackTarget::Master, test_plugin(&bundle, amount(0.3)));
    let path = dir.0.path().join("out.wav");
    let settings = crate::ExportSettings { format: crate::ExportFormat::Wav(crate::WavFormat::Float32), loudness: None };

    crate::export(&session, Span::between(0, session.frames()), &settings, &path, &mut |_| true).expect("exports");

    let exported = crate::load(&path).expect("decodes");
    let channels = &exported.data().channels;
    let interleaved: Vec<f32> = (0..PLUGGED_FRAMES).flat_map(|i| [channels[0][i], channels[1][i]]).collect();
    assert_eq!(bits(&played_plugged(&session)), bits(&interleaved));
}

#[test]
fn an_export_refuses_a_plugin_that_closed_the_app() {
    let dir = Dir::new("export-blocked");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, _) = plugged(2, crate::RackTarget::Master, test_plugin(&bundle, amount(0.3)));
    let path = dir.0.path().join("out.wav");
    let settings = crate::ExportSettings { format: crate::ExportFormat::Wav(crate::WavFormat::Float32), loudness: None };
    crate::set_blocked_plugins(vec![bundle.clone()]);

    let exported = crate::export(&session, Span::between(0, session.frames()), &settings, &path, &mut |_| true);

    crate::set_blocked_plugins(Vec::new());
    let blocked = PluginError::Load(crate::plugin::BLOCKED.into());
    assert!(matches!(exported, Err(crate::ExportError::Plugin { error, .. }) if error == blocked));
    assert!(!path.exists());
}

#[test]
fn a_mono_session_runs_its_plugin_on_one_channel_live_and_offline() {
    let dir = Dir::new("mono");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, _) = plugged(1, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));

    let live = played_plugged(&session);

    let mono = rendered(&session, 1);
    let left: Vec<f32> = live.iter().step_by(2).copied().collect();
    let right: Vec<f32> = live.iter().skip(1).step_by(2).copied().collect();
    assert_eq!(bits(&left), bits(&mono));
    assert_eq!(bits(&right), bits(&mono));
}

#[test]
fn a_missing_plugin_reports_once_and_passes_audio_through() {
    let dir = Dir::new("missing");
    let gone = dir.0.path().join("Gone.vst3");
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&gone, amount(0.6)));
    let mut dry = session.clone();
    dry.tracks[0].rack.slots.clear();
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);

    let live = played_through(&mut player, &mut pull, &session);
    player.set_session(Arc::new(session.clone()));

    let failed = PluginEvent::Failed { slot: id, name: "FM Studio Test Filter".into(), error: PluginError::Missing(gone) };
    assert_eq!(player.take_plugin_events(), vec![failed]);
    assert!(player.plugin(id).is_none());
    assert_eq!(bits(&live), bits(&rendered(&dry, CHANNELS)));
}

#[test]
fn a_blocked_bundle_is_never_loaded() {
    let dir = Dir::new("blocked");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let marker = dir.0.path().join("loading.txt");
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_load_marker(Some(marker.clone()));
    player.set_blocked(vec![bundle]);

    player.set_session(Arc::new(session));

    let error = PluginError::Load("it closed FM Studio the last time it ran".into());
    let failed = PluginEvent::Failed { slot: id, name: "FM Studio Test Filter".into(), error };
    assert_eq!(player.take_plugin_events(), vec![failed]);
    assert!(player.plugin(id).is_none());
    assert!(!marker.exists());
}

#[test]
fn the_load_marker_names_the_bundle_only_while_it_loads() {
    let dir = Dir::new("marker");
    let marker = dir.0.path().join("loading.txt");
    let bundle = dir.0.path().join("Some Plugin.vst3");

    let during = marked(Some(&marker), &bundle.to_string_lossy(), || fs::read_to_string(&marker).expect("marker written"));

    assert_eq!(during, format!("{}\n", bundle.display()));
    assert!(!marker.exists());
}

#[test]
fn a_live_load_leaves_no_marker_behind() {
    let dir = Dir::new("live-marker");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let marker = dir.0.path().join("loading.txt");
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_load_marker(Some(marker.clone()));

    player.set_session(Arc::new(session));

    assert_eq!(player.take_plugin_events(), vec![PluginEvent::Loaded { slot: id, latency: 0 }]);
    assert!(!marker.exists());
}

fn pull_blocks(pull: &mut Pull, blocks: usize) {
    let mut out = vec![0.0; PLUGGED_BLOCK * CHANNELS];
    for _ in 0..blocks {
        await_ready(pull);
        pull.fill(&mut out);
    }
}

fn read_state(player: &mut Player, id: u64) -> crate::PluginState {
    player.plugin(id).expect("loaded").state().expect("state")
}

#[test]
fn a_live_plugin_survives_adding_another_slot() {
    let dir = Dir::new("survives");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.play(0);
    player.take_plugin_events();
    player.plugin(id).expect("loaded").set_parameter(0, 0.9);
    pull_blocks(&mut pull, 2);
    let mut grown = session.clone();
    grown.insert_slot(crate::RackTarget::Master, 0, crate::EffectSettings::of(EffectKind::Amplify), None).expect("slot");

    player.set_session(Arc::new(grown));
    pull_blocks(&mut pull, 2);

    assert_eq!(player.take_plugin_events(), vec![]);
    assert_eq!(read_state(&mut player, id), amount(0.9));
}

#[test]
fn reordering_a_live_plugin_beside_a_built_in_keeps_the_loaded_plugin() {
    let dir = Dir::new("reordered");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, plugin) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let session = limited(&session, false);
    let limiter = session.tracks[0].rack.slots[0].id;
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.play(0);
    pulled(&mut pull);
    player.take_plugin_events();
    let loaded = Arc::as_ptr(&player.plugins[0].shared);
    let mut reordered = session.clone();
    reordered.move_slot(crate::RackTarget::Track(0), plugin, 0);
    let reordered = Arc::new(reordered);

    player.set_session(reordered.clone());
    let at = player.position();
    let want = rendered_at(&reordered, at);

    assert_eq!(bits(&pulled(&mut pull)), bits(&want));
    assert_ne!(bits(&want), bits(&rendered_at(&session, at)));
    assert_eq!(live_ids(&pull, crate::RackTarget::Track(0)), vec![plugin, limiter]);
    assert_eq!(player.take_plugin_events(), vec![]);
    assert_eq!(player.plugins.len(), 1);
    assert_eq!(Arc::as_ptr(&player.plugins[0].shared), loaded);
    assert!(player.retired.is_empty());
    assert_eq!(player.generation, 2);
    assert_eq!(player.underruns(), 0);
}

fn with_state(session: &Session, id: u64, state: crate::PluginState) -> Session {
    let mut s = session.clone();
    let slot = s.slot_mut(crate::RackTarget::Track(0), id).expect("slot");
    let plugin = slot.plugin.as_deref().expect("plugin").clone();
    slot.plugin = Some(Arc::new(PluginSlot { state, ..plugin }));
    s
}

fn with_bypass(session: &Session, id: u64, bypass: bool) -> Session {
    let mut s = session.clone();
    s.slot_mut(crate::RackTarget::Track(0), id).expect("slot").bypass = bypass;
    s
}

fn shown_bypass(player: &mut Player, id: u64) -> f64 {
    crate::plugin::tests::shown_bypass(player.plugin(id).expect("loaded"))
}

#[test]
fn a_plugin_loaded_into_a_slot_with_power_off_shows_its_bypass_on() {
    let dir = Dir::new("loaded-bypass");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);

    player.set_session(Arc::new(with_bypass(&session, id, true)));

    assert_eq!(shown_bypass(&mut player, id), 1.0);
}

#[test]
fn a_restored_state_keeps_showing_the_bypass_of_the_slot() {
    let dir = Dir::new("restored-bypass");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let off = with_bypass(&session, id, true);
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(off.clone()));

    player.set_session(Arc::new(with_state(&off, id, amount(0.1))));

    assert_eq!(read_state(&mut player, id), amount(0.1));
    assert_eq!(shown_bypass(&mut player, id), 1.0);
}

#[test]
fn toggling_the_slot_power_shows_on_the_plugin() {
    let dir = Dir::new("toggled-bypass");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));

    player.set_session(Arc::new(with_bypass(&session, id, true)));
    let off = shown_bypass(&mut player, id);
    player.set_session(Arc::new(session));

    assert_eq!(off, 1.0);
    assert_eq!(shown_bypass(&mut player, id), 0.0);
}

#[test]
fn a_new_slot_state_reaches_the_live_plugin() {
    let dir = Dir::new("state");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));

    player.set_session(Arc::new(with_state(&session, id, amount(0.1))));

    assert_eq!(read_state(&mut player, id), amount(0.1));
}

#[test]
fn committing_state_read_from_the_plugin_does_not_apply_it_again() {
    let dir = Dir::new("commit");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.play(0);
    player.plugin(id).expect("loaded").set_parameter(0, 0.4);
    pull_blocks(&mut pull, 1);
    let read = read_state(&mut player, id);
    player.plugin(id).expect("loaded").set_parameter(0, 0.9);
    pull_blocks(&mut pull, 1);

    player.set_session(Arc::new(with_state(&session, id, read.clone())));

    assert_eq!(read, amount(0.4));
    assert_eq!(read_state(&mut player, id), amount(0.9));
}

#[test]
fn returning_to_the_default_state_reloads_the_plugin() {
    let dir = Dir::new("defaults");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, crate::PluginState::default()));
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.set_session(Arc::new(with_state(&session, id, amount(0.6))));
    player.take_plugin_events();

    player.set_session(Arc::new(session));

    assert_eq!(player.take_plugin_events(), vec![PluginEvent::Loaded { slot: id, latency: 0 }]);
    assert_eq!(read_state(&mut player, id), amount(0.25));
}

#[test]
fn a_removed_plugin_is_kept_until_the_racks_let_go_of_it() {
    let dir = Dir::new("removed");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.play(0);
    pull_blocks(&mut pull, 1);
    let mut emptied = session.clone();
    emptied.remove_slot(crate::RackTarget::Track(0), id);

    player.set_session(Arc::new(emptied));
    player.take_plugin_events();

    assert!(player.plugin(id).is_none());
    assert_eq!(player.retired.len(), 1);
    drop(pull);
    player.take_plugin_events();
    assert!(player.retired.is_empty());
}

#[test]
fn playing_a_plugin_does_not_allocate_in_the_callback() {
    let dir = Dir::new("alloc");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session));
    player.play(0);
    player.plugin(id).expect("loaded").set_parameter(0, 0.5);
    let mut out = vec![0.0; PLUGGED_BLOCK * CHANNELS];
    await_ready(&pull);

    let before = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);
    for _ in 0..20 {
        pull.fill(&mut out);
    }
    let after = crate::plugin::tests::ALLOCATIONS.with(std::cell::Cell::get);

    assert_eq!(after, before);
}

#[test]
fn a_reload_that_missed_a_full_parameter_ring_reaches_the_racks_with_the_next_update() {
    let dir = Dir::new("reload-ring");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, crate::PluginState::default()));
    let tuned = Arc::new(with_state(&session, id, amount(0.6)));
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(tuned.clone());
    player.play(0);
    pull_blocks(&mut pull, 1);
    while player.params.push(Box::new(Params::of(&session, player.generation))).is_ok() {}
    player.set_session(Arc::new(session.clone()));
    pull_blocks(&mut pull, 1);

    player.set_session(Arc::new(session));
    pull_blocks(&mut pull, 1);

    assert_eq!(Arc::strong_count(&player.plugins[0].shared), 2);
}

#[test]
fn unblocking_a_bundle_loads_its_slot_on_the_next_update() {
    let dir = Dir::new("unblock");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let session = Arc::new(session);
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_blocked(vec![bundle]);
    player.set_session(session.clone());
    player.take_plugin_events();

    player.set_blocked(Vec::new());
    player.set_session(session);

    assert_eq!(player.take_plugin_events(), vec![PluginEvent::Loaded { slot: id, latency: 0 }]);
}

#[test]
fn a_slot_that_failed_in_one_session_loads_when_another_session_reuses_its_id() {
    let dir = Dir::new("reused-id");
    let later = dir.0.path().join("later");
    let bundle = later.join("FMStudioTestFilter.vst3");
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let mut other = session.clone();
    other.tracks[0].rack.slots.clear();
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.set_session(Arc::new(other));
    player.take_plugin_events();
    assert_eq!(crate::plugin::test_plugin::install(&later), bundle);

    player.set_session(Arc::new(session));

    assert_eq!(player.take_plugin_events(), vec![PluginEvent::Loaded { slot: id, latency: 0 }]);
}

#[test]
fn a_missing_plugin_loads_once_its_bundle_appears() {
    let dir = Dir::new("appears");
    let bundle = dir.0.path().join("FMStudioTestFilter.vst3");
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let session = Arc::new(session);
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_session(session.clone());
    player.take_plugin_events();
    assert_eq!(crate::plugin::test_plugin::install(dir.0.path()), bundle);

    player.set_session(session);

    assert_eq!(player.take_plugin_events(), vec![PluginEvent::Loaded { slot: id, latency: 0 }]);
}

fn corrupt() -> crate::PluginState {
    crate::PluginState { component: vec![1, 2, 3], controller: Vec::new() }
}

#[test]
fn a_state_the_plugin_refuses_fails_the_load_and_passes_audio_through() {
    let dir = Dir::new("refused");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, corrupt()));
    let mut dry = session.clone();
    dry.tracks[0].rack.slots.clear();
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);

    let live = played_through(&mut player, &mut pull, &session);

    let events = player.take_plugin_events();
    assert!(matches!(events[..], [PluginEvent::Failed { slot, error: PluginError::State(_), .. }] if slot == id));
    assert!(player.plugin(id).is_none());
    assert_eq!(bits(&live), bits(&rendered(&dry, CHANNELS)));
}

#[test]
fn a_state_a_live_plugin_refuses_unloads_it() {
    let dir = Dir::new("refused-live");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.take_plugin_events();

    player.set_session(Arc::new(with_state(&session, id, corrupt())));

    let events = player.take_plugin_events();
    assert!(matches!(events[..], [PluginEvent::Failed { slot, error: PluginError::State(_), .. }] if slot == id));
    assert!(player.plugin(id).is_none());
}

#[test]
fn a_plugin_reports_the_latency_of_its_restored_state() {
    let dir = Dir::new("loaded-latency");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let state = crate::plugin::tests::delayed_state(0.6, 64);
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, state));
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);

    player.set_session(Arc::new(session.clone()));
    let loaded = player.take_plugin_events();
    player.set_session(Arc::new(with_state(&session, id, amount(0.6))));

    assert_eq!(loaded, vec![PluginEvent::Loaded { slot: id, latency: 64 }]);
    assert_eq!(player.take_plugin_events(), vec![PluginEvent::Loaded { slot: id, latency: 0 }]);
}

#[test]
fn a_latency_the_plugin_reports_reaches_the_rack_when_its_state_is_committed() {
    let dir = Dir::new("reported-latency");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.25)));
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.take_plugin_events();
    crate::plugin::tests::report_latency(player.plugin(id).expect("loaded"), 64);
    let read = read_state(&mut player, id);

    player.set_session(Arc::new(with_state(&session, id, read)));

    assert_eq!(player.take_plugin_events(), vec![PluginEvent::Loaded { slot: id, latency: 64 }]);
}

#[test]
fn an_offline_render_compensates_the_latency_of_the_restored_state() {
    let dir = Dir::new("render-latency");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let delayed = crate::plugin::tests::delayed_state(0.6, 64);
    let (session, _) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let (late, _) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, delayed));

    let on_time = rendered(&session, CHANNELS);
    let shifted = rendered(&late, CHANNELS);

    let skip = 64 * CHANNELS;
    assert_eq!(bits(&shifted[..shifted.len() - skip]), bits(&on_time[skip..]));
}

#[test]
fn a_latent_plugin_plays_like_its_export_after_a_seek() {
    let dir = Dir::new("latent-seek");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let delayed = PluginSlot { latency: 64, ..test_plugin(&bundle, crate::plugin::tests::delayed_state(0.6, 64)) };
    let (session, _) = plugged(2, crate::RackTarget::Track(0), delayed);
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.play(0);
    pull_blocks(&mut pull, 3);

    player.play(5_000);

    for block in 0..4 {
        let at = player.position();
        assert_eq!(bits(&pulled(&mut pull)), bits(&rendered_at(&session, at)), "block {block} at {at}");
    }
    assert!(matches!(player.take_plugin_events()[..], [PluginEvent::Loaded { latency: 64, .. }]));
    assert_eq!(player.underruns(), 0);
}

#[test]
fn an_edit_while_stopped_reaches_the_state_read_for_saving() {
    let dir = Dir::new("stopped-edit");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let (mut player, _pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session));

    player.plugin(id).expect("loaded").set_parameter(0, 0.9);

    assert_eq!(read_state(&mut player, id), amount(0.9));
}

fn latent_routing() -> Session {
    use crate::RackTarget::{Bus, Master, Track as On};
    let mut session = session();
    session.buses = vec![crate::Bus::new("Reverb"), crate::Bus::new("Dry")];
    session.tracks[0].sends.push(crate::BusSend { bus: 0, level: 0.5, pan: 0.0, pre_fader: true });
    session.tracks[1].sends.push(crate::BusSend { bus: 1, level: 0.7, pan: 0.2, pre_fader: false });
    let lookahead = |ms: f32| {
        let mut l = limiter(-1.0, 0.0);
        l.values[2] = ms;
        l
    };
    let mut echo = crate::EffectSettings::of(crate::EffectKind::Delay);
    echo.values[0] = -40.0;
    session.insert_slot(On(0), 0, lookahead(1.0), None).expect("slot");
    session.insert_slot(On(1), 0, lookahead(8.0), None).expect("slot");
    session.insert_slot(Bus(0), 0, lookahead(3.0), None).expect("slot");
    session.insert_slot(Bus(0), 1, echo, None).expect("slot");
    session.insert_slot(Master, 0, lookahead(4.0), None).expect("slot");
    session
}

#[test]
fn tracks_sends_and_buses_with_different_latencies_play_like_their_export_through_seeks_and_edits() {
    let session = latent_routing();
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.play(1_234);
    let mut shorter = session.clone();
    shorter.buses[0].rack.slots[0].settings.values[2] = 1.0;

    for (step, next) in [(0, None), (1, None), (2, Some(shorter))] {
        if step == 1 {
            player.play(3_000);
        }
        if let Some(next) = next {
            player.set_session(Arc::new(next));
        }
        let live = player.session.clone().expect("session");
        for block in 0..4 {
            let at = player.position();
            assert_eq!(bits(&pulled(&mut pull)), bits(&rendered_at(&live, at)), "step {step}, block {block} at {at}");
        }
    }
    assert_eq!(player.underruns(), 0);
}

#[test]
fn a_feed_from_the_streamer_arrives_with_its_racks_warmed_up() {
    let session = latent_routing();
    let (mut streamer, mut feeds) = streamer(CHANNELS);
    let job = Job {
        generation: 1,
        session: Arc::new(session.clone()),
        from: 1_234,
        bounds: Bounds::WHOLE,
        latency: session.warm_up_frames(),
        preroll: 0,
        plugins: Vec::new(),
        slots: session.slot_states(&[], &mut 0),
    };
    let mut buf = vec![0.0; BLOCK * CHANNELS];
    let _source = streamer.start(job, &mut buf);
    let mut feed = feeds.pop().map_err(|_| "feed").unwrap();
    let mut mixer = Mixer::new(feed.racks.take().expect("racks"), CHANNELS, CHANNELS.min(2), MAX_BLOCK);
    let Feed { rings, owed, .. } = &mut *feed;
    let tracks = rings.len();
    let mut pull = |i: usize, layer: &mut [f32]| pop(&mut rings[i], &mut owed[i], layer);
    let mut out = vec![9.0; STEP * CHANNELS];

    let full = mixer.render(tracks, &mut pull, &mix::routing(&session), session.master, &mut out);

    assert!(full);
    assert_eq!(bits(&out), bits(&rendered_at(&session, 1_234)));
}

#[test]
fn a_feed_is_primed_for_the_latency_its_racks_report_even_when_the_job_declares_less() {
    let session = latent_routing();
    let (mut streamer, mut feeds) = streamer(CHANNELS);
    let job = Job {
        generation: 1,
        session: Arc::new(session.clone()),
        from: 0,
        bounds: Bounds::WHOLE,
        latency: 0,
        preroll: 0,
        plugins: Vec::new(),
        slots: session.slot_states(&[], &mut 0),
    };
    let mut buf = vec![0.0; BLOCK * CHANNELS];
    let _source = streamer.start(job, &mut buf);
    let feed = feeds.pop().map_err(|_| "feed").unwrap();

    assert!(session.warm_up_frames() > 0);
    assert_eq!(feed.owed, vec![0; feed.rings.len()]);
    assert!(feed.rings.iter().map(rtrb::Consumer::slots).min().unwrap() / CHANNELS >= 8_192);
}

#[test]
fn a_callback_that_panics_still_clears_its_rendering_flag() {
    let flag = AtomicBool::new(false);

    let caught = std::panic::catch_unwind(|| {
        let _rendering = Rendering::begin(&flag);
        panic!("callback failed");
    });

    assert!(caught.is_err());
    assert!(!flag.load(Ordering::SeqCst));
}

#[test]
fn a_plugin_removed_while_stopped_is_released_once_the_callback_takes_the_update() {
    let dir = Dir::new("removed-stopped");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let (session, id) = plugged(2, crate::RackTarget::Track(0), test_plugin(&bundle, amount(0.6)));
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.play(0);
    pull_blocks(&mut pull, 1);
    player.stop();
    let mut emptied = session.clone();
    emptied.remove_slot(crate::RackTarget::Track(0), id);

    player.set_session(Arc::new(emptied));
    let mut out = vec![0.0; STEP * CHANNELS];
    pull.fill(&mut out);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !player.retired.is_empty() {
        assert!(Instant::now() < deadline, "the removed plugin is still held");
        std::thread::yield_now();
        player.take_plugin_events();
    }
}

const PREROLL: u64 = 3 * 48_000;

fn eight_seconds(offset: u64) -> Session {
    let frames = 8 * 48_000;
    let mut clip = Clip::whole(source(vec![noise(7, frames), noise(11, frames)]), 0);
    (clip.offset, clip.len) = (offset, clip.len - offset);
    let mut track = Track::new("a");
    track.clips.push(clip);
    Session { tracks: vec![track], ..Session::empty(48_000, 2) }
}

fn dereverb() -> crate::EffectSettings {
    let mut dereverb = crate::EffectSettings::of(crate::EffectKind::DeReverb);
    (dereverb.values, dereverb.choice) = (vec![15.41, 0.0, 0.0], 1);
    dereverb
}

fn dereverbed(offset: u64) -> Session {
    let mut session = eight_seconds(offset);
    session.insert_slot(crate::RackTarget::Track(0), 0, dereverb(), None).expect("slot");
    session
}

fn continued(session: &Session, skip: u64, blocks: usize) -> Vec<Vec<f32>> {
    let mut renderer = crate::Renderer::new(session, 0, CHANNELS).expect("renders");
    renderer.render(&mut vec![0.0; skip as usize * CHANNELS]);
    let mut block = || {
        let mut out = vec![0.0; STEP * CHANNELS];
        renderer.render(&mut out);
        out
    };
    (0..blocks).map(|_| block()).collect()
}

#[test]
fn a_seek_into_a_dereverb_session_plays_on_as_if_played_from_3_s_earlier() {
    let at = 5 * 48_000;
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(dereverbed(0)));

    player.play(at);

    for (i, want) in continued(&dereverbed(at - PREROLL), PREROLL, 4).iter().enumerate() {
        assert_eq!(bits(&pulled(&mut pull)), bits(want), "block {i}");
    }
    assert_eq!(player.underruns(), 0);
}

#[test]
fn a_rack_change_while_playing_a_dereverb_session_refills_as_if_played_from_3_s_earlier() {
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(dereverbed(0)));
    player.play(4 * 48_000);
    pulled(&mut pull);

    player.set_session(Arc::new(limited(&dereverbed(0), false)));
    let at = player.position();

    for (i, want) in continued(&limited(&dereverbed(at - PREROLL), false), PREROLL, 4).iter().enumerate() {
        assert_eq!(bits(&pulled(&mut pull)), bits(want), "block {i}");
    }
    assert_eq!(player.generation, 2);
    assert_eq!(player.underruns(), 0);
}

#[test]
fn a_dereverb_pre_roll_primes_rings_of_the_same_size() {
    let session = dereverbed(0);
    let (mut streamer, mut feeds) = streamer(CHANNELS);

    let plain = primed_frames(&mut streamer, &mut feeds, session.clone(), 5 * 48_000, 0);
    let rolled = primed_frames(&mut streamer, &mut feeds, session.clone(), 5 * 48_000, session.preroll_frames());

    assert_eq!(session.preroll_frames(), PREROLL);
    assert_eq!(rolled, plain);
}

fn played_after_seek(session: &Session, at: u64) -> (Player, Vec<Vec<u32>>) {
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(session.clone()));
    player.play(at);
    let blocks = (0..4).map(|_| bits(&pulled(&mut pull))).collect();
    assert_eq!(player.underruns(), 0);
    (player, blocks)
}

fn continued_bits(session: &Session, skip: u64) -> Vec<Vec<u32>> {
    continued(session, skip, 4).iter().map(|block| bits(block)).collect()
}

#[test]
fn a_seek_less_than_3_s_into_a_dereverb_session_plays_on_as_if_played_from_its_start() {
    let at = 48_000;

    let (_player, played) = played_after_seek(&dereverbed(0), at);

    assert_eq!(played, continued_bits(&dereverbed(0), at));
}

#[test]
fn un_bypassing_a_dereverb_after_a_seek_plays_on_as_if_played_from_3_s_earlier() {
    let at = 5 * 48_000;
    let blocks = 3 * 48_000 / STEP;
    let powered = dereverbed(0);
    let mut bypassed = powered.clone();
    bypassed.tracks[0].rack.slots[0].bypass = true;
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(bypassed));
    player.play(at);
    pulled(&mut pull);

    player.set_session(Arc::new(powered));
    let played: Vec<Vec<f32>> = (1..blocks).map(|_| pulled(&mut pull)).collect();

    let warm = continued(&dereverbed(at - PREROLL), PREROLL, blocks);
    let after_fade = |blocks: &[Vec<f32>]| blocks[2..].concat();
    let (played, warm) = (after_fade(&played), after_fade(&warm[1..]));
    let power = |v: &[f32]| v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>();
    let error: Vec<f32> = played.iter().zip(&warm).map(|(p, w)| p - w).collect();
    println!("un-bypass after a seek: error {:.1} dB below the warm output over 3 s", 10.0 * (power(&warm) / power(&error)).log10());
    assert_eq!(bits(&played), bits(&warm));
    assert_eq!((player.generation, player.underruns()), (1, 0));
}

fn two_dereverbed(offset: u64) -> Session {
    let frames = 8 * 48_000;
    let mut session = dereverbed(offset);
    let mut clip = Clip::whole(source(vec![noise(13, frames), noise(17, frames)]), 0);
    (clip.offset, clip.len) = (offset, clip.len - offset);
    let mut track = Track::new("b");
    track.clips.push(clip);
    track.output = crate::Route::Bus(0);
    session.tracks.push(track);
    session.buses = vec![crate::Bus::new("Room")];
    session.insert_slot(crate::RackTarget::Track(1), 0, dereverb(), None).expect("slot");
    session
}

#[test]
fn a_seek_into_a_session_with_dereverbs_on_two_tracks_plays_on_as_if_played_from_3_s_earlier() {
    let at = 5 * 48_000;

    let (_player, played) = played_after_seek(&two_dereverbed(0), at);

    assert_eq!(played, continued_bits(&two_dereverbed(at - PREROLL), PREROLL));
}

fn bussed(offset: u64, racked: bool) -> Session {
    let mut session = eight_seconds(offset);
    session.buses = vec![crate::Bus::new("Room")];
    session.tracks[0].output = crate::Route::Bus(0);
    if racked {
        session.insert_slot(crate::RackTarget::Bus(0), 0, dereverb(), None).expect("slot");
    }
    session
}

#[test]
fn a_seek_into_a_session_with_a_bus_dereverb_plays_on_as_if_played_from_3_s_earlier() {
    let at = 5 * 48_000;

    let (_player, played) = played_after_seek(&bussed(0, true), at);

    assert_eq!(played, continued_bits(&bussed(at - PREROLL, true), PREROLL));
    assert_ne!(played, continued_bits(&bussed(at - PREROLL, false), PREROLL));
}

#[test]
fn a_seek_into_a_track_with_a_plugin_and_a_dereverb_plays_on_as_if_played_from_3_s_earlier() {
    let dir = Dir::new("plugin-dereverb");
    let bundle = crate::plugin::test_plugin::install(dir.0.path());
    let plugged = |offset| {
        let mut session = two_dereverbed(offset);
        session.insert_plugin(crate::RackTarget::Track(0), 0, test_plugin(&bundle, amount(0.6))).expect("plugin slot");
        session
    };
    let at = 5 * 48_000;

    let (mut player, played) = played_after_seek(&plugged(0), at);

    assert_eq!(played, continued_bits(&plugged(at - PREROLL), PREROLL));
    assert!(matches!(player.take_plugin_events()[..], [PluginEvent::Loaded { latency: 0, .. }]));
}

#[cfg(target_os = "windows")]
#[test]
fn a_seek_into_a_track_with_a_vst2_effect_and_a_dereverb_plays_on_as_if_played_from_3_s_earlier() {
    use crate::plugin::test_effect::{GAIN_ID, install};
    let dir = Dir::new("vst2-dereverb");
    let info = PluginInfo {
        path: install(dir.0.path(), "Gain"),
        class_id: GAIN_ID.into(),
        name: "FM Studio Test Gain".into(),
        vendor: "FM Studio".into(),
        version: "1.2.3".into(),
    };
    let plugged = |offset| {
        let mut session = two_dereverbed(offset);
        let gain = PluginSlot { info: info.clone(), state: crate::PluginState::default(), latency: 32 };
        session.insert_plugin(crate::RackTarget::Track(0), 0, gain).expect("plugin slot");
        session
    };
    let at = 5 * 48_000;

    let (mut player, played) = played_after_seek(&plugged(0), at);

    assert_eq!(played, continued_bits(&plugged(at - PREROLL), PREROLL));
    assert!(matches!(player.take_plugin_events()[..], [PluginEvent::Loaded { latency: 32, .. }]));
}
