use super::*;
use crate::app::AudioMode;
use crate::test_plugin;
use fm_studio_engine::scan_bundle;
use rune::{Key, Mods, PopupEntry};

const NAME: &str = "FM Studio Test Filter";

fn temp(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-plugin-window-{name}-")).tempdir().expect("temp dir")
}

fn loaded(name: &str) -> (State, u64, tempfile::TempDir) {
    let dir = temp(name);
    let bundle = test_plugin::install(dir.path());
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    multi::new_session(&mut s);
    let info = scan_bundle(&bundle).expect("scanned").remove(0);
    plugins::insert(&mut s, RackTarget::Master, info);
    let slot = s.multi.session().and_then(|x| x.master_rack.slots.first()).map(|x| x.id).expect("inserted");
    assert!(control(&mut s, slot).is_some(), "the plugin is live");
    (s, slot, dir)
}

fn bypassed(s: &State, slot: u64) -> bool {
    s.multi.session().and_then(|x| x.master_rack.slots.iter().find(|x| x.id == slot)).is_some_and(|x| x.bypass)
}

fn extension(s: &mut State, slot: u64) -> &'static str {
    control(s, slot).expect("live").info().format().preset_extension()
}

#[test]
fn the_power_button_and_the_rack_checkbox_flip_one_bypass_each_as_one_undo_step() {
    let (mut s, slot, _dir) = loaded("power");

    toggle(&mut s, slot);
    assert!(bypassed(&s, slot));
    multi::rack_edit(&mut s, |m| m.toggle_bypass(RackTarget::Master, slot));
    assert!(!bypassed(&s, slot));

    s.multi.undo();
    assert!(bypassed(&s, slot));
    s.multi.undo();
    assert!(!bypassed(&s, slot));
    assert!(target(&s, slot).is_some(), "the plugin stays in the rack");
}

#[test]
fn opening_a_plugin_window_twice_keeps_one() {
    let (mut s, slot, _dir) = loaded("twice");

    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    plugins::open_window(&mut s, RackTarget::Master, slot, true);

    assert_eq!(s.plugin_windows.slots(), vec![slot]);
}

#[test]
fn removing_the_slot_closes_its_window() {
    let (mut s, slot, _dir) = loaded("remove");
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    assert!(!poll(&mut s));

    multi::rack_edit(&mut s, |m| m.remove_effect(RackTarget::Master, slot));

    assert!(poll(&mut s));
    assert!(s.plugin_windows.slots().is_empty());
}

#[test]
fn closing_the_session_closes_its_windows() {
    let (mut s, slot, _dir) = loaded("session");
    plugins::open_window(&mut s, RackTarget::Master, slot, true);

    multi::new_session(&mut s);

    assert!(poll(&mut s));
    assert!(s.plugin_windows.slots().is_empty());
}

#[test]
fn another_session_closes_the_windows_even_when_its_slot_ids_repeat() {
    let (mut s, slot, _dir) = loaded("same-ids");
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    let same = fm_studio_engine::Session::clone(s.multi.session().expect("a session"));

    s.multi.set_session(same, None);

    assert!(poll(&mut s));
    assert!(s.plugin_windows.slots().is_empty());
}

#[test]
fn without_a_data_folder_a_preset_is_not_saved() {
    let (mut s, slot, _dir) = loaded("no-data");
    s.data_dir = None;
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    start_naming(&mut s, slot);
    naming(&mut s, slot).text = "Warm".into();

    save_as(&mut s, slot, |_, _| panic!("nothing to replace"));

    assert_eq!(s.plugin_windows.get(slot).and_then(|w| w.preset.clone()), None);
}

#[test]
fn the_menu_lists_user_presets_of_this_format_to_load_and_delete() {
    let (mut s, slot, _dir) = loaded("menu");
    let data = temp("menu-data");
    s.data_dir = Some(data.path().to_path_buf());
    let ext = extension(&mut s, slot);
    let folder = presets::folder(data.path(), NAME);
    let warm = presets::save(&folder, "Warm", ext, b"x").expect("saved");
    let other = presets::save(&folder, "Other format", "other", b"x").expect("saved");

    let menu = menu(&mut s, slot).expect("a menu");

    assert_eq!(menu.find(&format!("user:{}", warm.display())).map(PopupItem::title), Some("Warm"));
    assert!(menu.find(&format!("user:{}", other.display())).is_none());
}

#[test]
fn the_menu_lists_programs_then_shipped_presets_then_a_separator_then_user_presets() {
    let (mut s, slot, _dir) = loaded("order");
    let data = temp("order-data");
    s.data_dir = Some(data.path().to_path_buf());
    let ext = extension(&mut s, slot);
    let bytes = control(&mut s, slot).expect("live").save_preset().expect("preset bytes");
    let shelf = control(&mut s, slot).expect("live").info().path.join("Contents").join("Resources").join("Presets");
    std::fs::create_dir_all(&shelf).expect("folder");
    std::fs::write(shelf.join("Warm Pad.vstpreset"), &bytes).expect("write");
    let mine = presets::save(&presets::folder(data.path(), NAME), "Mine", ext, &bytes).expect("saved");

    let menu = menu(&mut s, slot).expect("a menu");

    let entries: Vec<Option<(&str, &str)>> = menu
        .entries()
        .iter()
        .map(|e| match e {
            PopupEntry::Item(item) => Some((item.id(), item.title())),
            _ => None,
        })
        .collect();
    let user = format!("{USER}{}", mine.display());
    assert_eq!(
        entries,
        [
            Some(("factory:0", "Default")),
            Some(("factory:1", "Smooth")),
            Some(("factory:2", "Open")),
            Some(("factory:3", "Warm Pad")),
            None,
            Some((user.as_str(), "Mine")),
        ]
    );
}

#[test]
fn a_shipped_preset_loads_as_the_menu_listed_it_and_cannot_be_deleted() {
    let (mut s, slot, _dir) = loaded("shipped");
    let data = temp("shipped-data");
    s.data_dir = Some(data.path().to_path_buf());
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    let bytes = control(&mut s, slot).expect("live").save_preset().expect("preset bytes");
    let file =
        control(&mut s, slot).expect("live").info().path.join("Contents").join("Resources").join("Presets").join("Warm Pad.vstpreset");
    std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
    std::fs::write(&file, &bytes).expect("write");
    assert!(menu(&mut s, slot).expect("a menu").find("factory:3").is_some());
    std::fs::write(file.with_file_name("Airy.vstpreset"), &bytes).expect("write");

    pick(&mut s, slot, "factory:3");
    delete_current(&mut s, slot, |_, _| panic!("a shipped preset is not deleted"));

    assert_eq!(s.plugins.notice, None);
    assert_eq!(s.plugin_windows.get(slot).and_then(|w| w.preset.clone()), Some(("Warm Pad".into(), None)));
    assert!(file.exists());
}

#[test]
fn a_loaded_user_preset_is_shown_and_delete_removes_it() {
    let (mut s, slot, _dir) = loaded("shown");
    let data = temp("shown-data");
    s.data_dir = Some(data.path().to_path_buf());
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    let ext = extension(&mut s, slot);
    let file = presets::folder(data.path(), NAME).join(format!("Warm.{ext}"));
    std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
    std::fs::write(&file, control(&mut s, slot).expect("live").save_preset().expect("preset bytes")).expect("write");

    pick(&mut s, slot, &format!("{USER}{}", file.display()));
    assert_eq!(s.plugin_windows.get(slot).and_then(|w| w.preset.clone()), Some(("Warm".into(), Some(file.clone()))));
    delete_current(&mut s, slot, |question, _| {
        assert_eq!(question, "Delete Warm?");
        true
    });

    assert!(!file.exists());
    assert_eq!(s.plugin_windows.get(slot).and_then(|w| w.preset.clone()), None);
}

#[test]
fn a_saved_preset_is_shown() {
    let (mut s, slot, _dir) = loaded("shown-save");
    let data = temp("shown-save-data");
    s.data_dir = Some(data.path().to_path_buf());
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    start_naming(&mut s, slot);
    naming(&mut s, slot).text = "Warm".into();

    save_as(&mut s, slot, |_, _| true);

    assert_eq!(s.plugin_windows.get(slot).and_then(|w| w.preset.as_ref()).map(|(name, _)| name.as_str()), Some("Warm"));
}

#[test]
fn a_user_preset_whose_file_name_would_be_cleaned_still_loads_and_deletes() {
    let (mut s, slot, _dir) = loaded("raw-name");
    let data = temp("raw-name-data");
    s.data_dir = Some(data.path().to_path_buf());
    let ext = extension(&mut s, slot);
    let folder = presets::folder(data.path(), NAME);
    std::fs::create_dir_all(&folder).expect("folder");
    let file = folder.join(format!("Vocal - Clean .{ext}"));
    std::fs::write(&file, control(&mut s, slot).expect("live").save_preset().expect("preset bytes")).expect("write");
    let id = |prefix: &str| format!("{prefix}{}", file.display());
    assert!(menu(&mut s, slot).expect("a menu").find(&id(USER)).is_some());

    load(&mut s, slot, &file);
    assert_eq!(s.plugins.notice, None);
    delete(&mut s, slot, &file, |question, _| {
        assert_eq!(question, "Delete Vocal - Clean ?");
        true
    });

    assert_eq!(s.plugins.notice, None);
    assert!(!file.exists());
}

#[test]
fn deleting_a_user_preset_asks_first_and_removes_only_its_file() {
    let (mut s, slot, _dir) = loaded("delete");
    let data = temp("delete-data");
    s.data_dir = Some(data.path().to_path_buf());
    let ext = extension(&mut s, slot);
    let folder = presets::folder(data.path(), NAME);
    let warm = presets::save(&folder, "Warm", ext, b"x").expect("saved");
    presets::save(&folder, "Bright", ext, b"x").expect("saved");
    let names = || presets::list(&folder, ext).into_iter().map(|p| p.name).collect::<Vec<_>>();

    delete(&mut s, slot, &warm, |question, _| {
        assert_eq!(question, "Delete Warm?");
        false
    });
    assert_eq!(names(), vec!["Bright".to_string(), "Warm".to_string()]);
    delete(&mut s, slot, &warm, |_, _| true);

    assert_eq!(names(), vec!["Bright".to_string()]);
    assert_eq!(s.plugins.notice, None);
}

#[test]
fn a_preset_that_cannot_be_read_is_reported_with_the_plugin_name() {
    let (mut s, slot, _dir) = loaded("unreadable");
    let data = temp("unreadable-data");
    s.data_dir = Some(data.path().to_path_buf());

    load(&mut s, slot, &data.path().join("Missing.vstpreset"));

    assert!(s.plugins.notice.as_deref().is_some_and(|e| e.starts_with(&format!("{}: ", NAME))), "{:?}", s.plugins.notice);
}

#[test]
fn a_failed_save_is_shown_and_keeps_the_typed_name() {
    let (mut s, slot, _dir) = loaded("failed-save");
    let data = temp("failed-save-data");
    let blocked = data.path().join("a file");
    std::fs::write(&blocked, b"x").expect("write");
    s.data_dir = Some(blocked);
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    start_naming(&mut s, slot);
    naming(&mut s, slot).text = "Warm".into();

    save_as(&mut s, slot, |_, _| true);

    assert!(s.plugins.notice.as_deref().is_some_and(|e| e.starts_with(&format!("{}: ", NAME))), "{:?}", s.plugins.notice);
    assert_eq!(s.plugin_windows.get(slot).and_then(|w| w.naming.as_ref()).map(|e| e.text.as_str()), Some("Warm"));
}

#[test]
fn a_saved_preset_leaves_naming() {
    let (mut s, slot, _dir) = loaded("saved");
    let data = temp("saved-data");
    s.data_dir = Some(data.path().to_path_buf());
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    start_naming(&mut s, slot);
    naming(&mut s, slot).text = "Warm".into();

    save_as(&mut s, slot, |_, _| true);

    assert_eq!(s.plugins.notice, None);
    assert!(s.plugin_windows.get(slot).is_some_and(|w| w.naming.is_none()));
}

#[test]
fn window_keys_name_their_slot() {
    assert_eq!(slot_of("plugin-42"), Some(42));
    assert_eq!(slot_of("main"), None);
}

#[test]
fn app_shortcuts_work_while_the_plugin_window_has_focus() {
    let (mut s, slot, _dir) = loaded("keys");
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    toggle(&mut s, slot);
    let undo = KeyEvent { key: Key::Command('z'), mods: Mods { cmd: true, ctrl: true, ..Mods::default() } };
    let mut rt = rune::Runtime::new(s, view, (MIN_W, CHROME_H), rune::Env::new(true, 1.0));

    let mut handled = false;
    rt.update(|s, tx| handled = on_key(s, &undo, tx));

    assert!(handled);
    assert!(!bypassed(&rt.state, slot));
}

#[test]
fn keys_stay_with_the_preset_name_field_while_it_has_focus() {
    let (mut s, slot, _dir) = loaded("typing");
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    toggle(&mut s, slot);
    start_naming(&mut s, slot);
    naming(&mut s, slot).focused = true;
    let undo = KeyEvent { key: Key::Command('z'), mods: Mods { cmd: true, ctrl: true, ..Mods::default() } };
    let mut rt = rune::Runtime::new(s, view, (MIN_W, CHROME_H), rune::Env::new(true, 1.0));

    let mut handled = true;
    rt.update(|s, tx| handled = on_key(s, &undo, tx));

    assert!(!handled);
    assert!(bypassed(&rt.state, slot));
}

#[test]
fn a_hosted_editor_that_is_no_longer_open_counts_as_lost() {
    let (mut s, slot, _dir) = loaded("lost");
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    assert!(!lost(&mut s, slot), "nothing was hosted yet");

    if let Some(w) = s.plugin_windows.get_mut(slot) {
        w.attached = true;
        w.hosting = true;
    }

    assert!(!control(&mut s, slot).expect("live").editor_open());
    assert!(lost(&mut s, slot));
}

#[test]
fn reopening_from_the_rack_attaches_a_window_without_an_open_editor_again() {
    let (mut s, slot, _dir) = loaded("reopen");
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    if let Some(w) = s.plugin_windows.get_mut(slot) {
        w.attached = true;
    }

    plugins::open_window(&mut s, RackTarget::Master, slot, true);

    assert!(s.plugin_windows.get(slot).is_some_and(|w| !w.attached));
}

fn shown_name(s: &State, slot: u64) -> Option<String> {
    s.plugin_windows.get(slot).and_then(|w| w.preset.as_ref()).map(|(name, _)| name.clone())
}

#[test]
fn a_preset_name_stays_through_its_own_load_and_turns_custom_when_a_knob_moves() {
    let (mut s, slot, _dir) = loaded("custom");
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    let first = menu(&mut s, slot).and_then(|_| s.plugin_windows.get(slot).and_then(|w| w.factory.first().cloned())).expect("a program");
    pick(&mut s, slot, &format!("{FACTORY}0"));
    plugins::commit_edits(&mut s, PluginControl::take_edited);
    assert_eq!(shown_name(&s, slot), Some(first));

    control(&mut s, slot).expect("live").set_parameter(0, 0.9);
    assert!(plugins::commit_edits(&mut s, |_| true));

    assert_eq!(s.plugin_windows.get(slot).and_then(|w| w.preset.clone()), Some((crate::dialog::CUSTOM_PRESET.into(), None)));
}

fn shown_params(s: &State, slot: u64) -> Vec<(String, String)> {
    let params = s.plugin_windows.get(slot).and_then(|w| w.params.as_ref());
    params.map(|p| p.iter().map(|p| (p.name.clone(), p.text.clone())).collect()).unwrap_or_default()
}

fn attached(s: &mut State, slot: u64, hosting: bool) {
    if let Some(w) = s.plugin_windows.get_mut(slot) {
        (w.attached, w.hosting) = (true, hosting);
    }
}

fn with_params(name: &str) -> (State, u64, tempfile::TempDir) {
    let (mut s, slot, dir) = loaded(name);
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    attached(&mut s, slot, false);
    assert!(poll(&mut s), "the parameters are read once the window is attached");
    (s, slot, dir)
}

#[test]
fn the_window_lists_the_parameters_a_user_can_change() {
    let (mut s, slot, _dir) = with_params("params");

    assert_eq!(shown_params(&s, slot), vec![("Amount".to_string(), "0.25".to_string())]);
    assert!(!poll(&mut s));
}

#[test]
fn a_window_hosting_an_editor_reads_no_parameters() {
    let (mut s, slot, _dir) = loaded("params-editor");
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    attached(&mut s, slot, true);

    assert!(!poll(&mut s));
    assert_eq!(s.plugin_windows.get(slot).map(|w| w.params.is_none()), Some(true));
}

#[test]
fn the_parameters_are_read_once_the_plugin_is_live() {
    let (mut s, slot, _dir) = loaded("params-late");
    plugins::open_window(&mut s, RackTarget::Master, slot, true);
    attached(&mut s, slot, false);
    let player = s.player.take();

    assert!(!poll(&mut s));
    s.player = player;
    assert!(poll(&mut s));
    assert_eq!(shown_params(&s, slot).len(), 1);
}

#[test]
fn a_drag_on_a_parameter_is_one_undo_step_that_marks_the_sound_custom() {
    let (mut s, slot, _dir) = with_params("param-drag");
    shown(&mut s, slot, Some(("Warm".into(), None)));
    let before = s.multi.session().cloned();

    set(&mut s, slot, 0, 0.5, false);
    set(&mut s, slot, 0, 0.7, false);
    assert_eq!(shown_params(&s, slot)[0].1, "0.7");
    assert!(Arc::ptr_eq(s.multi.session().expect("a session"), before.as_ref().expect("a session")), "a move alone commits nothing");
    set(&mut s, slot, 0, 0.9, true);
    plugins::poll(&mut s);

    assert_eq!(s.plugin_windows.get(slot).and_then(|w| w.preset.clone()), Some((CUSTOM_PRESET.to_string(), None)));
    multi::undo(&mut s);
    assert!(poll(&mut s));
    assert_eq!(shown_params(&s, slot)[0].1, "0.25");
}

#[test]
fn a_stepped_parameter_lands_on_its_steps() {
    let (mut s, slot, _dir) = with_params("param-steps");
    if let Some(p) = s.plugin_windows.get_mut(slot).and_then(|w| w.params.as_mut()?.first_mut()) {
        p.steps = 4;
    }

    set(&mut s, slot, 0, 0.6, true);

    assert_eq!(s.plugin_windows.get(slot).and_then(|w| Some(w.params.as_ref()?[0].value)), Some(0.5));
}
