use super::*;
use crate::app::State;
use fm_studio_engine::{AudioData, Span};

fn peak(min: f32, max: f32) -> Peak {
    Peak { min, max }
}

#[test]
fn full_scale_fills_the_meter_and_the_floor_empties_it() {
    assert_eq!(meter_frac(1.0), 1.0);
    assert_eq!(meter_frac(2.0), 1.0);
    assert_eq!(meter_frac(0.001), 0.0);
    assert_eq!(meter_frac(0.0), 0.0);
}

#[test]
fn minus_six_db_sits_at_nine_tenths() {
    assert!((meter_frac(10f32.powf(-6.0 / 20.0)) - 0.9).abs() < 1e-5);
    assert!((meter_frac(10f32.powf(-30.0 / 20.0)) - 0.5).abs() < 1e-5);
}

#[test]
fn a_held_peak_waits_then_falls_to_the_level() {
    assert_eq!(hold_step((0.8, 1.0), 0.5, 2.0), (0.8, 1.0));
    assert_eq!(hold_step((0.8, 1.0), 0.5, 2.6), (0.5, 2.6));
}

#[test]
fn a_higher_level_takes_the_hold_at_once() {
    assert_eq!(hold_step((0.5, 1.0), 0.7, 1.1), (0.7, 1.1));
}

#[test]
fn a_live_column_merges_the_blocks_it_covers() {
    let base = [peak(-0.1, 0.1), peak(-0.5, 0.2), peak(-0.2, 0.9)];
    assert_eq!(live_column(&base, 1000, 1000.0, 1128.0), Some(peak(-0.5, 0.2)));
    assert_eq!(live_column(&base, 1000, 1064.0, 1192.0), Some(peak(-0.5, 0.9)));
}

#[test]
fn a_live_column_before_the_take_or_past_its_end_is_empty() {
    let base = [peak(-0.1, 0.1)];
    assert_eq!(live_column(&base, 1000, 0.0, 900.0), None);
    assert_eq!(live_column(&base, 1000, 1100.0, 1200.0), None);
}

#[test]
fn simulated_mode_offers_only_the_simulated_input() {
    assert_eq!(inputs(AudioMode::Simulated), vec![(Input::Simulated, SIMULATED.to_string())]);
}

#[test]
fn an_empty_hold_sits_outside_the_bar() {
    assert!(hold_x(0.0) <= -METER_W);
    assert_eq!(hold_x(1.0), METER_W - 1.0);
}

#[test]
fn audio_the_ring_dropped_is_reported_in_milliseconds() {
    let mut rec = Rec::new();
    let (recorder, mut push) = Recorder::manual(1_000, 1);
    rec.recorder = Some(recorder);
    rec.start(Target::Wave { doc: 1, at: 0, limit: None }, None).expect("start");
    push.push(&[0.1; 5_000]);
    let stopped = rec.stop();
    assert_eq!(stopped.problem.as_deref(), Some("5000 ms of audio was lost"));
}

#[test]
fn a_clean_take_reports_no_problem() {
    let mut rec = Rec::new();
    let (recorder, mut push) = Recorder::manual(1_000, 1);
    rec.recorder = Some(recorder);
    rec.start(Target::Wave { doc: 1, at: 0, limit: None }, None).expect("start");
    push.push(&[0.1; 500]);
    let stopped = rec.stop();
    assert_eq!(stopped.problem, None);
    assert!(stopped.take.is_ok_and(|t| t.is_some()));
}

#[test]
fn a_drop_shorter_than_a_millisecond_is_still_reported() {
    let mut rec = Rec::new();
    let (recorder, mut push) = Recorder::manual(48_000, 1);
    rec.recorder = Some(recorder);
    rec.start(Target::Wave { doc: 1, at: 0, limit: None }, None).expect("start");
    push.push(&vec![0.1; 48_000 * 4 + 10]);
    let stopped = rec.stop();
    assert_eq!(stopped.problem.as_deref(), Some("4001 ms of audio was lost"));
}

#[test]
fn lost_audio_is_counted_at_the_device_rate() {
    let mut rec = Rec::new();
    let (recorder, mut push) = Recorder::manual_at(1_000, 2_000, 1);
    rec.recorder = Some(recorder);
    rec.start(Target::Wave { doc: 1, at: 0, limit: None }, None).expect("start");
    push.push(&[0.1; 5_000]);
    let stopped = rec.stop();
    assert_eq!(stopped.problem.as_deref(), Some("5000 ms of audio was lost"));
}

#[test]
fn an_input_opened_at_another_rate_reopens_at_its_own_rate() {
    let mut rec = Rec::new();
    rec.open(AudioMode::Simulated, Some(22_050)).expect("open at 22.05 kHz");

    rec.open(AudioMode::Simulated, None).expect("open at the input's rate");

    assert_eq!(rec.rate(), Some(48_000));
    rec.close();
}

#[test]
fn resetting_the_input_picks_the_default_and_reopens_at_the_same_rate() {
    let mut rec = Rec::new();
    rec.input = Input::Named("Line in".into());
    rec.input_name = "Line in".into();
    rec.open(AudioMode::Simulated, Some(22_050)).expect("open at 22.05 kHz");

    rec.reset_input(AudioMode::Simulated).expect("reopen");

    assert_eq!((&rec.input, rec.input_name.as_str(), rec.rate()), (&Input::Default, DEFAULT_INPUT, Some(22_050)));
    rec.close();
}

fn recording_over(selection: Span, doc_rate: u32, device_rate: u32, pushed: usize) -> State {
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    let audio = AudioData::from_vecs(doc_rate, vec![vec![0.25; doc_rate as usize]]);
    s.load_generated("A.wav", Arc::new(Peaks::build(Arc::new(audio))));
    s.selection = Some(selection);
    let (recorder, mut push) = Recorder::manual_at(device_rate, doc_rate, 1);
    s.rec.recorder = Some(recorder);
    s.rec.requested = Some(doc_rate);
    s.record();
    assert_eq!(s.rec.target, Some(Target::Wave { doc: 1, at: selection.start, limit: Some(selection.len()) }));
    push.push(&vec![0.5; pushed]);
    s.finish_record();
    s
}

#[test]
fn record_over_a_selection_stops_at_the_selection_end_and_keeps_it_selected() {
    let s = recording_over(Span::between(40_000, 46_000), 48_000, 48_000, 20_000);

    assert_eq!(s.selection, Some(Span::between(40_000, 46_000)));
    assert_eq!(s.frames(), 48_000);
}

#[test]
fn record_over_a_selection_through_a_rate_conversion_is_cut_in_document_frames() {
    let s = recording_over(Span::between(30_000, 40_000), 44_100, 48_000, 48_000);

    assert_eq!(s.selection, Some(Span::between(30_000, 40_000)));
    assert_eq!(s.frames(), 44_100);
}
