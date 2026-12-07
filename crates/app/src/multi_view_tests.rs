use super::*;
use fm_studio_engine::{AudioData, FadeShape};

fn track(fade_in: u64, fade_out: u64) -> Track {
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.0; 200]]))));
    let mut t = Track::new("Voice");
    let mut clip = Clip::whole(source, 100);
    clip.fade_in = Fade { len: fade_in, shape: FadeShape::Linear, skip: 0 };
    clip.fade_out = Fade { len: fade_out, shape: FadeShape::Linear, skip: 0 };
    t.clips.push(clip);
    t
}

fn viewport() -> Viewport {
    Viewport { start: 0.0, frames_per_point: 1.0, width: 400.0 }
}

#[test]
fn the_middle_of_a_clip_is_its_body() {
    assert_eq!(hit(&track(0, 0), &viewport(), 200.0, 40.0, LANE_H), Some((0, Part::Body)));
}

#[test]
fn the_sides_of_a_clip_trim_it() {
    let t = track(0, 0);

    assert_eq!(hit(&t, &viewport(), 102.0, 40.0, LANE_H), Some((0, Part::Start)));
    assert_eq!(hit(&t, &viewport(), 298.0, 40.0, LANE_H), Some((0, Part::End)));
}

#[test]
fn the_top_corners_hold_the_fade_handles() {
    let t = track(0, 0);

    assert_eq!(hit(&t, &viewport(), 104.0, 5.0, LANE_H), Some((0, Part::FadeIn)));
    assert_eq!(hit(&t, &viewport(), 296.0, 5.0, LANE_H), Some((0, Part::FadeOut)));
}

#[test]
fn a_fade_handle_sits_at_the_end_of_its_fade() {
    let t = track(50, 20);

    assert_eq!(handles(&t.clips[0], &viewport()), [150.0, 280.0]);
    assert_eq!(hit(&t, &viewport(), 150.0, 5.0, LANE_H), Some((0, Part::FadeIn)));
    assert_eq!(hit(&t, &viewport(), 104.0, 5.0, LANE_H), Some((0, Part::Start)));
}

#[test]
fn outside_every_clip_is_empty_lane() {
    let t = track(0, 0);

    assert_eq!(hit(&t, &viewport(), 50.0, 40.0, LANE_H), None);
    assert_eq!(hit(&t, &viewport(), 200.0, 0.5, LANE_H), None);
}

#[test]
fn silence_clips_are_not_hit() {
    let mut t = Track::new("Voice");
    t.clips.push(Clip::silence(300, 0));

    assert_eq!(hit(&t, &viewport(), 100.0, 40.0, LANE_H), None);
}

#[test]
fn a_narrow_clip_is_all_body() {
    let v = Viewport { start: 0.0, frames_per_point: 20.0, width: 400.0 };

    assert_eq!(hit(&track(0, 0), &v, 5.5, 40.0, LANE_H), Some((0, Part::Body)));
}

fn on_volume() -> f32 {
    envelope_edit::y_of(Line::Volume, 1.0, LANE_H)
}

#[test]
fn a_press_on_the_line_at_a_clip_edge_trims_the_clip() {
    let t = track(0, 0);

    assert_eq!(target(&t, &viewport(), 102.0, on_volume(), LANE_H, false), Target::Clip(Some((0, Part::Start))));
    assert_eq!(target(&t, &viewport(), 298.0, on_volume(), LANE_H, false), Target::Clip(Some((0, Part::End))));
}

#[test]
fn a_press_on_the_line_away_from_the_edges_adds_a_point() {
    let t = track(0, 0);

    assert_eq!(
        target(&t, &viewport(), 200.0, on_volume(), LANE_H, false),
        Target::Envelope(envelope_edit::Hit { clip: 0, line: Line::Volume, point: None })
    );
}

#[test]
fn a_press_on_the_body_off_the_line_moves_the_clip() {
    assert_eq!(target(&track(0, 0), &viewport(), 200.0, 60.0, LANE_H, false), Target::Clip(Some((0, Part::Body))));
}

#[test]
fn a_point_at_a_clip_edge_is_grabbed_before_the_edge() {
    let mut t = track(0, 0);
    t.clips[0].volume.insert(2, 1.0);

    assert_eq!(
        target(&t, &viewport(), 102.0, on_volume(), LANE_H, false),
        Target::Envelope(envelope_edit::Hit { clip: 0, line: Line::Volume, point: Some(0) })
    );
}

#[test]
fn volume_fills_from_the_left_by_db() {
    assert_eq!(volume_frac(MIN_DB), 0.0);
    assert_eq!(volume_frac(MAX_DB), 1.0);
    assert_eq!(volume_frac(0.0), 0.8);
}

#[test]
fn pan_fills_from_the_centre() {
    assert_eq!(pan_span(0.0), [0.5, 0.5]);
    assert_eq!(pan_span(-100.0), [0.0, 0.5]);
    assert_eq!(pan_span(50.0), [0.5, 0.75]);
}

fn fade(len: u64, skip: u64) -> Fade {
    Fade { len, shape: FadeShape::Linear, skip }
}

#[test]
fn a_cut_fade_in_starts_part_way_up_its_curve() {
    let curve = fade_in_curve(fade(101, 50), 200, 4);
    assert_eq!(curve.first(), Some(&[0.0, 0.5]));
    assert_eq!(curve.last(), Some(&[51.0, 1.0]));
}

#[test]
fn a_fade_longer_than_its_clip_keeps_its_slope_and_stops_short() {
    let curve = fade_in_curve(fade(201, 0), 100, 4);
    assert_eq!(curve.first(), Some(&[0.0, 0.0]));
    assert_eq!(curve.last(), Some(&[100.0, 0.5]));
    let out = fade_out_curve(fade(201, 0), 100, 4);
    assert_eq!(out.first().map(|p| (p[0], (p[1] * 1000.0).round())), Some((0.0, 495.0)));
    assert_eq!(out.last(), Some(&[100.0, 0.0]));
}

#[test]
fn a_cut_fade_out_ends_above_silence_at_the_clip_end() {
    let out = fade_out_curve(fade(101, 50), 200, 4);
    assert_eq!(out.first(), Some(&[149.0, 1.0]));
    assert_eq!(out.last().map(|p| (p[0], (p[1] * 1000.0).round())), Some((200.0, 490.0)));
}

#[test]
fn a_fade_handle_sits_where_the_visible_curve_ends() {
    let mut t = track(0, 0);
    t.clips[0].fade_in = fade(80, 30);
    t.clips[0].fade_out = fade(500, 400);
    assert_eq!(handles(&t.clips[0], &viewport()), [150.0, 200.0]);
}

fn mixing_runtime() -> rune::Runtime<State> {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    let mut session = Session::empty(48_000, 2);
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.0; 480_000]]))));
    let mut track = Track::new("Voice");
    track.clips.push(Clip::whole(source, 48_000));
    session.tracks.push(track);
    s.multi.set_session(session, None);
    s.set_mode(Mode::Multitrack);
    let mut rt = rune::Runtime::new(s, crate::view::view, (1280.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(1.0);
    rt
}

fn rect(rt: &rune::Runtime<State>, key: &str) -> [f32; 4] {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).map_or([0.0; 4], |e| e.rect)
}

#[test]
fn a_press_on_a_clips_volume_line_adds_a_point_through_the_view() {
    let mut rt = mixing_runtime();
    let lane = rect(&rt, "lane-0");
    let x = lane[0] + rt.state.multi.viewport.x_of(96_000.0);
    let y = lane[1] + envelope_edit::y_of(Line::Volume, 1.0, LANE_H);

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(2.0);

    let points = rt.state.multi.session().map_or(0, |s| s.tracks[0].clips[0].volume.points.len());
    assert_eq!(points, 1);
    assert!(rt.state.multi.point.is_some());
}

#[test]
fn a_noise_reduction_slot_with_a_print_at_another_rate_names_the_fix() {
    let mut rt = mixing_runtime();
    let noise = Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(44_100, vec![vec![0.5; 44_100]])))), "Noise");
    let print = fm_studio_engine::NoisePrint::capture(&noise, fm_studio_engine::Span::between(0, 44_100)).map(Arc::new);
    let settings = crate::dialog::Values::of(crate::dialog::Kind::NoiseReduction);
    rt.state.multi.insert_effect(RackTarget::Track(0), 0, settings, print);
    rt.state.multi.rack = Some(RackTarget::Track(0));
    rt.invalidate();
    rt.frame(2.0);

    let slot = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("rack-slot-0"));
    assert_eq!(slot.and_then(|e| e.help).as_deref(), Some(multi::STALE_PRINT));
}

#[test]
fn the_fx_control_opens_and_closes_the_track_rack() {
    let mut rt = mixing_runtime();
    let fx = rect(&rt, "fx-0");
    let (x, y) = (fx[0] + fx[2] / 2.0, fx[1] + fx[3] / 2.0);

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(2.0);
    assert_eq!(rt.state.multi.rack, Some(RackTarget::Track(0)));
    assert!(rect(&rt, "rack")[2] > 0.0);

    let close = rect(&rt, "rack-close");
    rt.pointer_down(close[0] + 4.0, close[1] + 4.0);
    rt.pointer_up(close[0] + 4.0, close[1] + 4.0);
    rt.frame(3.0);
    assert_eq!(rt.state.multi.rack, None);
}

fn press(rt: &mut rune::Runtime<State>, key: &str, at: f64) {
    let r = rect(rt, key);
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(at);
}

fn bused_runtime() -> rune::Runtime<State> {
    let mut rt = mixing_runtime();
    let mut session = Session::clone(rt.state.multi.session().unwrap());
    session.buses.push(fm_studio_engine::Bus::new("Reverb"));
    let send = fm_studio_engine::BusSend { bus: 0, level: fm_studio_engine::db_to_gain(-12.0), pan: 0.0, pre_fader: true };
    session.tracks[0].sends.push(send);
    rt.state.multi.set_session(session, None);
    rt.invalidate();
    rt.frame(2.0);
    rt
}

#[test]
fn a_track_header_shows_its_sends() {
    let rt = bused_runtime();

    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Send Reverb -12.0 dB pre")));
}

#[test]
fn a_bus_row_mutes_and_opens_its_rack() {
    let mut rt = bused_runtime();
    assert!(rect(&rt, "bus-0")[3] > 0.0);

    press(&mut rt, "bus-mute-0", 3.0);
    press(&mut rt, "fx-bus-0", 4.0);

    assert_eq!(rt.state.multi.session().map(|s| s.buses[0].mute), Some(true));
    assert_eq!(rt.state.multi.rack, Some(RackTarget::Bus(0)));
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Reverb")));
}

#[test]
fn a_bus_volume_edit_changes_the_bus_gain() {
    let mut rt = bused_runtime();
    rt.state.multi.set_param(Param::BusVolume(0), -6.0);

    let gain = rt.state.multi.session().map(|s| s.buses[0].gain);

    assert_eq!(gain, Some(fm_studio_engine::db_to_gain(-6.0)));
    assert_eq!(multi::get_param(rt.state.multi.session().unwrap(), Param::BusVolume(0)), Some(-6.0));
}
