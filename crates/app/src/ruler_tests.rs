use super::*;
use crate::editor::MIN_FRAMES_PER_POINT;

fn deepest(width: f32) -> Viewport {
    Viewport { start: 0.0, frames_per_point: MIN_FRAMES_PER_POINT, width }
}

#[test]
fn the_deepest_zoom_shows_several_distinct_labels_at_every_rate() {
    for rate in [8_000.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        let shown = labels(&deepest(400.0), rate, &[]);
        let visible: Vec<&str> = shown.iter().filter(|l| (0.0..400.0).contains(&l.x)).map(|l| l.text.as_str()).collect();

        assert!(visible.len() >= 2, "{rate} Hz: {visible:?}");
        assert!(visible.windows(2).all(|w| w[0] != w[1]), "{rate} Hz: {visible:?}");
    }
}

#[test]
fn labels_name_sub_millisecond_steps() {
    assert_eq!(label(0.00005, 0.00005), "0:00.00005");
    assert_eq!(label(0.0002, 0.0001), "0:00.0002");
    assert_eq!(label(61.5, 0.5), "1:01.5");
    assert_eq!(label(61.0, 1.0), "1:01");
}

#[test]
fn a_label_under_a_marker_flag_is_left_out() {
    let v = Viewport { start: 0.0, frames_per_point: 480.0, width: 1_000.0 };
    let all = labels(&v, 48_000.0, &[]);
    let hidden = all[1].x + LABEL_X + 2.0;

    let shown = labels(&v, 48_000.0, &[(hidden, hidden + 20.0)]);

    assert_eq!(shown.len(), all.len() - 1);
    assert!(shown.iter().all(|l| l.x != all[1].x));
}

#[test]
fn a_flag_between_labels_leaves_them_all() {
    let v = Viewport { start: 0.0, frames_per_point: 480.0, width: 1_000.0 };
    let all = labels(&v, 48_000.0, &[]);
    let gap = all[2].x - 1.0;

    assert_eq!(labels(&v, 48_000.0, &[(gap, gap + 4.0)]).len(), all.len());
}
