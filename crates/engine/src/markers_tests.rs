use super::*;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("fm-studio-markers-{name}-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("could not remove {}: {e}", self.0.display());
        }
    }
}

fn session() -> Session {
    Session::empty(48_000, 2)
}

fn marker(id: u64, name: &str, at: u64, len: u64) -> Marker {
    Marker { id, name: name.into(), at, len }
}

fn names(s: &Session) -> Vec<&str> {
    s.markers.iter().map(|m| m.name.as_str()).collect()
}

#[test]
fn new_markers_take_the_lowest_free_number_and_a_unique_id() {
    let mut s = session();
    let a = s.add_marker(100, 0);
    let b = s.add_marker(50, 0);
    s.remove_marker(a);
    let c = s.add_marker(200, 10);

    assert_eq!((a, b), (1, 2));
    assert_eq!(c, 3);
    assert_eq!(s.markers, [marker(2, "Marker 02", 50, 0), marker(3, "Marker 01", 200, 10)]);
}

#[test]
fn a_marker_with_the_largest_id_does_not_overflow_the_next_id() {
    let mut s = session();
    s.markers.push(marker(u64::MAX, "Marker 01", 0, 0));

    let id = s.add_marker(10, 0);

    assert_eq!(id, 1);
}

#[test]
fn numbers_past_99_keep_counting() {
    let mut s = session();
    for _ in 0..100 {
        s.add_marker(0, 0);
    }

    assert_eq!(s.markers.last().map(|m| m.name.as_str()), Some("Marker 100"));
}

#[test]
fn markers_stay_sorted_by_position_then_id() {
    let mut s = session();
    let a = s.add_marker(30, 0);
    let b = s.add_marker(10, 0);
    let c = s.add_marker(10, 5);
    s.move_marker(a, 10);

    assert_eq!(s.markers.iter().map(|m| m.id).collect::<Vec<_>>(), [a, b, c]);
    s.move_marker(b, 40);
    assert_eq!(s.markers.iter().map(|m| m.id).collect::<Vec<_>>(), [a, c, b]);
}

#[test]
fn rename_trims_and_a_blank_name_keeps_the_old_one() {
    let mut s = session();
    let id = s.add_marker(0, 0);

    s.rename_marker(id, "  Intro ");
    assert_eq!(s.marker(id).unwrap().name, "Intro");
    s.rename_marker(id, "   ");
    s.rename_marker(id, "");
    assert_eq!(s.marker(id).unwrap().name, "Intro");
    s.rename_marker(99, "Nobody");
    assert_eq!(names(&s), ["Intro"]);
}

#[test]
fn next_and_prev_skip_markers_at_the_position_itself() {
    let mut s = session();
    for at in [10, 20, 30] {
        s.add_marker(at, 0);
    }

    assert_eq!(s.next_marker(0).map(|m| m.at), Some(10));
    assert_eq!(s.next_marker(20).map(|m| m.at), Some(30));
    assert_eq!(s.next_marker(30), None);
    assert_eq!(s.prev_marker(20).map(|m| m.at), Some(10));
    assert_eq!(s.prev_marker(31).map(|m| m.at), Some(30));
    assert_eq!(s.prev_marker(10), None);
    assert!(s.marker(4).is_none());
}

#[test]
fn the_sidecar_sits_beside_the_audio_file_with_the_full_name() {
    assert_eq!(markers_path(Path::new("C:/shows/show.wav")), Path::new("C:/shows/show.wav.fmmarkers"));
    assert_eq!(markers_path(Path::new("take")), Path::new("take.fmmarkers"));
}

#[test]
fn sidecar_round_trips_names_and_positions() {
    let dir = Dir::new("round-trip");
    let audio = dir.0.join("show.wav");
    let markers = [marker(1, "Intro", 0, 0), marker(7, "Ad break", 48_000, 96_000)];

    write_markers(&audio, 48_000, &markers).unwrap();
    let read = read_markers(&audio, 48_000).unwrap();

    assert_eq!(read, [marker(1, "Intro", 0, 0), marker(2, "Ad break", 48_000, 96_000)]);
    let bytes = std::fs::read(dir.0.join("show.wav.fmmarkers")).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"format": "fm-studio-markers", "version": 1, "rate": 48000, "markers": [
            {"name": "Intro", "at": 0, "len": 0}, {"name": "Ad break", "at": 48000, "len": 96000}]})
    );
    let files: Vec<_> = std::fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(files, ["show.wav.fmmarkers"]);
}

#[test]
fn a_missing_sidecar_reads_as_no_markers() {
    let dir = Dir::new("missing");

    assert_eq!(read_markers(&dir.0.join("show.wav"), 48_000).unwrap(), []);
}

#[test]
fn markers_saved_at_another_rate_are_rescaled() {
    let dir = Dir::new("rescale");
    let audio = dir.0.join("show.wav");
    write_markers(&audio, 44_100, &[marker(1, "a", 44_100, 22_050), marker(2, "b", 1, 0)]).unwrap();

    let read = read_markers(&audio, 48_000).unwrap();

    assert_eq!(read, [marker(1, "b", 1, 0), marker(2, "a", 48_000, 24_000)]);
}

#[test]
fn writing_no_markers_deletes_the_sidecar() {
    let dir = Dir::new("delete");
    let audio = dir.0.join("show.wav");
    write_markers(&audio, 48_000, &[marker(1, "a", 0, 0)]).unwrap();

    write_markers(&audio, 48_000, &[]).unwrap();
    write_markers(&audio, 48_000, &[]).unwrap();

    assert!(!markers_path(&audio).exists());
}

#[test]
fn a_damaged_sidecar_is_invalid_data() {
    let dir = Dir::new("damaged");
    let audio = dir.0.join("show.wav");
    let bodies = [
        "{",
        r#"{"format":"other","version":1,"rate":48000,"markers":[]}"#,
        r#"{"format":"fm-studio-markers","version":2,"rate":48000,"markers":[]}"#,
        r#"{"format":"fm-studio-markers","version":1,"rate":0,"markers":[]}"#,
        r#"{"format":"fm-studio-markers","version":1,"rate":48000,"markers":[{"name":"a","at":1099511627776,"len":1}]}"#,
        r#"{"format":"fm-studio-markers","version":1,"rate":48000,"markers":[{"name":"a","at":18446744073709551615,"len":1}]}"#,
    ];
    for body in bodies {
        std::fs::write(markers_path(&audio), body).unwrap();
        let kind = read_markers(&audio, 48_000).map_err(|e| e.kind());
        assert_eq!(kind, Err(io::ErrorKind::InvalidData), "{body}");
    }
}
