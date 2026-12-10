use super::*;
use crate::app::AudioMode;
use crate::multi::{Param, Toggle};
use crate::test_plugin::{self, CLASS_ID};
use fm_studio_engine::Slot;
use std::sync::atomic::AtomicUsize;

const NAME: &str = "FM Studio Test Filter";
const REPORT_LATENCY: u32 = 99;
const CRASH_ID: &str = "464D53747564696F5465737443726173";

fn temp(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-plugins-{name}-")).tempdir().expect("temp dir")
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

fn scanned(s: &mut State, root: &Path, again: bool) {
    start_scan(s, vec![root.to_path_buf()], again);
    join(s);
    arrive(s);
}

fn titles(s: &State) -> Vec<(String, bool)> {
    menu(&s.plugins).iter().map(|i| (i.title().to_string(), i.is_enabled())).collect()
}

fn pick_first(s: &mut State) {
    let id = menu(&s.plugins).first().map(|i| i.id().to_string()).expect("a plugin is listed");
    pick(s, RackTarget::Master, &id);
}

fn ready(name: &str) -> (State, [tempfile::TempDir; 2]) {
    let root = temp(name);
    test_plugin::install(root.path());
    let data = temp(&format!("{name}-data"));
    let mut s = shell(in_process(), data.path());
    scanned(&mut s, root.path(), false);
    pick_first(&mut s);
    (s, [root, data])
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

fn info(path: &str, name: &str, class_id: &str) -> PluginInfo {
    PluginInfo { path: PathBuf::from(path), class_id: class_id.into(), name: name.into(), vendor: String::new(), version: "1.0".into() }
}

fn entry(path: &str, plugins: Vec<PluginInfo>, failed: Option<&str>) -> Entry {
    Entry { path: PathBuf::from(path), modified: 1, plugins, failed: failed.map(str::to_string) }
}

#[test]
fn a_scan_lists_each_effect_and_picking_one_inserts_and_loads_it_in_one_undo_step() {
    let root = temp("pick");
    let data = temp("pick-data");
    let bundle = test_plugin::install(root.path());
    let mut s = shell(in_process(), data.path());

    scanned(&mut s, root.path(), false);
    assert_eq!(titles(&s), vec![(NAME.to_string(), true)]);
    pick_first(&mut s);

    let slot = master(&s)[0].id;
    let p = plugin(&s, 0);
    assert_eq!((p.info.name.as_str(), p.info.class_id.as_str(), p.latency), (NAME, CLASS_ID, 0));
    assert_eq!(p.state, amount(0.25));
    assert!(matches!(s.plugins.status(slot, &bundle), Some(Status::Live)));
    s.multi.undo();
    assert!(master(&s).is_empty());
    assert!(!s.multi.can_undo());
    let mut cached = Plugins::new(in_process());
    cached.load(data.path());
    assert_eq!(cached.entry(&bundle).map(|e| e.plugins.iter().map(|p| p.name.clone()).collect()), Some(vec![NAME.to_string()]));
}

#[test]
fn while_a_scan_runs_the_menu_ends_with_a_disabled_scanning_item() {
    let root = temp("scanning");
    test_plugin::install(root.path());
    let data = temp("scanning-data");
    let mut s = shell(in_process(), data.path());

    start_scan(&mut s, vec![root.path().to_path_buf()], false);
    assert_eq!(titles(&s), vec![(SCANNING.to_string(), false)]);
    join(&mut s);
    arrive(&mut s);

    assert_eq!(titles(&s), vec![(NAME.to_string(), true)]);
    assert!(!s.plugins.scanning());
}

#[test]
fn the_menu_lists_scanned_classes_by_name_and_names_the_format_only_on_a_clash() {
    let mut p = Plugins::new(in_process());
    p.remember(entry("C:/VST3/TAL-Chorus-LX.vst3", vec![info("C:/VST3/TAL-Chorus-LX.vst3", "TAL-Chorus-LX", "A")], None));
    p.remember(entry("C:/VSTPlugins/TAL-Chorus-LX.dll", vec![info("C:/VSTPlugins/TAL-Chorus-LX.dll", "TAL-Chorus-LX", "B")], None));
    let samples = vec![info("C:/VST3/Samples.vst3", "mda Delay", "C"), info("C:/VST3/Samples.vst3", "AGain", "D")];
    p.remember(entry("C:/VST3/Samples.vst3", samples, None));
    p.remember(entry("C:/VST3/Broken.vst3", vec![info("C:/VST3/Broken.vst3", "Broken", "E")], Some(CRASHED)));

    let items: Vec<String> = menu(&p).iter().map(|i| i.title().to_string()).collect();

    assert_eq!(items, vec!["AGain", "mda Delay", "TAL-Chorus-LX (VST2)", "TAL-Chorus-LX (VST3)"]);
}

#[test]
fn picking_a_menu_item_inserts_that_class() {
    let root = temp("several");
    let bundle = test_plugin::install(root.path());
    let one = scan_bundle(&bundle).expect("scanned").remove(0);
    let two = PluginInfo { class_id: "0".repeat(32), name: "A Second".into(), ..one.clone() };
    let classes = vec![one.clone(), two];
    let scanner: Scanner = Arc::new(move |_: &Path| Ok(classes.clone()));
    let data = temp("several-data");
    let mut s = shell(scanner, data.path());
    scanned(&mut s, root.path(), false);
    let id = menu(&s.plugins).iter().find(|i| i.title() == NAME).map(|i| i.id().to_string()).expect("listed");

    pick(&mut s, RackTarget::Master, &id);

    assert_eq!(plugin(&s, 0).info, one);
}

#[test]
fn a_fresh_cache_entry_is_reused_without_a_precheck() {
    let cached = entry("C:/VST3/A.vst3", vec![info("C:/VST3/A.vst3", "A", "1")], None);

    let decision = decide(Some(&cached), 1, false, || panic!("no precheck for a fresh entry"));

    assert_eq!(decision, Decision::Reuse(cached));
}

#[test]
fn a_changed_or_rescanned_bundle_follows_its_precheck() {
    let cached = entry("C:/VST3/A.vst3", vec![info("C:/VST3/A.vst3", "A", "1")], None);
    let unusable = PluginError::Unsupported("it is a 32-bit plugin".into());

    assert_eq!(decide(Some(&cached), 2, false, || Precheck::Scan), Decision::Scan);
    assert_eq!(decide(Some(&cached), 1, true, || Precheck::Scan), Decision::Scan);
    assert_eq!(decide(None, 1, false, || Precheck::Skip), Decision::Hide);
    assert_eq!(decide(None, 1, false, || Precheck::Unusable(unusable)), Decision::Failed("it is a 32-bit plugin".into()));
}

#[test]
fn a_cached_bundle_is_not_scanned_again_until_its_files_change_or_the_user_scans_again() {
    let root = temp("cache");
    let data = temp("cache-data");
    let bundle = test_plugin::install(root.path());
    let classes = scan_bundle(&bundle).expect("scanned");
    let count = Arc::new(AtomicUsize::new(0));
    let mut s = shell(counting(count.clone()), data.path());
    s.plugins.remember(Entry { path: bundle.clone(), modified: modified(&bundle), plugins: classes, failed: None });

    scanned(&mut s, root.path(), false);
    assert_eq!((titles(&s).len(), count.load(Ordering::Relaxed)), (1, 0));

    scanned(&mut s, root.path(), true);
    assert_eq!(count.load(Ordering::Relaxed), 1);

    s.plugins.entries[0].modified += 1;
    scanned(&mut s, root.path(), false);
    assert_eq!(count.load(Ordering::Relaxed), 2);
    assert_eq!(s.plugins.entry(&bundle).map(|e| e.modified), Some(modified(&bundle)));
}

fn cache_with_failure(data: &Path, bundle: &Path, version: Option<u32>) {
    let mut stored = serde_json::json!({
        "bundles": [{ "path": bundle, "modified": modified(bundle), "plugins": [], "failed": CRASHED }],
        "blocked": ["C:/VST3/Crashy.vst3"],
    });
    if let Some(version) = version {
        stored["version"] = version.into();
    }
    std::fs::write(data.join(CACHE), serde_json::to_vec(&stored).expect("json")).expect("cache");
}

#[test]
fn failures_cached_by_an_older_release_are_scanned_again_once() {
    let root = temp("old-cache");
    let data = temp("old-cache-data");
    let bundle = test_plugin::install(root.path());
    cache_with_failure(data.path(), &bundle, None);
    let count = Arc::new(AtomicUsize::new(0));
    let mut s = shell(counting(count.clone()), data.path());

    scanned(&mut s, root.path(), false);

    assert_eq!(count.load(Ordering::Relaxed), 1);
    assert!(s.plugins.failures().is_empty());
    assert_eq!(titles(&s), vec![(NAME.to_string(), true)]);
    assert_eq!(s.plugins.blocked, vec![PathBuf::from("C:/VST3/Crashy.vst3")]);
}

#[test]
fn failures_cached_by_this_release_are_not_retried_at_launch() {
    let root = temp("new-cache");
    let data = temp("new-cache-data");
    let bundle = test_plugin::install(root.path());
    cache_with_failure(data.path(), &bundle, Some(CACHE_VERSION));
    let count = Arc::new(AtomicUsize::new(0));
    let mut s = shell(counting(count.clone()), data.path());

    scanned(&mut s, root.path(), false);

    assert_eq!(count.load(Ordering::Relaxed), 0);
    assert_eq!(s.plugins.failures(), vec![(stem(&bundle), CRASHED.to_string())]);
}

#[test]
fn a_bundle_that_fails_to_scan_is_left_out_of_the_menu_and_listed_with_its_reason() {
    let root = temp("broken");
    test_plugin::install_as(root.path(), "Broken");
    let scanner: Scanner = Arc::new(|_: &Path| Err(CRASHED.to_string()));
    let data = temp("broken-data");
    let mut s = shell(scanner, data.path());

    scanned(&mut s, root.path(), false);

    assert!(titles(&s).is_empty());
    assert_eq!(s.plugins.failures(), vec![("Broken".to_string(), CRASHED.to_string())]);
}

#[test]
fn a_bundle_without_effects_is_listed_as_unusable() {
    let root = temp("instrument");
    test_plugin::install_as(root.path(), "Synth");
    let data = temp("instrument-data");
    let mut s = shell(Arc::new(|_: &Path| Ok(Vec::new())), data.path());

    scanned(&mut s, root.path(), false);

    assert_eq!(s.plugins.failures(), vec![("Synth".to_string(), NO_EFFECTS.to_string())]);
}

#[test]
fn a_scan_stopped_by_quitting_records_nothing() {
    let root = temp("stopped");
    test_plugin::install_as(root.path(), "Slow");
    let data = temp("stopped-data");
    let mut s = shell(Arc::new(|_: &Path| Err(STOPPED.to_string())), data.path());

    scanned(&mut s, root.path(), false);

    assert!(s.plugins.entries.is_empty());
    assert!(!s.plugins.scanning());
}

#[test]
fn a_newer_scan_replaces_the_results_of_an_older_one() {
    let full = temp("older");
    test_plugin::install(full.path());
    let empty = temp("newer");
    let data = temp("older-data");
    let mut s = shell(in_process(), data.path());

    start_scan(&mut s, vec![full.path().to_path_buf()], false);
    start_scan(&mut s, vec![empty.path().to_path_buf()], false);
    join(&mut s);
    arrive(&mut s);

    assert!(titles(&s).is_empty());
    assert!(!s.plugins.scanning());
}

#[test]
fn a_batch_of_scan_results_is_written_once() {
    let data = temp("batch-data");
    let mut s = shell(in_process(), data.path());
    let run = s.plugins.run.load(Ordering::Relaxed);
    let bundles = ["C:/VST3/A.vst3", "C:/VST3/B.vst3", "C:/VST3/C.vst3"];
    let mut arrivals = vec![Arrival::Listed { run, known: Vec::new() }];
    arrivals.extend(bundles.iter().map(|b| Arrival::Scanned { run, entry: entry(b, vec![info(b, b, "1")], None) }));

    assert!(s.plugins.absorb(arrivals));

    assert!(!data.path().join(CACHE).exists());
    s.plugins.save();
    let mut cached = Plugins::new(in_process());
    cached.load(data.path());
    assert_eq!(cached.entries.len(), 3);
}

#[test]
fn results_of_an_older_scan_change_nothing() {
    let data = temp("stale-batch-data");
    let mut s = shell(in_process(), data.path());
    let run = s.plugins.run.load(Ordering::Relaxed) + 1;
    let path = "C:/VST3/A.vst3";

    let changed = s.plugins.absorb(vec![Arrival::Scanned { run, entry: entry(path, Vec::new(), None) }, Arrival::Done { run }]);

    assert!(!changed);
    assert!(s.plugins.entries.is_empty());
}

#[test]
fn a_scan_may_take_a_minute() {
    assert_eq!(SCAN_TIMEOUT, Duration::from_secs(60));
    assert!(TIMED_OUT.ends_with("within 60 seconds"));
}

#[test]
fn an_effect_without_a_window_says_nothing() {
    let (mut s, _dirs) = ready("no-editor");
    let info = plugin(&s, 0).info;

    opened(&mut s, &info, PluginError::NoEditor, true);

    assert_eq!(s.error, None);
}

#[test]
fn a_window_that_fails_to_open_is_reported_when_asked() {
    let (mut s, _dirs) = ready("editor-error");
    let info = plugin(&s, 0).info;

    opened(&mut s, &info, PluginError::Editor("the plugin window could not be opened".into()), true);

    assert_eq!(s.error, Some(format!("{NAME}: the plugin window could not be opened")));
}

#[test]
fn an_edit_reported_by_the_plugin_commits_its_state_as_one_undo_step() {
    let (mut s, _dirs) = ready("edit");
    let slot = master(&s)[0].id;

    control(&mut s, slot).set_state(&amount(0.75)).expect("state set");
    assert!(commit_edits(&mut s, |_| true));
    assert!(!commit_edits(&mut s, |_| true));

    assert_eq!(plugin(&s, 0).state, amount(0.75));
    s.multi.undo();
    multi::sync_player(&mut s);
    assert_eq!(plugin(&s, 0).state, amount(0.25));
    assert_eq!(control(&mut s, slot).state(), Ok(amount(0.25)));
}

#[test]
fn a_reported_edit_waits_for_a_mixer_drag_to_end() {
    let (mut s, _dirs) = ready("edit-drag");
    let slot = master(&s)[0].id;
    control(&mut s, slot).set_state(&amount(0.75)).expect("state set");

    s.multi.press_param(Param::Master);
    s.multi.drag_param(10.0);
    assert!(!commit_edits(&mut s, |_| true));
    s.multi.release_param(true);

    assert!(commit_edits(&mut s, |_| true));
    assert_eq!(plugin(&s, 0).state, amount(0.75));
}

#[test]
fn a_reported_edit_waits_for_a_recording_to_end() {
    let (mut s, _dirs) = ready("edit-record");
    let slot = master(&s)[0].id;
    s.multi.add_track();
    s.multi.toggle(0, Toggle::Arm);
    control(&mut s, slot).set_state(&amount(0.75)).expect("state set");
    s.record();
    assert!(s.rec.is_recording(), "{:?}", s.error);

    assert!(!commit_edits(&mut s, |_| true));
    s.finish_record();
    control(&mut s, slot).set_state(&amount(0.75)).expect("state set");

    assert!(commit_edits(&mut s, |_| true));
    assert_eq!(plugin(&s, 0).state, amount(0.75));
}

#[test]
fn flushing_a_clean_session_keeps_it_clean_and_adds_no_undo_step() {
    let root = temp("flush-clean");
    let bundle = test_plugin::install(root.path());
    let data = temp("flush-clean-data");
    let mut s = shell(in_process(), data.path());
    let info = scan_bundle(&bundle).expect("scanned").remove(0);
    let mut session = Session::clone(s.multi.session().expect("a session"));
    let slot = session.insert_plugin(RackTarget::Master, 0, PluginSlot { info, state: amount(0.25), latency: 0 }).expect("inserted");
    s.multi.set_session(session, None);
    multi::sync_player(&mut s);
    assert!(!s.multi.is_dirty());
    control(&mut s, slot).set_state(&amount(0.75)).expect("state set");

    flush(&mut s);

    assert_eq!(plugin(&s, 0).state, amount(0.75));
    assert!(!s.multi.is_dirty());
    assert!(!s.multi.can_undo());
}

#[test]
fn a_latency_change_the_plugin_reports_reaches_the_slot_without_an_undo_step() {
    let root = temp("latency");
    let data = temp("latency-data");
    let bundle = test_plugin::install(root.path());
    let mut s = shell(in_process(), data.path());
    let info = scan_bundle(&bundle).expect("scanned").remove(0);
    let mut session = Session::clone(s.multi.session().expect("a session"));
    session.insert_plugin(RackTarget::Master, 0, PluginSlot { info, state: amount(0.25), latency: 0 }).expect("inserted");
    s.multi.set_session(session, None);
    multi::sync_player(&mut s);
    poll(&mut s);

    let slot = master(&s)[0].id;
    control(&mut s, slot).set_parameter(REPORT_LATENCY, 0.064);
    poll(&mut s);

    assert_eq!((plugin(&s, 0).latency, plugin(&s, 0).state), (64, amount(0.25)));
    assert!(s.multi.shown().is_some_and(|x| Arc::ptr_eq(x, s.multi.session().expect("a session"))));
    assert!(!s.multi.is_dirty());
    assert!(!s.multi.can_undo());
}

#[test]
fn flushing_keeps_the_redo_steps() {
    let (mut s, _dirs) = ready("flush-redo");
    let slot = master(&s)[0].id;
    s.multi.add_track();
    s.multi.undo();
    control(&mut s, slot).set_state(&amount(0.75)).expect("state set");

    flush(&mut s);

    assert_eq!(plugin(&s, 0).state, amount(0.75));
    assert!(s.multi.can_redo());
}

#[test]
fn flushing_during_a_mixer_drag_leaves_the_drag_and_the_session_alone() {
    let (mut s, _dirs) = ready("flush-drag");
    let slot = master(&s)[0].id;
    control(&mut s, slot).set_state(&amount(0.75)).expect("state set");
    s.multi.press_param(Param::Master);
    s.multi.drag_param(10.0);
    let shown = s.multi.shown().cloned().expect("a preview");

    flush(&mut s);

    assert!(s.multi.shown().is_some_and(|x| Arc::ptr_eq(x, &shown)));
    assert_eq!(plugin(&s, 0).state, amount(0.25));
    s.multi.release_param(false);
    assert!(s.multi.session().is_some_and(|x| x.master != 1.0));
}

#[test]
fn a_latency_change_during_a_mixer_drag_waits_for_the_drag_to_end() {
    let (mut s, _dirs) = ready("latency-drag");
    let slot = master(&s)[0].id;
    s.multi.press_param(Param::Master);
    s.multi.drag_param(10.0);
    let shown = s.multi.shown().cloned().expect("a preview");
    control(&mut s, slot).set_parameter(REPORT_LATENCY, 0.064);

    poll(&mut s);

    assert!(s.multi.shown().is_some_and(|x| Arc::ptr_eq(x, &shown)));
    assert_eq!(plugin(&s, 0).latency, 0);
    s.multi.release_param(false);
    poll(&mut s);
    assert_eq!(plugin(&s, 0).latency, 64);
    assert!(s.multi.session().is_some_and(|x| x.master != 1.0));
}

#[test]
fn pressing_a_plugin_slot_opens_its_window() {
    let (mut s, _dirs) = ready("window");
    let slot = master(&s)[0].id;

    multi::edit_effect(&mut s, RackTarget::Master, slot);

    assert_eq!(s.plugin_windows.slots(), vec![slot]);
    assert_eq!(s.error, None);
}

#[test]
fn a_leftover_load_marker_blocks_that_plugin_and_tells_the_user_once() {
    for file in ["Crashy.vst3", "Crashy.dll"] {
        let data = temp(&format!("marker-{file}"));
        let bundle = data.path().join(file);
        std::fs::write(
            data.path().join(MARKER),
            format!(
                "{}
",
                bundle.display()
            ),
        )
        .expect("marker");

        let mut p = Plugins::new(in_process());
        p.load(data.path());

        assert_eq!(p.blocked, vec![bundle.clone()]);
        assert_eq!(
            p.notice.as_deref(),
            Some("Crashy closed FM Studio while loading, so it is turned off. Click it in the rack to try again.")
        );
        assert!(!data.path().join(MARKER).exists());
        let mut again = Plugins::new(in_process());
        again.load(data.path());
        assert_eq!((again.blocked, again.notice), (vec![bundle], None));
    }
}

#[test]
fn a_plugin_named_by_a_crash_while_it_ran_is_blocked_and_the_user_told() {
    let data = temp("running-marker");
    let bundle = data.path().join("Crashy.vst3");
    std::fs::write(data.path().join(RUNNING_MARKER), format!("{}\n", bundle.display())).expect("marker");

    let mut p = Plugins::new(in_process());
    p.load(data.path());

    assert_eq!(p.blocked, vec![bundle]);
    assert_eq!(p.notice.as_deref(), Some("Crashy closed FM Studio while it ran, so it is turned off. Click it in the rack to try again."));
    assert!(!data.path().join(RUNNING_MARKER).exists());
}

#[test]
fn picking_a_blocked_plugin_again_unblocks_it_everywhere() {
    let root = temp("unblock");
    let data = temp("unblock-data");
    let bundle = test_plugin::install(root.path());
    std::fs::write(data.path().join(MARKER), format!("{}\n", bundle.display())).expect("marker");
    let mut s = shell(in_process(), data.path());
    let info = scan_bundle(&bundle).expect("scanned").remove(0);
    let mut session = Session::clone(s.multi.session().expect("a session"));
    let first = session.insert_plugin(RackTarget::Master, 0, PluginSlot { info, state: PluginState::default(), latency: 0 });
    let first = first.expect("inserted");
    s.multi.set_session(session, None);
    multi::sync_player(&mut s);
    let blocked = PluginError::Load("it closed FM Studio the last time it ran".into());
    assert_eq!(s.plugins.status(first, &bundle), Some(&failed(&blocked)));
    scanned(&mut s, root.path(), false);

    pick_first(&mut s);

    assert!(s.plugins.blocked.is_empty());
    assert!(matches!(s.plugins.status(first, &bundle), Some(Status::Live)));
    assert!(matches!(s.plugins.status(master(&s)[1].id, &bundle), Some(Status::Live)));
    let mut cached = Plugins::new(in_process());
    cached.load(data.path());
    assert!(cached.blocked.is_empty());
}

fn blocked_slot(name: &str) -> (State, tempfile::TempDir, tempfile::TempDir, PathBuf, u64) {
    let root = temp(name);
    let data = temp(&format!("{name}-data"));
    let bundle = test_plugin::install(root.path());
    std::fs::write(data.path().join(MARKER), format!("{}\n", bundle.display())).expect("marker");
    let mut s = shell(in_process(), data.path());
    let info = scan_bundle(&bundle).expect("scanned").remove(0);
    let mut session = Session::clone(s.multi.session().expect("a session"));
    let slot = session.insert_plugin(RackTarget::Master, 0, PluginSlot { info, state: PluginState::default(), latency: 0 });
    s.multi.set_session(session, None);
    multi::sync_player(&mut s);
    (s, data, root, bundle, slot.expect("inserted"))
}

#[test]
fn pressing_a_blocked_slot_unblocks_and_loads_it_in_place() {
    let (mut s, data, _root, bundle, slot) = blocked_slot("retry-blocked");
    assert!(matches!(s.plugins.status(slot, &bundle), Some(Status::Failed(_))));

    multi::edit_effect(&mut s, RackTarget::Master, slot);

    assert!(matches!(s.plugins.status(slot, &bundle), Some(Status::Live)));
    assert_eq!(master(&s).len(), 1);
    assert!(s.plugins.blocked.is_empty());
    let mut cached = Plugins::new(in_process());
    cached.load(data.path());
    assert!(cached.blocked.is_empty());
}

#[test]
fn pressing_a_slot_whose_plugin_failed_tries_again_and_says_so_each_time() {
    let root = temp("retry-missing");
    let source = temp("retry-source");
    let bundle = test_plugin::install(source.path());
    let info = PluginInfo {
        path: root.path().join(bundle.file_name().expect("a bundle name")),
        ..scan_bundle(&bundle).expect("scanned").remove(0)
    };
    let data = temp("retry-missing-data");
    let mut s = shell(in_process(), data.path());
    let mut session = Session::clone(s.multi.session().expect("a session"));
    let slot = session.insert_plugin(RackTarget::Master, 0, PluginSlot { info: info.clone(), state: PluginState::default(), latency: 0 });
    let slot = slot.expect("inserted");
    s.multi.set_session(session, None);
    multi::sync_player(&mut s);
    let said = s.error.take();
    assert!(said.is_some());

    multi::edit_effect(&mut s, RackTarget::Master, slot);
    assert_eq!(s.error, said);
    test_plugin::install(root.path());
    multi::edit_effect(&mut s, RackTarget::Master, slot);

    assert!(matches!(s.plugins.status(slot, &info.path), Some(Status::Live)));
}

#[test]
fn scenes_scripts_and_the_storybook_count_as_isolated_runs() {
    let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();

    assert!(tooled(args(&["--scene", "mixing"])));
    assert!(tooled(args(&["--script", "a.json", "--native"])));
    assert!(tooled(args(&["--playground"])));
    assert!(!tooled(args(&["Show.fmsession"])));
}

#[test]
fn a_tooling_run_scans_plugins_only_with_its_own_data_folder() {
    assert!(isolates(true, None));
    assert!(isolates(true, Some(OsString::new())));
    assert!(!isolates(true, Some(OsString::from("C:/tooling-data"))));
    assert!(!isolates(false, None));
}

fn found(bundle: &Path) -> Result<Vec<PluginInfo>, String> {
    scan_bundle(bundle).map_err(|e| e.to_string())
}

#[test]
fn the_scan_child_mode_prints_the_plugin_classes_after_a_marker() {
    let source = temp("child");
    let bundle = test_plugin::install(source.path());

    let printed = report(&found(&bundle)).expect("printed");

    let classes = answer(printed.as_bytes()).expect("classes");
    assert_eq!(classes, scan_bundle(&bundle).expect("scanned"));
    assert_eq!(classes.iter().map(|c| (c.name.as_str(), c.class_id.as_str())).collect::<Vec<_>>(), vec![(NAME, CLASS_ID)]);
}

#[test]
fn the_scan_child_mode_reports_a_bundle_that_does_not_load() {
    let dir = temp("child-missing");
    let missing = dir.path().join("Gone.vst3");

    let printed = report(&found(&missing)).expect("printed");

    assert_eq!(answer(printed.as_bytes()), Err(PluginError::Missing(missing.clone()).to_string()));
}

#[test]
fn the_answer_is_found_among_whatever_else_the_plugin_printed() {
    let source = temp("child-noise");
    let bundle = test_plugin::install(source.path());
    let mut printed = b"loading \xff\xfe license check\n[ok]".to_vec();
    printed.extend(report(&found(&bundle)).expect("printed").bytes());
    printed.extend(b"goodbye {\"Ok\":[]}\n");

    assert_eq!(answer(printed.as_slice()), found(&bundle));
}

#[test]
fn a_scan_without_an_answer_crashed_and_a_garbled_answer_is_unreadable() {
    assert_eq!(answer(&b"[]\n"[..]), Err(CRASHED.to_string()));
    assert_eq!(answer(format!("{ANSWER}\n[1, 2\n").as_bytes()), Err(UNREADABLE.to_string()));
}

fn shell_command(script: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("cmd");
        command.raw_arg("/C").raw_arg(script);
        command
    }
    #[cfg(not(windows))]
    {
        let mut command = Command::new("sh");
        command.arg("-c").arg(script);
        command
    }
}

fn piped(mut command: Command) -> Command {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    command
}

fn children() -> Mutex<Children> {
    Mutex::new(Children { stopped: false, running: Vec::new() })
}

#[cfg(windows)]
const ANSWER_THEN_HELPER: &str = "echo noise& echo fm-studio-scan-answer& echo {\"Ok\":[]}& start /B ping -n 60 127.0.0.1";
#[cfg(not(windows))]
const ANSWER_THEN_HELPER: &str = "echo noise; echo fm-studio-scan-answer; echo '{\"Ok\":[]}'; sleep 60 &";
#[cfg(windows)]
const SILENT: &str = "ping -n 60 127.0.0.1 >NUL";
#[cfg(not(windows))]
const SILENT: &str = "sleep 60";

#[test]
fn a_scan_that_answered_counts_even_while_a_helper_keeps_its_output_open() {
    let children = children();

    let heard = watch(&mut piped(shell_command(ANSWER_THEN_HELPER)), Duration::from_secs(30), &children);

    assert_eq!(heard, Ok(Vec::new()));
    assert!(lock(&children).running.is_empty());
}

#[test]
fn a_scan_that_does_not_answer_in_time_is_stopped() {
    let children = children();

    let heard = watch(&mut piped(shell_command(SILENT)), Duration::from_millis(200), &children);

    assert_eq!(heard, Err(TIMED_OUT.to_string()));
    assert!(lock(&children).running.is_empty());
}

#[test]
fn quitting_stops_running_scans_and_refuses_new_ones() {
    let children = children();
    let running = Arc::new(Mutex::new(piped(shell_command(SILENT)).spawn().expect("spawned")));
    lock(&children).running.push(running.clone());

    stop(&children);

    assert!(!lock(&running).wait().expect("waited").success());
    assert_eq!(watch(&mut piped(shell_command(SILENT)), Duration::from_secs(30), &children), Err(STOPPED.to_string()));
}

#[test]
fn a_scan_stopped_while_it_runs_is_reported_as_stopped_not_as_a_crash() {
    let children = children();
    let child = spawn(&mut piped(shell_command(SILENT)), &children).expect("spawned");

    stop(&children);
    resume(&children);

    assert_eq!(hear(&child, Duration::from_secs(30), &children), Err(STOPPED.to_string()));
    assert_eq!(watch(&mut piped(shell_command(ANSWER_THEN_HELPER)), Duration::from_secs(30), &children), Ok(Vec::new()));
}

#[test]
fn a_newer_scan_stops_the_children_of_the_older_one_and_keeps_scanning() {
    let children = children();
    let older = spawn(&mut piped(shell_command(SILENT)), &children).expect("spawned");

    supersede(&children);

    assert_eq!(hear(&older, Duration::from_secs(30), &children), Err(STOPPED.to_string()));
    assert_eq!(watch(&mut piped(shell_command(ANSWER_THEN_HELPER)), Duration::from_secs(30), &children), Ok(Vec::new()));
}

const CRASH_MARKER: &str = "FM_STUDIO_TEST_CRASH_MARKER";
const CRASH_BUNDLE: &str = "FM_STUDIO_TEST_CRASH_BUNDLE";

#[test]
fn crash_child() {
    use fm_studio_engine::{ProcessMode, RackEffect};
    let (Some(marker), Some(bundle)) = (std::env::var_os(CRASH_MARKER), std::env::var_os(CRASH_BUNDLE)) else { return };
    let marker = PathBuf::from(marker);
    fm_studio_native::install_crash_handler(marker.with_extension("report"));
    fm_studio_native::set_crash_culprit(marker, fm_studio_engine::running_plugin);
    let loaded = fm_studio_engine::Plugin::load(Path::new(&bundle), CRASH_ID, ProcessMode::Offline, 48_000, 2, 64);
    let (mut fx, _control) = loaded.expect("the crashing plugin loads").split();
    let mut block = fm_studio_engine::Planar::new(2, 64);
    fx.process(&mut block);
}

#[cfg(unix)]
#[test]
fn a_plugin_that_crashes_while_it_runs_is_named_for_the_next_launch() {
    let root = temp("crash-running");
    let bundle = test_plugin::install(root.path());
    let marker = root.path().join(RUNNING_MARKER);
    let exe = std::env::current_exe().expect("test binary");

    let output = std::process::Command::new(exe)
        .args(["plugins::tests::crash_child", "--exact", "--nocapture", "--test-threads=1"])
        .env(CRASH_MARKER, &marker)
        .env(CRASH_BUNDLE, &bundle)
        .output()
        .expect("child runs");

    assert!(!output.status.success(), "the child should crash: {output:?}");
    assert_eq!(std::fs::read_to_string(&marker).expect("marker written"), format!("{}\n", bundle.display()));
    let mut p = Plugins::new(in_process());
    p.load(root.path());
    assert_eq!(p.blocked, vec![bundle]);
}
