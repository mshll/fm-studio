use super::*;

#[test]
fn title_names_the_app_without_a_file() {
    assert_eq!(title(None), "FM Studio");
}

#[test]
fn title_marks_unsaved_changes() {
    assert_eq!(title(Some(("take.wav", false))), "take.wav - FM Studio");
    assert_eq!(title(Some(("take.wav", true))), "take.wav* - FM Studio");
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

#[test]
fn close_waits_for_a_running_save_even_when_clean() {
    assert_eq!(close_step(true, false), CloseStep::AfterSave);
    assert_eq!(close_step(true, true), CloseStep::AfterSave);
}

#[test]
fn close_asks_only_when_dirty() {
    assert_eq!(close_step(false, true), CloseStep::Ask);
    assert_eq!(close_step(false, false), CloseStep::Close);
}

#[test]
fn a_save_that_leaves_the_doc_dirty_saves_again_before_the_pending_action() {
    assert_eq!(after_save(Some(Pending::Close), true), AfterSave::Ask(Pending::Close));
    assert_eq!(after_save(Some(Pending::Close), false), AfterSave::Run(Pending::Close));
    assert_eq!(after_save(None, true), AfterSave::Nothing);
}

#[test]
fn restart_to_update_asks_to_save_first_only_when_dirty() {
    assert_eq!(after_save(Some(Pending::Update), true), AfterSave::Ask(Pending::Update));
    assert_eq!(after_save(Some(Pending::Update), false), AfterSave::Run(Pending::Update));
}
