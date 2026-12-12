use super::*;

fn temp(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-settings-{name}-")).tempdir().expect("temp dir")
}

#[test]
fn a_missing_file_gives_the_defaults() {
    assert_eq!(Settings::load(temp("missing").path()), Settings::default());
}

#[test]
fn saved_settings_load_back() {
    let dir = temp("round-trip");
    Settings { latency_ms: -25, ..Settings::default() }.save(dir.path()).expect("save");

    assert_eq!(Settings::load(dir.path()), Settings { latency_ms: -25, ..Settings::default() });
}

#[test]
fn automatic_crossfades_default_on_and_an_off_choice_loads_back() {
    let dir = temp("crossfades");
    assert!(Settings::default().auto_crossfade);
    std::fs::write(dir.path().join("settings.json"), br#"{"latency_ms": 0}"#).expect("write");
    assert!(Settings::load(dir.path()).auto_crossfade);

    Settings { auto_crossfade: false, ..Settings::default() }.save(dir.path()).expect("save");

    assert!(!Settings::load(dir.path()).auto_crossfade);
}

#[test]
fn a_damaged_file_gives_the_defaults() {
    let dir = temp("damaged");
    std::fs::write(dir.path().join("settings.json"), b"{ latency").expect("write");

    assert_eq!(Settings::load(dir.path()), Settings::default());
}

#[test]
fn a_damaged_latency_uses_the_default_and_keeps_the_rest() {
    let dir = temp("damaged-latency");
    let stored = serde_json::json!({ "latency_ms": "fast", "audio_host": "asio", "favorites": [amplify("Louder")] });
    std::fs::write(dir.path().join("settings.json"), serde_json::to_vec(&stored).expect("json")).expect("write");

    let settings = Settings::load(dir.path());

    assert_eq!((settings.latency_ms, settings.audio_host, settings.favorites), (0, AudioHost::Asio, vec![amplify("Louder")]));
}

#[test]
fn damaged_favorites_are_dropped_and_the_rest_kept() {
    let dir = temp("damaged-favorites");
    std::fs::write(dir.path().join("settings.json"), br#"{"latency_ms": -25, "favorites": {"name": "Louder"}}"#).expect("write");

    assert_eq!(Settings::load(dir.path()), Settings { latency_ms: -25, ..Settings::default() });
}

#[test]
fn a_stored_latency_out_of_range_is_clamped() {
    let dir = temp("clamp");
    std::fs::write(dir.path().join("settings.json"), br#"{"latency_ms": 5000}"#).expect("write");

    assert_eq!(Settings::load(dir.path()).latency_ms, MAX_LATENCY_MS);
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

fn amplify(name: &str) -> Favorite {
    Favorite {
        name: name.into(),
        chain: Chain { steps: vec![fm_studio_engine::EffectSettings::of(fm_studio_engine::EffectKind::Amplify)] },
    }
}

#[test]
fn a_favorite_that_cannot_be_read_keeps_the_rest_and_survives_a_save() {
    let dir = temp("unknown-effect");
    let good = serde_json::to_value(amplify("Louder")).expect("json");
    let mut unknown = serde_json::to_value(amplify("From a newer version")).expect("json");
    unknown["chain"]["steps"][0]["kind"] = "no-such-effect".into();
    let stored = serde_json::json!({ "latency_ms": -25, "favorites": [unknown.clone(), good] });
    std::fs::write(dir.path().join("settings.json"), serde_json::to_vec(&stored).expect("json")).expect("write");

    let mut settings = Settings::load(dir.path());
    assert_eq!((settings.latency_ms, settings.favorites.clone()), (-25, vec![amplify("Louder")]));
    settings.favorites.push(amplify("Quieter"));
    settings.save(dir.path()).expect("save");

    let back: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.path().join("settings.json")).expect("read")).expect("json");
    assert!(back["favorites"].as_array().is_some_and(|f| f.contains(&unknown)), "{back}");
    assert_eq!(Settings::load(dir.path()).favorites, vec![amplify("Louder"), amplify("Quieter")]);
}

#[test]
fn the_audio_system_survives_a_save() {
    let dir = temp("audio-host");
    Settings { audio_host: AudioHost::Asio, ..Settings::default() }.save(dir.path()).expect("save");

    assert_eq!(Settings::load(dir.path()).audio_host, AudioHost::Asio);
}

#[test]
fn a_file_without_an_audio_system_uses_the_system_host() {
    let dir = temp("no-audio-host");
    std::fs::write(dir.path().join("settings.json"), br#"{"latency_ms": -25}"#).expect("write");

    assert_eq!(Settings::load(dir.path()), Settings { latency_ms: -25, ..Settings::default() });
}

#[test]
fn an_unknown_audio_system_uses_the_system_host_and_keeps_the_rest() {
    let dir = temp("unknown-audio-host");
    std::fs::write(dir.path().join("settings.json"), br#"{"latency_ms": -25, "audio_host": "jack"}"#).expect("write");

    assert_eq!(Settings::load(dir.path()), Settings { latency_ms: -25, audio_host: AudioHost::System, ..Settings::default() });
}

#[test]
fn without_stored_plugin_folders_the_default_folders_apply() {
    let settings = Settings::default();

    assert_eq!(settings.plugin_folders, None);
    assert_eq!(settings.plugin_folders(), default_plugin_dirs());
}

#[test]
fn stored_plugin_folders_replace_the_defaults_and_survive_a_save() {
    let dir = temp("plugin-folders");
    let folders = vec![PathBuf::from("D:/Plugins/VST3"), PathBuf::from("D:/Plugins/VST2")];
    Settings { plugin_folders: Some(folders.clone()), ..Settings::default() }.save(dir.path()).expect("save");

    let loaded = Settings::load(dir.path());

    assert_eq!(loaded.plugin_folders(), folders);
}

#[test]
fn the_default_folders_are_not_written_to_the_file() {
    let dir = temp("plugin-folders-default");
    Settings::default().save(dir.path()).expect("save");

    let written: Value = serde_json::from_slice(&std::fs::read(dir.path().join("settings.json")).expect("read")).expect("json");

    assert!(written.get("plugin_folders").is_none());
}

#[test]
fn damaged_plugin_folders_use_the_defaults_and_keep_the_rest() {
    let dir = temp("plugin-folders-damaged");
    std::fs::write(dir.path().join("settings.json"), br#"{"latency_ms": -25, "plugin_folders": [1, 2]}"#).expect("write");

    let loaded = Settings::load(dir.path());

    assert_eq!((loaded.latency_ms, loaded.plugin_folders), (-25, None));
}
