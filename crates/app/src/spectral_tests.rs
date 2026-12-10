use super::*;
use fm_studio_engine::level_byte;

fn luminance([r, g, b, _]: [u8; 4]) -> f64 {
    let lin = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

fn peaks(rows: &[usize], n: usize) -> Columns {
    let mut data = vec![level_byte(-120.0); rows.len() * n * SPECTRUM_ROWS];
    for (c, row) in rows.iter().enumerate() {
        for i in 0..n {
            data[(c * n + i) * SPECTRUM_ROWS + row] = level_byte(0.0);
        }
    }
    Columns { channels: rows.len(), n, data }
}

fn brightest_y(rgba: &[u8], width: usize, x: usize, ys: std::ops::Range<usize>) -> usize {
    let at = |y: usize| -> [u8; 4] { std::array::from_fn(|k| rgba[(y * width + x) * 4 + k]) };
    ys.max_by(|a, b| luminance(at(*a)).total_cmp(&luminance(at(*b)))).unwrap_or(0)
}

#[test]
fn the_heat_scale_runs_from_the_lane_colour_to_near_white_and_only_brightens() {
    let heat = heat();
    assert_eq!(heat[0][..3], theme::HEAT[0]);
    assert_eq!(heat[255][..3], theme::HEAT[theme::HEAT.len() - 1]);
    assert!(heat.windows(2).all(|w| luminance(w[1]) >= luminance(w[0])));
}

#[test]
fn the_range_puts_its_floor_at_the_darkest_colour_and_full_scale_at_the_brightest() {
    let heat = heat();
    for range in RANGES {
        let p = palette(range);
        assert_eq!(p[usize::from(level_byte(-f32::from(range)))], heat[0]);
        assert_eq!(p[usize::from(level_byte(-f32::from(range) - 10.0))], heat[0]);
        assert_eq!(p[usize::from(level_byte(0.0))], heat[255]);
    }
    let mid = usize::from(level_byte(-45.0));
    assert!(luminance(palette(90)[mid]) > luminance(palette(60)[mid]));
}

#[test]
fn labels_rise_with_frequency_stay_apart_and_stop_below_nyquist() {
    let labels = labels(400.0, 22_050);
    assert!(!labels.is_empty());
    assert!(labels.iter().all(|(_, l)| l != "20k"));
    assert!(labels.windows(2).all(|w| w[0].0 - w[1].0 >= LABEL_GAP));
    assert!(labels.iter().all(|(y, _)| *y >= LABEL_HALF_H && *y + LABEL_HALF_H <= 400.0));
    let wide = super::labels(400.0, 48_000);
    assert!(wide.iter().any(|(_, l)| l == "20k"));
}

#[test]
fn only_the_lowest_label_carries_the_unit() {
    let labels = labels(400.0, 48_000);
    assert_eq!(labels[0].1, "100 Hz");
    assert!(labels[1..].iter().all(|(_, l)| !l.contains("Hz")));
}

#[test]
fn a_short_lane_drops_labels_that_would_overlap() {
    let tall = labels(800.0, 48_000);
    let short = labels(60.0, 48_000);
    assert!(short.len() < tall.len());
    assert!(short.windows(2).all(|w| w[0].0 - w[1].0 >= LABEL_GAP));
}

#[test]
fn a_1k_tone_is_brightest_at_its_row_in_every_lane() {
    let row = row_of_hz(1000.0, 48_000).round() as usize;
    for height in [200, 1100] {
        let rgba = compose(&peaks(&[row, row], 3), height, DEFAULT_RANGE);
        let lane = height / 2;
        for c in 0..2 {
            let expected = c * lane + y_of_row(row as f64, lane as f64) as usize;
            let y = brightest_y(&rgba, 3, 1, c * lane..(c + 1) * lane);
            assert!(y.abs_diff(expected) <= 1, "height {height}, lane {c}: {y} vs {expected}");
        }
    }
}

#[test]
fn each_channel_draws_its_own_rows_with_low_frequencies_at_the_bottom() {
    let height = 300;
    let rgba = compose(&peaks(&[100, 400], 2), height, DEFAULT_RANGE);
    let lane = height / 2;
    let low = brightest_y(&rgba, 2, 0, 0..lane);
    let high = brightest_y(&rgba, 2, 0, lane..height);
    assert!(low.abs_diff(y_of_row(100.0, lane as f64) as usize) <= 1);
    assert!(high.abs_diff(lane + y_of_row(400.0, lane as f64) as usize) <= 1);
    assert!(low > lane / 2 && high - lane < lane / 2);
}

#[test]
fn a_one_row_peak_survives_a_lane_shorter_than_the_rows() {
    let rgba = compose(&peaks(&[257], 1), 64, DEFAULT_RANGE);
    let brightest = (0..64).map(|y| luminance(std::array::from_fn(|k| rgba[y * 4 + k]))).fold(0.0, f64::max);
    assert_eq!(brightest, luminance(heat()[255]));
}

#[test]
fn nothing_spawns_until_first_shown() {
    let mut s = Spectral::new(Arc::new(Shared::default()));
    assert!(!s.shown && s.worker.is_none());
    assert!(!s.poll());
    s.toggle();
    assert!(s.shown && s.worker.is_some());
    s.toggle();
    assert!(!s.shown && s.worker.is_some());
}

#[test]
fn another_documents_image_is_not_shown() {
    let mut s = Spectral::new(Arc::new(Shared::default()));
    s.cover = Some(Cover { doc: 1, start: 0.0, frames_per_px: 1.0, width_px: 4, height_px: 4 });
    assert_eq!(s.image_for(1).map(|c| c.doc), Some(1));
    assert!(s.image_for(2).is_none());
}

#[test]
fn a_point_in_a_lane_maps_to_the_frequency_drawn_there() {
    for hz in [100.0, 1_000.0, 10_000.0] {
        let y = y_of_hz(hz, 300.0, 48_000);
        assert!((hz_at(y, 300.0, 48_000) / hz - 1.0).abs() < 0.01, "{hz} Hz drew at {y} and read back {}", hz_at(y, 300.0, 48_000));
    }
}

#[test]
fn the_lane_edges_reach_zero_hz_and_nyquist() {
    assert_eq!(hz_at(300.0, 300.0, 48_000), 0.0);
    assert!(hz_at(0.0, 300.0, 48_000) >= 24_000.0);
    assert_eq!(y_of_hz(0.0, 300.0, 48_000), 300.0);
    assert_eq!(y_of_hz(f64::INFINITY, 300.0, 48_000), 0.0);
}

#[test]
fn a_box_draws_in_every_lane_and_no_time_band_behind_it() {
    let v = Viewport { start: 0.0, frames_per_point: 100.0, width: 400.0 };
    let marquee = Marquee { span: Selection::between(10_000, 20_000), band: Band { low_hz: 500.0, high_hz: 5_000.0 } };

    let boxed = overlay(Some(marquee.span), Some(marquee), &v, 2, 48_000, [400.0, 300.0], 1.0);
    let plain = overlay(Some(marquee.span), None, &v, 2, 48_000, [400.0, 300.0], 1.0);

    assert_ne!(format!("{boxed:?}"), format!("{plain:?}"));
}
