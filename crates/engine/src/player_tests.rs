use super::*;
use crate::{AudioData, Fade, FadeShape, Peaks, Track, render};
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
    let session = Session { tracks: vec![track], master: 1.0, ..Session::empty(48_000, 1) };
    params_tx.push(Box::new(Params::of(&session, 1))).map_err(|_| "params").unwrap();
    let feed = Feed { generation: 1, rings: vec![consumer], owed: vec![0], bounds: Bounds::WHOLE };
    feeds_tx.push(Box::new(feed)).map_err(|_| "feed").unwrap();
    shared.state.store(state(0, 1, true), Ordering::Release);
    (Callback::new((48_000, 1), shared, params_rx, feeds, (used_params, used_feeds)), ring)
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

fn primed_frames(streamer: &mut Streamer, feeds: &mut rtrb::Consumer<Box<Feed>>) -> usize {
    let job = Job { generation: 1, session: Arc::new(session()), from: 0, bounds: Bounds::WHOLE, latency: 0 };
    let mut buf = vec![0.0; BLOCK * streamer.channels];
    let _source = streamer.start(job, &mut buf);
    let feed = feeds.pop().map_err(|_| "feed").unwrap();
    feed.rings.iter().map(rtrb::Consumer::slots).min().unwrap() / streamer.channels
}

#[test]
fn a_new_feed_holds_at_least_8192_frames_per_track() {
    let (mut streamer, mut feeds) = streamer(CHANNELS);

    assert_eq!(primed_frames(&mut streamer, &mut feeds), 8_192);
}

#[test]
fn a_device_asking_for_more_than_8192_frames_gets_them_primed() {
    let (mut streamer, mut feeds) = streamer(CHANNELS);
    streamer.shared.demand.store(20_000, Ordering::Relaxed);

    assert!(primed_frames(&mut streamer, &mut feeds) >= 20_000);
}

#[test]
fn a_stream_error_is_counted_for_the_streamer_to_report() {
    let shared = Shared::default();

    stream_failed(&shared);

    assert_eq!(shared.stream_errors.load(Ordering::Relaxed), 1);
}

#[test]
fn a_stopped_player_is_ready_even_with_a_drained_ring() {
    let (mut callback, _ring) = hand_fed(&[1.0, 2.0]);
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
    amplify.values[0] = db;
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
    let mut renderer = crate::Renderer::new(&quieter, STEP as u64, CHANNELS);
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

    for (generation, next) in [(2, limited(&session, false)), (3, limited(&session, true)), (4, limited(&session, false))] {
        let next = Arc::new(next);
        player.set_session(next.clone());
        let at = player.position();
        let mut want = vec![0.0; STEP * CHANNELS];
        crate::Renderer::new(&next, at, CHANNELS).render(&mut want);

        assert_eq!(bits(&pulled(&mut pull)), bits(&want), "generation {generation}");
        assert_eq!(player.generation, generation);
    }
    assert_eq!(player.underruns(), 0);
}

#[test]
fn a_feed_is_primed_with_the_rack_warm_up_on_top() {
    let (mut streamer, mut feeds) = streamer(CHANNELS);
    let job = Job { generation: 1, session: Arc::new(session()), from: 0, bounds: Bounds::WHOLE, latency: 3_000 };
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
    crate::Renderer::new(&unrolled, 0, CHANNELS).render(&mut want);
    for (i, want) in want.chunks(STEP * CHANNELS).enumerate() {
        assert_eq!(bits(&pulled(&mut pull)), bits(want), "block {i}");
    }
    assert_eq!(player.generation, 1);
    assert_eq!(player.underruns(), 0);
}

#[test]
fn a_bypassed_slot_latency_change_neither_rebuilds_nor_refills_until_it_is_switched_back_on() {
    let bypassed = limited(&session(), true);
    let (mut player, mut pull) = Player::manual(48_000, CHANNELS);
    player.set_session(Arc::new(bypassed.clone()));
    player.play(0);
    pulled(&mut pull);
    let built = pull.callback.mixer.racks.tracks.as_ptr();
    let mut longer = bypassed;
    longer.tracks[0].rack.slots[0].settings.values[2] = 15.0;

    player.set_session(Arc::new(longer.clone()));
    let mut out = vec![9.0; STEP * CHANNELS];
    pull.fill(&mut out);

    assert_eq!(bits(&out), bits(&offline(&session(), STEP as u64)));
    assert_eq!(pull.callback.mixer.racks.tracks.as_ptr(), built);
    assert_eq!(player.generation, 1);

    longer.tracks[0].rack.slots[0].bypass = false;
    let on = Arc::new(longer);
    player.set_session(on.clone());
    let at = player.position();
    let mut want = vec![0.0; STEP * CHANNELS];
    crate::Renderer::new(&on, at, CHANNELS).render(&mut want);

    assert_eq!(bits(&pulled(&mut pull)), bits(&want));
    assert_eq!(player.generation, 2);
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
    crate::Renderer::new(&edited, at, CHANNELS).render(&mut want);

    assert_eq!(bits(&pulled(&mut pull)), bits(&want));
    assert_eq!(player.generation, 2);
}
