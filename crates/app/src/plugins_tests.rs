use super::*;
use crate::app::AudioMode;
use crate::multi::{Param, Toggle};
use crate::test_plugin::{self, CLASS_ID};
use fm_studio_engine::{PluginError, Slot};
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
fn a_bundle_that_fails_to_scan_is_named_and_picking_it_again_scans_it_again() {
    let root = temp("broken");
    std::fs::create_dir_all(root.join("Broken.vst3")).expect("bundle folder");
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let scanner: Scanner = Arc::new(move |_: &Path| {
        seen.fetch_add(1, Ordering::Relaxed);
        Err(CRASHED.to_string())
    });
    let mut s = shell(scanner, &temp("broken-data"));
    listed(&mut s, &root);

    pick_first(&mut s);

    assert_eq!(s.error.as_deref(), Some("Broken could not load: it crashed while loading"));
    assert_eq!(titles(&s), vec![("Broken (could not load)".to_string(), true)]);
    assert!(master(&s).is_empty());
    pick_first(&mut s);
    assert_eq!(count.load(Ordering::Relaxed), 2);
}

#[test]
fn a_plugin_picked_for_a_track_is_dropped_when_the_tracks_change_during_its_scan() {
    let root = temp("moved");
    test_plugin::install(&root);
    let mut s = shell(in_process(), &temp("moved-data"));
    listed(&mut s, &root);
    s.multi.add_track();
    s.multi.add_track();
    let id = menu(&s.plugins)[0].id().to_string();

    pick(&mut s, RackTarget::Track(1), &id);
    s.multi.undo();
    s.multi.add_track();
    join(&mut s);

    assert!(arrive(&mut s).is_none());
    let racks: Vec<usize> = s.multi.session().map(|x| x.tracks.iter().map(|t| t.rack.slots.len()).collect()).expect("a session");
    assert_eq!(racks, vec![0, 0]);
    assert_eq!(s.error.as_deref(), Some(format!("The tracks changed while {NAME} was loading, so it was not added.").as_str()));
}

#[test]
fn a_plugin_picked_for_the_master_lands_even_when_the_tracks_change_during_its_scan() {
    let root = temp("master-moved");
    test_plugin::install(&root);
    let mut s = shell(in_process(), &temp("master-moved-data"));
    listed(&mut s, &root);
    s.multi.add_track();
    let id = menu(&s.plugins)[0].id().to_string();

    pick(&mut s, RackTarget::Master, &id);
    s.multi.undo();
    join(&mut s);

    assert!(arrive(&mut s).is_none());
    assert_eq!((master(&s).len(), s.error.as_deref()), (1, None));
}

#[test]
fn a_bundle_with_several_effects_offers_no_choice_once_its_track_is_gone() {
    let root = temp("several");
    let bundle = test_plugin::install(&root);
    let one = scan_bundle(&bundle).expect("scanned").remove(0);
    let two = PluginInfo { class_id: "0".repeat(32), name: "Second".into(), ..one.clone() };
    let scanner: Scanner = Arc::new(move |_: &Path| Ok(vec![one.clone(), two.clone()]));
    let mut s = shell(scanner, &temp("several-data"));
    listed(&mut s, &root);
    s.multi.add_track();
    let id = menu(&s.plugins)[0].id().to_string();

    pick(&mut s, RackTarget::Track(0), &id);
    s.multi.undo();
    join(&mut s);

    assert!(arrive(&mut s).is_none());
    assert_eq!(s.error.as_deref(), Some(format!("The tracks changed while {STEM} was loading, so it was not added.").as_str()));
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
    let root = temp("edit-drag");
    test_plugin::install(&root);
    let mut s = shell(in_process(), &temp("edit-drag-data"));
    listed(&mut s, &root);
    pick_first(&mut s);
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
    let root = temp("edit-record");
    test_plugin::install(&root);
    let mut s = shell(in_process(), &temp("edit-record-data"));
    listed(&mut s, &root);
    pick_first(&mut s);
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
    let bundle = test_plugin::install(&root);
    let mut s = shell(in_process(), &temp("flush-clean-data"));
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
fn flushing_keeps_the_redo_steps() {
    let root = temp("flush-redo");
    test_plugin::install(&root);
    let mut s = shell(in_process(), &temp("flush-redo-data"));
    listed(&mut s, &root);
    pick_first(&mut s);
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
    let root = temp("flush-drag");
    test_plugin::install(&root);
    let mut s = shell(in_process(), &temp("flush-drag-data"));
    listed(&mut s, &root);
    pick_first(&mut s);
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
        Some("Crashy closed FM Studio while loading, so it is turned off. Click it in the rack to try again.")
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
    let blocked = PluginError::Load("it closed FM Studio the last time it loaded".into());
    assert_eq!(s.plugins.status(first, &bundle), Some(&failed(&blocked)));
    listed(&mut s, &root);

    pick_first(&mut s);

    assert!(s.plugins.blocked.is_empty());
    assert!(matches!(s.plugins.status(first, &bundle), Some(Status::Live { .. })));
    assert!(matches!(s.plugins.status(master(&s)[1].id, &bundle), Some(Status::Live { .. })));
    let mut cached = Plugins::new(in_process());
    cached.load(&data);
    assert!(cached.blocked.is_empty());
}

fn blocked_slot(name: &str) -> (State, PathBuf, PathBuf, u64) {
    let root = temp(name);
    let data = temp(&format!("{name}-data"));
    let bundle = test_plugin::install(&root);
    std::fs::write(data.join(MARKER), format!("{}\n", bundle.display())).expect("marker");
    let mut s = shell(in_process(), &data);
    let info = scan_bundle(&bundle).expect("scanned").remove(0);
    let mut session = Session::clone(s.multi.session().expect("a session"));
    let slot = session.insert_plugin(RackTarget::Master, 0, PluginSlot { info, state: PluginState::default(), latency: 0 });
    s.multi.set_session(session, None);
    multi::sync_player(&mut s);
    (s, data, bundle, slot.expect("inserted"))
}

#[test]
fn pressing_a_blocked_slot_unblocks_and_loads_it_in_place() {
    let (mut s, data, bundle, slot) = blocked_slot("retry-blocked");
    assert!(matches!(s.plugins.status(slot, &bundle), Some(Status::Failed(_))));

    multi::edit_effect(&mut s, RackTarget::Master, slot);

    assert!(matches!(s.plugins.status(slot, &bundle), Some(Status::Live { .. })));
    assert_eq!(master(&s).len(), 1);
    assert!(s.plugins.blocked.is_empty());
    let mut cached = Plugins::new(in_process());
    cached.load(&data);
    assert!(cached.blocked.is_empty());
}

#[test]
fn pressing_a_slot_whose_plugin_failed_tries_again_and_says_so_each_time() {
    let root = temp("retry-missing");
    let bundle = test_plugin::install(&temp("retry-source"));
    let info = PluginInfo { path: root.join(bundle.file_name().expect("a bundle name")), ..scan_bundle(&bundle).expect("scanned").remove(0) };
    let mut s = shell(in_process(), &temp("retry-missing-data"));
    let mut session = Session::clone(s.multi.session().expect("a session"));
    let slot = session.insert_plugin(RackTarget::Master, 0, PluginSlot { info: info.clone(), state: PluginState::default(), latency: 0 });
    let slot = slot.expect("inserted");
    s.multi.set_session(session, None);
    multi::sync_player(&mut s);
    let said = s.error.take();
    assert!(said.is_some());

    multi::edit_effect(&mut s, RackTarget::Master, slot);
    assert_eq!(s.error, said);
    test_plugin::install(&root);
    multi::edit_effect(&mut s, RackTarget::Master, slot);

    assert!(matches!(s.plugins.status(slot, &info.path), Some(Status::Live { .. })));
}

#[test]
fn scenes_scripts_and_the_storybook_count_as_isolated_runs() {
    let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();

    assert!(tooled(args(&["--scene", "mixing"])));
    assert!(tooled(args(&["--script", "a.json", "--native"])));
    assert!(tooled(args(&["--playground"])));
    assert!(!tooled(args(&["Show.fmsession"])));
}

fn found(bundle: &Path) -> Result<Vec<PluginInfo>, String> {
    scan_bundle(bundle).map_err(|e| e.to_string())
}

#[test]
fn the_scan_child_mode_prints_the_plugin_classes_after_a_marker() {
    let bundle = test_plugin::install(&temp("child"));

    let printed = report(&found(&bundle)).expect("printed");

    let classes = answer(printed.as_bytes()).expect("classes");
    assert_eq!(classes, scan_bundle(&bundle).expect("scanned"));
    assert_eq!(classes.iter().map(|c| (c.name.as_str(), c.class_id.as_str())).collect::<Vec<_>>(), vec![(NAME, CLASS_ID)]);
}

#[test]
fn the_scan_child_mode_reports_a_bundle_that_does_not_load() {
    let missing = temp("child-missing").join("Gone.vst3");

    let printed = report(&found(&missing)).expect("printed");

    assert_eq!(answer(printed.as_bytes()), Err(PluginError::Missing(missing.clone()).to_string()));
}

#[test]
fn the_answer_is_found_among_whatever_else_the_plugin_printed() {
    let bundle = test_plugin::install(&temp("child-noise"));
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
