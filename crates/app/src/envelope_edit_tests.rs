use super::*;
use fm_studio_engine::{AudioData, Peaks};
use std::sync::Arc;

const LANE: f32 = 76.0;

fn track(points: &[(u64, f32)]) -> Track {
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.0; 400]]))));
    let mut clip = Clip::whole(source, 100);
    clip.offset = 50;
    clip.len = 200;
    for &(pos, value) in points {
        clip.volume.insert(pos, value);
    }
    let mut t = Track::new("Voice");
    t.clips.push(clip);
    t
}

fn viewport() -> Viewport {
    Viewport { start: 0.0, frames_per_point: 1.0, width: 400.0 }
}

#[test]
fn unity_gain_sits_at_a_fixed_height_below_the_top() {
    let unity = y_of(Line::Volume, 1.0, LANE);

    assert!((unity - (TOP + height(LANE) * 15.0 / 63.0)).abs() < 0.01);
    assert_eq!(y_of(Line::Volume, 0.0, LANE), TOP + height(LANE));
    assert_eq!(y_of(Line::Volume, 100.0, LANE), TOP);
}

#[test]
fn the_bottom_of_the_volume_range_is_silence() {
    assert_eq!(value_at_y(Line::Volume, TOP + height(LANE), LANE), 0.0);
    assert!((value_at_y(Line::Volume, y_of(Line::Volume, 0.5, LANE), LANE) - 0.5).abs() < 1e-4);
}

#[test]
fn pan_centre_is_the_middle_and_left_is_up() {
    assert_eq!(y_of(Line::Pan, 0.0, LANE), TOP + height(LANE) / 2.0);
    assert_eq!(y_of(Line::Pan, -1.0, LANE), TOP);
    assert_eq!(value_at_y(Line::Pan, TOP + height(LANE), LANE), 1.0);
}

#[test]
fn positions_are_source_frames_clamped_to_the_clip() {
    let t = track(&[]);
    let clip = &t.clips[0];

    assert_eq!(pos_at(clip, 150), 100);
    assert_eq!(pos_at(clip, 0), 50);
    assert_eq!(pos_at(clip, 999), 250);
    assert_eq!(frame_of(clip, 100), Some(150));
    assert_eq!(frame_of(clip, 10), None);
}

#[test]
fn the_line_runs_from_edge_to_edge_through_the_visible_points() {
    let t = track(&[(10, 0.5), (150, 1.0)]);

    let line = polyline(Line::Volume, &t.clips[0], &viewport(), LANE);

    assert_eq!(line.len(), 3);
    assert_eq!(line[0][0], 100.0);
    assert_eq!(line[1][0], 200.0);
    assert_eq!(line[2][0], 300.0);
}

#[test]
fn a_press_near_a_point_picks_the_point() {
    let t = track(&[(150, 1.0)]);
    let y = y_of(Line::Volume, 1.0, LANE);

    assert_eq!(hit(&t, &viewport(), 203.0, y + 2.0, LANE, true), Some(Hit { clip: 0, line: Line::Volume, point: Some(0) }));
}

#[test]
fn a_press_on_a_line_away_from_points_picks_the_line() {
    let t = track(&[]);

    let pan = hit(&t, &viewport(), 150.0, y_of(Line::Pan, 0.0, LANE) + 1.0, LANE, true);
    let volume = hit(&t, &viewport(), 150.0, y_of(Line::Volume, 1.0, LANE) - 3.0, LANE, true);

    assert_eq!(pan, Some(Hit { clip: 0, line: Line::Pan, point: None }));
    assert_eq!(volume, Some(Hit { clip: 0, line: Line::Volume, point: None }));
}

#[test]
fn a_mono_session_has_no_pan_line() {
    let t = track(&[]);

    assert_eq!(hit(&t, &viewport(), 150.0, y_of(Line::Pan, 0.0, LANE), LANE, false), None);
}

#[test]
fn a_press_between_the_lines_or_outside_a_clip_misses() {
    let t = track(&[]);

    assert_eq!(hit(&t, &viewport(), 150.0, 40.0, LANE, true), None);
    assert_eq!(hit(&t, &viewport(), 50.0, y_of(Line::Pan, 0.0, LANE), LANE, true), None);
}

#[test]
fn a_press_over_overlapping_clips_edits_the_front_clips_line() {
    let mut t = track(&[]);
    let back = t.clips[0].clone();
    t.clips.insert(0, Clip { z: 1, ..back });

    let volume = hit(&t, &viewport(), 150.0, y_of(Line::Volume, 1.0, LANE) - 3.0, LANE, true);

    assert_eq!(volume, Some(Hit { clip: 0, line: Line::Volume, point: None }));
    t.clips[0].z = 0;
    t.clips[1].z = 1;
    let volume = hit(&t, &viewport(), 150.0, y_of(Line::Volume, 1.0, LANE) - 3.0, LANE, true);
    assert_eq!(volume, Some(Hit { clip: 1, line: Line::Volume, point: None }));
}
