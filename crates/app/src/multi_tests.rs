use super::*;
use crate::keys::VerticalZoom;
use crate::multi::envelope_edit::{Hit, Line, y_of};
use fm_studio_engine::Height;
use fm_studio_engine::{AudioData, ImportedEffect, Join, Track, load_session};

fn peaks(rate: u32, frames: usize) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(rate, vec![vec![0.5; frames]]))))
}

fn session(tracks: usize) -> Session {
    let mut s = Session::empty(NEW_RATE, NEW_CHANNELS);
    for i in 0..tracks {
        s.tracks.push(Track::new(format!("Track {}", i + 1)));
    }
    s
}

fn multi(session: Session) -> Multi {
    let mut m = Multi::new();
    m.set_session(session, None);
    m
}

fn clip(peaks: Arc<Peaks>, at: u64) -> Clip {
    Clip::whole(peaks, at)
}

#[test]
fn a_new_session_document_is_clean() {
    let m = multi(session(2));

    assert!(!m.is_dirty());
    assert!(!m.can_undo());
    assert_eq!(m.name().as_deref(), Some("Untitled Session"));
}

#[test]
fn armed_lists_the_armed_tracks_in_order() {
    let mut s = session(3);
    s.tracks[0].armed = true;
    s.tracks[2].armed = true;

    assert_eq!(multi(s).armed(), vec![0, 2]);
}

#[test]
fn a_recording_lands_on_every_listed_track_in_one_undo_step() {
    let mut m = multi(session(3));

    m.record(peaks(NEW_RATE, 100), 50, &[0, 2], 0.0, true).expect("placed");

    let s = m.session().cloned().unwrap_or_else(|| Arc::new(session(0)));
    assert_eq!(s.tracks[0].clips.iter().filter(|c| c.source.is_some()).map(|c| (c.at, c.len)).collect::<Vec<_>>(), vec![(50, 100)]);
    assert!(s.tracks[1].clips.is_empty());
    assert_eq!(s.tracks[2].clips.iter().filter(|c| c.source.is_some()).count(), 1);
    m.undo();
    assert!(!m.can_undo());
    assert!(!m.is_dirty());
}

#[test]
fn a_recording_ignores_tracks_that_do_not_exist() {
    let mut m = multi(session(1));

    m.record(peaks(NEW_RATE, 10), 0, &[4], 0.0, true).expect("placed");

    assert!(!m.can_undo());
}

#[test]
fn toggles_flip_one_flag_and_undo_restores_it() {
    let mut m = multi(session(2));

    m.toggle(1, Toggle::Solo);
    assert!(m.session().is_some_and(|s| s.tracks[1].solo && !s.tracks[0].solo));
    m.undo();
    assert!(m.session().is_some_and(|s| !s.tracks[1].solo));
}

#[test]
fn deleting_removes_the_selected_clip_and_clears_the_selection() {
    let mut s = session(2);
    s.place(1, clip(peaks(NEW_RATE, 100), 0));
    let mut m = multi(s);
    m.selected = Some((1, 0));

    assert!(m.delete_clip());

    assert!(m.session().is_some_and(|s| s.tracks[1].clips.is_empty()));
    assert_eq!(m.selected, None);
}

#[test]
fn deleting_with_no_selected_clip_does_nothing() {
    let mut m = multi(session(1));

    assert!(!m.delete_clip());
    assert!(!m.can_undo());
}

#[test]
fn undo_drops_a_selected_clip_that_no_longer_exists() {
    let mut m = multi(session(1));
    m.record(peaks(NEW_RATE, 10), 0, &[0], 0.0, true).expect("placed");
    m.selected = Some((0, 0));

    m.undo();

    assert_eq!(m.selected, None);
}

#[test]
fn volume_reads_and_writes_in_db() {
    let mut s = session(1);
    set_param(&mut s, Param::Volume(0), -6.0);

    assert!((s.tracks[0].gain - 0.501_187).abs() < 1e-5);
    assert_eq!(get_param(&s, Param::Volume(0)), Some(-6.0));
}

#[test]
fn volume_clamps_to_its_range() {
    let mut s = session(1);
    set_param(&mut s, Param::Master, 40.0);

    assert_eq!(get_param(&s, Param::Master), Some(MAX_DB));
}

#[test]
fn pan_is_stored_as_minus_one_to_one() {
    let mut s = session(1);
    set_param(&mut s, Param::Pan(0), -150.0);

    assert_eq!(s.tracks[0].pan, -1.0);
    assert_eq!(get_param(&s, Param::Pan(0)), Some(-100.0));
}

#[test]
fn setting_the_same_value_adds_no_undo_step() {
    let mut m = multi(session(1));

    m.set_param(Param::Volume(0), 0.0);

    assert!(!m.can_undo());
}

#[test]
fn a_mixer_drag_previews_then_commits_once() {
    let mut m = multi(session(1));

    m.press_param(Param::Volume(0));
    m.drag_param(-30.0);
    m.drag_param(-60.0);

    assert!(!m.can_undo());
    assert_eq!(m.shown().and_then(|s| get_param(s, Param::Volume(0))), Some(-6.0));
    m.release_param(false);
    assert!(m.can_undo());
    assert_eq!(m.session().and_then(|s| get_param(s, Param::Volume(0))), Some(-6.0));
}

#[test]
fn a_rack_output_drag_previews_then_commits_once() {
    let mut m = multi(session(1));
    let output = Param::RackOutput(RackTarget::Track(0));

    m.press_param(output);
    m.drag_param(-60.0);
    assert!(!m.can_undo());
    m.release_param(false);

    assert!(m.can_undo());
    assert_eq!(m.session().and_then(|s| get_param(s, output)), Some(-6.0));
}

#[test]
fn a_slotless_rack_with_an_output_gain_is_custom() {
    let mut m = multi(session(1));
    let output = Param::RackOutput(RackTarget::Track(0));
    assert_eq!(m.rack_preset_name(RackTarget::Track(0)), crate::dialog::DEFAULT_PRESET);

    m.set_param(output, -6.0);

    assert_eq!(m.rack_preset_name(RackTarget::Track(0)), crate::dialog::CUSTOM_PRESET);
}

#[test]
fn a_cancelled_mixer_drag_leaves_the_session_alone() {
    let mut m = multi(session(1));

    m.press_param(Param::Pan(0));
    m.drag_param(20.0);
    m.release_param(true);

    assert!(!m.can_undo());
    assert_eq!(m.shown().and_then(|s| get_param(s, Param::Pan(0))), Some(0.0));
}

#[test]
fn a_typed_value_commits_on_submit() {
    let mut m = multi(session(1));

    m.begin_edit(Param::Pan(0));
    m.edit = TextEdit::new("L 25");
    m.submit_edit();

    assert_eq!(m.session().and_then(|s| get_param(s, Param::Pan(0))), Some(-25.0));
    assert_eq!(m.editing, None);
}

#[test]
fn an_unparsable_typed_value_changes_nothing() {
    let mut m = multi(session(1));

    m.begin_edit(Param::Volume(0));
    m.edit = TextEdit::new("loud");
    m.submit_edit();

    assert!(!m.can_undo());
}

#[test]
fn a_fader_below_its_lowest_step_is_silent() {
    let mut s = session(1);
    set_param(&mut s, Param::Volume(0), MIN_DB);
    assert!((s.tracks[0].gain - db_to_gain(MIN_DB)).abs() < 1e-9);
    set_param(&mut s, Param::Volume(0), MIN_DB - 0.1);
    assert_eq!(s.tracks[0].gain, 0.0);
    assert_eq!(get_param(&s, Param::Volume(0)), Some(f32::NEG_INFINITY));
    set_param(&mut s, Param::Master, f32::NEG_INFINITY);
    assert_eq!(s.master, 0.0);
}

#[test]
fn the_rack_output_keeps_its_own_floor() {
    let mut m = multi(session(1));
    m.set_param(Param::RackOutput(RackTarget::Track(0)), f32::NEG_INFINITY);
    let output = m.session().and_then(|s| get_param(s, Param::RackOutput(RackTarget::Track(0))));
    assert_eq!(output, Some(RACK_OUTPUT_MIN_DB));
}

#[test]
fn silence_reads_and_types_as_minus_infinity() {
    assert_eq!(db_label(f32::NEG_INFINITY), "-∞ dB");
    for typed in ["-inf", "−∞", "-∞ dB", "-INF"] {
        assert_eq!(parse_db(typed), Some(f32::NEG_INFINITY), "{typed}");
    }
    assert_eq!(parse_db("-80"), Some(-80.0));
}

#[test]
fn dragging_up_from_silence_reaches_the_lowest_step() {
    let mut s = session(1);
    s.tracks[0].gain = 0.0;
    let mut m = multi(s);
    m.press_param(Param::Volume(0));
    m.drag_param(1.0);
    let preview = m.preview.as_ref().map(|p| p.tracks[0].gain);
    assert!(preview.is_some_and(|g| (g - db_to_gain(MIN_DB)).abs() < 1e-9), "{preview:?}");
    m.drag_param(0.0);
    assert_eq!(m.preview.as_ref().map(|p| p.tracks[0].gain), Some(0.0));
}

#[test]
fn typing_into_a_silent_fader_starts_from_minus_infinity() {
    let mut s = session(1);
    s.tracks[0].gain = 0.0;
    let mut m = multi(s);
    m.begin_edit(Param::Volume(0));
    assert_eq!(m.edit.text, "-∞");
}

#[test]
fn db_labels_carry_a_sign_and_one_decimal() {
    assert_eq!(db_label(0.0), "+0 dB");
    assert_eq!(db_label(-0.01), "+0 dB");
    assert_eq!(db_label(2.04), "+2 dB");
    assert_eq!(db_label(2.25), "+2.3 dB");
    assert_eq!(db_label(-12.25), "-12.3 dB");
}

#[test]
fn pan_labels_name_the_side() {
    assert_eq!(pan_label(0.0), "0");
    assert_eq!(pan_label(-30.0), "L30");
    assert_eq!(pan_label(100.0), "R100");
}

#[test]
fn db_parses_with_or_without_a_unit() {
    assert_eq!(parse_db("-3"), Some(-3.0));
    assert_eq!(parse_db(" -4.5 dB "), Some(-4.5));
    assert_eq!(parse_db("\u{2212}6"), Some(-6.0));
    assert_eq!(parse_db("99"), Some(MAX_DB));
    assert_eq!(parse_db("x"), None);
}

#[test]
fn pan_parses_sides_and_signed_numbers() {
    assert_eq!(parse_pan("C"), Some(0.0));
    assert_eq!(parse_pan("l40"), Some(-40.0));
    assert_eq!(parse_pan("R 15"), Some(15.0));
    assert_eq!(parse_pan("-20"), Some(-20.0));
    assert_eq!(parse_pan("300"), Some(100.0));
    assert_eq!(parse_pan("left"), None);
}

#[test]
fn meter_maps_minus_sixty_to_zero_db_onto_the_bar() {
    assert_eq!(meter_frac(0.0), 0.0);
    assert_eq!(meter_frac(1.0), 1.0);
    assert!((meter_frac(0.031_622_78) - 0.5).abs() < 1e-4);
    assert_eq!(meter_frac(2.0), 1.0);
}

#[test]
fn an_empty_session_takes_the_first_files_rate() {
    assert_eq!(rate_for(&session(1), 44_100), Ok(44_100));
}

#[test]
fn a_session_with_audio_refuses_another_rate() {
    let mut s = session(1);
    s.place(0, clip(peaks(NEW_RATE, 10), 0));

    assert_eq!(rate_for(&s, 44_100), Err(NEW_RATE));
    assert_eq!(rate_for(&s, NEW_RATE), Ok(NEW_RATE));
}

#[test]
fn files_dropped_on_a_track_go_end_to_end_from_the_cursor() {
    let mut s = session(2);

    let (placed, errors) =
        arrange(&mut s, 100, Some(1), vec![("a.wav".into(), peaks(NEW_RATE, 50)), ("b.wav".into(), peaks(NEW_RATE, 30))], true);

    assert!(placed);
    assert!(errors.is_empty());
    let clips: Vec<_> = s.tracks[1].clips.iter().filter(|c| c.source.is_some()).map(|c| (c.at, c.len)).collect();
    assert_eq!(clips, vec![(100, 50), (150, 30)]);
}

#[test]
fn a_file_at_another_rate_is_refused_by_name() {
    let mut s = session(1);
    s.place(0, clip(peaks(NEW_RATE, 10), 0));

    let (placed, errors) = arrange(&mut s, 0, Some(0), vec![("talk.wav".into(), peaks(44_100, 10))], true);

    assert!(!placed);
    assert_eq!(errors, vec!["talk.wav is 44100 Hz and the session is 48000 Hz".to_string()]);
}

#[test]
fn fade_length_follows_the_pointer_within_the_clip() {
    let c = clip(peaks(NEW_RATE, 100), 1000);

    assert_eq!(fade_len(&c, Edge::Start, 1030), 30);
    assert_eq!(fade_len(&c, Edge::Start, 900), 0);
    assert_eq!(fade_len(&c, Edge::End, 1080), 20);
    assert_eq!(fade_len(&c, Edge::End, 2000), 0);
    assert_eq!(fade_len(&c, Edge::Start, 5000), 100);
}

#[test]
fn fade_shape_keeps_its_curve_until_the_pointer_leaves_level() {
    assert_eq!(fade_shape(4.0, false, FadeShape::SCurve), (FadeShape::SCurve, false));
    assert_eq!(fade_shape(-12.0, false, FadeShape::Linear), (FadeShape::Logarithmic, true));
    assert_eq!(fade_shape(15.0, false, FadeShape::Linear), (FadeShape::SCurve, true));
    assert_eq!(fade_shape(2.0, true, FadeShape::SCurve), (FadeShape::Linear, true));
}

#[test]
fn a_clip_drag_moves_one_track_per_lane_height() {
    assert_eq!(target_track(1, 10.0, &[76.0; 4]), 1);
    assert_eq!(target_track(1, 40.0, &[76.0; 4]), 2);
    assert_eq!(target_track(1, -40.0, &[76.0; 4]), 0);
    assert_eq!(target_track(1, 1000.0, &[76.0; 4]), 3);
    assert_eq!(target_track(1, -1000.0, &[76.0; 4]), 0);
}

#[test]
fn a_rack_drop_gap_names_the_index_the_slot_lands_at() {
    assert_eq!(drop_index(2, 1), Some(1));
    assert_eq!(drop_index(1, 3), Some(2));
    assert_eq!(drop_index(3, 0), Some(0));
    assert_eq!(drop_index(0, 4), Some(3));
}

#[test]
fn the_gaps_on_either_side_of_a_dragged_slot_move_nothing() {
    assert_eq!(drop_index(2, 2), None);
    assert_eq!(drop_index(2, 3), None);
}

#[test]
fn a_click_on_a_clip_selects_it_without_an_undo_step() {
    let mut s = session(1);
    s.place(0, clip(peaks(NEW_RATE, 100), 0));
    let mut m = multi(s);
    m.viewport.width = 100.0;

    m.press_lane(0, Some((0, Part::Body)), 10.0, 38.0);
    m.drag_lane(11.0, 1.0, 1.0, true);
    m.release_lane(false);

    assert_eq!(m.selected, Some((0, 0)));
    assert_eq!(m.cursor, 10);
    assert!(!m.can_undo());
}

#[test]
fn a_drag_on_an_empty_lane_selects_time() {
    let mut m = multi(session(1));
    m.viewport.width = 100.0;

    m.press_lane(0, None, 20.0, 38.0);
    m.drag_lane(5.0, -15.0, 0.0, true);
    m.release_lane(false);

    assert_eq!(m.selection, Some(Selection::between(5, 20)));
    assert_eq!(m.selected, None);
}

#[test]
fn mixdown_covers_the_time_selection_or_the_whole_session() {
    let mut s = session(1);
    s.place(0, clip(peaks(NEW_RATE, 100), 0));

    assert_eq!(mixdown_span(&s, None), Span::between(0, 100));
    assert_eq!(mixdown_span(&s, Some(Span::at(40))), Span::between(0, 100));
    assert_eq!(mixdown_span(&s, Some(Span::between(10, 20))), Span::between(10, 20));
}

#[test]
fn the_timeline_reaches_past_the_last_clip() {
    let mut s = session(1);
    assert_eq!(extent(&s), u64::from(NEW_RATE) * 30);
    s.place(0, clip(peaks(NEW_RATE, NEW_RATE as usize * 60), 0));
    assert_eq!(extent(&s), u64::from(NEW_RATE) * 65);
}

#[test]
fn the_timeline_reaches_the_session_length_and_the_mixdown_stops_at_the_last_clip() {
    let mut s = session(1);
    s.place(0, clip(peaks(NEW_RATE, NEW_RATE as usize), 0));
    s.min_length = u64::from(NEW_RATE) * 600;
    assert_eq!(extent(&s), u64::from(NEW_RATE) * 600);
    assert_eq!(mixdown_span(&s, None), Span::between(0, u64::from(NEW_RATE)));
}

#[test]
fn session_paths_gain_the_session_extension() {
    assert_eq!(with_session_extension(PathBuf::from("a/show")), PathBuf::from("a/show.fmsession"));
    assert_eq!(with_session_extension(PathBuf::from("a/show.FMSESSION")), PathBuf::from("a/show.FMSESSION"));
}

fn audio(m: &Multi, track: usize) -> Vec<(u64, u64)> {
    m.session().map_or_else(Vec::new, |s| s.tracks[track].clips.iter().filter(|c| c.source.is_some()).map(|c| (c.at, c.len)).collect())
}

fn one_clip(tracks: usize) -> Multi {
    let mut s = session(tracks);
    s.place(0, clip(peaks(NEW_RATE, 100), 100));
    let mut m = multi(s);
    m.viewport.width = 400.0;
    m
}

#[test]
fn dragging_a_clip_body_moves_it_to_another_track_in_one_step() {
    let mut m = one_clip(2);

    m.press_lane(0, Some((0, Part::Body)), 150.0, 38.0);
    m.drag_lane(170.0, 20.0, 40.0, true);
    assert!(!m.can_undo());
    assert_eq!(m.shown().map(|s| s.tracks[1].clips.len()), Some(1));
    m.drag_lane(200.0, 50.0, 80.0, true);
    m.release_lane(false);

    assert_eq!(audio(&m, 0), vec![]);
    assert_eq!(audio(&m, 1), vec![(150, 100)]);
    assert_eq!(m.selected, Some((1, 0)));
    m.undo();
    assert_eq!(audio(&m, 0), vec![(100, 100)]);
}

#[test]
fn a_cancelled_clip_drag_changes_nothing() {
    let mut m = one_clip(2);

    m.press_lane(0, Some((0, Part::Body)), 150.0, 38.0);
    m.drag_lane(200.0, 50.0, 80.0, true);
    m.release_lane(true);

    assert!(!m.can_undo());
    assert_eq!(audio(&m, 0), vec![(100, 100)]);
}

#[test]
fn dragging_an_edge_trims_the_clip() {
    let mut m = one_clip(2);

    m.press_lane(0, Some((0, Part::End)), 200.0, 38.0);
    m.drag_lane(160.0, -40.0, 0.0, true);
    m.release_lane(false);

    assert_eq!(audio(&m, 0), vec![(100, 60)]);
}

#[test]
fn dragging_a_fade_handle_sets_length_and_shape() {
    let mut m = one_clip(2);

    m.press_lane(0, Some((0, Part::FadeIn)), 104.0, 38.0);
    m.drag_lane(134.0, 30.0, -20.0, true);
    m.release_lane(false);

    let fade = m.session().map(|s| s.tracks[0].clips.iter().find(|c| c.source.is_some()).map(|c| c.fade_in));
    assert_eq!(fade, Some(Some(Fade { len: 30, shape: FadeShape::Logarithmic, skip: 0 })));
}

#[test]
fn split_cuts_the_selected_clip_at_the_cursor() {
    let mut m = one_clip(2);
    m.selected = Some((0, 0));
    m.cursor = 140;

    assert!(m.split());

    assert_eq!(audio(&m, 0), vec![(100, 40), (140, 60)]);
}

#[test]
fn split_outside_every_clip_adds_no_undo_step() {
    let mut m = one_clip(2);
    m.cursor = 10;

    assert!(!m.split());
    assert!(!m.can_undo());
}

#[test]
fn split_all_cuts_every_clip_under_the_cursor_even_with_one_selected() {
    let mut m = one_clip(2);
    if let Some(mut s) = m.edited() {
        s.place(1, clip(peaks(NEW_RATE, 100), 120));
        m.commit(s);
    }
    m.selected = Some((0, 0));
    m.cursor = 140;

    assert!(m.split_all());

    assert_eq!(audio(&m, 0), vec![(100, 40), (140, 60)]);
    assert_eq!(audio(&m, 1), vec![(120, 20), (140, 80)]);
    assert_eq!(m.selected, Some((0, 0)));
}

fn two_clips() -> Multi {
    let mut s = session(1);
    s.place(0, clip(peaks(NEW_RATE, 100), 100));
    s.place(0, clip(peaks(NEW_RATE, 100), 250));
    let mut m = multi(s);
    m.viewport.frames_per_point = 30.0;
    m
}

#[test]
fn nudge_moves_the_selected_clip_one_point_in_its_own_undo_step() {
    let mut m = two_clips();
    m.selected = Some((0, 0));

    assert!(m.nudge_clip(false));
    assert!(m.nudge_clip(true));
    assert!(m.nudge_clip(true));

    assert_eq!(audio(&m, 0), vec![(130, 100), (250, 100)]);
    assert_eq!(m.selected, Some((0, 0)));
    m.undo();
    assert_eq!(audio(&m, 0), vec![(100, 100), (250, 100)]);
}

#[test]
fn nudge_runs_over_the_next_clip_into_a_crossfade_and_stops_at_the_session_start() {
    let mut m = two_clips();
    m.selected = Some((0, 0));
    for _ in 0..5 {
        assert!(m.nudge_clip(true));
    }
    assert_eq!(audio(&m, 0), vec![(250, 100), (250, 100)]);
    m.nudge_clip(false);
    assert_eq!(audio(&m, 0), vec![(220, 100), (250, 100)]);
    let crossfades = m.session().map(|s| s.tracks[0].crossfades().into_iter().map(|x| (x.span.start, x.span.end)).collect::<Vec<_>>());
    assert_eq!(crossfades, Some(vec![(250, 320)]));

    m.selected = Some((0, 1));
    for _ in 0..4 {
        m.nudge_clip(false);
    }
    assert_eq!(audio(&m, 0), vec![(130, 100), (220, 100)]);

    m.selected = Some((0, 0));
    for _ in 0..8 {
        m.nudge_clip(false);
    }
    assert_eq!(audio(&m, 0), vec![(0, 100), (220, 100)]);
}

#[test]
fn nudge_passes_over_silence_left_by_a_take() {
    let mut m = multi(session(1));
    m.viewport.frames_per_point = 30.0;
    m.record(peaks(NEW_RATE, 100), 50, &[0], 0.0, true).expect("placed");
    let clips = m.session().map(|s| s.tracks[0].clips.iter().map(|c| (c.at, c.source.is_some())).collect::<Vec<_>>());
    let take = m.session().and_then(|s| s.tracks[0].clips.iter().position(|c| c.source.is_some()));
    m.selected = take.map(|c| (0, c));

    assert!(m.nudge_clip(false), "{clips:?}");

    assert_eq!(audio(&m, 0), vec![(20, 100)]);
}

#[test]
fn nudge_without_a_selected_clip_does_nothing() {
    let mut m = two_clips();
    assert!(!m.nudge_clip(true));
    assert!(!m.can_undo());
}

#[test]
fn an_empty_session_takes_the_takes_rate_in_the_takes_undo_step() {
    let mut m = multi(session(1));
    m.cursor = 48_000;

    m.record(peaks(44_100, 100), 48_000, &[0], 0.0, true).expect("placed");

    assert_eq!(m.session().map(|s| s.rate), Some(44_100));
    assert_eq!(audio(&m, 0), vec![(44_100, 100)]);
    assert_eq!(m.cursor, 44_100);
    m.undo();
    assert_eq!(m.session().map(|s| s.rate), Some(NEW_RATE));
    assert!(!m.can_undo());
}

fn marked(tracks: usize) -> Session {
    let mut s = session(tracks);
    s.markers.push(Marker { id: 1, name: "Break".into(), at: 480_000, len: 48_000 });
    s
}

fn marks(m: &Multi) -> Vec<(u64, u64)> {
    m.session().map_or_else(Vec::new, |s| s.markers.iter().map(|x| (x.at, x.len)).collect())
}

#[test]
fn markers_keep_their_time_when_the_first_file_sets_the_rate() {
    let mut m = multi(marked(0));

    m.place_files(0, None, vec![("a.wav".into(), peaks(44_100, 100))], true);

    assert_eq!(m.session().map(|s| s.rate), Some(44_100));
    assert_eq!(marks(&m), vec![(441_000, 44_100)]);
}

#[test]
fn markers_keep_their_time_when_the_first_take_sets_the_rate() {
    let mut m = multi(marked(1));

    m.record(peaks(44_100, 100), 0, &[0], 0.0, true).expect("placed");

    assert_eq!(marks(&m), vec![(441_000, 44_100)]);
}

#[test]
fn a_session_with_audio_refuses_a_take_at_another_rate() {
    let mut s = session(1);
    s.place(0, clip(peaks(NEW_RATE, 10), 0));
    let mut m = multi(s);

    assert!(m.record(peaks(44_100, 10), 100, &[0], 0.0, true).is_err());

    assert!(!m.can_undo());
}

#[test]
fn a_positive_shift_lands_the_take_earlier() {
    let shifted = shifted(clip(peaks(NEW_RATE, 100), 50), 20).expect("clip");
    assert_eq!((shifted.at, shifted.offset, shifted.len), (30, 0, 100));
}

#[test]
fn a_shift_past_the_start_trims_the_take_instead_of_padding() {
    let shifted = shifted(clip(peaks(NEW_RATE, 100), 5), 20).expect("clip");
    assert_eq!((shifted.at, shifted.offset, shifted.len), (0, 15, 85));
}

#[test]
fn a_negative_shift_lands_the_take_later() {
    let shifted = shifted(clip(peaks(NEW_RATE, 100), 5), -20).expect("clip");
    assert_eq!((shifted.at, shifted.offset, shifted.len), (25, 0, 100));
}

#[test]
fn a_shift_longer_than_the_take_places_nothing() {
    assert!(shifted(clip(peaks(NEW_RATE, 10), 5), 20).is_none());
}

#[test]
fn a_fade_handle_sits_at_the_end_of_the_visible_curve() {
    let mut c = clip(peaks(NEW_RATE, 100), 1000);
    c.fade_in = Fade { len: 30, shape: FadeShape::Linear, skip: 10 };
    c.fade_out = Fade { len: 300, shape: FadeShape::Linear, skip: 250 };

    let track = Track { clips: vec![c], ..Track::new("A") };
    assert_eq!(held_at(&track, 0, Part::FadeIn), Some(1020));
    assert_eq!(held_at(&track, 0, Part::FadeOut), Some(1050));
}

#[test]
fn a_pending_open_or_add_is_busy() {
    let mut m = Multi::new();
    assert!(!m.busy());

    m.opening = Some(PathBuf::from("a.fmsession"));
    assert!(m.busy());
    m.opening = None;
    m.adding = 1;
    assert!(m.busy());
}

fn faded() -> Multi {
    let mut s = session(2);
    let mut c = clip(peaks(NEW_RATE, 100), 100);
    c.fade_in = Fade { len: 30, shape: FadeShape::Logarithmic, skip: 0 };
    s.place(0, c);
    let mut m = multi(s);
    m.viewport.width = 400.0;
    m
}

fn first(m: &Multi) -> Option<(u64, u64, u64, Fade)> {
    m.session().and_then(|s| s.tracks[0].clips.first().map(|c| (c.at, c.len, c.offset, c.fade_in)))
}

#[test]
fn a_click_on_an_edge_changes_nothing() {
    let mut m = faded();
    let before = first(&m);

    m.press_lane(0, Some((0, Part::Start)), 103.0, 38.0);
    m.drag_lane(103.0, 0.0, 0.0, true);
    m.release_lane(false);

    assert_eq!(first(&m), before);
    assert!(!m.can_undo());
}

#[test]
fn a_click_on_a_fade_handle_changes_nothing() {
    let mut m = faded();
    let before = first(&m);

    m.press_lane(0, Some((0, Part::FadeIn)), 136.0, 38.0);
    m.drag_lane(136.0, 0.0, 0.0, true);
    m.release_lane(false);

    assert_eq!(first(&m), before);
    assert!(!m.can_undo());
}

#[test]
fn an_edge_follows_the_pointer_from_where_it_was_grabbed() {
    let mut m = one_clip(2);

    m.press_lane(0, Some((0, Part::End)), 197.0, 38.0);
    m.drag_lane(157.0, -40.0, 0.0, true);
    m.release_lane(false);

    assert_eq!(audio(&m, 0), vec![(100, 60)]);
}

#[test]
fn a_fade_handle_follows_the_pointer_from_where_it_was_grabbed() {
    let mut m = faded();

    m.press_lane(0, Some((0, Part::FadeIn)), 136.0, 38.0);
    m.drag_lane(146.0, 10.0, 0.0, true);
    m.release_lane(false);

    assert_eq!(first(&m).map(|c| c.3.len), Some(40));
}

#[test]
fn a_drag_that_returns_to_its_start_adds_no_undo_step() {
    let mut m = one_clip(2);

    m.press_lane(0, Some((0, Part::End)), 197.0, 38.0);
    m.drag_lane(157.0, -40.0, 0.0, true);
    m.drag_lane(197.0, 0.0, 0.0, true);
    m.release_lane(false);

    assert_eq!(audio(&m, 0), vec![(100, 100)]);
    assert!(!m.can_undo());
}

#[test]
fn undo_after_a_move_does_not_leave_another_clip_selected() {
    let mut s = session(2);
    s.place(0, clip(peaks(NEW_RATE, 100), 100));
    s.place(1, clip(peaks(NEW_RATE, 50), 0));
    s.place(1, clip(peaks(NEW_RATE, 50), 300));
    let mut m = multi(s);
    m.viewport.width = 400.0;
    m.press_lane(0, Some((0, Part::Body)), 150.0, 38.0);
    m.drag_lane(200.0, 50.0, 80.0, true);
    m.release_lane(false);

    m.undo();

    assert_eq!(m.selected, None);
    assert!(!m.delete_clip());
    assert_eq!(audio(&m, 1), vec![(0, 50), (300, 50)]);
}

#[test]
fn a_recording_before_the_selected_clip_keeps_it_selected() {
    let mut s = session(2);
    s.place(0, clip(peaks(NEW_RATE, 100), 500));
    let mut m = multi(s);
    m.selected = Some((0, 0));

    m.record(peaks(NEW_RATE, 100), 0, &[0], 0.0, true).expect("placed");

    assert_eq!(m.selected, Some((0, 1)));
}

#[test]
fn redo_keeps_the_selected_clip_when_it_still_exists() {
    let mut s = session(2);
    s.place(0, clip(peaks(NEW_RATE, 100), 500));
    let mut m = multi(s);
    m.record(peaks(NEW_RATE, 100), 0, &[0], 0.0, true).expect("placed");
    m.undo();
    m.selected = Some((0, 0));

    m.redo();

    assert_eq!(m.selected, Some((0, 1)));
}

#[test]
fn a_cross_track_drag_highlights_the_clip_where_it_lands() {
    let mut s = session(2);
    s.place(0, clip(peaks(NEW_RATE, 100), 100));
    s.place(1, clip(peaks(NEW_RATE, 50), 0));
    let mut m = multi(s);
    m.viewport.width = 400.0;

    m.press_lane(0, Some((0, Part::Body)), 150.0, 38.0);
    m.drag_lane(200.0, 50.0, 80.0, true);

    assert_eq!(m.highlighted(), Some((1, 1)));
    m.release_lane(false);
    assert_eq!(m.highlighted(), Some((1, 1)));
}

#[test]
fn a_clip_on_a_one_track_session_trims_into_the_gap_before_it() {
    let mut s = session(1);
    s.place(0, clip(peaks(NEW_RATE, 100), 0));
    let mut m = multi(s);
    m.viewport.width = 400.0;
    m.cursor = 50;
    m.selected = Some((0, 0));
    m.split();
    m.press_lane(0, Some((1, Part::Body)), 60.0, 38.0);
    m.drag_lane(210.0, 150.0, 0.0, true);
    m.release_lane(false);
    let Some((t, c)) = m.selected else { panic!("the moved clip is not selected") };

    m.press_lane(t, Some((c, Part::Start)), 201.0, 38.0);
    m.drag_lane(171.0, -30.0, 0.0, true);
    m.release_lane(false);

    assert_eq!(audio(&m, 0), vec![(0, 50), (170, 80)]);
}

fn shell() -> State {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    new_session(&mut s);
    s
}

fn deliver(s: &State, done: Done) {
    if let Ok(mut inbox) = s.multi.inbox.lock() {
        inbox.push(done);
    }
}

fn track_count(s: &State) -> usize {
    s.multi.session().map_or(0, |x| x.tracks.len())
}

#[test]
fn a_save_that_finishes_after_a_new_session_does_not_name_it() {
    let mut s = shell();
    s.multi.add_track();
    let snapshot = s.multi.session().cloned().unwrap_or_else(|| Arc::new(session(0)));
    let generation = s.multi.generation;
    s.saving = true;
    new_session(&mut s);
    s.multi.add_track();

    deliver(&s, Done::Saved { generation, snapshot, path: PathBuf::from("old.fmsession"), result: Ok(()) });
    poll(&mut s);

    assert!(!s.saving);
    assert_eq!(s.multi.path(), None);
    assert!(s.multi.is_dirty());
}

#[test]
fn files_decoded_for_a_replaced_session_are_dropped() {
    let mut s = shell();
    let generation = s.multi.generation;
    s.multi.adding = 1;
    new_session(&mut s);

    deliver(&s, Done::Added { generation, at: 0, track: None, files: vec![("a.wav".into(), Ok(peaks(NEW_RATE, 10)))] });
    poll(&mut s);

    assert_eq!(s.multi.adding, 0);
    assert_eq!(track_count(&s), 0);
}

#[test]
fn two_adds_into_an_empty_view_both_land() {
    let mut s = State::new();
    let generation = s.multi.generation;
    s.multi.adding = 2;

    for name in ["a.wav", "b.wav"] {
        deliver(&s, Done::Added { generation, at: 0, track: None, files: vec![(name.into(), Ok(peaks(NEW_RATE, 10)))] });
    }
    poll(&mut s);

    assert_eq!(track_count(&s), 2);
    assert!(!s.multi.busy());
}

#[test]
fn a_new_session_cancels_a_pending_open() {
    let mut s = State::new();
    let path = PathBuf::from("show.fmsession");
    let generation = s.multi.generation;
    s.multi.opening = Some(path.clone());

    new_session(&mut s);
    deliver(&s, Done::Opened { generation, path, result: Ok(Opened { session: session(3), notes: Vec::new(), resolved: 0 }) });
    poll(&mut s);

    assert_eq!(s.multi.opening, None);
    assert_eq!(track_count(&s), 0);
    assert_eq!(s.multi.path(), None);
}

fn temp(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-multi-{name}-")).tempdir().expect("temp dir")
}

fn write_sesx(name: &str) -> (PathBuf, tempfile::TempDir) {
    let dir = temp(&format!("sesx-{name}"));
    let path = dir.path().join("Morning Show.sesx");
    let body = "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<!DOCTYPE sesx>\n<sesx version=\"1.7\"><session audioChannelType=\"stereo\" sampleRate=\"44100\"><tracks>\
        <audioTrack id=\"10001\"><trackParameters><name>Host</name></trackParameters>\
        <audioClip endPoint=\"100\" fileID=\"0\" sourceInPoint=\"0\" startPoint=\"0\" zOrder=\"0\"/></audioTrack>\
        </tracks></session><files><file absolutePath=\"Z:/gone/Host.wav\" id=\"0\" relativePath=\"gone/Host.wav\"/></files></sesx>";
    std::fs::write(&path, body).unwrap();
    (path, dir)
}

#[test]
fn an_imported_sesx_is_unsaved_with_no_path_and_its_notes_reach_the_user_once() {
    let (path, _dir) = write_sesx("import");
    let mut s = shell();
    s.multi.opening = Some(path.clone());

    deliver(&s, open_job(s.multi.generation, path.clone()));
    poll(&mut s);

    assert_eq!(s.multi.opening, None);
    assert_eq!(s.multi.path(), None);
    assert_eq!(s.multi.name().as_deref(), Some("Morning Show"));
    assert_eq!(s.multi.base_name(), "Morning Show");
    assert_eq!(s.multi.folder().as_deref(), path.parent());
    assert!(s.multi.is_dirty());
    assert_eq!(s.multi.session().map(|x| (x.rate, x.tracks.len())), Some((44_100, 1)));
    let notice = s.multi.take_notice().map(|n| (n.message_text().to_string(), n.detail_text().map(str::to_string)));
    assert_eq!(
        notice,
        Some(("Morning Show was imported with these differences".into(), Some("Missing file: Z:/gone/Host.wav (1 clip left out)".into())))
    );
    assert!(s.multi.take_notice().is_none());
}

#[test]
fn saving_an_imported_session_names_it_and_makes_it_clean() {
    let (path, _dir) = write_sesx("save");
    let mut s = shell();
    s.multi.opening = Some(path.clone());
    deliver(&s, open_job(s.multi.generation, path.clone()));
    poll(&mut s);
    let snapshot = s.multi.session().cloned().unwrap_or_else(|| Arc::new(session(0)));
    let saved = path.with_extension("fmsession");

    deliver(&s, Done::Saved { generation: s.multi.generation, snapshot, path: saved.clone(), result: Ok(()) });
    poll(&mut s);

    assert_eq!(s.multi.path(), Some(saved.as_path()));
    assert_eq!(s.multi.name().as_deref(), Some("Morning Show.fmsession"));
    assert!(!s.multi.is_dirty());
}

#[test]
fn a_new_session_clears_an_import() {
    let (path, _dir) = write_sesx("new");
    let mut s = shell();
    s.multi.opening = Some(path.clone());
    deliver(&s, open_job(s.multi.generation, path.clone()));
    poll(&mut s);

    new_session(&mut s);

    assert_eq!(s.multi.name().as_deref(), Some("Untitled Session"));
    assert!(!s.multi.is_dirty());
    assert!(s.multi.take_notice().is_none());
}

fn limiter_without_decay_to_ceiling() -> ImportedEffect {
    let params: String = [0.9, 0.5, 0.0, 0.375, 1.0, 0.0]
        .iter()
        .enumerate()
        .map(|(i, v)| format!(r#"<parameter index="{i}" name="p{i}" parameterValue="{v}"/>"#))
        .collect();
    let component = format!(
        r#"<component componentID="57c2006b-d675-40bc-a1aa-f7764ef79959" name="Hard Limiter" presetName="(Custom)">{params}</component>"#
    );
    ImportedEffect { name: "Hard Limiter".into(), preset: "(Custom)".into(), component }
}

#[test]
fn an_opened_session_whose_kept_effect_now_maps_reports_its_import_notes_once() {
    let dir = temp("kept");
    let path = dir.path().join("Show.fmsession");
    let mut session = Session::empty(NEW_RATE, NEW_CHANNELS);
    session.insert_imported(RackTarget::Master, 0, limiter_without_decay_to_ceiling());
    save_session(&session, &path).unwrap();
    let mut s = shell();
    s.multi.opening = Some(path.clone());

    deliver(&s, open_job(s.multi.generation, path.clone()));
    poll(&mut s);

    assert_eq!(s.multi.path(), Some(path.as_path()));
    assert!(s.multi.session().is_some_and(|x| x.master_rack.slots[0].imported.is_none()));
    assert!(s.multi.is_dirty(), "a re-mapped slot is not saved yet");
    let note = ImportNote::Unsupported { feature: "Hard Limiter decay to ceiling off".into(), place: "Master".into() };
    let notice = s.multi.take_notice();
    let title = notice.as_ref().map(|n| n.message_text().to_string());
    let detail = notice.and_then(|n| n.detail_text().map(str::to_string));
    assert_eq!(title.as_deref(), Some("Show was opened with these differences"));
    assert_eq!(detail, Some(note.to_string()));
    assert!(s.multi.take_notice().is_none());
}

fn armed_shell(latency_ms: i32) -> State {
    let mut s = shell();
    s.multi.add_track();
    s.settings.latency_ms = latency_ms;
    s
}

fn take_on(s: &State) -> Vec<(u64, u64, u64)> {
    s.multi
        .session()
        .map_or_else(Vec::new, |x| x.tracks[0].clips.iter().filter(|c| c.source.is_some()).map(|c| (c.at, c.offset, c.len)).collect())
}

#[test]
fn a_25_ms_setting_lands_a_take_25_ms_of_frames_earlier() {
    let take = peaks(NEW_RATE, 48_000);
    let mut plain = armed_shell(0);
    let mut late = armed_shell(25);

    add_recording(&mut plain, take.clone(), 96_000, &[0]);
    add_recording(&mut late, take, 96_000, &[0]);

    assert_eq!(take_on(&plain), vec![(96_000, 0, 48_000)]);
    assert_eq!(take_on(&late), vec![(96_000 - 1_200, 0, 48_000)]);
    assert_eq!(late.latency_report().last_take_ms, Some(25.0));
}

#[test]
fn a_take_recorded_near_zero_loses_its_start_to_the_shift() {
    let mut s = armed_shell(25);

    add_recording(&mut s, peaks(NEW_RATE, 48_000), 200, &[0]);

    assert_eq!(take_on(&s), vec![(0, 1_000, 47_000)]);
}

#[test]
fn a_take_shorter_than_the_shift_is_reported_and_not_placed() {
    let mut s = armed_shell(25);

    add_recording(&mut s, peaks(NEW_RATE, 1_000), 100, &[0]);

    assert_eq!(take_on(&s), Vec::new());
    assert_eq!(s.error.as_deref(), Some(TOO_SHORT));
    assert_eq!(s.latency_report().last_take_ms, None);
}

#[test]
fn a_file_added_at_another_rate_is_resampled_to_the_session() {
    let mut s = shell();
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let waker: rune::Waker = Arc::new(move || {
        if let Ok(tx) = tx.lock() {
            tx.send(()).expect("test is waiting");
        }
    });
    assert!(s.shared.waker.set(waker).is_ok());
    let generation = s.multi.generation;
    s.multi.adding = 2;
    deliver(&s, Done::Added { generation, at: 0, track: None, files: vec![("a.wav".into(), Ok(peaks(NEW_RATE, 480)))] });
    deliver(&s, Done::Added { generation, at: 0, track: None, files: vec![("b.wav".into(), Ok(peaks(44_100, 441)))] });

    poll(&mut s);
    assert!(s.multi.busy());
    rx.recv().expect("resampled");
    poll(&mut s);

    assert!(!s.multi.busy());
    assert_eq!(s.error, None);
    assert_eq!(audio(&s.multi, 1), vec![(0, 480)]);
}

#[test]
fn a_file_added_in_multitrack_is_autosaved_by_the_poll_it_lands_in() {
    let data = temp("autosave");
    let mut s = shell();
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let waker: rune::Waker = Arc::new(move || {
        if let Ok(tx) = tx.lock() {
            tx.send(()).expect("test is waiting");
        }
    });
    assert!(s.shared.waker.set(waker).is_ok());
    let recovery = crate::recovery::Recovery::claim(data.path()).expect("claim");
    let folder = recovery.take_path().parent().map(Path::to_path_buf).expect("recovery folder");
    s.recovery = Some(recovery);
    let generation = s.multi.generation;
    s.multi.adding = 1;
    deliver(&s, Done::Added { generation, at: 0, track: None, files: vec![("a.wav".into(), Ok(peaks(NEW_RATE, 480)))] });

    poll(&mut s);
    s.autosave();
    rx.recv().expect("autosaved");

    assert!(folder.join("multitrack.fmsession").is_file());
    s.end_recovery();
}

fn clip_session() -> Multi {
    let mut s = session(2);
    s.tracks[0].clips.push(clip(peaks(NEW_RATE, 1000), 100));
    s.tracks[1].clips.push(clip(peaks(NEW_RATE, 1000), 100));
    let mut m = multi(s);
    m.viewport = Viewport { start: 0.0, frames_per_point: 1.0, width: 2000.0 };
    m
}

fn volume(m: &Multi) -> Vec<(u64, f32)> {
    m.session().map_or_else(Vec::new, |s| s.tracks[0].clips[0].volume.points.iter().map(|p| (p.pos, p.value)).collect())
}

const LANE: f32 = 76.0;

fn on_line(x: f32) -> (Hit, f32, f32) {
    (Hit { clip: 0, line: Line::Volume, point: None }, x, y_of(Line::Volume, 1.0, LANE))
}

#[test]
fn a_click_on_the_volume_line_adds_a_point_on_the_line_in_one_step() {
    let mut m = clip_session();
    let (hit, x, y) = on_line(300.0);

    m.press_envelope(0, hit, x, y, LANE);
    m.release_envelope(false);

    assert_eq!(volume(&m), vec![(200, 1.0)]);
    assert_eq!(m.point, Some(PointRef { track: 0, clip: 0, line: Line::Volume, index: 0 }));
    m.undo();
    assert!(volume(&m).is_empty());
    assert!(!m.can_undo());
}

#[test]
fn dragging_a_point_moves_it_in_time_and_value_in_one_step() {
    let mut m = clip_session();
    let (hit, x, y) = on_line(300.0);
    m.press_envelope(0, hit, x, y, LANE);
    m.release_envelope(false);

    let point = Hit { point: Some(0), ..hit };
    let low = y_of(Line::Volume, 0.5, LANE);
    m.press_envelope(0, point, x, y, LANE);
    m.drag_envelope(350.0, low, 50.0, low - y, LANE);
    m.release_envelope(false);

    let moved = volume(&m);
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].0, 250);
    assert!((moved[0].1 - 0.5).abs() < 1e-3);
    m.undo();
    assert_eq!(volume(&m), vec![(200, 1.0)]);
}

#[test]
fn a_dragged_point_stays_between_its_neighbours() {
    let mut s = session(1);
    let mut c = clip(peaks(NEW_RATE, 1000), 100);
    c.volume.insert(100, 1.0);
    c.volume.insert(200, 1.0);
    c.volume.insert(300, 1.0);
    s.tracks[0].clips.push(c);
    let mut m = multi(s);
    m.viewport = Viewport { start: 0.0, frames_per_point: 1.0, width: 2000.0 };
    let y = y_of(Line::Volume, 1.0, LANE);

    m.press_envelope(0, Hit { clip: 0, line: Line::Volume, point: Some(1) }, 300.0, y, LANE);
    m.drag_envelope(900.0, y, 600.0, 0.0, LANE);
    m.release_envelope(false);

    assert_eq!(volume(&m)[1].0, 299);
}

#[test]
fn a_click_on_a_point_selects_it_without_an_undo_step() {
    let mut s = session(1);
    let mut c = clip(peaks(NEW_RATE, 1000), 100);
    c.pan.insert(200, 0.5);
    s.tracks[0].clips.push(c);
    let mut m = multi(s);
    m.viewport = Viewport { start: 0.0, frames_per_point: 1.0, width: 2000.0 };
    let y = y_of(Line::Pan, 0.5, LANE);

    m.press_envelope(0, Hit { clip: 0, line: Line::Pan, point: Some(0) }, 300.0, y, LANE);
    m.drag_envelope(301.0, y + 1.0, 1.0, 1.0, LANE);
    m.release_envelope(false);

    assert!(!m.can_undo());
    assert_eq!(m.point, Some(PointRef { track: 0, clip: 0, line: Line::Pan, index: 0 }));
}

#[test]
fn delete_removes_the_selected_point_before_the_clip() {
    let mut s = shell();
    s.multi.set_session(clip_session().session().map(|x| Session::clone(x)).unwrap_or_else(|| session(0)), None);
    s.multi.viewport = Viewport { start: 0.0, frames_per_point: 1.0, width: 2000.0 };
    let (hit, x, y) = on_line(300.0);
    s.multi.press_envelope(0, hit, x, y, LANE);
    s.multi.release_envelope(false);

    delete_clip(&mut s);

    assert!(volume(&s.multi).is_empty());
    assert_eq!(s.multi.point, None);
    assert_eq!(s.multi.session().map(|x| x.tracks[0].clips.len()), Some(1));
    delete_clip(&mut s);
    assert_eq!(s.multi.session().map(|x| x.tracks[0].clips.len()), Some(0));
}

#[test]
fn undo_during_a_point_drag_ends_the_drag() {
    let mut m = clip_session();
    let (hit, x, y) = on_line(300.0);
    m.press_envelope(0, hit, x, y, LANE);
    m.release_envelope(false);
    m.press_envelope(0, Hit { clip: 0, line: Line::Volume, point: Some(0) }, x, y, LANE);
    m.drag_envelope(x + 20.0, y + 10.0, 20.0, 10.0, LANE);

    m.undo();
    m.drag_envelope(x + 40.0, y + 10.0, 40.0, 10.0, LANE);
    m.release_envelope(false);

    assert!(volume(&m).is_empty());
    assert!(m.can_redo());
}

#[test]
fn undo_during_a_clip_drag_ends_the_drag() {
    let mut m = one_clip(2);
    m.add_track();
    m.press_lane(0, Some((0, Part::Body)), 150.0, 38.0);
    m.drag_lane(250.0, 100.0, 0.0, true);

    m.undo();
    m.drag_lane(300.0, 150.0, 0.0, true);
    m.release_lane(false);

    assert_eq!(audio(&m, 0), vec![(100, 100)]);
    assert!(m.can_redo());
}

#[test]
fn a_file_added_during_a_point_drag_lands_after_the_drag_and_keeps_it() {
    let mut s = shell();
    s.multi = clip_session();
    let (hit, x, y) = on_line(300.0);
    s.multi.press_envelope(0, hit, x, y, LANE);
    s.multi.release_envelope(false);
    let low = y_of(Line::Volume, 0.5, LANE);
    s.multi.press_envelope(0, Hit { point: Some(0), ..hit }, x, y, LANE);
    s.multi.drag_envelope(350.0, low, 50.0, low - y, LANE);
    let generation = s.multi.generation;
    deliver(&s, Done::Added { generation, at: 5_000, track: Some(1), files: vec![("Late".into(), Ok(peaks(NEW_RATE, 500)))] });

    poll(&mut s);
    s.multi.release_envelope(false);
    poll(&mut s);

    let moved = volume(&s.multi);
    assert_eq!((moved.len(), moved[0].0), (1, 250), "{moved:?}");
    assert_eq!(s.multi.session().map(|x| x.tracks[1].clips.len()), Some(2));
}

#[test]
fn recording_ends_a_held_point_drag_so_finished_jobs_still_land() {
    let mut s = shell();
    s.set_mode(Mode::Multitrack);
    let mut m = clip_session();
    if let Some(session) = m.session().cloned() {
        let mut armed = Session::clone(&session);
        armed.tracks[1].armed = true;
        m.set_session(armed, None);
    }
    s.multi = m;
    let (hit, x, y) = on_line(300.0);
    s.multi.press_envelope(0, hit, x, y, LANE);
    s.multi.drag_envelope(x + 20.0, y, 20.0, 0.0, LANE);

    s.record();
    let generation = s.multi.generation;
    deliver(&s, Done::Added { generation, at: 50_000, track: Some(0), files: vec![("Late".into(), Ok(peaks(NEW_RATE, 500)))] });
    poll(&mut s);

    assert!(s.rec.is_recording(), "{:?}", s.error);
    assert_eq!((s.multi.gesture.is_none(), volume(&s.multi).is_empty()), (true, true));
    assert_eq!(s.multi.session().map(|x| x.tracks[0].clips.len()), Some(2));
    s.finish_record();
}

#[test]
fn delete_while_adding_a_point_drops_the_point_and_keeps_the_clip() {
    let mut s = shell();
    s.multi.set_session(clip_session().session().map(|x| Session::clone(x)).unwrap_or_else(|| session(0)), None);
    s.multi.viewport = Viewport { start: 0.0, frames_per_point: 1.0, width: 2000.0 };
    let (hit, x, y) = on_line(300.0);
    s.multi.press_envelope(0, hit, x, y, LANE);

    delete_clip(&mut s);
    s.multi.drag_envelope(x + 20.0, y, 20.0, 0.0, LANE);
    s.multi.release_envelope(false);

    assert!(volume(&s.multi).is_empty());
    assert_eq!(s.multi.session().map(|x| x.tracks[0].clips.len()), Some(1));
    assert!(!s.multi.can_undo());
}

#[test]
fn a_cancelled_point_drag_adds_nothing() {
    let mut m = clip_session();
    let (hit, x, y) = on_line(300.0);

    m.press_envelope(0, hit, x, y, LANE);
    m.release_envelope(true);

    assert!(volume(&m).is_empty());
    assert_eq!(m.point, None);
    assert!(!m.can_undo());
}

fn kinds(m: &Multi, target: RackTarget) -> Vec<(Kind, bool)> {
    m.session().and_then(|s| s.rack(target).map(|r| r.slots.iter().map(|x| (x.settings.kind, x.bypass)).collect())).unwrap_or_default()
}

fn ids(m: &Multi, target: RackTarget) -> Vec<u64> {
    m.session().and_then(|s| s.rack(target).map(|r| r.slots.iter().map(|x| x.id).collect())).unwrap_or_default()
}

#[test]
fn each_rack_change_is_one_undo_step() {
    let mut m = multi(session(1));
    let t = RackTarget::Track(0);

    m.insert_effect(t, 0, Values::of(Kind::Eq), None);
    m.insert_effect(t, 1, Values::of(Kind::Limiter), None);
    let slots = ids(&m, t);
    let (eq, limiter) = (slots[0], slots[1]);
    assert!(m.move_effect(t, limiter, 0));
    assert_eq!(kinds(&m, t), vec![(Kind::Limiter, false), (Kind::Eq, false)]);
    assert!(m.toggle_bypass(t, eq));
    assert_eq!(kinds(&m, t), vec![(Kind::Limiter, false), (Kind::Eq, true)]);
    assert!(m.remove_effect(t, limiter));
    assert_eq!(kinds(&m, t), vec![(Kind::Eq, true)]);

    for _ in 0..4 {
        m.undo();
    }
    assert_eq!(kinds(&m, t), vec![(Kind::Eq, false)]);
    m.undo();
    assert!(!m.can_undo());
}

#[test]
fn undo_that_removes_the_racks_track_closes_the_rack() {
    let mut m = multi(session(1));
    m.add_track();
    m.rack = Some(RackTarget::Track(1));

    m.undo();
    assert_eq!(m.rack, None);

    m.rack = Some(RackTarget::Track(0));
    m.redo();
    m.undo();
    assert_eq!(m.rack, Some(RackTarget::Track(0)));
}

#[test]
fn moving_a_slot_to_its_own_place_adds_no_undo_step() {
    let mut m = multi(session(1));
    let id = m.insert_effect(RackTarget::Master, 0, Values::of(Kind::Amplify), None).unwrap_or_default();

    assert!(!m.move_effect(RackTarget::Master, id, 5));
    assert!(!m.remove_effect(RackTarget::Master, id + 1));
    m.undo();
    assert!(!m.can_undo());
}

#[test]
fn a_favorite_adds_its_live_steps_in_one_step_and_names_the_rest() {
    let mut m = multi(session(1));
    let steps = vec![Values::of(Kind::Normalize), Values::of(Kind::Eq), Values::of(Kind::NoiseReduction), Values::of(Kind::Compressor)];

    let left = m.add_chain(RackTarget::Track(0), &Chain { steps }, None);

    assert_eq!(kinds(&m, RackTarget::Track(0)), vec![(Kind::Eq, false), (Kind::Compressor, false)]);
    assert_eq!(left, vec![Kind::Normalize, Kind::NoiseReduction]);
    assert_eq!(
        left_out(&left).as_deref(),
        Some("Left out of the rack: Normalize (Waveform view only), Noise Reduction (needs a noise print at the session rate)")
    );
    m.undo();
    assert!(!m.can_undo());
}

#[test]
fn the_insert_menu_offers_live_effects_only() {
    let text = format!("{:?}", rack_menu(false, &[], Vec::new()));

    assert!(text.contains("\"eq\"") && text.contains("\"limiter\""));
    assert!(!text.contains("\"normalize\"") && !text.contains("\"reverse\""));
    assert!(!text.contains("Favorites"));
}

fn rack_shell() -> State {
    let mut s = shell();
    s.multi.add_track();
    s
}

#[test]
fn a_rack_dialog_is_heard_while_open_and_cancel_restores_the_committed_settings() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);
    s.multi.insert_effect(t, 0, Values::of(Kind::Amplify), None);
    let id = ids(&s.multi, t)[0];

    edit_effect(&mut s, t, id);
    if let Some(d) = s.dialog.as_mut() {
        d.params[0].set(6.0);
    }
    rack_dialog_changed(&mut s);
    let heard = s.multi.shown().and_then(|x| x.rack(t).map(|r| r.slots[0].settings.value(0)));
    s.close_dialog();

    assert_eq!(heard, Some(6.0));
    assert_eq!(s.multi.shown().and_then(|x| x.rack(t).map(|r| r.slots[0].settings.value(0))), Some(0.0));
}

#[test]
fn ok_on_an_insert_dialog_adds_the_slot_in_one_step() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);

    insert_kind(&mut s, t, Kind::Compressor);
    assert_eq!(s.multi.shown().and_then(|x| x.rack(t).map(|r| r.slots.len())), Some(1));
    assert!(kinds(&s.multi, t).is_empty());
    crate::sheet::confirm_configure(&mut s);

    assert_eq!(kinds(&s.multi, t), vec![(Kind::Compressor, false)]);
    s.multi.undo();
    assert!(kinds(&s.multi, t).is_empty());
}

fn power(s: &mut State) {
    if let Some(d) = s.dialog.as_mut() {
        d.on = !d.on;
    }
    rack_dialog_changed(s);
}

fn shown_bypass(s: &State, t: RackTarget) -> Option<bool> {
    s.multi.shown().and_then(|x| x.rack(t).map(|r| r.slots[0].bypass))
}

#[test]
fn power_in_a_rack_dialog_is_heard_and_cancel_turns_it_back() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);
    s.multi.insert_effect(t, 0, Values::of(Kind::Amplify), None);
    let id = ids(&s.multi, t)[0];

    edit_effect(&mut s, t, id);
    assert_eq!(s.dialog.as_ref().map(|d| d.on), Some(true));
    power(&mut s);
    let heard = shown_bypass(&s, t);
    s.close_dialog();

    assert_eq!(heard, Some(true));
    assert_eq!(shown_bypass(&s, t), Some(false));
}

#[test]
fn power_and_settings_from_a_rack_dialog_land_as_one_undo_step() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);
    s.multi.insert_effect(t, 0, Values::of(Kind::Amplify), None);
    let id = ids(&s.multi, t)[0];

    edit_effect(&mut s, t, id);
    if let Some(d) = s.dialog.as_mut() {
        d.params[0].set(-3.0);
    }
    power(&mut s);
    crate::sheet::confirm_configure(&mut s);
    assert_eq!(kinds(&s.multi, t), vec![(Kind::Amplify, true)]);
    s.multi.undo();

    assert_eq!(kinds(&s.multi, t), vec![(Kind::Amplify, false)]);
    assert_eq!(s.multi.shown().and_then(|x| x.rack(t).map(|r| r.slots[0].settings.value(0))), Some(0.0));
}

#[test]
fn a_bypassed_slot_opens_its_dialog_with_power_off() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);
    s.multi.insert_effect(t, 0, Values::of(Kind::Amplify), None);
    let id = ids(&s.multi, t)[0];
    s.multi.toggle_bypass(t, id);

    edit_effect(&mut s, t, id);

    assert_eq!(s.dialog.as_ref().map(|d| d.on), Some(false));
    assert_eq!(shown_bypass(&s, t), Some(true));
}

#[test]
fn an_insert_with_power_off_adds_a_bypassed_slot() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);

    insert_kind(&mut s, t, Kind::Compressor);
    power(&mut s);
    assert_eq!(shown_bypass(&s, t), Some(true));
    crate::sheet::confirm_configure(&mut s);

    assert_eq!(kinds(&s.multi, t), vec![(Kind::Compressor, true)]);
}

fn editing_a_slot(path: &Path) -> State {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);
    s.multi.insert_effect(t, 0, Values::of(Kind::Amplify), None);
    let id = ids(&s.multi, t)[0];
    edit_effect(&mut s, t, id);
    if let Some(d) = s.dialog.as_mut() {
        d.params[0].set(6.0);
    }
    rack_dialog_changed(&mut s);
    s.multi.opening = Some(path.to_path_buf());
    s
}

fn compressor_session() -> Session {
    let mut next = session(1);
    next.insert_slot(RackTarget::Track(0), 0, Values::of(Kind::Compressor), None);
    next
}

fn first_slot(s: &State) -> Option<Values> {
    s.multi.shown().and_then(|x| x.tracks[0].rack.slots.first()).map(|x| x.settings.clone())
}

#[test]
fn an_opened_session_closes_an_open_rack_dialog() {
    let path = PathBuf::from("other.fmsession");
    let mut s = editing_a_slot(&path);

    let opened = Opened { session: compressor_session(), notes: Vec::new(), resolved: 0 };
    deliver(&s, Done::Opened { generation: s.multi.generation, path, result: Ok(opened) });
    poll(&mut s);

    assert!(s.dialog.is_none());
    assert_eq!(first_slot(&s), Some(Values::of(Kind::Compressor)));
}

#[test]
fn an_imported_session_closes_an_open_rack_dialog() {
    let path = PathBuf::from("other.sesx");
    let mut s = editing_a_slot(&path);

    let imported = Imported { session: compressor_session(), notes: Vec::new() };
    deliver(&s, Done::Imported { generation: s.multi.generation, path, result: Ok(imported) });
    poll(&mut s);

    assert!(s.dialog.is_none());
    assert_eq!(first_slot(&s), Some(Values::of(Kind::Compressor)));
}

#[test]
fn a_new_session_closes_an_open_rack_dialog() {
    let mut s = rack_shell();

    insert_kind(&mut s, RackTarget::Master, Kind::Compressor);
    new_session(&mut s);

    assert!(s.dialog.is_none());
    assert!(s.multi.shown().is_some_and(|x| x.master_rack.slots.is_empty()));
}

fn print(rate: u32) -> Option<Arc<NoisePrint>> {
    let source = Session::single(peaks(rate, rate as usize), "Noise");
    NoisePrint::capture(&source, Span::between(0, u64::from(rate))).map(Arc::new)
}

fn noise_slot(print: Option<Arc<NoisePrint>>) -> Slot {
    Slot { id: 1, settings: Values::of(Kind::NoiseReduction), bypass: false, print, plugin: None, imported: None, preset: None }
}

#[test]
fn a_noise_reduction_slot_runs_only_with_a_print_at_the_session_rate() {
    assert!(slot_runs(&noise_slot(print(48_000)), 48_000));
    assert!(!slot_runs(&noise_slot(print(44_100)), 48_000));
    assert!(!slot_runs(&noise_slot(None), 48_000));
    assert!(slot_runs(
        &Slot { id: 2, settings: Values::of(Kind::Eq), bypass: false, print: None, plugin: None, imported: None, preset: None },
        48_000
    ));
}

#[test]
fn the_insert_menu_names_why_noise_reduction_is_off() {
    let without = format!("{:?}", rack_menu(false, &[], Vec::new()));
    let with = format!("{:?}", rack_menu(true, &[], Vec::new()));

    assert!(without.contains("Noise Reduction (needs a noise print at the session rate)"));
    assert!(with.contains("Noise Reduction…") && !with.contains("needs a noise print"));
}

#[test]
fn noise_reduction_is_not_offered_without_a_print() {
    let mut s = rack_shell();

    insert_kind(&mut s, RackTarget::Master, Kind::NoiseReduction);

    assert!(s.dialog.is_none());
    assert!(!runs_live(Kind::NoiseReduction, false));
    assert!(runs_live(Kind::NoiseReduction, true));
}

fn duck_shell(voice: Arc<Peaks>) -> State {
    let mut s = shell();
    let mut session = session(2);
    session.tracks[0].clips.push(clip(peaks(NEW_RATE, 48_000), 0));
    session.tracks[1].clips.push(clip(voice, 0));
    s.multi.set_session(session, None);
    open_duck(&mut s, 0);
    s
}

fn ducked(s: &State) -> Done {
    let base = s.multi.session().cloned().unwrap_or_else(|| Arc::new(session(0)));
    let duck = Duck::default();
    let result = (!duck_regions(&base, 1, &duck).is_empty()).then(|| auto_duck(&base, 0, 1, &duck));
    Done::Ducked { generation: s.multi.generation, base, result }
}

#[test]
fn auto_duck_lands_as_one_undo_step() {
    let mut s = duck_shell(peaks(NEW_RATE, 48_000));
    assert_eq!(s.multi.duck.as_ref().and_then(|d| d.voice), Some(1));

    deliver(&s, ducked(&s));
    poll(&mut s);

    assert!(s.multi.duck.is_none());
    assert!(!volume(&s.multi).is_empty());
    s.multi.undo();
    assert!(volume(&s.multi).is_empty());
    assert!(!s.multi.can_undo());
}

#[test]
fn a_duck_computed_on_an_older_session_is_dropped() {
    let mut s = duck_shell(peaks(NEW_RATE, 48_000));
    let done = ducked(&s);
    s.multi.add_track();

    deliver(&s, done);
    poll(&mut s);

    assert!(volume(&s.multi).is_empty());
    assert_eq!(s.error.as_deref(), Some("The session changed while Auto-Duck ran. Run it again"));
}

#[test]
fn a_duck_for_a_replaced_session_is_dropped_without_a_message() {
    let mut s = duck_shell(peaks(NEW_RATE, 48_000));
    let done = ducked(&s);
    new_session(&mut s);

    deliver(&s, done);
    poll(&mut s);

    assert_eq!(s.error, None);
    assert!(!s.multi.can_undo());
}

#[test]
fn a_duck_with_nothing_to_duck_says_so_and_adds_no_step() {
    let silent = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(NEW_RATE, vec![vec![0.0; 48_000]]))));
    let mut s = duck_shell(silent);

    deliver(&s, ducked(&s));
    poll(&mut s);

    assert!(!s.multi.can_undo());
    assert_eq!(s.error.as_deref(), Some("Nothing to duck: Track 2 never rises above -30 dB"));
}

#[test]
fn a_duck_with_nothing_to_duck_keeps_hand_drawn_music_points() {
    let silent = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(NEW_RATE, vec![vec![0.0; 48_000]]))));
    let mut s = duck_shell(silent);
    let Some(mut drawn) = s.multi.edited() else { return };
    drawn.tracks[0].clips[0].volume.insert(1000, 0.5);
    s.multi.set_session(drawn, None);
    open_duck(&mut s, 0);

    deliver(&s, ducked(&s));
    poll(&mut s);

    assert_eq!(volume(&s.multi), vec![(1000, 0.5)]);
    assert!(!s.multi.can_undo());
}

#[test]
fn an_edit_that_moves_clips_drops_the_selected_point() {
    let mut m = clip_session();
    let (hit, x, y) = on_line(300.0);
    m.press_envelope(0, hit, x, y, LANE);
    m.release_envelope(false);
    m.cursor = 500;

    assert!(m.split());

    assert_eq!(m.point, None);
    assert!(!m.delete_point());
}

fn plugin_info(dir: &Path) -> fm_studio_engine::PluginInfo {
    let bundle = crate::test_plugin::install(dir);
    fm_studio_engine::scan_bundle(&bundle).expect("scanned").remove(0)
}

fn master_plugin(session: &Session) -> Option<Arc<PluginSlot>> {
    session.master_rack.slots.first().and_then(|x| x.plugin.clone())
}

#[test]
fn saving_writes_the_live_plugin_state_into_the_session_file() {
    let dir = temp("plugin-save");
    let mut s = shell();
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let waker: rune::Waker = Arc::new(move || {
        if let Ok(tx) = tx.lock() {
            tx.send(()).expect("test is waiting");
        }
    });
    assert!(s.shared.waker.set(waker).is_ok());
    plugins::insert(&mut s, RackTarget::Master, plugin_info(dir.path()));
    let slot = s.multi.session().and_then(|x| x.master_rack.slots.first()).map(|x| x.id).expect("a slot");
    let edited = fm_studio_engine::PluginState { component: 0.6f64.to_le_bytes().to_vec(), controller: Vec::new() };
    s.player.as_mut().and_then(|p| p.plugin(slot)).expect("live").set_state(&edited).expect("state set");
    let path = dir.path().join("Show.fmsession");

    start_save(&mut s, path.clone());
    rx.recv().expect("saved");
    poll(&mut s);

    assert_eq!(s.error, None);
    assert!(!s.multi.is_dirty());
    let saved = load_session(&path).expect("saved session");
    assert_eq!(master_plugin(&saved).map(|p| p.state.clone()), Some(edited));
}

#[test]
fn a_session_whose_plugin_is_missing_opens_says_so_once_and_keeps_the_slot() {
    let dir = temp("plugin-missing");
    let mut info = plugin_info(dir.path());
    info.path = dir.path().join("Gone.vst3");
    let mut session = Session::empty(NEW_RATE, NEW_CHANNELS);
    let state = fm_studio_engine::PluginState { component: 0.4f64.to_le_bytes().to_vec(), controller: Vec::new() };
    session.insert_plugin(RackTarget::Master, 0, PluginSlot { info: info.clone(), state, latency: 0 });
    let path = dir.path().join("Show.fmsession");
    save_session(&session, &path).expect("saved");
    let mut s = shell();
    s.multi.opening = Some(path.clone());

    deliver(&s, open_job(s.multi.generation, path.clone()));
    poll(&mut s);

    let expected = format!("{} could not load: the plugin file is missing. It stays in the rack but does nothing.", info.name);
    assert_eq!(s.error.as_deref(), Some(expected.as_str()));
    let opened = s.multi.session().cloned().expect("opened");
    assert_eq!(master_plugin(&opened), master_plugin(&session));
    assert!(!s.multi.is_dirty());
    s.error = None;
    s.player = None;
    sync_player(&mut s);
    assert_eq!(s.error, None);
    assert_eq!(s.multi.session().and_then(|x| master_plugin(x)), master_plugin(&session));
}

#[test]
fn amending_a_document_without_history_keeps_it_clean_and_adds_no_undo_step() {
    let mut m = multi(session(1));

    m.amend(session(2));

    assert_eq!(m.session().map(|x| x.tracks.len()), Some(2));
    assert!(!m.is_dirty());
    assert!(!m.can_undo());
}

#[test]
fn amending_a_document_with_history_keeps_its_undo_steps() {
    let mut m = multi(session(1));
    m.add_track();

    m.amend(session(5));

    assert_eq!(m.session().map(|x| x.tracks.len()), Some(5));
    assert!(m.can_undo());
}

fn view_runtime(s: State) -> rune::Runtime<State> {
    let mut rt = rune::Runtime::new(s, crate::view::view, (1280.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn press(rt: &mut rune::Runtime<State>, key: &str, at: f64) {
    let (x, y) = rt.find(key).expect(key);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(at);
}

#[test]
fn a_single_click_on_a_track_volume_starts_typing_without_an_undo_step() {
    let mut s = shell();
    s.multi.set_session(session(2), None);
    let mut rt = view_runtime(s);

    press(&mut rt, "volume-0", 1.0);

    assert_eq!(rt.state.multi.editing, Some(Param::Volume(0)));
    assert!(!rt.state.multi.can_undo());
    rt.update(|s, _| s.multi.edit.replace_text("-6"));
    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(2.0);
    assert_eq!(rt.state.multi.editing, None);
    let gain = rt.state.multi.session().map(|x| x.tracks[0].gain).expect("session");
    assert!((gain - 0.501).abs() < 1e-3, "the typed -6 dB lands: {gain}");
}

#[test]
fn a_drag_on_a_track_volume_scrubs_and_does_not_start_typing() {
    let mut s = shell();
    s.multi.set_session(session(2), None);
    let mut rt = view_runtime(s);
    let (x, y) = rt.find("volume-0").expect("volume");

    rt.pointer_down(x, y);
    rt.pointer_move(x + 10.0, y);
    rt.pointer_move(x + 20.0, y);
    rt.pointer_up(x + 20.0, y);
    rt.frame(1.0);

    assert_eq!(rt.state.multi.editing, None);
    assert!(rt.state.multi.can_undo());
}

#[test]
fn the_duck_form_types_on_a_click_and_return_commits_without_ducking() {
    let mut rt = view_runtime(duck_shell(peaks(NEW_RATE, 48_000)));
    press(&mut rt, "duck-value-0", 1.0);
    assert_eq!(rt.state.multi.duck.as_ref().and_then(|d| d.typing), Some(0));
    rt.update(|s, _| {
        if let Some(d) = &mut s.multi.duck {
            d.fields[0].edit.replace_text("-30");
        }
    });

    rt.key(rune::KeyEvent::from(rune::Key::Enter));
    rt.frame(2.0);

    let duck = rt.state.multi.duck.as_ref().expect("the form stays open");
    assert_eq!(duck.fields[0].value, -30.0);
    assert_eq!(duck.typing, None);
    assert!(!duck.running);
}

#[test]
fn escape_in_a_typed_duck_value_cancels_typing_and_keeps_the_form() {
    let mut rt = view_runtime(duck_shell(peaks(NEW_RATE, 48_000)));
    let before = rt.state.multi.duck.as_ref().map(|d| d.fields[0].value);
    press(&mut rt, "duck-value-0", 1.0);
    rt.update(|s, _| {
        if let Some(d) = &mut s.multi.duck {
            d.fields[0].edit.replace_text("-30");
        }
    });

    rt.key(rune::KeyEvent::from(rune::Key::Escape));
    rt.frame(2.0);

    let duck = rt.state.multi.duck.as_ref().expect("the form stays open");
    assert_eq!(Some(duck.fields[0].value), before);
    assert_eq!(duck.typing, None);
}

#[test]
fn a_clip_drag_lands_on_the_row_under_it_with_mixed_heights() {
    let heights = [200.0, 30.0, 76.0];

    assert_eq!(target_track(0, 90.0, &heights), 0);
    assert_eq!(target_track(0, 105.0, &heights), 1);
    assert_eq!(target_track(0, 140.0, &heights), 2);
    assert_eq!(target_track(2, -60.0, &heights), 1);
    assert_eq!(target_track(2, -100.0, &heights), 0);
}

fn heights(m: &Multi) -> Vec<Height> {
    m.session().map_or_else(Vec::new, |s| s.tracks.iter().map(|t| t.height).chain(s.buses.iter().map(|b| b.height)).collect())
}

fn sized(px: f32) -> Height {
    Height { px: Some(px), collapsed: false }
}

fn resize(m: &mut Multi, row: Row, by: f32) {
    m.begin_resize(row);
    m.resize_by(by);
    m.end_resize(false);
}

#[test]
fn a_cancelled_resize_keeps_the_old_height() {
    let mut m = multi(session(1));

    m.begin_resize(Row::Track(0));
    m.resize_by(50.0);
    assert_eq!(m.session().map(|s| m.row_h(s, Row::Track(0))), Some(126.0));
    m.end_resize(true);

    assert_eq!(heights(&m), vec![Height::default()]);
    assert!(!m.is_dirty());
}

#[test]
fn a_resize_clamps_to_the_height_range() {
    let mut m = multi(session(2));

    resize(&mut m, Row::Track(0), -500.0);
    resize(&mut m, Row::Track(1), 900.0);

    assert_eq!(heights(&m), vec![sized(track_height::MIN_H), sized(track_height::MAX_H)]);
}

#[test]
fn vertical_zoom_scales_open_tracks_and_buses_and_leaves_collapsed_rows_and_the_master() {
    let mut s = session(2);
    s.buses.push(fm_studio_engine::Bus::new("Reverb"));
    s.tracks[1].height = Height { px: Some(100.0), collapsed: true };
    let mut m = multi(s);

    m.vertical_zoom(VerticalZoom::In);
    assert_eq!(heights(&m), vec![sized(95.0), Height { px: Some(100.0), collapsed: true }, sized(70.0)]);
    m.vertical_zoom(VerticalZoom::Out);
    m.vertical_zoom(VerticalZoom::Out);
    assert_eq!(heights(&m), vec![sized(61.0), Height { px: Some(100.0), collapsed: true }, sized(45.0)]);
    assert_eq!(m.session().map(|s| s.master_height), Some(Height::default()));
    assert!(m.is_dirty());
    assert!(!m.can_undo());
}

#[test]
fn fitting_gives_open_rows_an_equal_share_after_collapsed_rows_and_hairlines() {
    let mut s = session(3);
    s.tracks[1].height.collapsed = true;
    let mut m = multi(s);
    m.tracks_h = 400.0;

    m.vertical_zoom(VerticalZoom::Fit);

    assert_eq!(heights(&m), vec![sized(183.0), Height { px: None, collapsed: true }, sized(183.0)]);
}

#[test]
fn a_height_change_that_changes_nothing_keeps_the_session_clean() {
    let mut s = session(1);
    s.tracks[0].height = sized(track_height::MAX_H);
    let mut m = multi(s);

    m.vertical_zoom(VerticalZoom::In);

    assert!(!m.is_dirty());
}

#[test]
fn undo_and_redo_keep_the_heights_the_user_set_since() {
    let mut m = multi(session(2));
    resize(&mut m, Row::Track(0), 50.0);
    m.add_track();
    resize(&mut m, Row::Track(1), -20.0);
    m.toggle_collapsed(Row::Master);

    m.undo();
    assert_eq!(heights(&m), vec![sized(126.0), sized(56.0)]);
    assert_eq!(m.session().map(|s| s.master_height.collapsed), Some(true));
    m.redo();
    assert_eq!(heights(&m), vec![sized(126.0), sized(56.0), Height::default()]);
    assert_eq!(m.session().map(|s| s.master_height.collapsed), Some(true));
}

#[test]
fn heights_survive_a_save_and_reopen() {
    let dir = temp("heights");
    let path = dir.path().join("Show.fmsession");
    let mut s = shell();
    s.multi.add_track();
    s.multi.add_track();
    resize(&mut s.multi, Row::Track(0), 64.0);
    s.multi.toggle_collapsed(Row::Track(1));
    resize(&mut s.multi, Row::Master, 20.0);
    let saved = s.multi.session().cloned().expect("a session");
    save_session(&saved, &path).expect("saved");
    s.multi.opening = Some(path.clone());

    deliver(&s, open_job(s.multi.generation, path.clone()));
    poll(&mut s);

    assert_eq!(heights(&s.multi), vec![sized(140.0), Height { px: None, collapsed: true }]);
    assert_eq!(s.multi.session().map(|x| x.master_height), Some(sized(68.0)));
    assert!(!s.multi.is_dirty());
}

#[test]
fn a_resize_carried_back_onto_the_saved_session_by_undo_stays_unsaved() {
    let mut m = one_clip(2);
    m.press_lane(0, Some((0, Part::Body)), 150.0, 38.0);
    m.drag_lane(200.0, 50.0, 0.0, true);
    m.release_lane(false);
    resize(&mut m, Row::Track(0), 40.0);

    m.undo();

    assert_eq!(audio(&m, 0), vec![(100, 100)]);
    assert_eq!(heights(&m)[0], sized(116.0));
    assert!(m.is_dirty());
}

#[test]
fn a_clip_grabbed_near_the_top_of_a_tall_row_stays_while_the_pointer_does() {
    let mut s = session(2);
    s.tracks[0].height = sized(400.0);
    s.place(0, clip(peaks(NEW_RATE, 100), 100));
    let mut m = multi(s);
    m.viewport.width = 400.0;

    m.press_lane(0, Some((0, Part::Body)), 150.0, 10.0);
    m.drag_lane(150.0, 0.0, 220.0, true);
    assert_eq!(m.shown().map(|s| s.tracks[0].clips.iter().filter(|c| c.source.is_some()).count()), Some(1));
    m.drag_lane(150.0, 0.0, 400.0, true);
    m.release_lane(false);

    assert_eq!(audio(&m, 0), vec![]);
    assert_eq!(audio(&m, 1), vec![(100, 100)]);
}

#[test]
fn collapsing_a_track_drops_its_selected_envelope_point() {
    let mut m = one_clip(1);
    m.press_envelope(0, Hit { clip: 0, line: Line::Volume, point: None }, 150.0, y_of(Line::Volume, 1.0, 76.0), 76.0);
    m.release_envelope(false);
    assert!(m.point.is_some());

    m.toggle_collapsed(Row::Track(0));

    assert_eq!(m.point, None);
    assert!(!m.delete_point());
    assert_eq!(m.session().map(|s| s.tracks[0].clips.iter().map(|c| c.volume.points.len()).sum::<usize>()), Some(1));
}

fn slot_preset(s: &State, t: RackTarget) -> Option<String> {
    s.multi.shown().and_then(|x| x.rack(t)?.slots.first()?.preset.clone())
}

fn dialog_preset(s: &State) -> String {
    s.dialog.as_ref().map(Dialog::preset_name).unwrap_or_default()
}

#[test]
fn a_named_slot_opens_under_its_name_and_an_edit_makes_it_custom() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);
    let mut session = s.multi.session().map(|x| Session::clone(x)).expect("session");
    let id = session.insert_slot(t, 0, great_hall(NEW_RATE), None).expect("slot");
    session.slot_mut(t, id).expect("slot").preset = Some("Great Hall".into());
    s.multi.set_session(session, None);

    edit_effect(&mut s, t, id);
    assert_eq!(dialog_preset(&s), "Great Hall");
    if let Some(d) = s.dialog.as_mut() {
        d.params[3].set(50.0);
    }
    rack_dialog_changed(&mut s);
    assert_eq!(dialog_preset(&s), "(Custom)");
    assert_eq!(slot_preset(&s, t), None);
    crate::sheet::confirm_configure(&mut s);

    assert_eq!(slot_preset(&s, t), None);
    s.multi.undo();
    assert_eq!(slot_preset(&s, t), Some("Great Hall".into()));
}

fn great_hall(rate: u32) -> Values {
    fm_studio_engine::factory_presets(Kind::Reverb, rate).into_iter().find(|p| p.name == "Great Hall").expect("Great Hall").settings
}

fn named_reverb_session(settings: Values, name: &str) -> Session {
    let mut next = session(1);
    let id = next.insert_slot(RackTarget::Track(0), 0, settings, None).expect("slot");
    next.slot_mut(RackTarget::Track(0), id).expect("slot").preset = Some(name.into());
    next
}

fn dads_great_hall() -> Values {
    let mut settings = great_hall(NEW_RATE);
    settings.values[2] += 10.0;
    settings
}

fn imported(s: &mut State, session: Session) {
    let path = PathBuf::from("dad.sesx");
    s.multi.opening = Some(path.clone());
    deliver(s, Done::Imported { generation: s.multi.generation, path, result: Ok(Imported { session, notes: Vec::new() }) });
    poll(s);
}

fn opened(s: &mut State, session: Session) {
    let path = PathBuf::from("dad.fmsession");
    s.multi.opening = Some(path.clone());
    deliver(s, Done::Opened { generation: s.multi.generation, path, result: Ok(Opened { session, notes: Vec::new(), resolved: 0 }) });
    poll(s);
}

fn first_dialog_preset(s: &mut State) -> String {
    let id = ids(&s.multi, RackTarget::Track(0))[0];
    edit_effect(s, RackTarget::Track(0), id);
    dialog_preset(s)
}

#[test]
fn an_imported_slot_whose_values_differ_from_its_preset_is_custom() {
    let mut s = rack_shell();
    imported(&mut s, named_reverb_session(dads_great_hall(), "Great Hall"));

    assert_eq!(slot_preset(&s, RackTarget::Track(0)), None);
    assert_eq!(first_dialog_preset(&mut s), "(Custom)");
}

#[test]
fn an_imported_slot_equal_to_its_factory_preset_keeps_the_name() {
    let mut s = rack_shell();
    imported(&mut s, named_reverb_session(great_hall(NEW_RATE), "Great Hall"));

    assert_eq!(slot_preset(&s, RackTarget::Track(0)).as_deref(), Some("Great Hall"));
    assert_eq!(first_dialog_preset(&mut s), "Great Hall");
}

#[test]
fn a_difference_the_dialog_does_not_show_keeps_the_name() {
    let mut s = rack_shell();
    let mut settings = great_hall(NEW_RATE);
    settings.values[2] += 1e-4;
    imported(&mut s, named_reverb_session(settings, "Great Hall"));

    assert_eq!(slot_preset(&s, RackTarget::Track(0)).as_deref(), Some("Great Hall"));
}

#[test]
fn a_loaded_slot_whose_values_differ_from_its_preset_is_custom() {
    let mut s = rack_shell();
    opened(&mut s, named_reverb_session(dads_great_hall(), "Great Hall"));
    assert_eq!(slot_preset(&s, RackTarget::Track(0)), None);

    opened(&mut s, named_reverb_session(great_hall(NEW_RATE), "Great Hall"));
    assert_eq!(slot_preset(&s, RackTarget::Track(0)).as_deref(), Some("Great Hall"));
}

#[test]
fn a_slot_named_after_a_user_preset_keeps_the_name_only_while_equal() {
    let data = temp("user-preset");
    let mut mine = great_hall(NEW_RATE);
    mine.values[2] = 40.0;
    crate::effect_presets::save(&crate::effect_presets::folder(data.path(), Kind::Reverb), "FHD Hall", &mine).expect("saved");
    let mut s = rack_shell();
    s.data_dir = Some(data.path().to_path_buf());

    imported(&mut s, named_reverb_session(mine.clone(), "FHD Hall"));
    assert_eq!(slot_preset(&s, RackTarget::Track(0)).as_deref(), Some("FHD Hall"));

    imported(&mut s, named_reverb_session(great_hall(NEW_RATE), "FHD Hall"));
    assert_eq!(slot_preset(&s, RackTarget::Track(0)), None);
}

#[test]
fn an_applied_rack_preset_keeps_slot_names_only_while_equal() {
    let mut s = rack_shell();
    let rack = |settings: Values| named_reverb_session(settings, "Great Hall").tracks[0].rack.clone();

    apply_rack(&mut s, RackTarget::Track(0), rack(dads_great_hall()));
    assert_eq!(slot_preset(&s, RackTarget::Track(0)), None);

    apply_rack(&mut s, RackTarget::Track(0), rack(great_hall(NEW_RATE)));
    assert_eq!(slot_preset(&s, RackTarget::Track(0)).as_deref(), Some("Great Hall"));
}

#[test]
fn a_factory_preset_picked_in_a_slot_dialog_names_the_slot() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);
    s.multi.insert_effect(t, 0, Values::of(Kind::Amplify), None);
    let id = ids(&s.multi, t)[0];

    edit_effect(&mut s, t, id);
    let menu = crate::effect_presets::menu(&s);
    let picked = menu.entries().iter().find_map(|e| match e {
        rune::PopupEntry::Item(item) if item.title() == "+3dB Boost" => Some(item.id().to_string()),
        _ => None,
    });
    crate::effect_presets::pick(&mut s, &picked.expect("+3dB Boost in the menu"));
    assert_eq!(slot_preset(&s, t).as_deref(), Some("+3dB Boost"), "heard while open");
    crate::sheet::confirm_configure(&mut s);

    assert_eq!(slot_preset(&s, t).as_deref(), Some("+3dB Boost"));
    edit_effect(&mut s, t, id);
    assert_eq!(dialog_preset(&s), "+3dB Boost");
}

#[test]
fn naming_a_slot_with_unchanged_values_is_its_own_undo_step() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);
    s.multi.insert_effect(t, 0, Values::of(Kind::Amplify), None);
    let id = ids(&s.multi, t)[0];

    assert!(s.multi.set_effect(t, id, Values::of(Kind::Amplify), false, Some("Flat".into()), None));

    assert_eq!(slot_preset(&s, t).as_deref(), Some("Flat"));
    s.multi.undo();
    assert_eq!(slot_preset(&s, t), None);
}

#[test]
fn a_noise_reduction_slot_takes_the_current_print_on_request_as_one_undo_step() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);
    let earlier = print(NEW_RATE);
    s.multi.insert_effect(t, 0, Values::of(Kind::NoiseReduction), earlier.clone());
    let id = s.multi.session().map(|x| x.tracks[0].rack.slots[0].id).expect("slot");
    s.noise_print = print(NEW_RATE);
    s.noise_from = Some("Room tone 0:01.000–0:02.000".into());
    let slot_print = |s: &State| s.multi.session().and_then(|x| x.tracks[0].rack.slots[0].print.clone());
    let note = |s: &State| s.dialog.as_ref().and_then(|d| d.note.clone());

    edit_effect(&mut s, t, id);
    assert_eq!(note(&s).as_deref(), Some(EARLIER_PRINT));
    assert!(can_take_print(&s));

    take_current_print(&mut s);

    assert!(slot_print(&s).zip(earlier.clone()).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b)));
    assert_eq!(note(&s), s.noise_from);
    assert!(!can_take_print(&s));
    let heard = s.multi.preview.as_ref().and_then(|x| x.tracks[0].rack.slots[0].print.clone());
    assert!(heard.zip(s.noise_print.clone()).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b)));
    crate::sheet::confirm_configure(&mut s);
    assert!(slot_print(&s).zip(s.noise_print.clone()).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b)));
    s.multi.undo();
    assert!(slot_print(&s).zip(earlier).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b)));
    s.multi.undo();
    assert!(s.multi.session().is_some_and(|x| x.tracks[0].rack.slots.is_empty()));
}

#[test]
fn cancel_drops_a_print_taken_in_the_rack_dialog() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);
    let earlier = print(NEW_RATE);
    s.multi.insert_effect(t, 0, Values::of(Kind::NoiseReduction), earlier.clone());
    let id = s.multi.session().map(|x| x.tracks[0].rack.slots[0].id).expect("slot");
    s.noise_print = print(NEW_RATE);
    let dirty = s.multi.is_dirty();
    edit_effect(&mut s, t, id);
    take_current_print(&mut s);

    s.close_dialog();

    let kept = s.multi.session().and_then(|x| x.tracks[0].rack.slots[0].print.clone());
    assert!(kept.zip(earlier).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b)));
    assert_eq!(s.multi.is_dirty(), dirty);
    assert!(s.multi.preview.is_none());
    s.multi.undo();
    assert!(s.multi.session().is_some_and(|x| x.tracks[0].rack.slots.is_empty()));
}

#[test]
fn a_noise_reduction_slot_with_no_print_says_so_and_offers_the_current_one() {
    let mut s = rack_shell();
    let t = RackTarget::Track(0);
    s.multi.insert_effect(t, 0, Values::of(Kind::NoiseReduction), None);
    let id = s.multi.session().map(|x| x.tracks[0].rack.slots[0].id).expect("slot");
    s.noise_print = print(NEW_RATE);
    s.noise_from = Some("Room tone".into());

    edit_effect(&mut s, t, id);

    assert_eq!(s.dialog.as_ref().and_then(|d| d.note.clone()).as_deref(), Some(NO_PRINT));
    assert!(can_take_print(&s));
}

fn crossfaded() -> State {
    let mut s = shell();
    let mut next = session(1);
    next.add_clip(0, clip(peaks(NEW_RATE, 100), 100));
    next.add_clip(0, clip(peaks(NEW_RATE, 100), 150));
    replace_session(&mut s, next, None);
    s.multi.selected = Some((0, 1));
    s
}

fn shapes(s: &State) -> Vec<(FadeShape, FadeShape)> {
    s.multi.session().map_or_else(Vec::new, |x| x.tracks[0].clips.iter().map(|c| (c.fade_in.shape, c.fade_out.shape)).collect())
}

#[test]
fn the_clip_menu_offers_crossfade_symmetry_only_on_a_crossfaded_edge_and_stacking_only_over_another_clip() {
    let s = crossfaded();
    let menu = clip_menu(&s);
    let on = |id: &str| menu.find(id).is_some_and(|i| i.is_enabled());
    let checked = |id: &str| menu.find(id).is_some_and(|i| i.is_checked());

    assert!(on("fade-in-symmetric") && on("fade-in-asymmetric") && checked("fade-in-asymmetric") && !checked("fade-in-symmetric"));
    assert!(!on("fade-out-symmetric") && !on("fade-out-linear"));
    assert!(on("fade-in-cosine") && checked("fade-in-cosine") && !checked("fade-in-linear"));
    assert!(checked("auto-crossfade"));
    assert!(!on("front") && on("back"));
}

#[test]
fn an_asymmetric_crossfade_shapes_only_the_picked_side_and_a_symmetric_one_shapes_both() {
    let mut s = crossfaded();
    let (cosine, linear) = (FadeShape::SCurve, FadeShape::Linear);

    clip_command(&mut s, "fade-in-linear");
    assert_eq!(shapes(&s), [(cosine, cosine), (linear, cosine)]);

    clip_command(&mut s, "fade-in-symmetric");
    assert_eq!(shapes(&s), [(cosine, linear), (linear, cosine)]);
    clip_command(&mut s, "fade-in-cosine");
    assert_eq!(shapes(&s), [(cosine, cosine), (cosine, cosine)]);
    assert!(clip_menu(&s).find("fade-in-symmetric").is_some_and(|i| i.is_checked()));

    s.multi.undo();
    assert_eq!(shapes(&s), [(cosine, linear), (linear, cosine)]);
}

#[test]
fn restacking_moves_which_clip_covers_the_overlap() {
    let mut s = shell();
    let mut next = session(1);
    next.add_clip(0, crossfading(clip(peaks(NEW_RATE, 100), 100), false));
    next.add_clip(0, crossfading(clip(peaks(NEW_RATE, 100), 150), false));
    replace_session(&mut s, next, None);
    s.multi.selected = Some((0, 1));

    clip_command(&mut s, "back");

    let track = s.multi.session().map(|x| x.tracks[0].clone()).expect("session");
    assert_eq!(track.front_order(), [1, 0]);
    assert!(track.crossfades().is_empty());
    let menu = clip_menu(&s);
    assert!(menu.find("front").is_some_and(|i| i.is_enabled()) && !menu.find("back").is_some_and(|i| i.is_enabled()));

    clip_command(&mut s, "front");
    assert_eq!(s.multi.session().map(|x| x.tracks[0].front_order()), Some(vec![0, 1]));
    s.multi.undo();
    assert_eq!(s.multi.selected, Some((0, 1)));
}

#[test]
fn turning_automatic_crossfades_off_makes_the_next_move_cover_instead() {
    let mut s = crossfaded();
    clip_command(&mut s, "auto-crossfade");
    assert!(!s.settings.auto_crossfade);
    assert!(!clip_menu(&s).find("auto-crossfade").is_some_and(|i| i.is_checked()));

    let x = s.multi.viewport.x_of(200.0);
    s.multi.press_lane(0, Some((1, Part::Body)), x, 20.0);
    s.multi.drag_lane(x + 10.0, 10.0, 0.0, s.settings.auto_crossfade);
    s.multi.release_lane(false);

    let track = s.multi.session().map(|x| x.tracks[0].clone()).expect("session");
    let at = track.clips[1].at;
    assert!(at > 150 && track.crossfades().is_empty(), "{at}");
    assert_eq!(track.clips.iter().map(|c| c.z).collect::<Vec<_>>(), [0, 1]);
}

fn crossfaded_multi(asymmetric: bool) -> Multi {
    let mut s = session(1);
    s.add_clip(0, clip(peaks(NEW_RATE, 100), 100));
    s.add_clip(0, Clip { head: Join { crossfade: true, asymmetric }, ..clip(peaks(NEW_RATE, 100), 150) });
    multi(s)
}

fn drag_handle(m: &mut Multi, clip: usize, part: Part, at: u64) {
    let x = m.viewport.x_of(at as f64);
    m.press_lane(0, Some((clip, part)), x, 5.0);
    m.drag_lane(x - 30.0, -30.0, -SHAPE_DY - 1.0, true);
    m.release_lane(false);
}

fn fades(m: &Multi) -> Vec<(Fade, Fade)> {
    m.session().map_or_else(Vec::new, |s| s.tracks[0].clips.iter().map(|c| (c.fade_in, c.fade_out)).collect())
}

fn crossfade_spans(m: &Multi) -> Vec<(u64, u64)> {
    m.session().map_or_else(Vec::new, |s| s.tracks[0].crossfades().into_iter().map(|x| (x.span.start, x.span.end)).collect())
}

#[test]
fn dragging_a_crossfade_handle_reshapes_both_sides_in_one_undo_step_and_keeps_its_length() {
    let mut m = crossfaded_multi(false);
    let before = fades(&m);

    drag_handle(&mut m, 1, Part::FadeIn, 200);

    assert_eq!(crossfade_spans(&m), [(150, 200)]);
    let after = fades(&m);
    assert_eq!((after[0].1.shape, after[1].0.shape), (FadeShape::Linear, FadeShape::Linear));
    assert_eq!((after[0].1.len, after[1].0.len), (before[0].1.len, before[1].0.len));
    m.undo();
    assert_eq!(fades(&m), before);
}

#[test]
fn the_clip_menu_checks_the_shape_a_crossfade_handle_drag_gave() {
    let mut s = crossfaded();

    drag_handle(&mut s.multi, 1, Part::FadeIn, 200);

    let menu = clip_menu(&s);
    let checked = |id: &str| menu.find(id).is_some_and(|i| i.is_checked());
    assert_eq!(shapes(&s)[1].0, FadeShape::Linear);
    assert!(checked("fade-in-linear") && !checked("fade-in-cosine") && checked("fade-in-asymmetric"));
}

#[test]
fn dragging_the_back_clips_handle_of_an_asymmetric_crossfade_reshapes_only_that_side() {
    let mut m = crossfaded_multi(true);

    drag_handle(&mut m, 0, Part::FadeOut, 150);

    assert_eq!(crossfade_spans(&m), [(150, 200)]);
    let after = fades(&m);
    assert_eq!((after[0].1.shape, after[1].0.shape), (FadeShape::Linear, FadeShape::SCurve));
}

fn level(value: f32, frames: usize) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(NEW_RATE, vec![vec![value; frames]]))))
}

fn render_bits(s: &Session) -> Vec<u32> {
    let mut out = vec![0.0; s.frames() as usize * s.channels];
    fm_studio_engine::render_all(s, 0, &mut out, s.channels);
    out.iter().map(|v| v.to_bits()).collect()
}

fn lcg(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    *seed >> 33
}

#[test]
fn nudging_a_covered_clip_over_another_and_back_keeps_its_stacking_and_the_render() {
    let mut next = session(1);
    next.add_clip(0, clip(level(0.2, 300), 0));
    next.add_clip(0, clip(level(0.4, 300), 200));
    next.add_clip(0, clip(level(0.8, 200), 400));
    next.restack(0, 2, false);
    let mut m = multi(next);
    m.viewport.frames_per_point = 10.0;
    m.selected = Some((0, 2));
    let before = m.session().map(|s| (s.tracks[0].clone(), render_bits(s))).expect("session");

    for _ in 0..30 {
        assert!(m.nudge_clip(true));
    }
    let moved = m.selected.and_then(|(_, c)| m.session().map(|s| s.tracks[0].clips[c].clone())).expect("moved clip");
    assert_eq!((moved.at, moved.z, moved.head, moved.tail), (700, before.0.clips[2].z, before.0.clips[2].head, before.0.clips[2].tail));
    for _ in 0..30 {
        assert!(m.nudge_clip(false));
    }

    let after = m.session().map(|s| (s.tracks[0].clips.iter().map(|c| (c.at, c.z)).collect::<Vec<_>>(), render_bits(s))).expect("session");
    assert_eq!(after.0, before.0.clips.iter().map(|c| (c.at, c.z)).collect::<Vec<_>>());
    assert_eq!(after.1, before.1);
}

fn covered(track: &Track, front_of: usize, (from, to): (u64, u64)) -> bool {
    let z = track.clips[front_of].z;
    let mut front: Vec<(u64, u64)> = track.clips.iter().filter(|o| o.z > z && o.source.is_some()).map(|o| (o.at, o.end())).collect();
    front.sort_unstable();
    let mut reach = from;
    for (at, end) in front {
        if at <= reach && end > reach {
            reach = end;
        }
    }
    reach >= to
}

fn heard_only_through_a_ramp_in_front(track: &Track, overlaps: &fm_studio_engine::Overlaps, clip: usize, edge: Edge) -> bool {
    let crossfades: Vec<_> =
        overlaps.crossfades().iter().filter(|x| if edge == Edge::Start { x.into == clip } else { x.out == clip }).copied().collect();
    if crossfades.is_empty() {
        let c = &track.clips[clip];
        let (fade_in, fade_out) = overlaps.fades(clip).expect("fades");
        let region =
            if edge == Edge::Start { (c.at, c.at + visible(fade_in, c.len)) } else { (c.end() - visible(fade_out, c.len), c.end()) };
        return covered(track, clip, region);
    }
    crossfades.iter().all(|x| covered(track, x.front, (x.span.start, x.span.end)))
}

#[test]
fn every_fade_handle_a_press_reaches_shapes_the_render_and_every_edge_seen_outside_a_front_ramp_has_one() {
    let lane_h = 120.0;
    for seed in 0..300u64 {
        let mut rng = seed;
        let mut s = shell();
        let mut next = session(1);
        let count = 3 + lcg(&mut rng) % 3;
        for k in 0..count {
            let at = 100 * (lcg(&mut rng) % 10);
            let len = 100 * (2 + lcg(&mut rng) % 6);
            let mut c = clip(level(0.1 + 0.17 * k as f32, len as usize), at);
            for edge in [Edge::Start, Edge::End] {
                if lcg(&mut rng).is_multiple_of(3) {
                    *c.fade_mut(edge) = Fade { len: 40, shape: FadeShape::Linear, skip: 0 };
                }
                c.join_mut(edge).asymmetric = lcg(&mut rng).is_multiple_of(2);
            }
            next.add_clip(0, c);
        }
        replace_session(&mut s, next, None);
        s.multi.viewport = Viewport { start: 0.0, frames_per_point: 4.0, width: 2000.0 };
        let track = s.multi.session().map(|x| x.tracks[0].clone()).expect("session");
        let v = s.multi.viewport.clone();
        let overlaps = track.overlaps();
        let mut reached = std::collections::BTreeSet::new();
        for h in crate::multi_view::lane_handles(&track, &overlaps, &v) {
            let (fade_in, fade_out) = overlaps.fades(h.clip).expect("fades");
            if visible(if h.edge == Edge::Start { fade_in } else { fade_out }, track.clips[h.clip].len) == 0 {
                continue;
            }
            let part = if h.edge == Edge::Start { Part::FadeIn } else { Part::FadeOut };
            let pressed =
                (-12..=12).any(|k| crate::multi_view::hit(&track, &v, h.x + k as f32 * 0.5, 2.0 + 4.0, lane_h) == Some((h.clip, part)));
            assert!(
                pressed,
                "seed {seed}: {h:?} takes no press: {:?} {:?} {:?}",
                (-12..=12).map(|k| crate::multi_view::hit(&track, &v, h.x + k as f32 * 0.5, 2.0 + 4.0, lane_h)).collect::<Vec<_>>(),
                track.clips.iter().map(|c| (c.at, c.len, c.z, c.fade_in.len, c.fade_out.len)).collect::<Vec<_>>(),
                crate::multi_view::lane_handles(&track, &overlaps, &v)
            );
            reached.insert((h.clip, h.edge == Edge::Start));
        }
        for i in 0..track.clips.len() {
            let Some((fade_in, fade_out)) = overlaps.fades(i) else { continue };
            for (start, fade, id) in [(true, fade_in, "fade-in"), (false, fade_out, "fade-out")] {
                let edge = if start { Edge::Start } else { Edge::End };
                if visible(fade, track.clips[i].len) == 0 || heard_only_through_a_ramp_in_front(&track, &overlaps, i, edge) {
                    continue;
                }
                s.multi.selected = Some((0, i));
                let before = render_bits(s.multi.session().expect("session"));
                let shape = if fade.shape == FadeShape::Linear { "cosine" } else { "linear" };
                clip_command(&mut s, &format!("{id}-{shape}"));
                let after = render_bits(s.multi.session().expect("session"));
                if s.multi.session().is_some_and(|x| {
                    x.tracks[0]
                        .clips
                        .iter()
                        .zip(&track.clips)
                        .any(|(a, b)| a.fade(Edge::Start) != b.fade(Edge::Start) || a.fade(Edge::End) != b.fade(Edge::End))
                }) {
                    s.multi.undo();
                }
                assert_eq!(
                    after != before,
                    reached.contains(&(i, start)),
                    "seed {seed}, clip {i}, {id}: {:?}",
                    track.clips.iter().map(|c| (c.at, c.len, c.z)).collect::<Vec<_>>()
                );
            }
        }
    }
}

#[test]
fn a_flat_drag_on_a_symmetric_crossfades_back_handle_keeps_the_shape_the_render_plays() {
    let mut next = session(1);
    next.add_clip(0, Clip { fade_out: Fade { shape: FadeShape::Linear, ..Fade::CLIP }, ..clip(level(0.2, 100), 100) });
    next.add_clip(0, Clip { head: Join { crossfade: true, asymmetric: false }, ..clip(level(0.8, 100), 150) });
    let mut m = multi(next);
    let before = render_bits(m.session().expect("session"));

    let x = m.viewport.x_of(150.0);
    m.press_lane(0, Some((0, Part::FadeOut)), x, 5.0);
    m.drag_lane(x + 20.0, 20.0, 0.0, true);
    m.release_lane(false);

    assert_eq!(render_bits(m.session().expect("session")), before);
    assert_eq!(fades(&m)[1].0.shape, FadeShape::SCurve);
}
