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
        TOOLBAR_UNDO_MIN_W,
        TOOLBAR_CLIPBOARD_MIN_W,
        TOOLBAR_DELETE_MIN_W,
        TOOLBAR_TIME_MIN_W,
        TOOLBAR_ZOOM_MIN_W,
        TOOLBAR_INPUT_MIN_W,
        TOOLBAR_SPECTRAL_MIN_W,
        TOOLBAR_MULTI_UNDO_MIN_W,
        TOOLBAR_MULTI_MIXDOWN_MIN_W,
        TOOLBAR_MULTI_SAVE_SESSION_MIN_W,
        TOOLBAR_MULTI_TIME_MIN_W,
        TOOLBAR_MULTI_ZOOM_MIN_W,
        TOOLBAR_MULTI_INPUT_MIN_W,
    ];
    [640.0, 700.0, 820.0, 960.0, 1060.0, 1180.0, 1280.0, 1400.0].into_iter().chain(edges.into_iter().flat_map(|w| [w - 1.0, w])).collect()
}

#[test]
fn the_toolbar_fits_every_width_and_keeps_the_view_switch() {
    for name in ["record", "multitrack", "spectral-marquee"] {
        let natural: std::collections::HashMap<String, f32> =
            toolbar_items(name, 3000.0).into_iter().filter(|(_, _, b)| *b).map(|(k, r, _)| (k, r[2])).collect();
        for width in breakpoints() {
            let items = toolbar_items(name, width);
            let edit = if name == "multitrack" { &[][..] } else { &["edit"][..] };
            for key in ["file", "views", "view-wave", "view-multi", "to-start", "play", "record", "loop"].iter().chain(edit) {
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
    assert!(!wave.undo && !wave.clipboard && !wave.delete && !wave.time && !wave.zoom && !wave.input);
    let default = shown(Mode::Waveform, 1280.0);
    assert!(default.undo && default.time && default.input && default.zoom && default.clipboard && !default.delete);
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
fn every_menu_and_tooltip_shortcut_parses() {
    let menus = [
        "mod+n",
        "mod+shift+n",
        "mod+o",
        "mod+s",
        "mod+shift+s",
        "mod+shift+e",
        "mod+w",
        "mod+r",
        "mod+q",
        "mod+z",
        "mod+shift+z",
        "mod+x",
        "mod+c",
        "mod+v",
        "delete",
        "mod+t",
        "mod+a",
        "mod+shift+a",
    ];
    let tips = ["home", "space", "shift+space", "mod+l", "-", "=", "backslash", "shift+d", "9", "0", "mod+k", "enter", "escape", "alt+1"];
    for keys in menus.into_iter().chain(tips) {
        assert!(keys.parse::<rune::Shortcut>().is_ok(), "{keys}");
        assert!(!keycaps(keys).is_empty(), "{keys}");
    }
}

fn loaded(seconds: usize) -> State {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    let data = fm_studio_engine::AudioData::from_vecs(48_000, vec![vec![0.0; 48_000 * seconds]; 2]);
    s.load_generated("A.wav", Arc::new(fm_studio_engine::Peaks::build(Arc::new(data))));
    s
}

fn enabled(menu: &PopupMenu) -> Vec<&str> {
    ["undo", "redo", "cut", "copy", "paste", "delete", "crop", "select-all"]
        .into_iter()
        .filter(|id| menu.find(id).expect("item").is_enabled())
        .collect()
}

#[test]
fn the_edit_menu_offers_select_all_on_a_file_and_selection_edits_once_a_range_is_selected() {
    let mut s = loaded(1);
    assert_eq!(enabled(&edit_menu(&s)), ["select-all"]);
    s.selection = Some(crate::editor::Selection::between(0, 4_800));
    assert_eq!(enabled(&edit_menu(&s)), ["cut", "copy", "delete", "crop", "select-all"]);
}

#[test]
fn deselect_all_needs_a_selection_and_clears_it() {
    let mut s = loaded(1);
    assert!(!edit_menu(&s).find("deselect-all").expect("item").is_enabled());
    s.selection = Some(fm_studio_engine::Span::between(10, 400));
    assert!(edit_menu(&s).find("deselect-all").expect("item").is_enabled());

    s.deselect_all();

    assert_eq!(s.selection, None);
}

fn ids(menu: &PopupMenu) -> Vec<String> {
    menu.entries()
        .iter()
        .map(|e| match e {
            rune::PopupEntry::Item(item) => item.id().to_string(),
            rune::PopupEntry::Separator => "-".to_string(),
            rune::PopupEntry::Submenu { title, .. } => title.clone(),
            _ => String::new(),
        })
        .collect()
}

#[test]
fn the_file_menu_starts_like_auditions_new_submenu_and_ends_with_exit() {
    let menu = file_menu(&loaded(1));
    let ids = ids(&menu);

    assert_eq!(ids[..3], ["new-session", "new-file", "open"]);
    let n: rune::Shortcut = "mod+n".parse().expect("mod+n");
    assert_eq!(menu.find("new-session").and_then(PopupItem::key_equivalent_shortcut), Some(&n));
    let e: rune::Shortcut = "mod+shift+e".parse().expect("mod+shift+e");
    assert_eq!(menu.find("export").and_then(PopupItem::key_equivalent_shortcut), Some(&e));
    assert_eq!(ids.last().map(String::as_str) == Some("exit"), !cfg!(target_os = "macos"));
}

#[test]
fn the_effects_menu_follows_auditions_order() {
    let ids = ids(&effects_menu(&loaded(1)));

    let want = [
        Kind::Invert.id(),
        Kind::Reverse.id(),
        Kind::Silence.id(),
        "-",
        AUTO_HEAL,
        "-",
        "Amplitude and Compression",
        "Delay and Echo",
        "Filter and EQ",
        "Noise Reduction / Restoration",
        "Reverb",
        "Special",
        "Favorites",
    ];
    assert_eq!(ids, want);
}

#[test]
fn the_edit_menu_has_nothing_to_select_without_a_file_or_while_recording() {
    assert!(!edit_menu(&State::new()).find("select-all").expect("item").is_enabled());
    let mut s = scene("record");
    assert!(!edit_menu(&s).find("select-all").expect("item").is_enabled());
    s.stop();
}

#[test]
fn bit_depth_names_each_wav_format() {
    assert_eq!(
        [WavFormat::Int16, WavFormat::Int24, WavFormat::Int32, WavFormat::Float32].map(bit_depth),
        ["16-bit", "24-bit", "32-bit", "32-bit (float)"]
    );
}

fn rect(els: &[rune::ElementInfo], key: &str) -> [f32; 4] {
    els.iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}")).rect
}

fn laid_out(s: State, size: (f32, f32)) -> rune::Runtime<State> {
    let mut rt = rune::Runtime::new(s, view, size, rune::Env::new(true, 1.0));
    for t in [0.0, 1.0, 2.0] {
        rt.frame(t);
    }
    rt
}

#[test]
fn overview_ruler_and_wave_area_share_the_view_width_with_the_gutter_to_their_right() {
    let mut rt = laid_out(loaded(2), (1280.0, 760.0));
    let els = rt.elements();
    let wave = rect(&els, "wave");
    assert_eq!(wave[2], rt.state.viewport.width);
    for key in ["overview", "ruler"] {
        let r = rect(&els, key);
        assert_eq!((r[0], r[2]), (wave[0], wave[2]), "{key}");
    }
    let gutter = rect(&els, "gutter");
    assert_eq!((gutter[0], gutter[2]), (wave[0] + wave[2], theme::GUTTER_W));
    assert_eq!(gutter[0] + gutter[2], 1280.0);
    assert_eq!(rect(&els, "db-scale")[1], wave[1]);
    rt.state.stop();
}

fn settle(rt: &mut rune::Runtime<State>) -> Vec<rune::ElementInfo> {
    for t in [3.0, 4.0, 5.0] {
        rt.frame(t);
    }
    rt.elements()
}

#[test]
fn the_gutter_follows_the_spectral_toggle_and_scales_only_the_waveform_pane() {
    let mut rt = laid_out(loaded(2), (1280.0, 760.0));
    let full = rect(&rt.elements(), "wave");
    click(&mut rt, "spectral-toggle");
    let els = settle(&mut rt);
    assert!(rt.state.spectral.shown);
    let (pane, scale) = (rect(&els, "wave-pane"), rect(&els, "db-scale"));
    assert_eq!((scale[1], scale[3]), (pane[1], pane[3]));
    assert!(pane[3] < full[3] * 0.5);
    click(&mut rt, "spectral-toggle");
    let els = settle(&mut rt);
    let scale = rect(&els, "db-scale");
    assert_eq!((scale[1], scale[3]), (full[1], full[3]));
    rt.state.stop();
}

#[test]
fn the_overview_marks_the_visible_window_unless_the_view_fits() {
    let mut s = loaded(10);
    s.fit = true;
    let mut rt = laid_out(s, (1280.0, 760.0));
    assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("overview-window")));
    rt.state.stop();
    let mut s = loaded(10);
    s.fit = false;
    s.viewport.width = 1280.0 - theme::GUTTER_W;
    s.viewport.frames_per_point = 48_000.0 * 10.0 / f64::from(s.viewport.width) / 4.0;
    s.viewport.start = 48_000.0 * 5.0;
    let mut rt = laid_out(s, (1280.0, 760.0));
    let els = rt.elements();
    let (strip, window) = (rect(&els, "overview"), rect(&els, "overview-window"));
    assert!((window[0] - strip[0] - strip[2] * 0.5).abs() < 0.5);
    assert!((window[2] - strip[2] * 0.25).abs() < 0.5);
    rt.state.stop();
}

#[test]
fn pressing_a_selection_edge_keeps_the_selection() {
    let mut s = loaded(2);
    s.selection = Some(crate::editor::Selection::between(24_000, 72_000));
    let mut rt = laid_out(s, (1280.0, 760.0));
    click(&mut rt, "selection-start");
    assert!(rt.state.selection.is_some());
    rt.state.stop();
}

#[test]
fn a_selection_gets_a_drag_handle_on_each_edge() {
    let mut rt = laid_out(loaded(2), (1280.0, 760.0));
    assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("selection-start")));
    rt.state.stop();
    let mut s = loaded(2);
    s.selection = Some(crate::editor::Selection::between(24_000, 72_000));
    let mut rt = laid_out(s, (1280.0, 760.0));
    let els = rt.elements();
    let v = rt.state.viewport.clone();
    let wave = rect(&els, "wave");
    for (key, frame) in [("selection-start", 24_000.0), ("selection-end", 72_000.0)] {
        let r = rect(&els, key);
        assert_eq!(r[2], EDGE_HIT);
        assert!((r[0] + r[2] / 2.0 - wave[0] - v.x_of(frame)).abs() < 0.5, "{key}");
        assert_eq!((r[1], r[3]), (wave[1], wave[3]));
    }
    rt.state.stop();
}

#[test]
fn transport_tooltips_name_the_shortcut() {
    let mut rt = laid_out(loaded(1), (1280.0, 760.0));
    let els = rt.elements();
    let help = |key: &str| els.iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.help.clone()).unwrap_or_default();
    for (key, spec) in [("to-start", "home"), ("play", "space"), ("record", "shift+space"), ("loop", "mod+l"), ("zoom-fit", "backslash")] {
        for cap in keycaps(spec) {
            assert!(help(key).contains(&cap), "{key}: {:?} lacks {cap}", help(key));
        }
    }
    rt.state.stop();
}

#[test]
fn meters_turn_yellow_at_minus_18_1_and_red_at_minus_6_dbfs_as_in_audition() {
    let [warn, hot] = zone_edges(120.0, record::meter_frac);
    assert!((warn - 120.0 * (60.0 - 18.1) / 60.0).abs() < 1e-3, "{warn}");
    assert!((hot - 120.0 * 54.0 / 60.0).abs() < 1e-3, "{hot}");
    let [warn, hot] = zone_edges(600.0, crate::multi::meter_frac);
    assert!((warn - 600.0 * (60.0 - 18.1) / 60.0).abs() < 1e-2, "{warn}");
    assert!((hot - 600.0 * 54.0 / 60.0).abs() < 1e-2, "{hot}");
}

#[test]
fn the_input_meter_labels_fit_inside_the_toolbar() {
    let items = toolbar_items("record", 1280.0);
    let meter = items.iter().find(|(k, _, _)| k == "input-meter").expect("input meter inside the toolbar").1;
    assert!(meter[3] <= theme::BAR_H);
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

fn helps(s: State, width: f32) -> std::collections::HashMap<String, String> {
    let mut rt = laid_out(s, (width, 760.0));
    let helps = rt.elements().into_iter().filter_map(|e| Some((e.key?, e.help?))).collect();
    rt.state.stop();
    helps
}

#[test]
fn multitrack_and_rack_buttons_have_tooltips_naming_their_shortcuts() {
    let s = scene("mixing-rack");
    let target = s.multi.rack.expect("an open rack");
    let ids: Vec<u64> = s.multi.session().and_then(|x| x.rack(target)).expect("rack").slots.iter().map(|x| x.id).collect();
    let helps = helps(s, 1400.0);
    let slot = |part: &str, i: usize| format!("rack-{part}-{}", ids[i]);
    let rack = [slot("on", 0), slot("slot", 0), slot("up", 1), slot("down", 0), slot("remove", 0)];
    let keys = ["split", "mixdown", "save-session", "mute-0", "solo-0", "arm-0", "fx-0", "fx-master"].map(String::from);
    for key in keys.iter().chain(&rack) {
        assert!(helps.get(key).is_some_and(|h| !h.is_empty()), "{key} has no tooltip");
    }
    for (key, spec) in [("split", "mod+k"), ("save-session", "mod+s")] {
        for cap in keycaps(spec) {
            assert!(helps[key].contains(&cap), "{key}: {:?} lacks {cap}", helps[key]);
        }
    }
}

#[test]
fn auto_duck_buttons_name_enter_and_escape() {
    let mut s = scene("mixing-rack");
    crate::multi::open_duck(&mut s, 1);
    let helps = helps(s, 1400.0);
    assert!(helps.get("duck-voice").is_some_and(|h| !h.is_empty()));
    for (key, spec) in [("duck-run", "enter"), ("duck-cancel", "escape")] {
        for cap in keycaps(spec) {
            assert!(helps[key].contains(&cap), "{key}: {:?} lacks {cap}", helps[key]);
        }
    }
}

#[test]
fn the_default_window_shows_the_clipboard_and_no_favorites_button() {
    let items = toolbar_items("record", 1280.0);
    for key in ["cut", "copy", "paste"] {
        assert!(items.iter().any(|(k, _, _)| k == key), "record at 1280 pt lacks {key}");
    }
    assert!(items.iter().all(|(k, _, _)| k != "favorites"));
}

fn with_favorites(mut s: State, names: &[&str]) -> State {
    s.settings.favorites = names
        .iter()
        .map(|name| crate::settings::Favorite {
            name: (*name).into(),
            chain: fm_studio_engine::Chain { steps: vec![crate::dialog::Values::of(Kind::Amplify)] },
        })
        .collect();
    s
}

#[test]
fn the_effects_menu_ends_with_a_favorites_submenu() {
    let s = with_favorites(loaded(1), &["Voice", "Music"]);
    let menu = effects_menu(&s);
    for id in ["favorite-0", "favorite-1", "new-favorite", "edit-favorites", Kind::Amplify.id()] {
        assert!(menu.find(id).is_some_and(PopupItem::is_enabled), "{id}");
    }
    let alt_1: rune::Shortcut = "alt+1".parse().expect("alt+1");
    assert_eq!(menu.find("favorite-0").and_then(PopupItem::key_equivalent_shortcut), Some(&alt_1));
    let Some(rune::PopupEntry::Submenu { title, .. }) = menu.entries().last() else { panic!("last entry is not a submenu") };
    assert_eq!(title, "Favorites");
}

#[test]
fn edit_favorites_is_off_in_the_effects_menu_with_no_favorites() {
    let s = loaded(1);
    assert!(!effects_menu(&s).find("edit-favorites").expect("item").is_enabled());
    assert!(effects_menu(&s).find("new-favorite").expect("item").is_enabled());
}

#[test]
fn with_no_file_the_toolbar_offers_an_enabled_effects_button() {
    let mut rt = rune::Runtime::new(State::new(), view, (1280.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);

    let effects = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("effects"));

    assert!(effects.is_some_and(|e| e.focusable));
}

#[test]
fn with_no_file_the_effects_menu_turns_off_every_effect_and_favorite_but_not_their_management() {
    let s = with_favorites(State::new(), &["Voice"]);
    let menu = effects_menu(&s);

    for kind in dialog::TOP.iter().chain(dialog::GROUPS.iter().flat_map(|(_, kinds)| kinds.iter())) {
        assert!(menu.find(kind.id()).is_some_and(|i| !i.is_enabled()), "{}", kind.id());
    }
    assert!(menu.find("favorite-0").is_some_and(|i| !i.is_enabled()));
    for id in ["new-favorite", "edit-favorites"] {
        assert!(menu.find(id).is_some_and(PopupItem::is_enabled), "{id}");
    }
}

#[test]
fn an_empty_new_file_still_offers_favorites_but_no_effects() {
    let s = with_favorites(loaded(0), &["Voice"]);
    let mut rt = rune::Runtime::new(s, view, (1280.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);

    let effects = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("effects"));
    assert!(effects.is_some_and(|e| e.focusable));
    let menu = effects_menu(&rt.state);
    assert!(menu.find("amplify").is_some_and(|i| !i.is_enabled()));
    assert!(menu.find("favorite-0").is_some_and(|i| !i.is_enabled()));
    assert!(menu.find("new-favorite").is_some_and(PopupItem::is_enabled));
    rt.state.stop();
}

#[test]
fn with_no_file_new_favorite_opens_the_favorites_sheet() {
    let mut s = State::new();

    effects_command(&mut s, "new-favorite");

    assert_eq!(s.sheets.open, Some(sheet::Open::Favorites));
}

#[test]
fn an_effects_command_routes_favorites_and_effects() {
    let mut s = with_favorites(loaded(1), &["Voice"]);
    effects_command(&mut s, "edit-favorites");
    assert_eq!(s.sheets.open, Some(sheet::Open::Favorites));
    sheet::close(&mut s);
    effects_command(&mut s, Kind::Amplify.id());
    assert!(s.dialog.is_some());
    s.dialog = None;
    effects_command(&mut s, "favorite-0");
    assert!(s.fx.busy());
    s.stop();
}

#[test]
fn the_multitrack_view_menu_offers_vertical_zoom_with_shortcuts_that_parse() {
    for (_, _, keys, _) in VERTICAL_ZOOM {
        assert!(keys.parse::<rune::Shortcut>().is_ok(), "{keys}");
    }
    let mut s = scene("multitrack");
    let menu = view_menu(&s);
    s.stop();
    assert!(VERTICAL_ZOOM.iter().all(|(id, ..)| menu.find(id).is_some_and(|i| i.is_enabled())));
    let items = toolbar_items("multitrack", 1280.0);
    let file = items.iter().find(|(k, _, _)| k == "file").map(|(_, r, _)| r[0]);
    let view = items.iter().find(|(k, _, _)| k == "view").map(|(_, r, _)| r[0]);
    assert!(file < view, "{file:?} {view:?}");
}

#[test]
fn a_disabled_loop_button_shows_no_fill_while_looping_is_on() {
    let mut s = State::new();
    s.looping = true;
    let mut rt = rune::Runtime::new(s, view, (1280.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    let button = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("loop")).expect("loop");

    assert_eq!(button.fill.a, 0.0, "{:?}", button.fill);
}

fn status_only(s: &State, _: &mut Cx<State>) -> El {
    status_bar(s, None)
}

fn status_updating(s: &State, _: &mut Cx<State>) -> El {
    status_bar(s, Some("10.10.10"))
}

const LONG_NAME: &str = "Friday interview with the mayor, full raw take (final).wav";
const LONG_DEVICE: &str = "Speakers (Realtek(R) High Definition Audio Device)";

fn long_device(mut s: State) -> State {
    s.player.as_mut().expect("player").device = LONG_DEVICE.into();
    s
}

fn worst_wave() -> State {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    let data = fm_studio_engine::AudioData::from_vecs(192_000, vec![vec![0.0; 384_000]; 2]);
    s.load_generated(LONG_NAME, Arc::new(fm_studio_engine::Peaks::build(Arc::new(data))));
    s.doc.as_mut().expect("doc").format = Some(WavFormat::Float32);
    long_device(s)
}

fn worst_multi() -> State {
    long_device(scene("multitrack"))
}

fn status_texts(mut s: State, width: f32, selecting: bool, updating: bool) -> Vec<(String, [f32; 4])> {
    s.free = crate::disk::FreeSpace::showing(crate::disk::folder(&s).expect("folder"), 1_099_500_795_658);
    if selecting {
        match s.mode {
            Mode::Waveform => s.selection = Some(crate::editor::Selection::between(0, 4_800)),
            Mode::Multitrack => s.multi.selection = Some(crate::editor::Selection::between(0, 4_800)),
        }
    }
    s.window_w = width;
    let view = if updating { status_updating } else { status_only };
    let mut rt = rune::Runtime::new(s, view, (width, 26.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    let out = rt.elements().into_iter().filter_map(|e| Some((e.text?, e.rect))).collect();
    rt.state.stop();
    out
}

#[test]
fn the_status_bar_follows_auditions_order_and_wording() {
    let texts = |s: State| status_texts(s, 1280.0, false, false).into_iter().map(|(t, _)| t).collect::<Vec<_>>();

    assert_eq!(texts(worst_wave())[1..6], ["192000 Hz • 32-bit (float) • Stereo", "2.93 MB", "0:02.000", "1023.99 GB free", LONG_DEVICE]);
    assert_eq!(texts(worst_multi())[1..6], ["48000 Hz • 32-bit Mixing", "24.17 MB", "1:06.000", "1023.99 GB free", LONG_DEVICE]);
}

#[test]
fn an_empty_template_reads_its_own_length_and_size_as_in_audition() {
    let texts: Vec<String> = status_texts(scene("status-template"), 1280.0, false, false).into_iter().map(|(t, _)| t).collect();

    assert!(texts.iter().any(|t| t == "0:30.000"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "5.05 MB"), "{texts:?}");
}

#[test]
fn the_size_and_free_space_drop_first_as_the_window_narrows() {
    assert_eq!(status_shown(780.0, false, false), StatusShown { size: true, free: true });
    assert_eq!(status_shown(779.0, false, false), StatusShown { size: true, free: false });
    assert_eq!(status_shown(659.0, false, false), StatusShown { size: false, free: false });
    let hidden = StatusShown { size: false, free: false };
    assert_eq!(status_shown(STATUS_UPDATE_NOTE_MIN_W, false, true), hidden);
    assert_eq!(status_shown(STATUS_UPDATE_SELECTION_NOTE_MIN_W, true, true), hidden);
}

#[test]
fn the_status_bar_fits_at_every_breakpoint_without_overlap() {
    let cases = [
        (false, false, STATUS_SIZE_MIN_W, STATUS_FREE_MIN_W),
        (false, true, STATUS_UPDATE_SIZE_MIN_W, STATUS_UPDATE_FREE_MIN_W),
        (true, false, STATUS_SELECTION_SIZE_MIN_W, STATUS_SELECTION_FREE_MIN_W),
        (true, true, STATUS_UPDATE_SELECTION_SIZE_MIN_W, STATUS_UPDATE_SELECTION_FREE_MIN_W),
    ];
    let truncating = [LONG_NAME, "Untitled Session", LONG_DEVICE];
    for (name, make) in [("wave", worst_wave as fn() -> State), ("multi", worst_multi as fn() -> State)] {
        for (selecting, updating, size_min, free_min) in cases {
            let natural: std::collections::HashMap<String, f32> =
                status_texts(make(), 3000.0, selecting, updating).into_iter().map(|(t, r)| (t, r[2])).collect();
            for width in [size_min - 1.0, size_min, free_min - 1.0, free_min] {
                let case = format!("{name} at {width} pt, selecting {selecting}, updating {updating}");
                let mut texts = status_texts(make(), width, selecting, updating);
                texts.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
                let has = |suffix: &str| texts.iter().any(|(t, _)| t.ends_with(suffix));
                assert_eq!(has(" free"), width >= free_min, "{case}: free space");
                assert_eq!(texts.iter().any(|(t, _)| t.ends_with(" KB") || t.ends_with(" MB")), width >= size_min, "{case}: size");
                for pair in texts.windows(2) {
                    let ((a, ra), (b, rb)) = (&pair[0], &pair[1]);
                    assert!(ra[0] + ra[2] <= rb[0] + 0.5, "{case}: {a} runs into {b}");
                }
                for (t, r) in &texts {
                    assert!(r[0] + r[2] <= width - 12.0 + 0.5, "{case}: {t} ends at {}", r[0] + r[2]);
                    if !truncating.contains(&t.as_str()) {
                        assert!((r[2] - natural[t]).abs() < 0.5, "{case} squeezes {t}: {} of {}", r[2], natural[t]);
                    }
                }
            }
        }
    }
}
