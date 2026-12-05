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

fn scene(name: &str) -> State {
    let mut s = State::new();
    let (_, setup) = crate::scenes::SCENES.iter().find(|(n, _)| *n == name).expect("scene");
    setup(&mut s);
    s
}

fn toolbar_items(name: &str, width: f32) -> Vec<(String, [f32; 4], bool)> {
    let mut rt = rune::Runtime::new(scene(name), view, (width, 760.0), rune::Env::new(true, 1.0));
    for t in [0.0, 1.0, 2.0] {
        rt.frame(t);
    }
    let els = rt.elements();
    let bar = els.iter().find(|e| e.key.as_deref() == Some("toolbar")).expect("toolbar").rect;
    let items = els
        .into_iter()
        .filter(|e| !e.exiting && e.rect[1] >= bar[1] && e.rect[1] + e.rect[3] <= bar[1] + bar[3])
        .filter_map(|e| Some((e.key?, e.rect, matches!(e.role, "button" | "radio"))))
        .filter(|(k, _, _)| k != "toolbar" && k != "spacer")
        .collect();
    rt.state.stop();
    items
}

fn breakpoints() -> Vec<f32> {
    let edges = [
        TOOLBAR_CLIPBOARD_MIN_W,
        TOOLBAR_DELETE_MIN_W,
        TOOLBAR_TIME_MIN_W,
        TOOLBAR_ZOOM_MIN_W,
        TOOLBAR_INPUT_MIN_W,
        TOOLBAR_MULTI_UNDO_MIN_W,
        TOOLBAR_MULTI_MIXDOWN_MIN_W,
        TOOLBAR_MULTI_SAVE_SESSION_MIN_W,
        TOOLBAR_MULTI_TIME_MIN_W,
        TOOLBAR_MULTI_ZOOM_MIN_W,
        TOOLBAR_MULTI_INPUT_MIN_W,
    ];
    [640.0, 700.0, 820.0, 960.0, 1060.0, 1180.0, 1400.0].into_iter().chain(edges.into_iter().map(|w| w - 1.0)).collect()
}

#[test]
fn the_toolbar_fits_every_width_and_keeps_the_view_switch() {
    for name in ["record", "multitrack"] {
        let natural: std::collections::HashMap<String, f32> =
            toolbar_items(name, 3000.0).into_iter().filter(|(_, _, b)| *b).map(|(k, r, _)| (k, r[2])).collect();
        for width in breakpoints() {
            let items = toolbar_items(name, width);
            for key in ["file", "views", "view-wave", "view-multi", "play", "record"] {
                assert!(items.iter().any(|(k, _, _)| k == key), "{name} at {width} pt lacks {key}");
            }
            for (key, rect, _) in &items {
                assert!(rect[0] + rect[2] <= width - 12.0 + 0.5, "{name} at {width} pt: {key} ends at {}", rect[0] + rect[2]);
                if let Some(w) = natural.get(key) {
                    assert!((rect[2] - w).abs() < 0.5, "{name} at {width} pt squeezes {key}: {} of {w}", rect[2]);
                }
            }
        }
    }
}

#[test]
fn narrow_windows_drop_controls_that_the_file_menu_or_a_shortcut_still_reach() {
    let narrow = shown(Mode::Multitrack, 640.0);
    assert!(!narrow.undo && !narrow.mixdown && !narrow.save_session && !narrow.time);
    let wide = shown(Mode::Multitrack, 1400.0);
    assert!(wide.undo && wide.mixdown && wide.save_session && wide.time && wide.zoom && wide.input);
    let wave = shown(Mode::Waveform, 640.0);
    assert!(wave.undo && !wave.clipboard && !wave.delete);
    assert!(shown(Mode::Waveform, 1260.0).input);
}

#[test]
fn the_default_window_shows_the_input_picker_in_both_views() {
    for name in ["record", "multitrack"] {
        let items = toolbar_items(name, 1280.0);
        assert!(items.iter().any(|(k, _, _)| k == "input"), "{name} at 1280 pt lacks the input picker");
    }
}

#[test]
fn the_status_bar_names_the_version_with_nothing_open() {
    let mut rt = rune::Runtime::new(State::new(), view, (640.0, 360.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    let version = crate::sheet::version();
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some(version.as_str())));
}

#[test]
fn every_file_menu_shortcut_parses() {
    for keys in ["mod+shift+n", "mod+o", "mod+s", "mod+shift+s"] {
        assert!(keys.parse::<rune::Shortcut>().is_ok(), "{keys}");
    }
}

#[test]
fn preferences_stay_shut_while_recording() {
    let mut s = scene("record");
    assert!(s.rec.is_recording());
    assert!(!file_menu(&s).find("preferences").expect("item").is_enabled());
    sheet::open_preferences(&mut s);
    assert_eq!(s.sheets.open, None);
    s.finish_record();
    assert!(file_menu(&s).find("preferences").expect("item").is_enabled());
    s.stop();
}
