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

fn click(rt: &mut rune::Runtime<State>, key: &str) {
    let e = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).expect("element by key");
    let (x, y) = (e.rect[0] + e.rect[2] * 0.5, e.rect[1] + e.rect[3] * 0.5);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

fn focused(rt: &rune::Runtime<State>) -> Option<String> {
    rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key)
}

#[test]
fn clicking_a_toolbar_button_leaves_space_to_the_window() {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    let wave: Vec<f32> = vec![0.0; 4_800];
    let data = fm_studio_engine::AudioData::from_vecs(48_000, vec![wave]);
    s.load_generated("A.wav", Arc::new(fm_studio_engine::Peaks::build(Arc::new(data))));
    let mut rt = rune::Runtime::new(s, view, (1280.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    click(&mut rt, "play");
    assert_eq!(focused(&rt), None);
    rt.state.stop();
}
