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

#[test]
fn restart_to_update_waits_for_a_save_or_another_pending_action() {
    assert!(update_allowed(false, None));
    assert!(!update_allowed(true, None));
    assert!(!update_allowed(false, Some(&Pending::Close)));
    assert!(!update_allowed(false, Some(&Pending::Update)));
}

#[test]
fn a_later_launch_opens_its_first_argument_against_its_own_folder() {
    let args = [OsString::from("take.wav"), OsString::from("other.wav")];
    assert_eq!(launch_path(&args, Some(Path::new("C:/audio"))), Some(PathBuf::from("C:/audio/take.wav")));
    assert_eq!(launch_path(&args, None), Some(PathBuf::from("take.wav")));
}

#[test]
fn a_later_launch_keeps_an_absolute_path_and_ignores_an_empty_one() {
    let absolute = std::env::temp_dir().join("mix").join("final.wav");
    let args = [absolute.clone().into_os_string()];
    assert_eq!(launch_path(&args, Some(Path::new("C:/audio"))), Some(absolute));
    assert_eq!(launch_path(&[], Some(Path::new("C:/audio"))), None);
}

#[test]
fn closing_asks_about_both_the_file_and_the_session() {
    assert_eq!(concerns(&Pending::Close), (true, true));
    assert_eq!(concerns(&Pending::Update), (true, true));
}

#[test]
fn opening_a_session_asks_only_about_the_session() {
    assert_eq!(concerns(&Pending::Open(PathBuf::from("C:/a/show.FMSESSION"))), (false, true));
    assert_eq!(concerns(&Pending::NewSession), (false, true));
}

#[test]
fn opening_audio_or_a_new_file_asks_only_about_the_file() {
    assert_eq!(concerns(&Pending::Open(PathBuf::from("C:/a/take.wav"))), (true, false));
    assert_eq!(concerns(&Pending::NewFile), (true, false));
}
