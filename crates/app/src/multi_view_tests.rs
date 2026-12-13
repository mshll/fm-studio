use super::*;
use crate::multi::track_height;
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

    assert_eq!(handles(&t.overlaps(), &t, 0, &viewport()), [150.0, 280.0]);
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
    assert_eq!(handles(&t.overlaps(), &t, 0, &viewport()), [150.0, 200.0]);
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

    let key = slot_key(&rt, RackTarget::Track(0), "slot", 0);
    let slot = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key.as_str()));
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

    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Send Reverb -12 dB pre")));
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

fn amplify(db: f32) -> fm_studio_engine::EffectSettings {
    let mut settings = fm_studio_engine::EffectSettings::of(fm_studio_engine::EffectKind::Amplify);
    settings.values[..2].fill(db);
    settings
}

fn rack_runtime(target: RackTarget) -> rune::Runtime<State> {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    let mut session = Session::empty(48_000, 2);
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.3; 4_800]]))));
    let mut track = Track::new("Voice");
    track.clips.push(Clip::whole(source, 0));
    session.tracks.push(track);
    session.buses.push(Bus::new("Reverb"));
    let limiter = fm_studio_engine::EffectSettings::of(fm_studio_engine::EffectKind::Limiter);
    for settings in [amplify(12.0), limiter, amplify(-3.0)] {
        session.insert_slot(target, usize::MAX, settings, None);
    }
    s.multi.set_session(session, None);
    s.set_mode(Mode::Multitrack);
    s.multi.rack = Some(target);
    let mut rt = rune::Runtime::new(s, crate::view::view, (1280.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(1.0);
    rt
}

#[test]
fn a_tall_lane_moves_the_volume_line_down_and_keeps_the_fade_handles_on_top() {
    let t = track(0, 0);
    let line = envelope_edit::y_of(Line::Volume, 1.0, 200.0);

    assert_eq!(
        target(&t, &viewport(), 200.0, line, 200.0, false),
        Target::Envelope(envelope_edit::Hit { clip: 0, line: Line::Volume, point: None })
    );
    assert_eq!(target(&t, &viewport(), 200.0, on_volume(), 200.0, false), Target::Clip(Some((0, Part::Body))));
    assert_eq!(hit(&t, &viewport(), 110.0, 5.0, 200.0), Some((0, Part::FadeIn)));
    assert_eq!(hit(&t, &viewport(), 200.0, 150.0, 200.0), Some((0, Part::Body)));
}

#[test]
fn a_collapsed_lane_offers_only_the_clip_body_and_edges() {
    let t = track(0, 0);
    let h = track_height::MIN_H;

    assert_eq!(hit(&t, &viewport(), 110.0, 5.0, h), Some((0, Part::Body)));
    assert_eq!(hit(&t, &viewport(), 102.0, 5.0, h), Some((0, Part::Start)));
    assert_eq!(target(&t, &viewport(), 200.0, envelope_edit::y_of(Line::Volume, 1.0, h), h, false), Target::Clip(Some((0, Part::Body))));
}

fn height(rt: &rune::Runtime<State>, row: Row) -> fm_studio_engine::Height {
    rt.state.multi.session().and_then(|s| row.height(s)).unwrap_or_default()
}

fn drag(rt: &mut rune::Runtime<State>, key: &str, dy: f32, at: f64) {
    let r = rect(rt, key);
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_down(x, y);
    rt.pointer_move(x, y + dy);
    rt.pointer_up(x, y + dy);
    rt.frame(at);
}

#[test]
fn dragging_a_track_handle_resizes_the_row_without_an_undo_step() {
    let mut rt = mixing_runtime();

    drag(&mut rt, "resize-0", 60.0, 2.0);

    assert_eq!(height(&rt, Row::Track(0)), fm_studio_engine::Height { px: Some(136.0), collapsed: false });
    assert_eq!(rect(&rt, "track-0")[3], 136.0);
    assert!(rt.state.multi.is_dirty());
    assert!(!rt.state.multi.can_undo());
}

#[test]
fn dragging_the_master_handle_up_grows_the_master() {
    let mut rt = mixing_runtime();

    drag(&mut rt, "resize-master", -40.0, 2.0);

    assert_eq!(height(&rt, Row::Master).px, Some(88.0));
    assert_eq!(rect(&rt, "meter")[3], 88.0);
}

#[test]
fn the_chevron_collapses_a_track_to_its_name_row_and_expands_it_again() {
    let mut rt = mixing_runtime();

    press(&mut rt, "collapse-0", 2.0);
    assert!(height(&rt, Row::Track(0)).collapsed);
    assert_eq!(rect(&rt, "track-0")[3], track_height::MIN_H);
    assert_eq!(rect(&rt, "volume-0")[2], 0.0);
    assert!(rt.state.multi.is_dirty());

    press(&mut rt, "collapse-0", 3.0);
    assert!(!height(&rt, Row::Track(0)).collapsed);
    assert_eq!(rect(&rt, "track-0")[3], LANE_H);
}

#[test]
fn dragging_a_collapsed_rows_handle_expands_it() {
    let mut rt = mixing_runtime();
    press(&mut rt, "collapse-0", 2.0);

    drag(&mut rt, "resize-0", 30.0, 3.0);

    assert_eq!(height(&rt, Row::Track(0)), fm_studio_engine::Height { px: Some(60.0), collapsed: false });
}

#[test]
fn a_press_on_the_volume_line_of_a_tall_lane_adds_a_point() {
    let mut rt = mixing_runtime();
    rt.state.multi.begin_resize(Row::Track(0));
    rt.state.multi.resize_by(124.0);
    rt.state.multi.end_resize(false);
    rt.invalidate();
    rt.frame(2.0);
    let lane = rect(&rt, "lane-0");
    let x = lane[0] + rt.state.multi.viewport.x_of(96_000.0);
    let y = lane[1] + envelope_edit::y_of(Line::Volume, 1.0, 200.0);

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(3.0);

    let points = rt.state.multi.session().map_or(0, |s| s.tracks[0].clips[0].volume.points.len());
    assert_eq!(points, 1);
}

fn rows_runtime(tracks: usize) -> rune::Runtime<State> {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    let mut session = Session::empty(48_000, 2);
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.0; 480_000]]))));
    for t in 0..tracks {
        let mut track = Track::new(format!("Track {t}"));
        track.clips.push(Clip::whole(source.clone(), 48_000));
        session.tracks.push(track);
    }
    session.buses.push(Bus::new("Reverb"));
    s.multi.set_session(session, None);
    s.set_mode(Mode::Multitrack);
    let mut rt = rune::Runtime::new(s, crate::view::view, (1280.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(1.0);
    rt
}

fn order(rt: &rune::Runtime<State>, target: RackTarget) -> Vec<u64> {
    rt.state.multi.session().and_then(|s| s.rack(target)).map_or_else(Vec::new, |r| r.slots.iter().map(|x| x.id).collect())
}

fn has(rt: &rune::Runtime<State>, key: &str) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some(key))
}

fn hold_and_drag(rt: &mut rune::Runtime<State>, key: &str, dy: f32, at: f64) -> (f32, f32) {
    let r = rect(rt, key);
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_down(x, y);
    rt.pointer_move(x, y + dy / 2.0);
    rt.pointer_move(x, y + dy);
    rt.frame(at);
    (x, y + dy)
}

fn drag_row(rt: &mut rune::Runtime<State>, key: &str, dy: f32, at: f64) {
    let (x, y) = hold_and_drag(rt, key, dy, at);
    rt.pointer_up(x, y);
    rt.frame(at + 1.0);
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; 4_800 * 2];
    fm_studio_engine::Renderer::new(session, 0, 2).expect("renders").render(&mut out);
    out
}

#[test]
fn dragging_a_rack_slot_past_the_next_moves_it_in_one_undo_step() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);
    let original = Session::clone(rt.state.multi.session().unwrap());
    assert!(!rt.state.multi.can_undo());

    let key = slot_key(&rt, target, "slot", 0);
    let (x, y) = hold_and_drag(&mut rt, &key, 45.0, 2.0);
    assert!(has(&rt, "rack-insert"));
    rt.pointer_up(x, y);
    rt.frame(3.0);

    assert_eq!(order(&rt, target), [before[1], before[0], before[2]]);
    assert_eq!(rt.state.multi.rack_drag, None);
    assert!(!has(&rt, "rack-insert"));
    let mut moved = original.clone();
    moved.move_slot(target, before[0], 1);
    let result = rendered(rt.state.multi.session().unwrap());
    assert_eq!(result, rendered(&moved));
    assert_ne!(result, rendered(&original));
    rt.state.multi.undo();
    assert_eq!(order(&rt, target), before);
    assert!(!rt.state.multi.can_undo());
}

#[test]
fn a_rack_slot_drags_to_the_top_and_to_the_end() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);

    let key = slot_key(&rt, target, "slot", 2);
    drag_row(&mut rt, &key, -200.0, 2.0);
    assert_eq!(order(&rt, target), [before[2], before[0], before[1]]);

    let key = slot_key(&rt, target, "slot", 0);
    drag_row(&mut rt, &key, 200.0, 4.0);
    assert_eq!(order(&rt, target), before);
}

#[test]
fn escape_during_a_rack_drag_moves_nothing() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);

    let key = slot_key(&rt, target, "slot", 0);
    let (x, y) = hold_and_drag(&mut rt, &key, 45.0, 2.0);
    assert!(has(&rt, "rack-insert"));
    rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() });
    rt.frame(3.0);
    rt.pointer_up(x, y);
    rt.frame(4.0);

    assert_eq!(order(&rt, target), before);
    assert_eq!(rt.state.multi.rack_drag, None);
    assert!(!has(&rt, "rack-insert"));
    assert!(!rt.state.multi.can_undo());
}

#[test]
fn a_click_on_a_rack_slot_still_opens_its_editor() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);

    let key = slot_key(&rt, target, "slot", 0);
    press(&mut rt, &key, 2.0);

    assert!(rt.state.dialog.is_some());
    assert_eq!(order(&rt, target), before);
    assert_eq!(rt.state.multi.rack_drag, None);
}

fn right_click(rt: &mut rune::Runtime<State>, key: &str, at: f64) -> rune::PopupMenu {
    let r = rect(rt, key);
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(at);
    rt.popup_menu().cloned().expect("a slot menu")
}

fn enabled(menu: &rune::PopupMenu) -> [bool; 2] {
    ["up", "down"].map(|id| menu.find(id).is_some_and(|item| item.is_enabled()))
}

#[test]
fn a_slot_menu_moves_only_where_there_is_room() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);

    let (first, last) = (slot_key(&rt, target, "slot", 0), slot_key(&rt, target, "slot", 2));
    assert_eq!(enabled(&right_click(&mut rt, &first, 2.0)), [false, true]);
    rt.resolve_popup(None).unwrap();
    assert_eq!(enabled(&right_click(&mut rt, &last, 3.0)), [true, false]);
    rt.resolve_popup(None).unwrap();

    rack_view::slot_pick(&mut rt.state, target, before[0], 0, "up");
    rack_view::slot_pick(&mut rt.state, target, before[2], 2, "down");
    assert_eq!(order(&rt, target), before);
    assert!(!rt.state.multi.can_undo());
}

#[test]
fn move_down_in_a_slot_menu_moves_it_one_place_in_one_undo_step() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);

    let key = slot_key(&rt, target, "slot", 0);
    right_click(&mut rt, &key, 2.0);
    rt.resolve_popup(Some("down")).unwrap();
    rt.frame(3.0);

    assert_eq!(order(&rt, target), [before[1], before[0], before[2]]);
    rt.state.multi.undo();
    assert_eq!(order(&rt, target), before);
    assert!(!rt.state.multi.can_undo());
}

#[test]
fn the_menu_key_and_shift_f10_open_a_focused_slots_menu() {
    let mut rt = rack_runtime(RackTarget::Track(0));
    let first = slot_key(&rt, RackTarget::Track(0), "slot", 0);
    let keys = [
        rune::KeyEvent { key: rune::Key::ContextMenu, mods: rune::Mods::default() },
        rune::KeyEvent { key: rune::Key::Function(10), mods: rune::Mods { shift: true, ..rune::Mods::default() } },
    ];

    for (n, key) in keys.into_iter().enumerate() {
        rt.update(|_, tx| tx.focus(first.as_str(), true));
        rt.frame(2.0 + n as f64);
        rt.key(key);
        rt.frame(2.5 + n as f64);

        let menu = rt.popup_menu().cloned().expect("a slot menu");
        assert_eq!(enabled(&menu), [false, true]);
        rt.resolve_popup(None).unwrap();
    }
}

#[test]
fn bus_and_master_racks_reorder_by_drag() {
    for target in [RackTarget::Bus(0), RackTarget::Master] {
        let mut rt = rack_runtime(target);
        let before = order(&rt, target);

        let key = slot_key(&rt, target, "slot", 0);
        drag_row(&mut rt, &key, 45.0, 2.0);

        assert_eq!(order(&rt, target), [before[1], before[0], before[2]], "{target:?}");
        rt.state.multi.undo();
        assert_eq!(order(&rt, target), before, "{target:?}");
    }
}

#[test]
fn a_dropped_rack_slot_plays_in_its_new_order_at_once() {
    const BLOCK: usize = 512;
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let (player, mut pull) = fm_studio_engine::Player::manual(48_000, 2);
    rt.state.player = Some(player);
    multi::sync_player(&mut rt.state);
    let original = Session::clone(rt.state.multi.session().unwrap());
    rt.state.player.as_mut().expect("player").play(0);
    let mut out = vec![0.0; BLOCK * 2];
    while !pull.ready() {
        std::thread::yield_now();
    }
    pull.fill(&mut out);

    let key = slot_key(&rt, target, "slot", 0);
    drag_row(&mut rt, &key, 45.0, 2.0);
    let at = rt.state.player.as_ref().expect("player").position();
    while !pull.ready() {
        std::thread::yield_now();
    }
    pull.fill(&mut out);

    let block = |session: &Session| {
        let mut want = vec![0.0; BLOCK * 2];
        fm_studio_engine::Renderer::new(session, at, 2).expect("renders").render(&mut want);
        want
    };
    assert_eq!(out, block(rt.state.multi.session().unwrap()));
    assert_ne!(out, block(&original));
    rt.state.stop();
}

#[test]
fn a_drag_that_stays_on_its_own_row_moves_nothing() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);

    let key = slot_key(&rt, target, "slot", 1);
    let (x, y) = hold_and_drag(&mut rt, &key, 10.0, 2.0);
    assert!(!has(&rt, "rack-insert"));
    rt.pointer_up(x, y);
    rt.frame(3.0);

    assert_eq!(order(&rt, target), before);
    assert!(!rt.state.multi.can_undo());
}

#[test]
fn move_up_in_a_slot_menu_moves_it_one_place_in_one_undo_step() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);

    let key = slot_key(&rt, target, "slot", 2);
    right_click(&mut rt, &key, 2.0);
    rt.resolve_popup(Some("up")).unwrap();
    rt.frame(3.0);

    assert_eq!(order(&rt, target), [before[0], before[2], before[1]]);
    rt.state.multi.undo();
    assert_eq!(order(&rt, target), before);
}

#[test]
fn fitting_shares_the_measured_tracks_area_between_the_rows() {
    let mut rt = rows_runtime(6);
    let area = rt.state.multi.tracks_h;
    assert_eq!(area, rect(&rt, "tracks")[3]);

    rt.state.multi.fit_tracks();
    rt.invalidate();
    rt.frame(2.0);

    let rows: f32 = (0..6).map(|t| rect(&rt, &format!("track-{t}"))[3] + 1.0).sum::<f32>() + rect(&rt, "bus-0")[3] + 1.0;
    assert!(rows <= area && rows > area - 7.0, "{rows} of {area}");
}

fn wheel_over(rt: &mut rune::Runtime<State>, key: &str, mods: rune::Mods, dy: f32, at: f64) {
    let r = rect(rt, key);
    rt.wheel_event(rune::WheelEvent::new(0.0, dy).at(r[0] + 200.0, r[1] + 10.0).mods(mods));
    rt.frame(at);
}

#[test]
fn a_wheel_over_a_header_scrolls_the_tracks() {
    let mut rt = rows_runtime(12);
    rt.set_wheel_glide(false);
    let top = rect(&rt, "track-0")[1];

    let name = rect(&rt, "collapse-3");
    rt.wheel_event(rune::WheelEvent::new(0.0, -120.0).at(name[0] + 60.0, name[1]));
    rt.frame(2.0);
    assert!(rect(&rt, "track-0")[1] < top);
}

#[test]
fn a_plain_wheel_over_a_lane_scrolls_the_tracks_and_keeps_the_zoom() {
    let mut rt = rows_runtime(12);
    rt.set_wheel_glide(false);
    let top = rect(&rt, "track-0")[1];
    let (zoom, start) = (rt.state.multi.viewport.frames_per_point, rt.state.multi.viewport.start);
    assert_eq!(rect(&rt, "track-11")[3], LANE_H);

    wheel_over(&mut rt, "lane-3", rune::Mods::default(), -120.0, 2.0);

    assert!(rect(&rt, "track-0")[1] < top);
    assert_eq!((rt.state.multi.viewport.frames_per_point, rt.state.multi.viewport.start), (zoom, start));
}

#[test]
fn ctrl_wheel_over_a_lane_zooms_time_and_keeps_the_tracks_still() {
    let mut rt = rows_runtime(12);
    rt.set_wheel_glide(false);
    let top = rect(&rt, "track-0")[1];
    let zoom = rt.state.multi.viewport.frames_per_point;

    wheel_over(&mut rt, "lane-3", rune::Mods { cmd: true, ctrl: true, ..rune::Mods::default() }, 120.0, 2.0);

    assert!(rt.state.multi.viewport.frames_per_point < zoom);
    assert_eq!(rect(&rt, "track-0")[1], top);
}

#[test]
fn shift_wheel_over_a_lane_scrolls_time() {
    let mut rt = rows_runtime(12);
    rt.set_wheel_glide(false);
    rt.state.multi.viewport.zoom_at(0.0, 0.1, rt.state.multi.extent());
    rt.frame(2.0);
    let (zoom, start) = (rt.state.multi.viewport.frames_per_point, rt.state.multi.viewport.start);

    wheel_over(&mut rt, "lane-3", rune::Mods { shift: true, ..rune::Mods::default() }, -120.0, 3.0);

    assert!(rt.state.multi.viewport.start > start);
    assert_eq!(rt.state.multi.viewport.frames_per_point, zoom);
}

#[test]
fn alt_wheel_over_a_lane_zooms_the_track_heights() {
    let mut rt = rows_runtime(3);
    rt.set_wheel_glide(false);
    let alt = rune::Mods { alt: true, ..rune::Mods::default() };

    wheel_over(&mut rt, "lane-1", alt, 120.0, 2.0);
    assert!(rect(&rt, "track-0")[3] > LANE_H);

    wheel_over(&mut rt, "lane-1", alt, -120.0, 3.0);
    wheel_over(&mut rt, "lane-1", alt, -120.0, 4.0);
    assert!(rect(&rt, "track-0")[3] < LANE_H);
}

#[test]
fn a_plain_wheel_over_the_ruler_zooms_time() {
    let mut rt = rows_runtime(3);
    rt.set_wheel_glide(false);
    let zoom = rt.state.multi.viewport.frames_per_point;

    wheel_over(&mut rt, "multi-ruler", rune::Mods::default(), 120.0, 2.0);

    assert!(rt.state.multi.viewport.frames_per_point < zoom);
}

fn slot_key(rt: &rune::Runtime<State>, target: RackTarget, part: &str, i: usize) -> String {
    format!("rack-{part}-{}", order(rt, target)[i])
}

fn focused_slot(rt: &rune::Runtime<State>, target: RackTarget) -> Option<(u64, String)> {
    let elements = rt.elements();
    let rack = format!("{}/", elements.iter().find(|e| e.key.as_deref() == Some("rack"))?.path);
    let rows: Vec<String> = elements
        .iter()
        .filter(|e| e.role == "checkbox" && e.path.starts_with(&rack))
        .filter_map(|e| e.path.rsplit_once('/').map(|(row, _)| format!("{row}/")))
        .collect();
    let focused = elements.iter().find(|e| e.focused)?;
    let row = rows.iter().position(|r| focused.path.starts_with(r))?;
    Some((order(rt, target)[row], focused.label.clone()?))
}

fn press_focused(rt: &mut rune::Runtime<State>, key: &str, at: f64) {
    let key = key.to_string();
    rt.update(|_, tx| tx.focus(key, true));
    rt.frame(at);
    rt.key(rune::KeyEvent { key: rune::Key::Text(" ".into()), mods: rune::Mods::default() });
    rt.frame(at + 0.5);
}

#[test]
fn move_down_keeps_focus_on_the_moved_effect() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);

    let key = slot_key(&rt, target, "down", 0);
    press_focused(&mut rt, &key, 2.0);

    assert_eq!(order(&rt, target), [before[1], before[0], before[2]]);
    assert_eq!(focused_slot(&rt, target), Some((before[0], "Move down".to_string())));
}

#[test]
fn move_down_into_last_place_hands_focus_to_move_up() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);

    let key = slot_key(&rt, target, "down", 1);
    press_focused(&mut rt, &key, 2.0);

    assert_eq!(order(&rt, target), [before[0], before[2], before[1]]);
    assert_eq!(focused_slot(&rt, target), Some((before[1], "Move up".to_string())));
}

#[test]
fn move_up_into_first_place_hands_focus_to_move_down() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);

    let key = slot_key(&rt, target, "up", 1);
    press_focused(&mut rt, &key, 2.0);

    assert_eq!(order(&rt, target), [before[1], before[0], before[2]]);
    assert_eq!(focused_slot(&rt, target), Some((before[1], "Move down".to_string())));
}

#[test]
fn move_up_in_a_slot_menu_keeps_focus_on_the_moved_effect() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);
    let key = slot_key(&rt, target, "slot", 2);
    rt.update(|_, tx| tx.focus(key, true));
    rt.frame(2.0);

    rt.key(rune::KeyEvent { key: rune::Key::ContextMenu, mods: rune::Mods::default() });
    rt.frame(2.5);
    rt.resolve_popup(Some("up")).unwrap();
    rt.frame(3.0);

    assert_eq!(order(&rt, target), [before[0], before[2], before[1]]);
    assert_eq!(focused_slot(&rt, target), Some((before[2], "Amplify".to_string())));
}

fn labelled_key(rt: &rune::Runtime<State>, label: &str) -> Option<String> {
    rt.elements().into_iter().find(|e| e.label.as_deref() == Some(label)).and_then(|e| e.key)
}

#[test]
fn a_rack_drag_keeps_each_effects_controls_keyed_to_it() {
    let target = RackTarget::Track(0);
    let mut rt = rack_runtime(target);
    let before = order(&rt, target);
    let held = labelled_key(&rt, "Hard Limiter");

    let key = slot_key(&rt, target, "slot", 0);
    drag_row(&mut rt, &key, 45.0, 2.0);

    assert_eq!(order(&rt, target), [before[1], before[0], before[2]]);
    assert_eq!(labelled_key(&rt, "Hard Limiter"), held);
}

fn swipe_over(rt: &mut rune::Runtime<State>, key: &str, mods: rune::Mods, dys: &[f32], at: f64) {
    let r = rect(rt, key);
    for &dy in dys {
        rt.wheel_event(rune::WheelEvent::new(0.0, dy).at(r[0] + 200.0, r[1] + 10.0).mods(mods).precise(true));
    }
    rt.frame(at);
}

#[test]
fn a_trackpad_swipe_over_the_ruler_zooms_by_its_distance_not_its_event_count() {
    let mut rt = rows_runtime(3);
    rt.set_wheel_glide(false);
    let zoom = rt.state.multi.viewport.frames_per_point;

    swipe_over(&mut rt, "multi-ruler", rune::Mods::default(), &[4.0; 10], 2.0);

    let ratio = rt.state.multi.viewport.frames_per_point / zoom;
    assert!((ratio - 0.8).abs() < 0.01, "{ratio}");
}

#[test]
fn an_empty_gesture_event_over_the_ruler_or_a_lane_zooms_nothing() {
    let mut rt = rows_runtime(3);
    rt.set_wheel_glide(false);
    let zoom = rt.state.multi.viewport.frames_per_point;
    let height = rect(&rt, "track-0")[3];

    let mods = [
        rune::Mods::default(),
        rune::Mods { alt: true, ..rune::Mods::default() },
        rune::Mods { cmd: true, ctrl: true, ..rune::Mods::default() },
    ];
    for (n, (key, mods)) in ["multi-ruler", "lane-1", "lane-1"].into_iter().zip(mods).enumerate() {
        let r = rect(&rt, key);
        for phase in [rune::GesturePhase::Began, rune::GesturePhase::Ended] {
            rt.wheel_event(rune::WheelEvent::new(0.0, 0.0).at(r[0] + 200.0, r[1] + 10.0).mods(mods).precise(true).phase(phase));
        }
        rt.frame(2.0 + n as f64);
    }

    assert_eq!(rt.state.multi.viewport.frames_per_point, zoom);
    assert_eq!(rect(&rt, "track-0")[3], height);
}

#[test]
fn an_alt_trackpad_swipe_over_a_lane_zooms_the_heights_by_its_distance() {
    let mut rt = rows_runtime(3);
    rt.set_wheel_glide(false);

    swipe_over(&mut rt, "lane-1", rune::Mods { alt: true, ..rune::Mods::default() }, &[4.0; 10], 2.0);

    let ratio = rect(&rt, "track-0")[3] / LANE_H;
    assert!((ratio - 1.25).abs() < 0.03, "{ratio}");
}

#[test]
fn the_master_volume_ends_with_the_track_toggles_inside_the_header() {
    let rt = mixing_runtime();
    let volume = rect(&rt, "master-volume");
    let arm = rect(&rt, "arm-0");

    assert_eq!(volume[2], VOLUME_W);
    assert!(volume[0] + volume[2] <= HEADER_W);
    assert_eq!(volume[0] + volume[2], arm[0] + arm[2]);
}

fn label_overlaps(labels: &[(f32, String)]) -> bool {
    labels.windows(2).any(|w| w[0].0 + meter_label_w(&w[0].1) + METER_LABEL_GAP > w[1].0)
}

fn texts(labels: &[(f32, String)]) -> Vec<&str> {
    labels.iter().map(|l| l.1.as_str()).collect()
}

#[test]
fn a_wide_meter_labels_every_tick() {
    let labels = meter_labels(1000.0);

    assert_eq!(texts(&labels), ["-48", "-36", "-24", "-12", "-6", "0"]);
    assert!(!label_overlaps(&labels));
}

#[test]
fn a_narrow_meter_drops_the_labels_that_would_collide_and_keeps_zero() {
    let labels = meter_labels(214.0);

    assert_eq!(texts(&labels), ["-48", "-36", "-24", "-12", "0"]);
    assert!(!label_overlaps(&labels));
}

#[test]
fn a_tiny_meter_keeps_zero_without_overlap() {
    let labels = meter_labels(40.0);

    assert_eq!(texts(&labels), ["-48", "0"]);
    assert!(!label_overlaps(&labels));
}

fn layered(crossfade: bool) -> Track {
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.0; 200]]))));
    let mut t = Track::new("Voice");
    t.clips.push(Clip::whole(source.clone(), 100));
    let mut front = Clip { z: 1, ..Clip::whole(source, 250) };
    front.set_crossfade(crossfade);
    t.clips.push(front);
    t
}

#[test]
fn the_front_clip_takes_presses_where_clips_overlap() {
    let t = layered(false);

    assert_eq!(hit(&t, &viewport(), 275.0, 40.0, LANE_H), Some((1, Part::Body)));
    assert_eq!(hit(&t, &viewport(), 200.0, 40.0, LANE_H), Some((0, Part::Body)));
}

#[test]
fn both_crossfade_handles_stay_reachable_over_the_overlap() {
    let t = layered(true);

    assert_eq!(handles(&t.overlaps(), &t, 0, &viewport())[1], 250.0);
    assert_eq!(handles(&t.overlaps(), &t, 1, &viewport())[0], 300.0);
    assert_eq!(hit(&t, &viewport(), 300.0, 5.0, LANE_H), Some((1, Part::FadeIn)));
    assert_eq!(hit(&t, &viewport(), 250.0, 5.0, LANE_H), Some((0, Part::FadeOut)));
}

#[test]
fn the_front_clip_draws_the_back_clips_curve_and_audio_over_the_crossfade() {
    let t = layered(true);
    let order = t.front_order();
    let overlaps = t.overlaps();
    let handles = lane_handles(&t, &overlaps, &viewport());
    let layers = Layers { order: &order, overlaps, handles, highlighted: None };

    let front = partners(&t, 1, &layers);
    let below = under(&t, 1, &layers);

    let span = Span { start: 250, end: 300 };
    assert_eq!(front.iter().map(|p| (p.span, p.front_rising, p.complement)).collect::<Vec<_>>(), [(span, true, false)]);
    let drawn = layers.handles.iter().filter(|h| h.drawer == 1).map(|h| (h.clip, h.edge, h.x)).collect::<Vec<_>>();
    assert!(drawn.contains(&(0, Edge::End, 250.0)) && drawn.contains(&(1, Edge::Start, 300.0)), "{drawn:?}");
    assert_eq!(below.iter().map(|u| (u.at, u.from, u.to)).collect::<Vec<_>>(), [(100, 250, 300)]);
    assert!(partners(&t, 0, &layers).is_empty());
    assert!(under(&t, 0, &layers).is_empty());
}

#[test]
fn a_covered_clips_handle_inside_the_front_clips_body_takes_no_press() {
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.0; 200]]))));
    let mut t = Track::new("Voice");
    let mut back = Clip::whole(source.clone(), 100);
    back.fade_in = Fade { len: 80, shape: FadeShape::Linear, skip: 0 };
    t.clips.push(back);
    t.clips.push(Clip { z: 1, len: 100, ..Clip::whole(source, 150) });

    assert_eq!(handles(&t.overlaps(), &t, 0, &viewport())[0], 180.0);
    assert_eq!(hit(&t, &viewport(), 180.0, 5.0, LANE_H), Some((1, Part::Body)));
    assert_eq!(hit(&t, &viewport(), 104.0, 5.0, LANE_H), Some((0, Part::Start)));
}

#[test]
fn clips_draw_from_the_back_to_the_front() {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    let mut session = Session::empty(48_000, 2);
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.0; 96_000]]))));
    let mut track = Track::new("Voice");
    for (at, z) in [(0, 2), (1_000, 0), (2_000, 1)] {
        track.clips.push(Clip { z, ..Clip::whole(source.clone(), at) });
    }
    session.tracks.push(track);
    s.multi.set_session(session, None);
    s.set_mode(Mode::Multitrack);
    let mut rt = rune::Runtime::new(s, crate::view::view, (1280.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt.frame(1.0);

    let drawn: Vec<String> = rt.elements().into_iter().filter_map(|e| e.key.filter(|k| k.starts_with("clip-0-"))).collect();
    assert_eq!(drawn, ["clip-0-1", "clip-0-2", "clip-0-0"]);
}

#[test]
fn a_press_on_a_crossfade_handle_drawn_over_a_clip_inside_the_back_one_edits_the_back_clip() {
    let peaks = |frames: usize| Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.5; frames]]))));
    let mut t = Track::new("t");
    let mut e = Clip::whole(peaks(200), 300);
    e.fade_out = Fade { len: 50, shape: FadeShape::Linear, skip: 0 };
    t.clips = vec![Clip { z: 0, ..Clip::whole(peaks(1000), 0) }, Clip { z: 1, ..e }, Clip { z: 2, ..Clip::whole(peaks(1000), 400) }];
    let v = Viewport { start: 0.0, frames_per_point: 1.0, width: 2000.0 };

    assert_eq!(hit(&t, &v, 400.0, 5.0, LANE_H), Some((0, Part::FadeOut)));
    let handles = lane_handles(&t, &t.overlaps(), &v);
    assert!(handles.iter().all(|h| (h.clip, h.edge) != (1, Edge::End)), "{handles:?}");
}
