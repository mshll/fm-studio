use super::*;
use crate::app::AudioMode;
use crate::test_plugin::{self, CLASS_ID};
use fm_studio_engine::Slot;
use std::sync::atomic::{AtomicUsize, Ordering};

const NAME: &str = "FM Studio Test Filter";
const STEM: &str = "FMStudioTestFilter";

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-plugins-{}-{name}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear old test files");
    }
    std::fs::create_dir_all(&dir).expect("test folder");
    dir
}

fn in_process() -> Scanner {
    Arc::new(|b: &Path| scan_bundle(b).map_err(|e| e.to_string()))
}

fn counting(count: Arc<AtomicUsize>) -> Scanner {
    Arc::new(move |b: &Path| {
        count.fetch_add(1, Ordering::Relaxed);
        scan_bundle(b).map_err(|e| e.to_string())
    })
}

fn shell(scanner: Scanner, data: &Path) -> State {
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    s.plugins = Plugins::new(scanner);
    s.plugins.load(data);
    multi::new_session(&mut s);
    s
}

fn join(s: &mut State) {
    for job in s.plugins.jobs.drain(..) {
        job.join().expect("the job finishes");
    }
}

fn listed(s: &mut State, root: &Path) {
    start_listing(s, vec![root.to_path_buf()]);
    join(s);
    assert!(arrive(s).is_none());
}

fn titles(s: &State) -> Vec<(String, bool)> {
    menu(&s.plugins).iter().map(|i| (i.title().to_string(), i.is_enabled())).collect()
}

fn pick_first(s: &mut State) {
    let id = menu(&s.plugins).first().map(|i| i.id().to_string()).expect("a plugin is listed");
    pick(s, RackTarget::Master, &id);
    join(s);
    assert!(arrive(s).is_none());
}

fn master(s: &State) -> Vec<Slot> {
    s.multi.session().map_or_else(Vec::new, |x| x.master_rack.slots.clone())
}

fn plugin(s: &State, i: usize) -> PluginSlot {
    master(s).get(i).and_then(|x| x.plugin.as_deref().cloned()).expect("a plugin slot")
}

fn amount(value: f64) -> PluginState {
    PluginState { component: value.to_le_bytes().to_vec(), controller: Vec::new() }
}

fn control(s: &mut State, slot: u64) -> &mut PluginControl {
    s.player.as_mut().and_then(|p| p.plugin(slot)).expect("the plugin is live")
}

#[test]
fn listing_an_injected_root_names_unscanned_bundles_by_file_stem() {
    let root = temp("listing");
    let bundle = test_plugin::install(&root.join("Vendor"));
    let mut s = shell(in_process(), &temp("listing-data"));

    listed(&mut s, &root);

    assert_eq!(s.plugins.bundles, vec![(bundle.clone(), modified(&bundle))]);
    assert_eq!(titles(&s), vec![(STEM.to_string(), true)]);
    assert_eq!(master(&s).len(), 0);
}

#[test]
fn picking_an_unscanned_plugin_scans_inserts_and_loads_it_in_one_undo_step() {
    let root = temp("pick");
    let data = temp("pick-data");
    let bundle = test_plugin::install(&root);
    let mut s = shell(in_process(), &data);
    listed(&mut s, &root);

    pick_first(&mut s);

    let slot = master(&s)[0].id;
    let p = plugin(&s, 0);
    assert_eq!((p.info.name.as_str(), p.info.class_id.as_str(), p.latency), (NAME, CLASS_ID, 0));
    assert_eq!(p.state, amount(0.25));
    let editor = control(&mut s, slot).has_editor();
    assert_eq!(s.plugins.status(slot, &bundle), Some(&Status::Live { editor }));
    assert_eq!(titles(&s), vec![(NAME.to_string(), true)]);
    s.multi.undo();
    assert!(master(&s).is_empty());
    assert!(!s.multi.can_undo());
    let mut cached = Plugins::new(in_process());
    cached.load(&data);
    assert_eq!(cached.entry(&bundle).map(|e| e.plugins.iter().map(|p| p.name.clone()).collect()), Some(vec![NAME.to_string()]));
}

#[test]
fn a_cached_bundle_inserts_without_a_scan_until_its_files_change() {
    let root = temp("cache");
    let data = temp("cache-data");
    let bundle = test_plugin::install(&root);
    let classes = scan_bundle(&bundle).expect("scanned");
    let count = Arc::new(AtomicUsize::new(0));
    let mut s = shell(counting(count.clone()), &data);
    s.plugins.entries = vec![Entry { path: bundle.clone(), modified: modified(&bundle), plugins: classes.clone(), failed: None }];
    s.plugins.save();
    s.plugins = Plugins::new(counting(count.clone()));
    s.plugins.load(&data);
    listed(&mut s, &root);

    pick_first(&mut s);
    assert_eq!((master(&s).len(), count.load(Ordering::Relaxed)), (1, 0));

    s.plugins.entries[0].modified += 1;
    pick_first(&mut s);
    assert_eq!((master(&s).len(), count.load(Ordering::Relaxed)), (2, 1));
    assert_eq!(s.plugins.entry(&bundle).map(|e| e.modified), Some(modified(&bundle)));
}

#[test]
fn a_bundle_that_fails_to_scan_is_named_in_the_error_and_disabled_in_the_menu() {
    let root = temp("broken");
    std::fs::create_dir_all(root.join("Broken.vst3")).expect("bundle folder");
    let scanner: Scanner = Arc::new(|_: &Path| Err(CRASHED.to_string()));
    let mut s = shell(scanner, &temp("broken-data"));
    listed(&mut s, &root);

    pick_first(&mut s);

    assert_eq!(s.error.as_deref(), Some("Broken could not load: it crashed while loading"));
    assert_eq!(titles(&s), vec![("Broken (could not load)".to_string(), false)]);
    assert!(master(&s).is_empty());
}

#[test]
fn an_edit_reported_by_the_plugin_commits_its_state_as_one_undo_step() {
    let root = temp("edit");
    test_plugin::install(&root);
    let mut s = shell(in_process(), &temp("edit-data"));
    listed(&mut s, &root);
    pick_first(&mut s);
    let slot = master(&s)[0].id;

    control(&mut s, slot).set_state(&amount(0.75)).expect("state set");
    assert!(commit_live(&mut s, |_| true));
    assert!(!commit_live(&mut s, |_| true));

    assert_eq!(plugin(&s, 0).state, amount(0.75));
    s.multi.undo();
    multi::sync_player(&mut s);
    assert_eq!(plugin(&s, 0).state, amount(0.25));
    assert_eq!(control(&mut s, slot).state(), Ok(amount(0.25)));
}

#[test]
fn pressing_a_plugin_slot_opens_its_window_or_says_why_it_could_not() {
    let root = temp("window");
    test_plugin::install(&root);
    let mut s = shell(in_process(), &temp("window-data"));
    listed(&mut s, &root);
    pick_first(&mut s);
    let slot = master(&s)[0].id;
    assert_eq!(s.error, None);

    multi::edit_effect(&mut s, RackTarget::Master, slot);

    let expected = control(&mut s, slot)
        .has_editor()
        .then(|| format!("{NAME}: the plugin window could not be opened (the plugin has no window)"));
    assert_eq!(s.error, expected);
}

#[test]
fn a_leftover_load_marker_blocks_that_plugin_and_tells_the_user_once() {
    let data = temp("marker");
    let bundle = data.join("Crashy.vst3");
    std::fs::write(data.join(MARKER), format!("{}\n", bundle.display())).expect("marker");

    let mut p = Plugins::new(in_process());
    p.load(&data);

    assert_eq!(p.blocked, vec![bundle.clone()]);
    assert_eq!(
        p.notice.as_deref(),
        Some("Crashy closed FM Studio while loading, so it is turned off. Add it again from Plugins to turn it back on.")
    );
    assert!(!data.join(MARKER).exists());
    let mut again = Plugins::new(in_process());
    again.load(&data);
    assert_eq!((again.blocked, again.notice), (vec![bundle], None));
}

#[test]
fn picking_a_blocked_plugin_again_unblocks_it_everywhere() {
    let root = temp("unblock");
    let data = temp("unblock-data");
    let bundle = test_plugin::install(&root);
    std::fs::write(data.join(MARKER), format!("{}\n", bundle.display())).expect("marker");
    let mut s = shell(in_process(), &data);
    let info = scan_bundle(&bundle).expect("scanned").remove(0);
    let mut session = Session::clone(s.multi.session().expect("a session"));
    let first = session.insert_plugin(RackTarget::Master, 0, PluginSlot { info, state: PluginState::default(), latency: 0 });
    let first = first.expect("inserted");
    s.multi.set_session(session, None);
    multi::sync_player(&mut s);
    assert_eq!(s.plugins.status(first, &bundle), Some(&Status::Failed("Could not load: it closed FM Studio the last time it loaded".into())));
    listed(&mut s, &root);

    pick_first(&mut s);

    assert!(s.plugins.blocked.is_empty());
    assert!(matches!(s.plugins.status(first, &bundle), Some(Status::Live { .. })));
    assert!(matches!(s.plugins.status(master(&s)[1].id, &bundle), Some(Status::Live { .. })));
    let mut cached = Plugins::new(in_process());
    cached.load(&data);
    assert!(cached.blocked.is_empty());
}

#[test]
fn the_scan_child_mode_prints_the_plugin_classes_as_json() {
    let bundle = test_plugin::install(&temp("child"));

    let json = scan_report(&bundle).expect("scanned");

    let classes: Vec<PluginInfo> = serde_json::from_str(&json).expect("json");
    assert_eq!(classes, scan_bundle(&bundle).expect("scanned"));
    assert_eq!(classes.iter().map(|c| (c.name.as_str(), c.class_id.as_str())).collect::<Vec<_>>(), vec![(NAME, CLASS_ID)]);
}

#[test]
fn the_scan_child_mode_reports_a_bundle_that_does_not_load() {
    let missing = temp("child-missing").join("Gone.vst3");

    assert_eq!(scan_report(&missing), Err(fm_studio_engine::PluginError::Missing(missing.clone()).to_string()));
}
