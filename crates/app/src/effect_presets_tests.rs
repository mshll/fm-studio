use super::*;
use crate::app::State;
use crate::dialog::Dialog;

fn temp(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-effect-presets-{name}-")).tempdir().expect("temp dir")
}

fn with_dialog(kind: Kind, data: Option<&Path>) -> State {
    let mut s = State::new();
    s.data_dir = data.map(Path::to_path_buf);
    s.dialog = Some(Dialog::new(kind));
    s
}

fn name(s: &State) -> String {
    s.dialog.as_ref().map(Dialog::preset_name).unwrap_or_default()
}

fn set(s: &mut State, i: usize, value: f32) {
    if let Some(d) = &mut s.dialog {
        d.params[i].set(value);
    }
}

fn type_name(s: &mut State, text: &str) {
    start_naming(s);
    naming(s).replace_text(text);
}

#[test]
fn a_saved_preset_names_the_dialog_until_a_value_moves() {
    let data = temp("saved");
    let mut s = with_dialog(Kind::Limiter, Some(data.path()));
    assert_eq!(name(&s), "(Default)");
    set(&mut s, 0, -3.0);
    assert_eq!(name(&s), "(Custom)");

    type_name(&mut s, "Broadcast");
    save_as(&mut s, |_, _| panic!("nothing to replace"));

    assert_eq!(name(&s), "Broadcast");
    assert!(s.dialog.as_ref().is_some_and(|d| d.naming.is_none()));
    set(&mut s, 0, -2.0);
    assert_eq!(name(&s), "(Custom)");
}

#[test]
fn picking_a_preset_loads_its_values_and_default_puts_them_back() {
    let data = temp("pick");
    let mut values = Values::of(Kind::Limiter);
    values.values[0] = -6.0;
    let path = save(&folder(data.path(), Kind::Limiter), "Loud", &values).expect("saved");
    let mut s = with_dialog(Kind::Limiter, Some(data.path()));
    let menu = menu(&s);
    let id = format!("user:{}", path.display());
    assert_eq!(menu.find(&id).map(PopupItem::title), Some("Loud"));

    pick(&mut s, &id);
    assert_eq!(s.dialog.as_ref().map(|d| d.params[0].value), Some(-6.0));
    assert_eq!(name(&s), "Loud");

    pick(&mut s, "default");
    assert_eq!(name(&s), "(Default)");
    assert_eq!(s.dialog.as_ref().map(|d| d.values()), Some(Dialog::new(Kind::Limiter).values()));
}

#[test]
fn a_preset_of_another_effect_is_refused() {
    let data = temp("other");
    let path = save(data.path(), "Gain", &Values::of(Kind::Amplify)).expect("saved");
    let mut s = with_dialog(Kind::Limiter, Some(data.path()));

    pick(&mut s, &format!("user:{}", path.display()));

    assert_eq!(name(&s), "(Default)");
    assert!(s.error.as_deref().is_some_and(|e| e.contains("Amplify")), "{:?}", s.error);
}

#[test]
fn saving_over_a_preset_asks_first() {
    let data = temp("replace");
    let mut s = with_dialog(Kind::Limiter, Some(data.path()));
    type_name(&mut s, "Loud");
    save_as(&mut s, |_, _| true);
    set(&mut s, 0, -9.0);

    type_name(&mut s, "Loud");
    save_as(&mut s, |question, _| {
        assert_eq!(question, "Replace Loud?");
        false
    });

    assert_eq!(
        load(&folder(data.path(), Kind::Limiter).join("Loud.json"), Kind::Limiter).map(|v| v.values[0]).ok(),
        Some(Values::of(Kind::Limiter).values[0])
    );
    assert_eq!(s.dialog.as_ref().and_then(|d| d.naming.as_ref()).map(|e| e.text.as_str()), Some("Loud"), "the typed name stays");
}

#[test]
fn delete_removes_the_shown_preset_after_asking() {
    let data = temp("delete");
    let mut s = with_dialog(Kind::Limiter, Some(data.path()));
    type_name(&mut s, "Loud");
    save_as(&mut s, |_, _| true);
    let file = folder(data.path(), Kind::Limiter).join("Loud.json");

    delete(&mut s, |_, _| false);
    assert!(file.exists());
    delete(&mut s, |question, _| {
        assert_eq!(question, "Delete Loud?");
        true
    });

    assert!(!file.exists());
    assert_eq!(name(&s), "(Default)");
}

#[test]
fn delete_does_nothing_once_the_values_left_the_preset() {
    let data = temp("moved");
    let mut s = with_dialog(Kind::Limiter, Some(data.path()));
    type_name(&mut s, "Loud");
    save_as(&mut s, |_, _| true);
    set(&mut s, 0, -9.0);

    delete(&mut s, |_, _| panic!("no preset is shown"));

    assert!(folder(data.path(), Kind::Limiter).join("Loud.json").exists());
}

#[test]
fn without_a_data_folder_presets_cannot_be_saved() {
    let s = with_dialog(Kind::Limiter, None);
    assert!(!can_save(&s));
    assert_eq!(menu(&s).find("default").map(PopupItem::title), Some("(Default)"));
}

fn entries(menu: &PopupMenu) -> Vec<String> {
    menu.entries()
        .iter()
        .map(|e| match e {
            rune::PopupEntry::Item(item) => item.title().to_string(),
            _ => "-".to_string(),
        })
        .collect()
}

fn id_of(menu: &PopupMenu, title: &str) -> String {
    let found = menu.entries().iter().find_map(|e| match e {
        rune::PopupEntry::Item(item) if item.title() == title => Some(item.id().to_string()),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("no {title} in the menu"))
}

const AMPLIFY_FACTORY: [&str; 8] =
    ["+10dB Boost", "+1dB Boost", "+3dB Boost", "+6dB Boost", "-10dB Cut", "-1dB Cut", "-3dB Cut", "-6dB Cut"];

#[test]
fn the_menu_lists_default_then_factory_presets_then_user_presets() {
    let data = temp("order");
    save(&folder(data.path(), Kind::Amplify), "+3dB Boost", &Values::of(Kind::Amplify)).expect("saved");
    let s = with_dialog(Kind::Amplify, Some(data.path()));

    let menu = menu(&s);

    let want: Vec<&str> = ["(Default)"].into_iter().chain(AMPLIFY_FACTORY).chain(["-", "+3dB Boost"]).collect();
    assert_eq!(entries(&menu), want);
    let ids: Vec<&str> =
        menu.entries().iter().filter_map(|e| if let rune::PopupEntry::Item(i) = e { Some(i.id()) } else { None }).collect();
    assert!(ids.iter().enumerate().all(|(i, id)| !ids[..i].contains(id)), "{ids:?}");
}

#[test]
fn without_user_presets_the_factory_presets_end_the_menu() {
    let s = with_dialog(Kind::Amplify, None);
    let want: Vec<&str> = ["(Default)"].into_iter().chain(AMPLIFY_FACTORY).collect();
    assert_eq!(entries(&menu(&s)), want);
}

#[test]
fn an_effect_without_factory_presets_keeps_the_plain_menu() {
    let data = temp("plain");
    save(&folder(data.path(), Kind::Hum), "Studio", &Values::of(Kind::Hum)).expect("saved");
    let s = with_dialog(Kind::Hum, Some(data.path()));
    assert_eq!(entries(&menu(&s)), ["(Default)", "-", "Studio"]);
}

#[test]
fn a_factory_preset_loads_by_name_and_cannot_be_deleted_or_renamed() {
    let data = temp("factory");
    let mut s = with_dialog(Kind::Amplify, Some(data.path()));
    let id = id_of(&menu(&s), "+3dB Boost");

    pick(&mut s, &id);

    assert_eq!(s.dialog.as_ref().map(|d| d.params[0].value), Some(3.0));
    assert_eq!(name(&s), "+3dB Boost");
    assert!(s.dialog.as_ref().is_some_and(|d| d.user_preset().is_none()));
    delete(&mut s, |_, _| panic!("a factory preset is not deletable"));
    start_naming(&mut s);
    assert_eq!(naming(&mut s).text, "");
    stop_naming(&mut s);
    set(&mut s, 0, 2.0);
    assert_eq!(name(&s), "(Custom)");
}

#[test]
fn a_user_preset_keeps_delete_and_its_name_for_saving() {
    let data = temp("user");
    let path = save(&folder(data.path(), Kind::Amplify), "Mine", &Values::of(Kind::Amplify)).expect("saved");
    let mut s = with_dialog(Kind::Amplify, Some(data.path()));

    pick(&mut s, &format!("user:{}", path.display()));
    start_naming(&mut s);

    assert_eq!(s.dialog.as_ref().and_then(|d| d.user_preset()).map(|p| p.path.clone()), Some(path));
    assert_eq!(naming(&mut s).text, "Mine");
}

#[test]
fn the_dialog_rate_follows_what_the_effect_runs_on() {
    let mut s = with_dialog(Kind::Eq, None);
    assert_eq!(rate(&s), 48_000);
    let document = fm_studio_engine::Document::new(fm_studio_engine::Session::empty(32_000, 1));
    s.doc = Some(Doc { id: 1, name: "a.wav".into(), path: PathBuf::from("a.wav"), document, format: None, markers_unread: false });
    assert_eq!(rate(&s), 32_000);
    s.multi.set_session(fm_studio_engine::Session::empty(44_100, 2), None);
    if let Some(d) = &mut s.dialog {
        d.configure = Some(Configure::Slot { target: fm_studio_engine::RackTarget::Master, id: 1 });
    }
    assert_eq!(rate(&s), 44_100);
    if let Some(d) = &mut s.dialog {
        d.configure = Some(Configure::Add);
    }
    assert_eq!(rate(&s), 48_000);
}

#[test]
fn dynamics_processing_factory_presets_load_at_the_session_rate() {
    let mut s = with_dialog(Kind::DynamicsProcessing, None);
    s.multi.set_session(fm_studio_engine::Session::empty(44_100, 2), None);
    if let Some(d) = &mut s.dialog {
        d.configure = Some(Configure::Insert { target: fm_studio_engine::RackTarget::Master, index: 0 });
    }
    let first = fm_studio_engine::factory_presets(Kind::DynamicsProcessing, 44_100).remove(0);
    let id = id_of(&menu(&s), &first.name);

    pick(&mut s, &id);

    let loaded = |rate| {
        let mut d = Dialog::new(Kind::DynamicsProcessing);
        d.load(&fm_studio_engine::factory_presets(Kind::DynamicsProcessing, rate).remove(0).settings);
        d.values()
    };
    assert_eq!(name(&s), first.name);
    assert_eq!(s.dialog.as_ref().map(Dialog::values), Some(loaded(44_100)));
    assert_ne!(loaded(44_100), loaded(48_000));
}
