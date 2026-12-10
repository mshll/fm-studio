use super::*;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-desktop-{}-{name}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear old test files");
    }
    dir
}

fn line<'a>(entry: &'a str, key: &str) -> Option<&'a str> {
    entry.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
}

#[test]
fn the_entry_opens_one_file_with_the_appimage_and_lists_audio_and_both_session_types() {
    let entry = entry(Path::new("/home/dad/Apps/FMStudio.AppImage"));

    assert_eq!(line(&entry, "Exec"), Some("\"/home/dad/Apps/FMStudio.AppImage\" %f"));
    let types: Vec<&str> = line(&entry, "MimeType").expect("types").split(';').filter(|t| !t.is_empty()).collect();
    for wanted in ["audio/vnd.wave", "audio/mpeg", "audio/flac", "audio/ogg", "audio/mp4", "audio/x-aiff", SESSION_TYPE, SESX_TYPE] {
        assert!(types.contains(&wanted), "{wanted} in {types:?}");
    }
    assert!(entry.starts_with("[Desktop Entry]\n") && entry.contains("\nType=Application\n") && entry.contains("\nIcon=fm-studio\n"));
}

#[test]
fn a_path_with_spaces_quotes_dollars_backslashes_and_percents_is_escaped_for_exec() {
    let entry = entry(Path::new(r#"/home/dad/My "Apps"/$x\100%.AppImage"#));

    assert_eq!(line(&entry, "Exec"), Some(r#""/home/dad/My \\"Apps\\"/\\$x\\\\100%%.AppImage" %f"#));
}

#[test]
fn install_writes_the_entry_types_and_icon_once_and_rewrites_the_entry_when_the_appimage_moves() {
    let home = temp("install");

    assert!(install(&home, Path::new("/opt/FMStudio.AppImage")).expect("installed"));
    assert!(!install(&home, Path::new("/opt/FMStudio.AppImage")).expect("checked"));
    assert!(install(&home, Path::new("/home/dad/FMStudio.AppImage")).expect("moved"));

    let entry = std::fs::read_to_string(home.join("applications/fm-studio.desktop")).expect("entry");
    assert_eq!(line(&entry, "Exec"), Some("\"/home/dad/FMStudio.AppImage\" %f"));
    let types = std::fs::read_to_string(home.join("mime/packages/fm-studio.xml")).expect("types");
    assert!(types.contains(r#"<glob pattern="*.fmsession"/>"#) && types.contains(r#"<glob pattern="*.sesx"/>"#));
    assert_eq!(std::fs::read(home.join("icons/hicolor/512x512/apps/fm-studio.png")).expect("icon"), ICON_PNG);
    std::fs::remove_dir_all(&home).expect("clean up");
}
