use super::test_plugin::{CLASS_ID, install, install_as};
use super::*;
use crate::{Planar, RackEffect};
use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::time::Instant;

thread_local! {
    pub(crate) static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: AllocLayout) -> *mut u8 {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: AllocLayout) {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: AllocLayout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const RATE: u32 = 48_000;
const MAX_BLOCK: usize = 256;
const LIFECYCLE: &str = "464D53747564696F546573744C696665";
const FIXED_STEREO: &str = "464D53747564696F5465737446697832";
const MONO_ONLY: &str = "464D53747564696F546573744D6F6E6F";
const MONO_TO_STEREO: &str = "464D53747564696F546573744D325374";
const NO_INPUT: &str = "464D53747564696F546573744E6F496E";
const TIMED: &str = "464D53747564696F5465737443747874";
const DOUBLE: &str = "464D53747564696F5465737444626C36";
const SIDECHAIN: &str = "464D53747564696F5465737453696465";
const SETTLING: &str = "464D53747564696F546573745374746C";
#[cfg(target_os = "windows")]
const WINDOWED: &str = "464D53747564696F5465737457696E64";

struct Probe(libloading::Library);

impl Probe {
    fn open(bundle: &Path) -> Probe {
        Probe(unsafe { libloading::Library::new(module::binary(bundle).expect("the test plugin has a binary")) }.expect("the test plugin opens"))
    }

    fn overlaps(&self) -> u32 {
        let read = unsafe { self.0.get::<unsafe extern "system" fn() -> u32>(b"FMStudioTestOverlaps") };
        unsafe { read.expect("the test plugin reports overlaps")() }
    }

    fn events(&self) -> Vec<u8> {
        let read = unsafe { self.0.get::<unsafe extern "system" fn(*mut u8, usize) -> usize>(b"FMStudioTestEvents") };
        let mut events = [0u8; 256];
        let n = unsafe { read.expect("the test plugin reports events")(events.as_mut_ptr(), events.len()) };
        events[..n].to_vec()
    }
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let path = std::env::temp_dir().join(format!("fm-studio-plugin-{name}-{}", std::process::id()));
        if path.exists() {
            fs::remove_dir_all(&path).expect("stale folder removed");
        }
        fs::create_dir_all(&path).expect("folder created");
        Dir(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.0) {
            eprintln!("could not remove {}: {e}", self.0.display());
        }
    }
}

fn load(bundle: &Path, channels: usize) -> Plugin {
    Plugin::load(bundle, CLASS_ID, ProcessMode::Offline, RATE, channels, MAX_BLOCK).expect("the test plugin loads")
}

fn signal(channels: usize, frames: usize) -> Vec<Vec<f32>> {
    (0..channels).map(|c| (0..frames).map(|i| (i as f32 * 0.05 + c as f32).sin() * 0.8).collect()).collect()
}

fn filtered(input: &[f32], amount: f64) -> Vec<f32> {
    let a = amount as f32;
    let mut y = 0.0f32;
    input
        .iter()
        .map(|&x| {
            y += a * (x - y);
            y
        })
        .collect()
}

fn run(fx: &mut impl RackEffect, input: &[Vec<f32>], block: usize) -> Vec<Vec<f32>> {
    let frames = input[0].len();
    let mut planar = Planar::new(input.len(), block);
    let mut output = vec![Vec::new(); input.len()];
    for start in (0..frames).step_by(block) {
        planar.set_frames(block.min(frames - start));
        for (c, channel) in input.iter().enumerate() {
            let n = planar.frames();
            planar.channel_mut(c).copy_from_slice(&channel[start..start + n]);
        }
        fx.process(&mut planar);
        for (c, out) in output.iter_mut().enumerate() {
            out.extend_from_slice(planar.channel(c));
        }
    }
    output
}

fn amount_state(amount: f64) -> PluginState {
    PluginState { component: amount.to_le_bytes().to_vec(), controller: Vec::new() }
}

#[test]
fn find_bundles_lists_bundle_folders_and_windows_libraries_without_entering_bundles() {
    let dir = Dir::new("find");
    let nested = dir.0.join("Vendor").join("Effect.vst3");
    fs::create_dir_all(nested.join("Contents").join("x86_64-win")).unwrap();
    fs::write(nested.join("Contents").join("x86_64-win").join("Effect.vst3"), b"").unwrap();
    let top = dir.0.join("Another.VST3");
    fs::create_dir_all(&top).unwrap();
    fs::write(dir.0.join("notes.txt"), b"").unwrap();
    fs::write(dir.0.join("Effect.dll"), b"").unwrap();
    fs::create_dir_all(dir.0.join("Empty")).unwrap();

    let found = find_bundles(&[dir.0.clone(), dir.0.join("missing"), dir.0.clone()]);

    let library = cfg!(target_os = "windows").then(|| dir.0.join("Effect.dll"));
    assert_eq!(found, [Some(top), library, Some(nested)].into_iter().flatten().collect::<Vec<_>>());
}

#[test]
fn scan_lists_the_test_filter() {
    let dir = Dir::new("scan");
    let bundle = install(&dir.0);

    let infos = scan_bundle(&bundle).expect("scans");

    assert_eq!(
        infos,
        vec![PluginInfo {
            path: bundle,
            class_id: CLASS_ID.into(),
            name: "FM Studio Test Filter".into(),
            vendor: "FM Studio".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        }]
    );
}

#[test]
fn a_bundle_name_with_dots_loads() {
    let dir = Dir::new("dots");
    let bundle = install_as(&dir.0, "Test Filter 1.5");

    let plugin = Plugin::load(&bundle, CLASS_ID, ProcessMode::Offline, RATE, 2, MAX_BLOCK);

    assert_eq!(plugin.map(|p| p.info().name.clone()).ok(), Some("FM Studio Test Filter".into()));
}

#[test]
fn a_renamed_bundle_loads() {
    let dir = Dir::new("renamed");
    let renamed = dir.0.join("Renamed.vst3");
    fs::rename(install_as(&dir.0, "Original"), &renamed).expect("bundle renamed");

    let plugin = Plugin::load(&renamed, CLASS_ID, ProcessMode::Offline, RATE, 2, MAX_BLOCK);

    assert_eq!(plugin.map(|p| p.info().name.clone()).ok(), Some("FM Studio Test Filter".into()));
}

#[test]
fn stereo_output_matches_a_one_pole_filter() {
    let dir = Dir::new("stereo");
    let plugin = load(&install(&dir.0), 2);
    let (mut fx, _control) = plugin.split();
    let input = signal(2, 1000);

    let output = run(&mut fx, &input, 100);

    assert_eq!(output[0], filtered(&input[0], 0.25));
    assert_eq!(output[1], filtered(&input[1], 0.25));
}

#[test]
fn mono_output_matches_a_one_pole_filter() {
    let dir = Dir::new("mono");
    let plugin = load(&install(&dir.0), 1);
    let (mut fx, _control) = plugin.split();
    let input = signal(1, 1000);

    let output = run(&mut fx, &input, 100);

    assert_eq!(output[0], filtered(&input[0], 0.25));
}

#[test]
fn blocks_longer_than_the_maximum_are_processed_in_pieces() {
    let dir = Dir::new("long");
    let plugin = load(&install(&dir.0), 2);
    let (mut fx, _control) = plugin.split();
    let input = signal(2, 1500);

    let output = run(&mut fx, &input, 700);

    assert_eq!(output[0], filtered(&input[0], 0.25));
    assert_eq!(output[1], filtered(&input[1], 0.25));
}

#[test]
fn state_round_trips_and_moves_to_a_second_instance() {
    let dir = Dir::new("state");
    let bundle = install(&dir.0);
    let mut first = load(&bundle, 2);
    let mut second = load(&bundle, 2);
    assert_eq!(first.state().unwrap(), amount_state(0.25));

    first.set_state(&amount_state(0.6)).unwrap();
    let state = first.state().unwrap();
    second.set_state(&state).unwrap();
    let input = signal(2, 600);
    let (mut a, _a) = first.split();
    let (mut b, _b) = second.split();

    assert_eq!(state, amount_state(0.6));
    let from_first = run(&mut a, &input, 128);
    assert_eq!(from_first[0], filtered(&input[0], 0.6));
    assert_eq!(run(&mut b, &input, 128), from_first);
}

pub(crate) fn delayed_state(amount: f64, latency: u32) -> PluginState {
    let mut state = amount_state(amount);
    state.component.extend(latency.to_le_bytes());
    state
}

pub(crate) fn report_latency(control: &PluginControl, latency: u32) {
    let ControlKind::Vst3(vst3) = &*control.kind else { panic!("the test filter is a VST3 plugin") };
    let stream = Stream::new(delayed_state(0.25, latency).component);
    let handler = vst3.instance.handler.to_com_ptr::<IComponentHandler>().expect("a component handler");
    unsafe {
        vst3.instance.component.setState(raw::<_, IBStream>(&stream));
        handler.restartComponent(RestartFlags_::kLatencyChanged);
    }
}

#[test]
fn a_latency_change_the_plugin_reports_reaches_the_control() {
    let dir = Dir::new("restart-latency");
    let (_fx, control) = load(&install(&dir.0), 2).split();

    report_latency(&control, 64);

    assert_eq!(control.latency(), 64);
}

#[test]
fn a_reported_latency_change_is_read_after_the_plugin_restarts() {
    let dir = Dir::new("settling-latency");
    let plugin = Plugin::load(&install(&dir.0), SETTLING, ProcessMode::Offline, RATE, 2, MAX_BLOCK);
    let (mut fx, control) = plugin.expect("the test plugin loads").split();
    let input = signal(2, 300);

    report_latency(&control, 64);

    assert_eq!((control.latency(), fx.latency()), (64, 64));
    assert_eq!(run(&mut fx, &input, 100)[0], filtered(&input[0], 0.25));
}

#[test]
fn restoring_a_state_updates_the_latency() {
    let dir = Dir::new("latency");
    let mut plugin = load(&install(&dir.0), 2);

    plugin.set_state(&delayed_state(0.5, 64)).unwrap();

    assert_eq!(plugin.latency(), 64);
    let (fx, control) = plugin.split();
    assert_eq!((fx.latency(), control.latency()), (64, 64));
}

#[test]
fn reset_clears_the_filter_memory() {
    let dir = Dir::new("reset");
    let plugin = load(&install(&dir.0), 1);
    let (mut fx, _control) = plugin.split();
    let input = signal(1, 400);
    run(&mut fx, &input, 200);

    fx.reset();

    assert_eq!(run(&mut fx, &input, 200)[0], filtered(&input[0], 0.25));
}

#[test]
fn set_parameter_reaches_the_processor() {
    let dir = Dir::new("parameter");
    let plugin = load(&install(&dir.0), 2);
    let (mut fx, mut control) = plugin.split();
    let input = signal(2, 300);

    control.set_parameter(0, 0.9);

    assert_eq!(run(&mut fx, &input, 100)[1], filtered(&input[1], 0.9));
    assert_eq!(control.state().unwrap(), amount_state(0.9));
    assert!(!control.take_edited());
}

#[test]
fn set_parameter_reaches_the_state_without_processing() {
    let dir = Dir::new("parameter-state");
    let plugin = load(&install(&dir.0), 2);
    let (_fx, mut control) = plugin.split();

    control.set_parameter(0, 0.9);

    assert_eq!(control.state().unwrap(), amount_state(0.9));
}

#[test]
fn a_plugin_edit_reaches_the_state_without_processing() {
    let dir = Dir::new("edit-state");
    let plugin = load(&install(&dir.0), 2);
    let (_fx, mut control) = plugin.split();
    let ControlKind::Vst3(vst3) = &*control.kind else { panic!("the test filter is a VST3 plugin") };
    let handler = vst3.instance.handler.to_com_ptr::<IComponentHandler>().unwrap();

    unsafe { handler.performEdit(0, 0.7) };

    assert_eq!(control.state().unwrap(), amount_state(0.7));
}

#[test]
fn restoring_a_state_drops_parameter_changes_queued_before_it() {
    let dir = Dir::new("parameter-restore");
    let plugin = load(&install(&dir.0), 2);
    let (mut fx, mut control) = plugin.split();
    let input = signal(2, 300);
    control.set_parameter(0, 0.9);

    control.set_state(&amount_state(0.3)).unwrap();

    assert_eq!(run(&mut fx, &input, 100)[0], filtered(&input[0], 0.3));
    assert_eq!(control.state().unwrap(), amount_state(0.3));
}

#[test]
fn edits_past_a_full_queue_still_reach_the_processor() {
    let dir = Dir::new("parameter-flood");
    let plugin = load(&install(&dir.0), 2);
    let (mut fx, mut control) = plugin.split();
    let input = signal(2, 300);
    let last = 3000;

    for i in 0..=last {
        control.set_parameter(0, f64::from(i) / f64::from(last) * 0.5);
    }

    assert_eq!(control.state().unwrap(), amount_state(0.5));
    assert_eq!(run(&mut fx, &input, 100)[0], filtered(&input[0], 0.5));
}

#[test]
fn a_missing_bundle_or_unknown_class_is_reported() {
    let dir = Dir::new("errors");
    let bundle = install(&dir.0);
    let missing = dir.0.join("Gone.vst3");
    let unknown = "00000000000000000000000000000000";

    let gone = Plugin::load(&missing, CLASS_ID, ProcessMode::Realtime, RATE, 2, MAX_BLOCK).err();
    let wrong = Plugin::load(&bundle, unknown, ProcessMode::Realtime, RATE, 2, MAX_BLOCK).err();
    let garbled = Plugin::load(&bundle, "not a class", ProcessMode::Realtime, RATE, 2, MAX_BLOCK).err();

    assert_eq!(gone, Some(PluginError::Missing(missing)));
    assert_eq!(wrong, Some(PluginError::NoClass(unknown.into())));
    assert_eq!(garbled, Some(PluginError::NoClass("not a class".into())));
}

#[test]
fn instances_never_start_or_stop_at_the_same_time() {
    let dir = Dir::new("lifecycle");
    let bundle = install(&dir.0);
    let probe = Probe::open(&bundle);
    let cycle = |bundle: PathBuf| {
        move || {
            for _ in 0..20 {
                let plugin = Plugin::load(&bundle, LIFECYCLE, ProcessMode::Offline, RATE, 2, MAX_BLOCK);
                let (fx, control) = plugin.expect("the test plugin loads").split();
                drop(control);
                drop(fx);
            }
        }
    };

    let threads: Vec<_> = (0..2).map(|_| std::thread::spawn(cycle(bundle.clone()))).collect();
    threads.into_iter().for_each(|t| t.join().expect("the loading thread finishes"));

    assert_eq!(probe.overlaps(), 0);
}

fn heard_in_mono(input: &[Vec<f32>]) -> Vec<f32> {
    match input {
        [left, right] => left.iter().zip(right).map(|(l, r)| (l + r) * 0.5).collect(),
        _ => input[0].clone(),
    }
}

#[test]
fn plugins_with_fixed_or_mismatched_widths_run_in_mono_and_stereo_sessions() {
    let dir = Dir::new("widths");
    let bundle = install(&dir.0);
    for channels in [1, 2] {
        let input = signal(channels, 600);
        let cases = [
            (FIXED_STEREO, input.clone()),
            (MONO_ONLY, vec![heard_in_mono(&input); channels]),
            (MONO_TO_STEREO, vec![heard_in_mono(&input); channels]),
            (NO_INPUT, vec![vec![1.0; 600]; channels]),
        ];
        for (class, heard) in cases {
            let plugin = Plugin::load(&bundle, class, ProcessMode::Offline, RATE, channels, MAX_BLOCK);
            let (mut fx, _control) = plugin.unwrap_or_else(|e| panic!("{class} loads in {channels} channels: {e}")).split();

            let output = run(&mut fx, &input, 100);

            let expected: Vec<_> = heard.iter().map(|x| filtered(x, 0.25)).collect();
            assert_eq!(output, expected, "{class} in {channels} channels");
        }
    }
}

#[test]
fn plugins_hear_a_playing_transport_and_get_event_lists() {
    let dir = Dir::new("transport");
    let plugin = Plugin::load(&install(&dir.0), TIMED, ProcessMode::Offline, RATE, 2, MAX_BLOCK);
    let (mut fx, _control) = plugin.expect("the test plugin loads").split();
    let input = signal(2, 300);

    let output = run(&mut fx, &input, 100);

    assert_eq!(output[0], filtered(&input[0], 0.25));
}

fn filtered_wide(input: &[f32], amount: f64) -> Vec<f32> {
    let mut y = 0.0f64;
    input
        .iter()
        .map(|&x| {
            y += amount * (f64::from(x) - y);
            y as f32
        })
        .collect()
}

#[test]
fn a_plugin_that_takes_only_64_bit_audio_runs() {
    let dir = Dir::new("double");
    let plugin = Plugin::load(&install(&dir.0), DOUBLE, ProcessMode::Offline, RATE, 2, MAX_BLOCK);
    let (mut fx, _control) = plugin.expect("the test plugin loads").split();
    let input = signal(2, 600);

    let output = run(&mut fx, &input, 100);

    assert_eq!(output, vec![filtered_wide(&input[0], 0.25), filtered_wide(&input[1], 0.25)]);
}

#[test]
fn a_plugin_with_a_sidechain_and_an_aux_output_gets_silent_buffers_for_both() {
    let dir = Dir::new("sidechain");
    let bundle = install(&dir.0);
    for channels in [1, 2] {
        let plugin = Plugin::load(&bundle, SIDECHAIN, ProcessMode::Offline, RATE, channels, MAX_BLOCK);
        let (mut fx, _control) = plugin.expect("the test plugin loads").split();
        let input = signal(channels, 600);

        let output = run(&mut fx, &input, 100);

        let expected: Vec<_> = input.iter().map(|x| filtered(x, 0.25)).collect();
        assert_eq!(output, expected, "{channels} channels");
    }
}

#[test]
fn teardown_releases_the_connection_and_controller_before_the_component_stops() {
    let dir = Dir::new("teardown");
    let bundle = install(&dir.0);
    let probe = Probe::open(&bundle);

    drop(load(&bundle, 2));

    assert_eq!(probe.events(), b"dDT~t");
}

#[test]
fn a_plugin_without_a_window_refuses_to_open_one() {
    let dir = Dir::new("editor");
    let plugin = load(&install(&dir.0), 2);
    let (_fx, mut control) = plugin.split();

    let opened = control.open_editor("Test Filter");

    assert_eq!(opened, Err(PluginError::NoEditor));
    assert!(!control.editor_open());
}

#[cfg(target_os = "windows")]
#[test]
fn a_plugin_window_learns_the_screen_scale_before_it_is_sized_and_attached() {
    let dir = Dir::new("editor-scale");
    let bundle = install(&dir.0);
    let probe = Probe::open(&bundle);
    let plugin = Plugin::load(&bundle, WINDOWED, ProcessMode::Realtime, RATE, 2, MAX_BLOCK);
    let (_fx, mut control) = plugin.expect("the test plugin loads").split();

    let opened = control.open_editor("Test Filter");

    assert_eq!(opened, Ok(()));
    assert!(control.editor_open());
    assert_eq!(probe.events()[..3], *b"sga");
}

#[cfg(target_os = "windows")]
#[test]
fn a_plugin_window_hears_the_size_it_asks_for_while_attaching() {
    let dir = Dir::new("editor-resize");
    let bundle = install(&dir.0);
    let probe = Probe::open(&bundle);
    let plugin = Plugin::load(&bundle, WINDOWED, ProcessMode::Realtime, RATE, 2, MAX_BLOCK);
    let (_fx, mut control) = plugin.expect("the test plugin loads").split();

    control.open_editor("Test Filter").expect("the window opens");

    assert_eq!(probe.events()[..5], *b"sgaor");
}

#[test]
fn processing_does_not_allocate_on_the_calling_thread() {
    let dir = Dir::new("alloc");
    let bundle = install(&dir.0);
    for class in [CLASS_ID, MONO_ONLY, NO_INPUT, DOUBLE, SIDECHAIN] {
        let plugin = Plugin::load(&bundle, class, ProcessMode::Offline, RATE, 2, MAX_BLOCK).expect("the test plugin loads");
        let (mut fx, mut control) = plugin.split();
        let mut planar = Planar::new(2, MAX_BLOCK);
        control.set_parameter(0, 0.5);

        let before = ALLOCATIONS.with(Cell::get);
        for _ in 0..100 {
            fx.process(&mut planar);
        }
        fx.reset();
        let after = ALLOCATIONS.with(Cell::get);

        assert_eq!(after, before, "{class}");
    }
}

#[test]
#[ignore = "timing, run in release with --ignored --nocapture"]
fn process_timing() {
    let dir = Dir::new("timing");
    let plugin = Plugin::load(&install(&dir.0), CLASS_ID, ProcessMode::Realtime, RATE, 2, 1024).unwrap();
    let (mut fx, _control) = plugin.split();
    let mut planar = Planar::new(2, 1024);
    let input = signal(2, 1024);
    let blocks = 5000;

    let started = Instant::now();
    for _ in 0..blocks {
        planar.channel_mut(0).copy_from_slice(&input[0]);
        planar.channel_mut(1).copy_from_slice(&input[1]);
        fx.process(&mut planar);
    }
    let elapsed = started.elapsed();

    println!("{} ns per 1024-frame stereo block", elapsed.as_nanos() / blocks);
}

#[cfg(target_os = "windows")]
#[test]
fn loading_a_plugin_enters_com_on_the_loading_thread() {
    use windows_sys::Win32::Foundation::S_FALSE;
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    let dir = Dir::new("com");
    let bundle = install(&dir.0);

    let entered = std::thread::spawn(move || {
        let _plugin = load(&bundle, 2);
        // SAFETY: a null reserved pointer is required; the thread already being in COM is what the test reads.
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) }
    })
    .join()
    .expect("the loading thread finishes");

    assert_eq!(entered, S_FALSE);
}
