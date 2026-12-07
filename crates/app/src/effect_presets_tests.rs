use super::*;
use crate::app::State;
use crate::dialog::Dialog;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-effect-presets-{}-{name}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear old test files");
    }
    std::fs::create_dir_all(&dir).expect("test folder");
    dir
}

fn with_dialog(kind: Kind, data: Option<PathBuf>) -> State {
    let mut s = State::new();
    s.data_dir = data;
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
    let mut s = with_dialog(Kind::Limiter, Some(temp("saved")));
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
    let path = save(&folder(&data, Kind::Limiter), "Loud", &values).expect("saved");
    let mut s = with_dialog(Kind::Limiter, Some(data));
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
    let path = save(&data, "Gain", &Values::of(Kind::Amplify)).expect("saved");
    let mut s = with_dialog(Kind::Limiter, Some(data));

    pick(&mut s, &format!("user:{}", path.display()));

    assert_eq!(name(&s), "(Default)");
    assert!(s.error.as_deref().is_some_and(|e| e.contains("Amplify")), "{:?}", s.error);
}

#[test]
fn saving_over_a_preset_asks_first() {
    let data = temp("replace");
    let mut s = with_dialog(Kind::Limiter, Some(data.clone()));
    type_name(&mut s, "Loud");
    save_as(&mut s, |_, _| true);
    set(&mut s, 0, -9.0);

    type_name(&mut s, "Loud");
    save_as(&mut s, |question, _| {
        assert_eq!(question, "Replace Loud?");
        false
    });

    assert_eq!(load(&folder(&data, Kind::Limiter).join("Loud.json"), Kind::Limiter).map(|v| v.values[0]).ok(), Some(Values::of(Kind::Limiter).values[0]));
    assert_eq!(s.dialog.as_ref().and_then(|d| d.naming.as_ref()).map(|e| e.text.as_str()), Some("Loud"), "the typed name stays");
}

#[test]
fn delete_removes_the_shown_preset_after_asking() {
    let data = temp("delete");
    let mut s = with_dialog(Kind::Limiter, Some(data.clone()));
    type_name(&mut s, "Loud");
    save_as(&mut s, |_, _| true);
    let file = folder(&data, Kind::Limiter).join("Loud.json");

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
    let mut s = with_dialog(Kind::Limiter, Some(data.clone()));
    type_name(&mut s, "Loud");
    save_as(&mut s, |_, _| true);
    set(&mut s, 0, -9.0);

    delete(&mut s, |_, _| panic!("no preset is shown"));

    assert!(folder(&data, Kind::Limiter).join("Loud.json").exists());
}

#[test]
fn without_a_data_folder_presets_cannot_be_saved() {
    let s = with_dialog(Kind::Limiter, None);
    assert!(!can_save(&s));
    assert_eq!(menu(&s).find("default").map(PopupItem::title), Some("(Default)"));
}
