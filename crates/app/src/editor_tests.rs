use super::*;

fn viewport(width: f32, frames: u64) -> Viewport {
    let mut v = Viewport::new();
    v.width = width;
    v.fit(frames);
    v
}

#[test]
fn fit_shows_the_whole_file() {
    let v = viewport(1000.0, 480_000);
    assert_eq!(v.frames_per_point, 480.0);
    assert_eq!(v.frame_at(1000.0), 480_000.0);
}

#[test]
fn zoom_keeps_the_frame_under_the_pointer() {
    let mut v = viewport(1000.0, 480_000);
    let before = v.frame_at(250.0);

    v.zoom_at(250.0, 0.25, 480_000);

    assert_eq!(v.frames_per_point, 120.0);
    assert!((v.frame_at(250.0) - before).abs() < 1e-6);
}

#[test]
fn zoom_out_stops_at_the_whole_file() {
    let mut v = viewport(1000.0, 480_000);
    v.zoom_at(500.0, 8.0, 480_000);
    assert_eq!(v.frames_per_point, 480.0);
    assert_eq!(v.start, 0.0);
}

#[test]
fn scrolling_stays_inside_the_file() {
    let mut v = viewport(1000.0, 480_000);
    v.zoom_at(0.0, 0.5, 480_000);

    v.scroll_by(-50.0, 480_000);
    assert_eq!(v.start, 0.0);

    v.scroll_by(1e9, 480_000);
    assert_eq!(v.start, 240_000.0);
}

#[test]
fn reveal_pages_to_an_offscreen_frame() {
    let mut v = viewport(1000.0, 480_000);
    v.zoom_at(0.0, 0.1, 480_000);

    v.reveal(100_000, 480_000);

    assert!(v.frame_at(0.0) <= 100_000.0 && 100_000.0 <= v.frame_at(1000.0));
}

#[test]
fn selection_orders_its_ends() {
    let s = Selection::between(900, 100);
    assert_eq!((s.start, s.end, s.len()), (100, 900, 800));
}

#[test]
fn timecode_formats_minutes_and_hours() {
    assert_eq!(timecode(66_150, 44_100), "0:01.500");
    assert_eq!(timecode(48_000 * 3725, 48_000), "1:02:05.000");
}

#[test]
fn clamp_narrows_the_view_when_the_file_shrinks() {
    let mut v = viewport(1000.0, 480_000);

    v.clamp(330_000);

    assert_eq!(v.frames_per_point, 330.0);
    assert_eq!(v.frame_at(1000.0), 330_000.0);
}
