use super::*;

#[test]
fn title_names_the_app_without_a_file() {
    assert_eq!(title(None), "Takes");
}

#[test]
fn title_marks_unsaved_changes() {
    assert_eq!(title(Some(("take.wav", false))), "take.wav - Takes");
    assert_eq!(title(Some(("take.wav", true))), "take.wav* - Takes");
}

#[test]
fn save_name_swaps_the_extension_for_wav() {
    assert_eq!(save_name(Path::new("C:/audio/interview.mp3")), "interview.wav");
    assert_eq!(save_name(Path::new("C:/audio/take.wav")), "take.wav");
}

#[test]
fn wav_extension_is_added_only_when_missing() {
    assert_eq!(with_wav_extension(PathBuf::from("C:/a/take")), PathBuf::from("C:/a/take.wav"));
    assert_eq!(with_wav_extension(PathBuf::from("C:/a/take.mp3")), PathBuf::from("C:/a/take.mp3.wav"));
    assert_eq!(with_wav_extension(PathBuf::from("C:/a/take.WAV")), PathBuf::from("C:/a/take.WAV"));
}
