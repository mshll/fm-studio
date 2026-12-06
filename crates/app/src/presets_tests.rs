use super::*;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-presets-{}-{name}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear old test files");
    }
    std::fs::create_dir_all(&dir).expect("test folder");
    dir
}

#[test]
fn each_plugin_gets_its_own_folder_under_presets_in_the_data_folder() {
    let data = Path::new("data");

    assert_eq!(folder(data, "ReaEQ (Cockos)"), data.join("Presets").join("ReaEQ (Cockos)"));
    assert_eq!(folder(data, "EQ: 8/band"), data.join("Presets").join("EQ_ 8_band"));
}

#[test]
fn names_lose_the_characters_windows_refuses_in_file_names() {
    assert_eq!(file_name(r#"a<b>c:d"e/f\g|h?i*j"#), "a_b_c_d_e_f_g_h_i_j");
    assert_eq!(file_name("tab\there"), "tab_here");
    assert_eq!(file_name("  Warm vocal. . "), "Warm vocal");
    assert_eq!(file_name(" ... "), "_");
    assert_eq!(file_name(""), "_");
}

#[test]
fn device_names_are_escaped_with_or_without_an_extension() {
    for name in ["CON", "con", "Aux", "NUL.txt", "com1", "LPT9", "prn .x"] {
        assert_eq!(file_name(name), format!("_{}", name.trim_end_matches(['.', ' '])), "{name}");
    }
    for name in ["CONSOLE", "COM0", "COM10", "LPT", "Nullify"] {
        assert_eq!(file_name(name), name, "{name}");
    }
}

#[test]
fn listing_shows_only_this_formats_presets_sorted_by_name() {
    let dir = temp("list");
    for file in ["b.vstpreset", "A.VSTPRESET", "c.fxp", "notes.txt", "d"] {
        std::fs::write(dir.join(file), b"x").expect("write");
    }
    std::fs::create_dir_all(dir.join("e.vstpreset")).expect("folder");

    let names = |extension| list(&dir, extension).into_iter().map(|p| p.name).collect::<Vec<_>>();
    assert_eq!(names("vstpreset"), vec!["A".to_string(), "b".to_string()]);
    assert_eq!(names("fxp"), vec!["c".to_string()]);
    assert!(list(&dir.join("missing"), "fxp").is_empty());
}

#[test]
fn a_saved_preset_lists_reads_back_and_deletes() {
    let dir = temp("round-trip").join("Presets").join("Plugin");

    let saved = save(&dir, "Warm: vocal", "fxp", b"preset bytes").expect("saved");

    assert_eq!(saved, dir.join("Warm_ vocal.fxp"));
    assert_eq!(list(&dir, "fxp"), vec![Preset { name: "Warm_ vocal".to_string(), path: saved.clone() }]);
    assert_eq!(std::fs::read(path(&dir, "Warm_ vocal", "fxp")).expect("read"), b"preset bytes");
    save(&dir, "Warm: vocal", "fxp", b"replaced").expect("saved again");
    assert_eq!(std::fs::read(&saved).expect("read"), b"replaced");
}

#[test]
fn a_listed_file_keeps_its_own_path_even_when_its_name_would_be_cleaned() {
    let dir = temp("raw-name");
    let file = dir.join("Vocal - Clean .fxp");
    std::fs::write(&file, b"x").expect("write");

    assert_eq!(list(&dir, "fxp"), vec![Preset { name: "Vocal - Clean ".to_string(), path: file }]);
}
