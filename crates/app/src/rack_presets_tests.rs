use super::*;
use crate::app::{AudioMode, Mode};
use crate::dialog::{Kind, Values};
use fm_studio_engine::{AudioData, Clip, Peaks, PluginInfo, PluginSlot, PluginState, Renderer, Session, Track};
use std::sync::Arc;

const RATE: u32 = 48_000;
const FRAMES: usize = 12_000;
const VOICE: RackTarget = RackTarget::Track(0);
const MUSIC: RackTarget = RackTarget::Track(1);

fn temp(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-rack-presets-{name}-")).tempdir().expect("temp dir")
}

fn tone(step: f32) -> Vec<f32> {
    (0..FRAMES).map(|i| 0.7 * (i as f32 * step).sin()).collect()
}

fn tuned(kind: Kind, values: &[(usize, f32)]) -> Values {
    let mut v = Values::of(kind);
    for &(i, x) in values {
        v.values[i] = x;
    }
    v
}

fn studio(name: &str) -> (State, tempfile::TempDir) {
    let peaks = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, vec![tone(0.023), tone(0.041)]))));
    let mut session = Session::empty(RATE, 2);
    for name in ["Voice", "Music"] {
        let mut track = Track::new(name);
        track.clips.push(Clip::whole(peaks.clone(), 0));
        session.tracks.push(track);
    }
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    let dir = temp(name);
    s.data_dir = Some(dir.path().to_path_buf());
    s.multi.set_session(session, None);
    s.set_mode(Mode::Multitrack);
    (s, dir)
}

fn five_effects(s: &mut State) {
    let chain = [
        tuned(Kind::Amplify, &[(0, 8.0)]),
        Values::of(Kind::Eq),
        tuned(Kind::Compressor, &[(0, -28.0)]),
        Values::of(Kind::Invert),
        tuned(Kind::Limiter, &[(0, -9.0)]),
    ];
    for (i, values) in chain.into_iter().enumerate() {
        s.multi.place_effect(VOICE, i, values, None, i == 1, None);
    }
}

fn rack(s: &State, target: RackTarget) -> Vec<(Values, bool)> {
    let slots = s.multi.session().and_then(|x| x.rack(target)).map(|r| r.slots.clone()).unwrap_or_default();
    slots.into_iter().map(|x| (x.settings, x.bypass)).collect()
}

fn save_rack(s: &mut State, target: RackTarget, name: &str, confirm: impl FnOnce(String, &str) -> bool) {
    s.multi.rack = Some(target);
    pick(s, target, SAVE, |_, _| panic!("nothing to confirm"));
    naming(s).replace_text(name);
    save_as(s, confirm);
}

fn apply_id(s: &State, name: &str) -> String {
    let path = s.data_dir.as_deref().map(|d| presets::path(&folder(d), name, EXTENSION)).unwrap_or_default();
    format!("{APPLY}{}", path.display())
}

fn solo(s: &State, track: usize) -> Vec<f32> {
    let mut session = s.multi.session().map(|x| Session::clone(x)).expect("session");
    for (i, t) in session.tracks.iter_mut().enumerate() {
        t.mute = i != track;
    }
    let mut out = vec![0.0; FRAMES * 2];
    Renderer::new(&session, 0, 2).expect("renders").render(&mut out);
    out
}

fn missing_plugin() -> PluginSlot {
    let info = PluginInfo {
        path: PathBuf::from("C:/Nowhere/Gone Verb.vst3"),
        class_id: "0123456789ABCDEF0123456789ABCDEF".into(),
        name: "Gone Verb".into(),
        vendor: "Nobody".into(),
        version: "1.0".into(),
    };
    PluginSlot { info, state: PluginState { component: vec![1, 2, 3], controller: vec![4, 5] }, latency: 0 }
}

#[test]
fn a_saved_rack_applied_to_another_track_renders_sample_for_sample_like_the_source() {
    let (mut s, _dir) = studio("render");
    five_effects(&mut s);
    s.multi.insert_effect(MUSIC, 0, tuned(Kind::Amplify, &[(0, -12.0)]), None);

    save_rack(&mut s, VOICE, "Voice Over", |_, _| panic!("nothing to replace"));
    assert!(s.multi.rack_naming.is_none());
    let id = apply_id(&s, "Voice Over");
    pick(&mut s, MUSIC, &id, |_, _| panic!("nothing to confirm"));

    assert_eq!(rack(&s, MUSIC), rack(&s, VOICE));
    assert_eq!(rack(&s, MUSIC).len(), 5);
    let (voice, music) = (solo(&s, 0), solo(&s, 1));
    assert!(voice.iter().any(|v| v.abs() > 0.01));
    assert_eq!(voice, music);
}

#[test]
fn applying_a_preset_replaces_the_rack_in_one_undo_step() {
    let (mut s, _dir) = studio("undo");
    five_effects(&mut s);
    save_rack(&mut s, VOICE, "Five", |_, _| true);
    s.multi.insert_effect(RackTarget::Master, 0, Values::of(Kind::Invert), None);
    let before = rack(&s, RackTarget::Master);

    let id = apply_id(&s, "Five");
    pick(&mut s, RackTarget::Master, &id, |_, _| true);
    assert_eq!(rack(&s, RackTarget::Master), rack(&s, VOICE));

    s.multi.undo();
    assert_eq!(rack(&s, RackTarget::Master), before);
    s.multi.redo();
    assert_eq!(rack(&s, RackTarget::Master), rack(&s, VOICE));
}

#[test]
fn a_plugin_that_is_not_installed_comes_back_as_its_missing_plugin_slot() {
    let (mut s, _dir) = studio("missing");
    let plugged = s.multi.with_plugin(VOICE, missing_plugin()).map(|(session, _)| session).expect("plugin slot");
    s.multi.commit(plugged);
    save_rack(&mut s, VOICE, "Plugged", |_, _| true);

    let id = apply_id(&s, "Plugged");
    pick(&mut s, MUSIC, &id, |_, _| true);

    let slots = s.multi.session().and_then(|x| x.rack(MUSIC)).map(|r| r.slots.clone()).unwrap_or_default();
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].plugin.as_deref(), Some(&missing_plugin()));
    let path = missing_plugin().info.path;
    let missing = plugins::failed(&fm_studio_engine::PluginError::Missing(path.clone()));
    assert_eq!(s.plugins.status(slots[0].id, &path), Some(&missing));
}

#[test]
fn the_preset_file_round_trips_and_lists_by_name() {
    let (mut s, _dir) = studio("file");
    five_effects(&mut s);
    save_rack(&mut s, VOICE, "zeta", |_, _| true);
    save_rack(&mut s, VOICE, "Alpha", |_, _| true);
    let folder = s.data_dir.as_deref().map(folder).expect("data dir");

    let names: Vec<String> = list(&folder).into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["Alpha", "zeta"]);
    let back = load(&presets::path(&folder, "Alpha", EXTENSION)).expect("loads");
    assert_eq!(back.slots.iter().map(|x| (x.settings.clone(), x.bypass)).collect::<Vec<_>>(), rack(&s, VOICE));
}

#[test]
fn names_follow_the_effect_preset_rules() {
    let (mut s, _dir) = studio("names");
    five_effects(&mut s);
    save_rack(&mut s, VOICE, "a/b", |_, _| true);
    save_rack(&mut s, VOICE, "CON", |_, _| true);
    let folder = s.data_dir.as_deref().map(folder).expect("data dir");

    let names: Vec<String> = list(&folder).into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["_CON", "a_b"]);
}

#[test]
fn an_existing_name_is_replaced_only_after_confirming() {
    let (mut s, _dir) = studio("replace");
    five_effects(&mut s);
    save_rack(&mut s, VOICE, "Voice", |_, _| true);
    s.multi.insert_effect(VOICE, 0, Values::of(Kind::Invert), None);
    let path = s.data_dir.as_deref().map(|d| presets::path(&folder(d), "Voice", EXTENSION)).expect("data dir");

    let mut asked = String::new();
    save_rack(&mut s, VOICE, "Voice", |q, _| {
        asked = q;
        false
    });
    assert_eq!(asked, "Replace Voice?");
    assert_eq!(load(&path).expect("loads").slots.len(), 5);
    assert!(s.multi.rack_naming.is_some());

    save_rack(&mut s, VOICE, "Voice", |_, _| true);
    assert_eq!(load(&path).expect("loads").slots.len(), 6);
}

#[test]
fn delete_removes_the_file_after_confirming() {
    let (mut s, _dir) = studio("delete");
    save_rack(&mut s, VOICE, "Empty", |_, _| true);
    let path = s.data_dir.as_deref().map(|d| presets::path(&folder(d), "Empty", EXTENSION)).expect("data dir");
    let id = format!("{DELETE}{}", path.display());

    pick(&mut s, VOICE, &id, |_, _| false);
    assert!(path.exists());
    pick(&mut s, VOICE, &id, |q, action| q == "Delete Empty?" && action == "Delete");
    assert!(!path.exists());
}

#[test]
fn the_menu_offers_presets_to_apply_save_and_delete() {
    let (mut s, _dir) = studio("menu");
    let empty = format!("{:?}", menu(&s));
    assert!(empty.contains("Save Rack as Preset…") && !empty.contains("Delete Preset"));

    save_rack(&mut s, VOICE, "Voice Over", |_, _| true);
    let text = format!("{:?}", menu(&s));
    assert!(text.contains(&apply_id(&s, "Voice Over").replace('\\', "\\\\")));
    assert!(text.contains("Delete Preset"));

    s.data_dir = None;
    pick(&mut s, VOICE, SAVE, |_, _| true);
    assert!(s.multi.rack_naming.is_none());
}

#[test]
fn a_damaged_preset_reports_its_name_and_changes_nothing() {
    let (mut s, _dir) = studio("damaged");
    five_effects(&mut s);
    let folder = s.data_dir.as_deref().map(folder).expect("data dir");
    std::fs::create_dir_all(&folder).expect("folder");
    let path = presets::path(&folder, "Broken", EXTENSION);
    std::fs::write(&path, b"{").expect("written");
    let before = rack(&s, VOICE);

    apply(&mut s, VOICE, &path);

    assert_eq!(rack(&s, VOICE), before);
    assert!(s.error.as_deref().is_some_and(|e| e.starts_with("Broken: ")));
}

#[test]
fn switching_racks_drops_an_unsaved_name_and_typing_holds_the_delete_key() {
    let (mut s, _dir) = studio("switch");
    s.multi.rack = Some(VOICE);
    start_naming(&mut s);
    assert!(crate::keys::typing(&s));

    multi::toggle_rack(&mut s, MUSIC);

    assert!(s.multi.rack_naming.is_none());
    assert!(!crate::keys::typing(&s));
}

fn titles(menu: &PopupMenu) -> Vec<String> {
    menu.entries()
        .iter()
        .map(|e| match e {
            rune::PopupEntry::Item(item) => item.title().to_string(),
            _ => "-".to_string(),
        })
        .collect()
}

fn factory_id(s: &State, name: &str) -> String {
    let item = menu(s).entries().iter().find_map(|e| match e {
        rune::PopupEntry::Item(item) if item.title() == name => Some(item.id().to_string()),
        _ => None,
    });
    item.unwrap_or_else(|| panic!("{name} in the menu"))
}

#[test]
fn audition_rack_presets_come_first_then_the_users() {
    let (mut s, _dir) = studio("factory-menu");
    save_rack(&mut s, VOICE, "Voice Over", |_, _| true);

    let titles = titles(&menu(&s));

    let factory = ["(Default)", "Compressor-EQ (flat)", "EQ-Compressor (flat)", "Radio Announcer Voice", "Smashed Dynamics"];
    assert_eq!(titles[..6], [&factory[..], &["-"]].concat());
    assert_eq!(titles[6], "Voice Over");
}

#[test]
fn an_audition_rack_preset_replaces_the_rack_in_one_undo_step() {
    let (mut s, _dir) = studio("factory-apply");
    five_effects(&mut s);

    let radio = factory_id(&s, "Radio Announcer Voice");
    pick(&mut s, VOICE, &radio, |_, _| panic!("nothing to confirm"));

    let kinds: Vec<Kind> = rack(&s, VOICE).into_iter().map(|(v, _)| v.kind).collect();
    assert_eq!(kinds, [Kind::Multiband, Kind::Eq, Kind::Limiter]);
    s.multi.undo();
    assert_eq!(rack(&s, VOICE).len(), 5);
}

#[test]
fn the_rack_shows_its_preset_name_until_it_changes() {
    let (mut s, _dir) = studio("header");
    assert_eq!(current(&s, VOICE), "(Default)");
    five_effects(&mut s);
    assert_eq!(current(&s, VOICE), "(Custom)");

    let radio = factory_id(&s, "Radio Announcer Voice");
    pick(&mut s, VOICE, &radio, |_, _| panic!("nothing to confirm"));
    assert_eq!(current(&s, VOICE), "Radio Announcer Voice");
    assert_eq!(current(&s, MUSIC), "(Default)");

    let id = s.multi.session().and_then(|x| x.rack(VOICE)).map(|r| r.slots[0].id).expect("slot");
    s.multi.toggle_bypass(VOICE, id);
    assert_eq!(current(&s, VOICE), "(Custom)");
    s.multi.undo();
    assert_eq!(current(&s, VOICE), "Radio Announcer Voice");
}

#[test]
fn a_saved_or_applied_user_rack_shows_its_name() {
    let (mut s, _dir) = studio("header-user");
    five_effects(&mut s);
    save_rack(&mut s, VOICE, "Voice Over", |_, _| true);
    assert_eq!(current(&s, VOICE), "Voice Over");

    let voice_over = apply_id(&s, "Voice Over");
    pick(&mut s, MUSIC, &voice_over, |_, _| panic!("nothing to confirm"));
    assert_eq!(current(&s, MUSIC), "Voice Over");
}

#[test]
fn undoing_back_to_an_earlier_applied_preset_shows_its_name_again() {
    let (mut s, _dir) = studio("header-undo");
    let radio = factory_id(&s, "Radio Announcer Voice");
    let flat = factory_id(&s, "Compressor-EQ (flat)");
    pick(&mut s, VOICE, &radio, |_, _| panic!("nothing to confirm"));
    pick(&mut s, VOICE, &flat, |_, _| panic!("nothing to confirm"));
    assert_eq!(current(&s, VOICE), "Compressor-EQ (flat)");

    s.multi.undo();

    assert_eq!(current(&s, VOICE), "Radio Announcer Voice");
}

#[test]
fn a_deleted_or_replaced_user_preset_no_longer_names_other_racks() {
    let (mut s, _dir) = studio("header-stale");
    five_effects(&mut s);
    save_rack(&mut s, VOICE, "Voice Over", |_, _| true);
    let voice_over = apply_id(&s, "Voice Over");
    pick(&mut s, MUSIC, &voice_over, |_, _| panic!("nothing to confirm"));
    let radio = factory_id(&s, "Radio Announcer Voice");
    pick(&mut s, VOICE, &radio, |_, _| panic!("nothing to confirm"));

    save_rack(&mut s, VOICE, "Voice Over", |_, _| true);
    assert_eq!(current(&s, VOICE), "Voice Over");
    assert_eq!(current(&s, MUSIC), "(Custom)");

    let path = s.data_dir.as_deref().map(|d| presets::path(&folder(d), "Voice Over", EXTENSION)).expect("data");
    delete(&mut s, &path, |_, _| true);
    assert_eq!(current(&s, VOICE), "Radio Announcer Voice");
}

fn output_db(s: &State, target: RackTarget) -> f32 {
    s.multi.session().and_then(|x| x.rack(target)).map(|r| r.output_db).expect("rack")
}

#[test]
fn smashed_dynamics_sets_the_rack_output_and_the_next_preset_puts_it_back() {
    let (mut s, _dir) = studio("factory-output");

    let smashed = factory_id(&s, "Smashed Dynamics");
    pick(&mut s, VOICE, &smashed, |_, _| panic!("nothing to confirm"));
    assert!((output_db(&s, VOICE) + 3.0).abs() < 1e-4, "{}", output_db(&s, VOICE));
    assert_eq!(current(&s, VOICE), "Smashed Dynamics");

    let radio = factory_id(&s, "Radio Announcer Voice");
    pick(&mut s, VOICE, &radio, |_, _| panic!("nothing to confirm"));
    assert_eq!(output_db(&s, VOICE), 0.0);
    s.multi.undo();
    assert!((output_db(&s, VOICE) + 3.0).abs() < 1e-4);
}

#[test]
fn a_changed_rack_output_makes_the_preset_custom_and_saves_with_the_rack() {
    let (mut s, _dir) = studio("output-custom");
    let smashed = factory_id(&s, "Smashed Dynamics");
    pick(&mut s, VOICE, &smashed, |_, _| panic!("nothing to confirm"));

    s.multi.set_param(crate::multi::Param::RackOutput(VOICE), -6.0);
    assert_eq!((output_db(&s, VOICE), current(&s, VOICE)), (-6.0, "(Custom)".to_string()));
    save_rack(&mut s, VOICE, "Quieter", |_, _| true);
    let quieter = apply_id(&s, "Quieter");
    pick(&mut s, MUSIC, &quieter, |_, _| panic!("nothing to confirm"));

    assert_eq!(output_db(&s, MUSIC), -6.0);
    s.multi.undo();
    s.multi.undo();
    assert!((output_db(&s, VOICE) + 3.0).abs() < 1e-4);
}
