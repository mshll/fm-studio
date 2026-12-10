use super::*;
use crate::settings::Settings;

fn louder(db: f32) -> Values {
    let mut v = Values::of(Kind::Amplify);
    v.values[..2].fill(db);
    v
}

fn favorite(name: &str, steps: Vec<Values>) -> Favorite {
    Favorite { name: name.into(), chain: Chain { steps } }
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-favorites-{}-{name}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear old test dir");
    }
    dir
}

#[test]
fn a_new_favorite_takes_the_lowest_free_number() {
    assert_eq!(new_name(&[]), "Favorite 1");
    assert_eq!(new_name(&[favorite("Favorite 1", vec![]), favorite("Favorite 3", vec![])]), "Favorite 2");
}

#[test]
fn a_new_favorite_is_saved_in_memory_without_a_data_dir() {
    let mut s = State::new();
    open_new(&mut s, vec![louder(3.0)]);
    assert_eq!(s.sheets.open, Some(Open::Favorites));
    save(&mut s);
    assert_eq!(s.settings.favorites, vec![favorite("Favorite 1", vec![louder(3.0)])]);
    assert_eq!((s.sheets.open, s.error.as_deref()), (None, None));
}

#[test]
fn a_favorite_applied_with_no_file_does_nothing() {
    let mut s = State::new();
    s.settings.favorites = vec![favorite("Voice", vec![louder(3.0)])];

    apply(&mut s, 0);

    assert_eq!((s.doc.is_none(), s.fx.busy(), s.error.as_deref()), (true, false, None));
}

#[test]
fn saving_renames_and_replaces_the_chain_of_the_edited_favorite() {
    let mut s = State::new();
    s.settings.favorites = vec![favorite("Voice", vec![louder(3.0)]), favorite("Music", vec![louder(-3.0)])];
    open_edit(&mut s);
    select(&mut s, 1);
    s.sheets.favorite.name.replace_text("  Music bed ");
    s.sheets.favorite.steps.push(Values::of(Kind::Invert));
    save(&mut s);
    assert_eq!(s.settings.favorites[1], favorite("Music bed", vec![louder(-3.0), Values::of(Kind::Invert)]));
    assert_eq!(s.settings.favorites[0], favorite("Voice", vec![louder(3.0)]));
}

#[test]
fn a_taken_name_is_refused_and_the_sheet_stays_open() {
    let mut s = State::new();
    s.settings.favorites = vec![favorite("Voice", vec![louder(3.0)])];
    open_new(&mut s, vec![louder(1.0)]);
    s.sheets.favorite.name.replace_text("voice");
    save(&mut s);
    assert_eq!(s.settings.favorites.len(), 1);
    assert_eq!(s.sheets.favorite.error.as_deref(), Some("A favorite named voice already exists"));
    assert_eq!(s.sheets.open, Some(Open::Favorites));
}

#[test]
fn a_blank_name_or_an_empty_chain_cannot_be_saved() {
    let mut s = State::new();
    open_new(&mut s, Vec::new());
    save(&mut s);
    s.sheets.favorite.steps.push(louder(1.0));
    s.sheets.favorite.name.replace_text("   ");
    save(&mut s);
    assert!(s.settings.favorites.is_empty());
}

#[test]
fn a_delete_waits_for_save() {
    let mut s = State::new();
    s.settings.favorites = vec![favorite("Voice", vec![louder(3.0)]), favorite("Music", vec![louder(-3.0)])];
    open_edit(&mut s);
    delete(&mut s);
    assert_eq!(s.settings.favorites.len(), 2);
    assert_eq!((s.sheets.open, s.sheets.favorite.editing), (Some(Open::Favorites), Some(0)));
    assert_eq!(s.sheets.favorite.name.text, "Music");
    save(&mut s);
    assert_eq!(s.settings.favorites, vec![favorite("Music", vec![louder(-3.0)])]);
    assert_eq!(s.sheets.open, None);
}

#[test]
fn cancel_undoes_a_delete() {
    let mut s = State::new();
    s.settings.favorites = vec![favorite("Voice", vec![louder(3.0)])];
    open_edit(&mut s);
    delete(&mut s);
    open_new(&mut s, Vec::new());
    close(&mut s);
    assert_eq!(s.settings.favorites, vec![favorite("Voice", vec![louder(3.0)])]);
}

#[test]
fn deleting_the_last_favorite_can_still_be_saved() {
    let mut s = State::new();
    s.settings.favorites = vec![favorite("Voice", vec![louder(3.0)])];
    open_edit(&mut s);
    delete(&mut s);
    assert!(s.sheets.favorite.can_save());
    open_new(&mut s, Vec::new());
    save(&mut s);
    assert!(s.settings.favorites.is_empty());
    assert_eq!(s.sheets.open, None);
}

#[test]
fn favorites_are_stored_in_the_settings_file() {
    let dir = temp("store");
    let mut s = State::new();
    s.data_dir = Some(dir.clone());
    open_new(&mut s, vec![louder(2.0)]);
    save(&mut s);
    assert_eq!(Settings::load(&dir).favorites, vec![favorite("Favorite 1", vec![louder(2.0)])]);
    std::fs::remove_dir_all(&dir).expect("clean up");
}

#[test]
fn a_favorite_saved_from_the_batch_sheet_returns_to_it() {
    let mut s = State::new();
    sheet::open_batch(&mut s);
    s.sheets.batch.steps = vec![louder(4.0)];
    let steps = s.sheets.batch.steps.clone();
    open_new(&mut s, steps);
    save(&mut s);
    assert_eq!(s.sheets.open, Some(Open::Batch));
    assert_eq!(s.settings.favorites[0].chain.steps, vec![louder(4.0)]);
    open_new(&mut s, Vec::new());
    open_new(&mut s, Vec::new());
    close(&mut s);
    assert_eq!(s.sheets.open, Some(Open::Batch));
}

#[test]
fn picking_a_menu_entry_routes_to_its_action() {
    let mut s = State::new();
    pick(&mut s, "edit-favorites");
    assert_eq!((s.sheets.open, s.sheets.favorite.editing), (Some(Open::Favorites), None));
    sheet::close(&mut s);
    s.settings.favorites = vec![favorite("Voice", vec![louder(3.0)])];
    pick(&mut s, "edit-favorites");
    assert_eq!(s.sheets.favorite.editing, Some(0));
    pick(&mut s, "favorite-0");
    assert!(!s.fx.busy());
}
