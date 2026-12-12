use super::*;
use crate::{AudioData, Peaks, Track};
use std::sync::Arc;

const RATE: u32 = 1_000;

fn source(channels: Vec<Vec<f32>>) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, channels))))
}

fn voice(frames: usize, bursts: &[(usize, usize)]) -> Arc<Peaks> {
    let mut samples = vec![0.0; frames];
    for &(from, to) in bursts {
        for (i, v) in samples[from..to].iter_mut().enumerate() {
            *v = if i % 2 == 0 { 0.5 } else { -0.5 };
        }
    }
    source(vec![samples])
}

fn duck(hold_ms: f32) -> Duck {
    Duck { threshold_db: -30.0, amount_db: -12.0, fade_down_ms: 100.0, fade_up_ms: 200.0, hold_ms }
}

fn session(bursts: &[(usize, usize)], music: Vec<Clip>) -> Session {
    let mut s = Session::empty(RATE, 1);
    s.tracks.push(Track { clips: music, ..Track::new("Music") });
    s.tracks.push(Track { clips: vec![Clip::whole(voice(3_000, bursts), 0)], ..Track::new("Voice") });
    s
}

fn bed(offset: u64, len: u64, at: u64) -> Clip {
    Clip { source: Some(source(vec![vec![0.1; 5_000]])), offset, len, at, ..Clip::silence(0, 0) }
}

fn spots(e: &Envelope) -> Vec<(u64, f32)> {
    e.points.iter().map(|p| (p.pos, p.value)).collect()
}

fn low() -> f32 {
    db_to_gain(-12.0)
}

#[test]
fn defaults_follow_the_contract() {
    let d = Duck::default();

    assert_eq!((d.threshold_db, d.amount_db), (-30.0, -12.0));
    assert_eq!((d.fade_down_ms, d.fade_up_ms, d.hold_ms), (500.0, 500.0, 1000.0));
}

#[test]
fn a_voice_burst_covered_by_a_clip_in_front_does_not_duck() {
    let mut s = session(&[(500, 800), (2_000, 2_300)], Vec::new());
    s.add_clip(1, Clip::whole(voice(1_000, &[]), 1_800));

    let regions = duck_regions(&s, 1, &duck(500.0));

    assert_eq!(regions, [Span { start: 500, end: 800 }]);
}

#[test]
fn two_bursts_give_two_regions() {
    let s = session(&[(500, 800), (2_000, 2_300)], Vec::new());

    let regions = duck_regions(&s, 1, &duck(500.0));

    assert_eq!(regions, [Span { start: 500, end: 800 }, Span { start: 2_000, end: 2_300 }]);
}

#[test]
fn two_bursts_duck_the_music_with_exactly_these_points() {
    let s = session(&[(500, 800), (2_000, 2_300)], vec![bed(1_000, 3_000, 0)]);

    let ducked = auto_duck(&s, 0, 1, &duck(500.0));

    let g = low();
    let expected = [(1_400, 1.0), (1_500, g), (1_800, g), (2_000, 1.0), (2_900, 1.0), (3_000, g), (3_300, g), (3_500, 1.0)];
    assert_eq!(spots(&ducked.tracks[0].clips[0].volume), expected);
    assert!(ducked.tracks[1].clips[0].volume.is_empty());
}

#[test]
fn bursts_closer_than_hold_merge() {
    let s = session(&[(500, 800), (1_100, 1_400)], Vec::new());

    assert_eq!(duck_regions(&s, 1, &duck(500.0)), [Span { start: 500, end: 1_400 }]);
    assert_eq!(duck_regions(&s, 1, &duck(300.0)).len(), 2);
}

#[test]
fn a_clip_starting_inside_a_region_starts_ducked() {
    let s = session(&[(500, 800)], vec![bed(0, 650, 0), bed(650, 2_350, 650)]);

    let ducked = auto_duck(&s, 0, 1, &duck(500.0));

    let g = low();
    let [first, second] = &ducked.tracks[0].clips[..] else { panic!("expected two clips") };
    assert_eq!(spots(&first.volume), [(400, 1.0), (500, g)]);
    assert_eq!(spots(&second.volume), [(800, g), (1_000, 1.0)]);
    assert_eq!(second.volume.value_at(second.offset, 1.0), g);
}

#[test]
fn a_clip_starting_on_a_ramp_gets_the_ramp_value_at_its_start() {
    let s = session(&[(500, 800)], vec![bed(0, 2_000, 450)]);

    let ducked = auto_duck(&s, 0, 1, &duck(500.0));

    let g = low();
    let volume = &ducked.tracks[0].clips[0].volume;
    let half = (1.0 + (f64::from(g) - 1.0) * 0.5) as f32;
    assert_eq!(spots(volume), [(0, half), (50, g), (350, g), (550, 1.0)]);
}

#[test]
fn clips_inside_or_outside_every_region_get_one_point_or_none() {
    let s = session(&[(500, 800)], vec![bed(0, 100, 600), bed(0, 500, 1_200)]);

    let ducked = auto_duck(&s, 0, 1, &duck(500.0));

    assert_eq!(spots(&ducked.tracks[0].clips[0].volume), [(0, low())]);
    assert!(ducked.tracks[0].clips[1].volume.is_empty());
}

#[test]
fn ducking_replaces_an_old_envelope() {
    let mut music = bed(0, 3_000, 0);
    music.volume.insert(10, 0.3);
    let s = session(&[], vec![music]);

    let ducked = auto_duck(&s, 0, 1, &duck(500.0));

    assert!(ducked.tracks[0].clips[0].volume.is_empty());
}

#[test]
fn ramps_of_close_regions_meet_in_one_point() {
    let s = session(&[(500, 800), (1_000, 1_300)], vec![bed(0, 3_000, 0)]);

    let ducked = auto_duck(&s, 0, 1, &duck(0.0));

    let g = low();
    let points = spots(&ducked.tracks[0].clips[0].volume);
    assert_eq!(points.len(), 7);
    let (meet, value) = points[3];
    assert_eq!(meet, 933);
    assert!((value - (g + (1.0 - g) * 133.0 / 200.0)).abs() < 1e-6);
    assert_eq!(points[2..5].iter().map(|p| p.0).collect::<Vec<_>>(), [800, 933, 1_000]);
}

#[test]
fn a_region_at_the_start_ramps_from_before_the_timeline() {
    let s = session(&[(0, 300)], vec![bed(0, 3_000, 0)]);

    let ducked = auto_duck(&s, 0, 1, &duck(500.0));

    assert_eq!(spots(&ducked.tracks[0].clips[0].volume), [(300, low()), (500, 1.0)]);
}

#[test]
fn voice_activity_follows_clip_gain_and_volume_envelope() {
    let mut s = session(&[(500, 800), (2_000, 2_300)], Vec::new());
    let clip = &mut s.tracks[1].clips[0];
    clip.volume.insert(1_900, 1.0);
    clip.volume.insert(1_901, 0.0);

    assert_eq!(duck_regions(&s, 1, &duck(500.0)), [Span { start: 500, end: 800 }]);
    s.tracks[1].clips[0].gain = 0.01;
    assert!(duck_regions(&s, 1, &duck(500.0)).is_empty());
}

#[test]
fn the_voice_track_counts_while_muted() {
    let mut s = session(&[(500, 800)], Vec::new());
    s.tracks[1].mute = true;
    s.tracks[1].gain = 0.0;

    assert_eq!(duck_regions(&s, 1, &duck(500.0)).len(), 1);
}

#[test]
fn a_missing_or_identical_track_changes_nothing() {
    let mut music = bed(0, 3_000, 0);
    music.volume.insert(10, 0.3);
    let s = session(&[(500, 800)], vec![music]);

    for (music, voice) in [(0, 0), (0, 5), (5, 1)] {
        let out = auto_duck(&s, music, voice, &Duck::default());
        assert_eq!(out.tracks[0].clips[0].volume, s.tracks[0].clips[0].volume, "music {music}, voice {voice}");
    }
}
