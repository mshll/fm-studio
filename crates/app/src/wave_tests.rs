use super::*;
use fm_studio_engine::{AudioData, Peaks};

fn session(channels: Vec<Vec<f32>>) -> Session {
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, channels)))), "test")
}

fn level_y(db: f32, lane_h: f32, above: bool) -> f32 {
    let off = 10f32.powf(db / 20.0) * (lane_h / 2.0 - 2.0);
    if above { lane_h / 2.0 - off } else { lane_h / 2.0 + off }
}

#[test]
fn marks_always_hold_minus_six_both_sides_and_infinity_at_the_centre() {
    for lane_h in [48.0, 80.0, 200.0, 600.0] {
        let marks = db_marks(lane_h, 0);
        let at = |label: &str| marks.iter().filter(|m| m.1 == label).map(|m| m.0).collect::<Vec<_>>();
        assert_eq!(at("−∞"), vec![lane_h / 2.0], "{lane_h}");
        let six = at("−6");
        assert_eq!(six.len(), 2, "{lane_h}");
        assert!((six[0] - level_y(-6.0, lane_h, true)).abs() < 1e-4, "{lane_h}");
        assert!((six[1] - level_y(-6.0, lane_h, false)).abs() < 1e-4, "{lane_h}");
    }
}

#[test]
fn small_lanes_keep_only_the_fixed_marks() {
    assert_eq!(db_marks(80.0, 0).iter().map(|m| m.1.as_str()).collect::<Vec<_>>(), ["−6", "−∞", "−6"]);
}

#[test]
fn tall_lanes_add_levels_at_their_level_heights() {
    let marks = db_marks(600.0, 0);
    assert!(marks.len() > 3);
    for (y, label) in &marks {
        if *label == "−∞" {
            continue;
        }
        let db: f32 = label.replace('−', "-").parse().unwrap();
        let near = [level_y(db, 600.0, true), level_y(db, 600.0, false)].iter().any(|l| (l - y).abs() < 1e-3);
        assert!(near, "{label} at {y}");
    }
}

#[test]
fn marks_stay_at_least_fourteen_points_apart() {
    for lane_h in [64.0, 80.0, 120.0, 160.0, 240.0, 320.0, 480.0, 900.0] {
        let marks = db_marks(lane_h, 0);
        for pair in marks.windows(2) {
            assert!(pair[1].0 - pair[0].0 >= MARK_GAP, "{lane_h}: {pair:?}");
        }
    }
}

#[test]
fn each_amplitude_step_relabels_the_marks_six_db_lower_at_their_new_heights() {
    for zoom in 1..=MAX_ZOOM {
        let marks = db_marks(200.0, zoom);
        let shift = 6 * i32::from(zoom);
        let labels: Vec<&str> = marks.iter().map(|m| m.1.as_str()).collect();
        assert!(labels.contains(&format!("−{}", 6 + shift).as_str()), "{zoom}: {labels:?}");
        for (y, label) in &marks {
            if label == "−∞" {
                continue;
            }
            let db: f32 = label.replace('−', "-").parse().unwrap();
            let off = 10f32.powf(db / 20.0) * gain(zoom) * 98.0;
            assert!([100.0 - off, 100.0 + off].iter().any(|l| (l - y).abs() < 1e-3), "{zoom}: {label} at {y}");
            assert!(*y > 0.0 && *y < 200.0, "{zoom}: {label} at {y}");
        }
    }
}

#[test]
fn zoomed_waveforms_stay_inside_their_lane() {
    let loud = session(vec![vec![0.9, -0.9, 0.9, -0.9]]);
    let view = WaveView { session: Arc::new(loud), viewport: Viewport { start: 0.0, frames_per_point: 2.0, width: 2.0 }, zoom: MAX_ZOOM };
    let shape = shape(&view, [2.0, 100.0], 1.0);
    assert!(!shape.is_empty());
    assert_eq!(scaled(0.9, gain(MAX_ZOOM)), 1.0);
    assert_eq!(scaled(-0.01, gain(2)), -0.04);
}

#[test]
fn overview_of_an_empty_session_is_empty() {
    assert!(overview(&Session::empty(48_000, 2), [400.0, 32.0], 2.0).is_empty());
}

#[test]
fn overview_of_a_file_draws() {
    let s = session(vec![vec![0.5; 4800], vec![-0.5; 4800]]);
    assert!(!overview(&s, [400.0, 32.0], 2.0).is_empty());
}

#[test]
fn deep_zoom_points_sit_on_the_exact_samples() {
    let samples: Vec<f32> = (0..1000).map(|i| ((i * 37) % 101) as f32 / 50.0 - 1.0).collect();
    let s = session(vec![samples.clone()]);
    let v = Viewport { start: 100.25, frames_per_point: 0.125, width: 80.0 };
    let points = sample_points(&s, 0, &v, 80.0, 50.0, 40.0, 1.0);
    assert_eq!(points.len(), 12);
    for (k, [x, y]) in points.iter().enumerate() {
        let f = 100 + k;
        assert!((x - v.x_of(f as f64)).abs() < 1e-4);
        assert!((y - (50.0 - samples[f] * 40.0)).abs() < 1e-5, "frame {f}");
    }
}

#[test]
fn deep_zoom_stops_at_the_end_of_the_file() {
    let s = session(vec![vec![0.25; 10]]);
    let v = Viewport { start: 4.0, frames_per_point: 0.25, width: 100.0 };
    assert_eq!(sample_points(&s, 0, &v, 100.0, 50.0, 40.0, 1.0).len(), 6);
}
