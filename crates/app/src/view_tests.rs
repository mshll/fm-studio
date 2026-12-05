use super::*;

#[test]
fn a_wide_window_names_the_ready_version() {
    assert_eq!(update_line("0.1.1", 1280.0, false), UpdateLine::Note("FM Studio 0.1.1 is ready".into()));
    assert_eq!(update_line("0.1.1", 1280.0, true), UpdateLine::Note("FM Studio 0.1.1 is ready".into()));
}

#[test]
fn the_minimum_window_keeps_only_the_restart_button() {
    assert_eq!(update_line("0.1.1", 640.0, false), UpdateLine::Button);
}

#[test]
fn selection_facts_push_the_note_out_first_then_the_button() {
    assert_eq!(update_line("0.1.1", 1000.0, true), UpdateLine::Button);
    assert_eq!(update_line("0.1.1", 880.0, true), UpdateLine::Hidden);
}

#[test]
fn the_empty_hint_names_the_open_shortcut_of_each_platform() {
    assert_eq!(empty_hint(KeyPlatform::Windows), "Drop an audio file here, or press Ctrl+O");
    assert_eq!(empty_hint(KeyPlatform::Linux), "Drop an audio file here, or press Ctrl+O");
    assert_eq!(empty_hint(KeyPlatform::Mac), "Drop an audio file here, or press ⌘O");
}
