use super::*;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-settings-{}-{name}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear old test dir");
    }
    dir
}

#[test]
fn a_missing_file_gives_the_defaults() {
    assert_eq!(Settings::load(&temp("missing")), Settings::default());
}

#[test]
fn saved_settings_load_back() {
    let dir = temp("round-trip");
    Settings { latency_ms: -25, ..Settings::default() }.save(&dir).expect("save");

    assert_eq!(Settings::load(&dir), Settings { latency_ms: -25, ..Settings::default() });
    std::fs::remove_dir_all(&dir).expect("clean up");
}

#[test]
fn a_damaged_file_gives_the_defaults() {
    let dir = temp("damaged");
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("settings.json"), b"{ latency").expect("write");

    assert_eq!(Settings::load(&dir), Settings::default());
    std::fs::remove_dir_all(&dir).expect("clean up");
}

#[test]
fn a_stored_latency_out_of_range_is_clamped() {
    let dir = temp("clamp");
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("settings.json"), br#"{"latency_ms": 5000}"#).expect("write");

    assert_eq!(Settings::load(&dir).latency_ms, MAX_LATENCY_MS);
    std::fs::remove_dir_all(&dir).expect("clean up");
}

#[test]
fn the_override_wins_even_headless() {
    let picked = pick_data_dir(Some("C:/data".into()), true, || Some(PathBuf::from("C:/real")));
    assert_eq!(picked, Some(PathBuf::from("C:/data")));
}

#[test]
fn headless_without_the_override_has_no_data_dir() {
    assert_eq!(pick_data_dir(None, true, || Some(PathBuf::from("C:/real"))), None);
    assert_eq!(pick_data_dir(Some(OsString::new()), true, || Some(PathBuf::from("C:/real"))), None);
}

#[test]
fn a_window_without_the_override_uses_the_platform_dir() {
    assert_eq!(pick_data_dir(None, false, || Some(PathBuf::from("C:/real"))), Some(PathBuf::from("C:/real")));
}
