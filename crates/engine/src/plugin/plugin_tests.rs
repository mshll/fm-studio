use super::test_plugin::{CLASS_ID, install, install_as};
use super::*;
use crate::{Planar, RackEffect};
use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::sync::atomic::AtomicUsize;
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
const UNITS: &str = "464D53747564696F54657374556E6974";
const REPORT_LATENCY: u32 = 99;
#[cfg(target_os = "windows")]
const GATE: &str = "464D53747564696F5465737447617465";
#[cfg(target_os = "windows")]
const WINDOWED: &str = "464D53747564696F5465737457696E64";

struct Probe(libloading::Library);

impl Probe {
    fn open(bundle: &Path) -> Probe {
        Probe(
            unsafe { libloading::Library::new(module::binary(bundle).expect("the test plugin has a binary")) }
                .expect("the test plugin opens"),
        )
    }

    fn overlaps(&self) -> u32 {
        let read = unsafe { self.0.get::<unsafe extern "system" fn() -> u32>(b"FMStudioTestOverlaps") };
        unsafe { read.expect("the test plugin reports overlaps")() }
    }

    #[cfg(target_os = "windows")]
    fn resize_view(&self, width: i32, height: i32) -> tresult {
        let resize = unsafe { self.0.get::<unsafe extern "system" fn(i32, i32) -> tresult>(b"FMStudioTestResizeView") };
        unsafe { resize.expect("the test plugin resizes its view")(width, height) }
    }

    #[cfg(target_os = "windows")]
    fn gate_on(&self, window: &Parent) {
        let set = unsafe { self.0.get::<unsafe extern "system" fn(*mut std::ffi::c_void)>(b"FMStudioTestGateWindow") };
        unsafe { set.expect("the test plugin takes a gate window")(window.0) };
    }

    #[cfg(target_os = "windows")]
    fn wait_at_gate(&self) {
        let wait = unsafe { self.0.get::<unsafe extern "system" fn()>(b"FMStudioTestWaitAtGate") };
        unsafe { wait.expect("the test plugin reports its gate")() };
    }

    fn events(&self) -> Vec<u8> {
        let read = unsafe { self.0.get::<unsafe extern "system" fn(*mut u8, usize) -> usize>(b"FMStudioTestEvents") };
        let mut events = [0u8; 256];
        let n = unsafe { read.expect("the test plugin reports events")(events.as_mut_ptr(), events.len()) };
        events[..n].to_vec()
    }
}

#[cfg(target_os = "windows")]
pub(crate) struct Parent(windows_sys::Win32::Foundation::HWND);

#[cfg(target_os = "windows")]
impl Parent {
    pub(crate) fn new() -> Parent {
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WS_OVERLAPPEDWINDOW};
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                ptr::null(),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                800,
                600,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "the host window opens");
        Parent(hwnd)
    }

    pub(crate) fn at(&self, top: i32) -> EditorParent {
        EditorParent { handle: self.0 as isize, top }
    }

    pub(crate) fn placed(&self) -> Option<(i32, i32, i32, i32)> {
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetClientRect, GetWindowRect};
        let child = unsafe { FindWindowExW(self.0, ptr::null_mut(), windows_sys::w!("FMStudioPluginEditor"), ptr::null()) };
        if child.is_null() {
            return None;
        }
        let (mut outer, mut inner) = (RECT { left: 0, top: 0, right: 0, bottom: 0 }, RECT { left: 0, top: 0, right: 0, bottom: 0 });
        unsafe { GetWindowRect(child, &mut outer) };
        unsafe { GetClientRect(child, &mut inner) };
        let mut corner = POINT { x: outer.left, y: outer.top };
        unsafe { ScreenToClient(self.0, &mut corner) };
        Some((corner.x, corner.y, inner.right, inner.bottom))
    }

    pub(crate) fn close(&self) {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0) };
    }
}

#[cfg(target_os = "windows")]
impl Drop for Parent {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyWindow, IsWindow};
        if unsafe { IsWindow(self.0) } != 0 {
            unsafe { DestroyWindow(self.0) };
        }
    }
}

pub(crate) fn counted(control: &mut PluginControl) -> Arc<AtomicUsize> {
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = woken.clone();
    control.set_edit_waker(Arc::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    }));
    woken
}

pub(crate) struct Dir(pub(crate) tempfile::TempDir);

impl Dir {
    pub(crate) fn new(name: &str) -> Dir {
        Dir(tempfile::Builder::new().prefix(&format!("fm-studio-plugin-{name}-")).tempdir().expect("temp dir"))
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
    let nested = dir.0.path().join("Vendor").join("Effect.vst3");
    fs::create_dir_all(nested.join("Contents").join("x86_64-win")).unwrap();
    fs::write(nested.join("Contents").join("x86_64-win").join("Effect.vst3"), b"").unwrap();
    let top = dir.0.path().join("Another.VST3");
    fs::create_dir_all(&top).unwrap();
    fs::write(dir.0.path().join("notes.txt"), b"").unwrap();
    fs::write(dir.0.path().join("Effect.dll"), b"").unwrap();
    fs::create_dir_all(dir.0.path().join("Empty")).unwrap();

    let found = find_bundles(&[dir.0.path().to_path_buf(), dir.0.path().join("missing"), dir.0.path().to_path_buf()]);

    let library = cfg!(target_os = "windows").then(|| dir.0.path().join("Effect.dll"));
    assert_eq!(found, [Some(top), library, Some(nested)].into_iter().flatten().collect::<Vec<_>>());
}

#[test]
fn scan_lists_the_test_filter() {
    let dir = Dir::new("scan");
    let bundle = install(dir.0.path());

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
    let bundle = install_as(dir.0.path(), "Test Filter 1.5");

    let plugin = Plugin::load(&bundle, CLASS_ID, ProcessMode::Offline, RATE, 2, MAX_BLOCK);

    assert_eq!(plugin.map(|p| p.info().name.clone()).ok(), Some("FM Studio Test Filter".into()));
}

#[test]
fn a_renamed_bundle_loads() {
    let dir = Dir::new("renamed");
    let renamed = dir.0.path().join("Renamed.vst3");
    fs::rename(install_as(dir.0.path(), "Original"), &renamed).expect("bundle renamed");

    let plugin = Plugin::load(&renamed, CLASS_ID, ProcessMode::Offline, RATE, 2, MAX_BLOCK);

    assert_eq!(plugin.map(|p| p.info().name.clone()).ok(), Some("FM Studio Test Filter".into()));
}

#[test]
fn stereo_output_matches_a_one_pole_filter() {
    let dir = Dir::new("stereo");
    let plugin = load(&install(dir.0.path()), 2);
    let (mut fx, _control) = plugin.split();
    let input = signal(2, 1000);

    let output = run(&mut fx, &input, 100);

    assert_eq!(output[0], filtered(&input[0], 0.25));
    assert_eq!(output[1], filtered(&input[1], 0.25));
}

#[test]
fn mono_output_matches_a_one_pole_filter() {
    let dir = Dir::new("mono");
    let plugin = load(&install(dir.0.path()), 1);
    let (mut fx, _control) = plugin.split();
    let input = signal(1, 1000);

    let output = run(&mut fx, &input, 100);

    assert_eq!(output[0], filtered(&input[0], 0.25));
}

#[test]
fn blocks_longer_than_the_maximum_are_processed_in_pieces() {
    let dir = Dir::new("long");
    let plugin = load(&install(dir.0.path()), 2);
    let (mut fx, _control) = plugin.split();
    let input = signal(2, 1500);

    let output = run(&mut fx, &input, 700);

    assert_eq!(output[0], filtered(&input[0], 0.25));
    assert_eq!(output[1], filtered(&input[1], 0.25));
}

#[test]
fn state_round_trips_and_moves_to_a_second_instance() {
    let dir = Dir::new("state");
    let bundle = install(dir.0.path());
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

pub(crate) fn shown_bypass(control: &PluginControl) -> f64 {
    let ControlKind::Vst3(vst3) = &*control.kind else { panic!("the test filter is a VST3 plugin") };
    let id = vst3.special.bypass.expect("the test filter has a bypass parameter");
    unsafe { vst3.instance.controller.as_ref().expect("the test filter has controls").getParamNormalized(id) }
}

#[test]
fn a_latency_change_the_plugin_reports_reaches_the_control() {
    let dir = Dir::new("restart-latency");
    let (_fx, control) = load(&install(dir.0.path()), 2).split();

    report_latency(&control, 64);

    assert_eq!(control.latency(), 64);
}

#[test]
fn a_reported_latency_change_is_read_after_the_plugin_restarts() {
    let dir = Dir::new("settling-latency");
    let plugin = Plugin::load(&install(dir.0.path()), SETTLING, ProcessMode::Offline, RATE, 2, MAX_BLOCK);
    let (mut fx, control) = plugin.expect("the test plugin loads").split();
    let input = signal(2, 300);

    report_latency(&control, 64);

    assert_eq!((control.latency(), fx.latency()), (64, 64));
    assert_eq!(run(&mut fx, &input, 100)[0], filtered(&input[0], 0.25));
}

#[test]
fn restoring_a_state_updates_the_latency() {
    let dir = Dir::new("latency");
    let mut plugin = load(&install(dir.0.path()), 2);

    plugin.set_state(&delayed_state(0.5, 64)).unwrap();

    assert_eq!(plugin.latency(), 64);
    let (fx, control) = plugin.split();
    assert_eq!((fx.latency(), control.latency()), (64, 64));
}

#[test]
fn reset_clears_the_filter_memory() {
    let dir = Dir::new("reset");
    let plugin = load(&install(dir.0.path()), 1);
    let (mut fx, _control) = plugin.split();
    let input = signal(1, 400);
    run(&mut fx, &input, 200);

    fx.reset();

    assert_eq!(run(&mut fx, &input, 200)[0], filtered(&input[0], 0.25));
}

#[test]
fn set_parameter_reaches_the_processor() {
    let dir = Dir::new("parameter");
    let plugin = load(&install(dir.0.path()), 2);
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
    let plugin = load(&install(dir.0.path()), 2);
    let (_fx, mut control) = plugin.split();

    control.set_parameter(0, 0.9);

    assert_eq!(control.state().unwrap(), amount_state(0.9));
}

#[test]
fn the_parameters_leave_out_bypass_program_read_only_and_hidden_ones() {
    let dir = Dir::new("parameters");
    let plugin = load(&install(dir.0.path()), 2);
    let (_fx, control) = plugin.split();

    let amount = PluginParameter { id: 0, name: "Amount".into(), unit: "x".into(), steps: 0, value: 0.25, text: "0.25".into() };
    assert_eq!(control.parameters(), vec![amount]);
}

#[test]
fn parameter_text_drops_trailing_zeros_from_plain_decimals_only() {
    let tidied = ["80.000000", "0.400000", "16000.0", "-6.50", "1e5", "3.0 dB", "Off", "100"].map(|t| parameters::tidy(t.into()));

    assert_eq!(tidied, ["80", "0.4", "16000", "-6.5", "1e5", "3.0 dB", "Off", "100"]);
}

#[test]
fn reading_a_parameter_follows_a_set() {
    let dir = Dir::new("parameter-read");
    let plugin = load(&install(dir.0.path()), 2);
    let (_fx, mut control) = plugin.split();
    let mut amount = control.parameters().remove(0);

    control.set_parameter(amount.id, 0.9);
    control.read_parameter(&mut amount);

    assert_eq!((amount.value, amount.text.as_str()), (0.9, "0.9"));
}

#[test]
fn marking_an_edit_is_taken_once_and_wakes_the_host() {
    let dir = Dir::new("mark-edit");
    let plugin = load(&install(dir.0.path()), 2);
    let (_fx, mut control) = plugin.split();
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = woken.clone();
    control.set_edit_waker(Arc::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    }));

    control.mark_edited();

    assert_eq!((control.take_edited(), control.take_edited(), woken.load(Ordering::Relaxed)), (true, false, 1));
}

#[test]
fn a_plugin_edit_reaches_the_state_without_processing() {
    let dir = Dir::new("edit-state");
    let plugin = load(&install(dir.0.path()), 2);
    let (_fx, mut control) = plugin.split();
    let ControlKind::Vst3(vst3) = &*control.kind else { panic!("the test filter is a VST3 plugin") };
    let handler = vst3.instance.handler.to_com_ptr::<IComponentHandler>().unwrap();

    unsafe { handler.performEdit(0, 0.7) };

    assert_eq!(control.state().unwrap(), amount_state(0.7));
}

#[test]
fn restoring_a_state_drops_parameter_changes_queued_before_it() {
    let dir = Dir::new("parameter-restore");
    let plugin = load(&install(dir.0.path()), 2);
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
    let plugin = load(&install(dir.0.path()), 2);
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
    let bundle = install(dir.0.path());
    let missing = dir.0.path().join("Gone.vst3");
    let unknown = "00000000000000000000000000000000";

    let gone = Plugin::load(&missing, CLASS_ID, ProcessMode::Realtime, RATE, 2, MAX_BLOCK).err();
    let wrong = Plugin::load(&bundle, unknown, ProcessMode::Realtime, RATE, 2, MAX_BLOCK).err();
    let garbled = Plugin::load(&bundle, "not a class", ProcessMode::Realtime, RATE, 2, MAX_BLOCK).err();

    assert_eq!(gone, Some(PluginError::Missing(missing)));
    assert_eq!(wrong, Some(PluginError::NoClass(unknown.into())));
    assert_eq!(garbled, Some(PluginError::NoClass("not a class".into())));
}

#[test]
fn a_latency_change_the_plugin_reports_is_read_and_marks_an_edit() {
    let dir = Dir::new("reported-latency");
    let bundle = install(dir.0.path());
    let plugin = Plugin::load(&bundle, CLASS_ID, ProcessMode::Realtime, RATE, 2, MAX_BLOCK).expect("the test plugin loads");
    let (_fx, mut control) = plugin.split();

    control.set_parameter(REPORT_LATENCY, 0.064);

    assert!(control.take_edited());
    assert_eq!(control.latency(), 64);
}

fn named_running() -> Vec<u8> {
    let mut named = Vec::new();
    running_plugin(&mut |bytes| named.extend_from_slice(bytes));
    named
}

#[test]
fn the_running_plugin_is_named_only_while_it_runs() {
    assert!(named_running().is_empty());
    {
        let _outer = Running::enter(b"A.vst3\n");
        {
            let _inner = Running::enter(b"B.vst3\n");
            assert_eq!(named_running(), b"B.vst3\n");
        }
        assert_eq!(named_running(), b"A.vst3\n");
        assert!(std::thread::spawn(named_running).join().expect("the other thread finishes").is_empty());
    }
    assert!(named_running().is_empty());
}

#[cfg(target_os = "windows")]
#[test]
fn a_start_that_waits_on_this_thread_finishes_while_this_thread_starts_another() {
    let dir = Dir::new("gate");
    let bundle = install(dir.0.path());
    let probe = Probe::open(&bundle);
    let window = Parent::new();
    probe.gate_on(&window);
    let starting = {
        let bundle = bundle.clone();
        std::thread::spawn(move || Plugin::load(&bundle, GATE, ProcessMode::Offline, RATE, 2, MAX_BLOCK).map(drop))
    };
    probe.wait_at_gate();

    let here = Plugin::load(&bundle, CLASS_ID, ProcessMode::Offline, RATE, 2, MAX_BLOCK);

    assert!(here.is_ok());
    assert_eq!(starting.join().expect("the starting thread finishes"), Ok(()));
}

#[test]
fn instances_never_start_or_stop_at_the_same_time() {
    let dir = Dir::new("lifecycle");
    let bundle = install(dir.0.path());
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
    let bundle = install(dir.0.path());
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
    let plugin = Plugin::load(&install(dir.0.path()), TIMED, ProcessMode::Offline, RATE, 2, MAX_BLOCK);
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
    let plugin = Plugin::load(&install(dir.0.path()), DOUBLE, ProcessMode::Offline, RATE, 2, MAX_BLOCK);
    let (mut fx, _control) = plugin.expect("the test plugin loads").split();
    let input = signal(2, 600);

    let output = run(&mut fx, &input, 100);

    assert_eq!(output, vec![filtered_wide(&input[0], 0.25), filtered_wide(&input[1], 0.25)]);
}

#[test]
fn a_plugin_with_a_sidechain_and_an_aux_output_gets_silent_buffers_for_both() {
    let dir = Dir::new("sidechain");
    let bundle = install(dir.0.path());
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
    let bundle = install(dir.0.path());
    let probe = Probe::open(&bundle);

    drop(load(&bundle, 2));

    assert_eq!(probe.events(), b"dDT~t");
}

#[test]
fn a_plugin_without_a_window_refuses_to_open_one() {
    let dir = Dir::new("editor");
    let plugin = load(&install(dir.0.path()), 2);
    let (_fx, mut control) = plugin.split();

    let opened = control.open_editor(EditorParent { handle: 0, top: 0 });

    assert_eq!(opened, Err(PluginError::NoEditor));
    assert!(!control.editor_open());
}

#[cfg(target_os = "windows")]
fn windowed(dir: &Dir) -> (PluginProcessor, PluginControl, Probe) {
    let bundle = install(dir.0.path());
    let probe = Probe::open(&bundle);
    let plugin = Plugin::load(&bundle, WINDOWED, ProcessMode::Realtime, RATE, 2, MAX_BLOCK);
    let (fx, control) = plugin.expect("the test plugin loads").split();
    (fx, control, probe)
}

#[cfg(target_os = "windows")]
#[test]
fn a_plugin_window_learns_the_screen_scale_before_it_is_sized_and_attached() {
    let dir = Dir::new("editor-scale");
    let (_fx, mut control, probe) = windowed(&dir);
    let parent = Parent::new();

    let opened = control.open_editor(parent.at(0)).map(|_| ());

    assert_eq!(opened, Ok(()));
    assert!(control.editor_open());
    assert_eq!(probe.events()[..3], *b"sga");
}

#[cfg(target_os = "windows")]
#[test]
fn a_plugin_window_hears_the_size_it_asks_for_while_attaching() {
    let dir = Dir::new("editor-resize");
    let (_fx, mut control, probe) = windowed(&dir);
    let parent = Parent::new();

    let opened = control.open_editor(parent.at(0));

    assert_eq!(opened, Ok((360, 240)));
    assert_eq!(probe.events()[..5], *b"sgaor");
}

#[cfg(target_os = "windows")]
#[test]
fn a_plugin_window_sits_inside_the_host_below_the_header() {
    let dir = Dir::new("editor-placed");
    let (_fx, mut control, _probe) = windowed(&dir);
    let parent = Parent::new();

    control.open_editor(parent.at(40)).expect("the window opens");

    assert_eq!(parent.placed(), Some((0, 40, 360, 240)));
    assert_eq!(control.editor_size(), Some((360, 240)));
    assert_eq!(control.open_editor(parent.at(40)), Ok((360, 240)));
    assert_eq!(control.take_editor_resized(), None);
}

#[cfg(target_os = "windows")]
#[test]
fn a_size_the_plugin_asks_for_is_reported_once_and_wakes_the_host() {
    let dir = Dir::new("editor-request");
    let (_fx, mut control, probe) = windowed(&dir);
    let parent = Parent::new();
    control.open_editor(parent.at(0)).expect("the window opens");
    let woken = counted(&mut control);

    let answer = probe.resize_view(500, 400);

    assert_eq!(answer, kResultTrue);
    assert_eq!(control.take_editor_resized(), Some((500, 400)));
    assert_eq!(control.take_editor_resized(), None);
    assert_eq!(parent.placed(), Some((0, 0, 500, 400)));
    assert_eq!(woken.load(Ordering::Relaxed), 1);
    assert!(!control.take_edited());
}

#[cfg(target_os = "windows")]
#[test]
fn the_host_resizes_a_plugin_window_within_the_size_the_plugin_allows() {
    let dir = Dir::new("editor-host-resize");
    let (_fx, mut control, probe) = windowed(&dir);
    let parent = Parent::new();
    control.open_editor(parent.at(0)).expect("the window opens");
    let heard = probe.events().len();

    let applied = control.resize_editor(100, 300);

    assert!(control.editor_resizable());
    assert_eq!(applied, Some((200, 300)));
    assert_eq!(parent.placed(), Some((0, 0, 200, 300)));
    assert_eq!(probe.events()[heard..], *b"o");
    assert_eq!(control.take_editor_resized(), None);
}

#[cfg(target_os = "windows")]
#[test]
fn a_missing_host_window_is_refused() {
    let dir = Dir::new("editor-no-host");
    let (_fx, mut control, _probe) = windowed(&dir);
    let closed = Parent::new();
    closed.close();

    for parent in [EditorParent { handle: 0, top: 0 }, closed.at(0)] {
        let opened = control.open_editor(parent);

        assert!(matches!(opened, Err(PluginError::Editor(_))), "{parent:?} gave {opened:?}");
        assert!(!control.editor_open());
    }
}

#[cfg(target_os = "windows")]
#[test]
fn closing_the_host_window_closes_the_plugin_window() {
    let dir = Dir::new("editor-host-closed");
    let (_fx, mut control, _probe) = windowed(&dir);
    let parent = Parent::new();
    control.open_editor(parent.at(0)).expect("the window opens");

    parent.close();

    assert!(!control.editor_open());
    assert_eq!(control.editor_size(), None);
    assert_eq!(control.resize_editor(300, 300), None);
}

#[cfg(target_os = "windows")]
#[test]
fn reopening_after_the_host_window_closed_releases_the_old_view_first() {
    let dir = Dir::new("editor-reopen");
    let (_fx, mut control, probe) = windowed(&dir);
    let closed = Parent::new();
    control.open_editor(closed.at(0)).expect("the window opens");
    closed.close();
    let heard = probe.events().len();
    let parent = Parent::new();

    let reopened = control.open_editor(parent.at(0));

    assert_eq!(reopened, Ok((360, 240)));
    assert_eq!(probe.events()[heard..heard + 2], *b"vs");
}

#[cfg(target_os = "windows")]
#[test]
fn closing_the_plugin_window_leaves_the_host_window() {
    let dir = Dir::new("editor-close");
    let (_fx, mut control, _probe) = windowed(&dir);
    let parent = Parent::new();
    control.open_editor(parent.at(0)).expect("the window opens");

    control.close_editor();

    assert!(!control.editor_open());
    assert_eq!(parent.placed(), None);
    assert_ne!(unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(parent.0) }, 0);
}

#[test]
fn bypass_passes_the_input_through_unchanged_without_marking_an_edit() {
    let dir = Dir::new("bypass");
    let plugin = load(&install(dir.0.path()), 2);
    let (mut fx, mut control) = plugin.split();
    let input = signal(2, 600);

    control.set_bypass(true);
    let controlled = run(&mut fx, &input, 100);
    fx.set_bypass(true);

    assert!(control.has_bypass());
    assert!(fx.has_bypass());
    assert_eq!(controlled[0], filtered(&input[0], 0.25));
    assert_eq!(run(&mut fx, &input, 100), input);
    assert!(!control.take_edited());
}

#[test]
fn a_bypass_set_outside_the_rack_never_reaches_the_processor() {
    let dir = Dir::new("window-bypass");
    let plugin = load(&install(dir.0.path()), 2);
    let (mut fx, mut control) = plugin.split();
    let ControlKind::Vst3(vst3) = &*control.kind else { panic!("the test filter is a VST3 plugin") };
    let handler = vst3.instance.handler.to_com_ptr::<IComponentHandler>().unwrap();
    let input = signal(2, 600);

    unsafe { handler.performEdit(1, 1.0) };
    control.set_parameter(1, 1.0);
    assert_eq!(control.state(), Ok(amount_state(0.25)));
    assert_eq!(run(&mut fx, &input, 100)[0], filtered(&input[0], 0.25));
    fx.set_bypass(true);
    unsafe { handler.performEdit(1, 0.0) };

    assert_eq!(run(&mut fx, &input, 100), input);
}

#[test]
fn each_factory_preset_changes_the_output_and_marks_an_edit() {
    let dir = Dir::new("factory");
    let plugin = load(&install(dir.0.path()), 2);
    let (mut fx, mut control) = plugin.split();
    let woken = counted(&mut control);
    let input = signal(2, 300);
    control.set_parameter(0, 0.9);

    assert_eq!(control.factory_presets(), ["Default", "Smooth", "Open"]);
    for (index, amount) in [0.25, 0.1, 0.75].into_iter().enumerate() {
        assert_eq!(control.load_factory_preset(index), Ok(()));
        assert!(control.take_edited());
        fx.reset();
        assert_eq!(run(&mut fx, &input, 100)[0], filtered(&input[0], amount), "preset {index}");
        assert_eq!(control.state(), Ok(amount_state(amount)), "preset {index}");
    }
    assert_eq!(woken.load(Ordering::Relaxed), 3);
    assert!(matches!(control.load_factory_preset(3), Err(PluginError::State(_))));
}

#[test]
fn programs_on_a_unit_below_the_root_are_listed_and_load() {
    let dir = Dir::new("factory-unit");
    let plugin = Plugin::load(&install(dir.0.path()), UNITS, ProcessMode::Offline, RATE, 2, MAX_BLOCK).expect("the test plugin loads");
    let (mut fx, mut control) = plugin.split();
    let input = signal(2, 300);

    assert_eq!(control.factory_presets(), ["Default", "Smooth", "Open"]);
    assert_eq!(control.load_factory_preset(2), Ok(()));
    fx.reset();
    assert_eq!(run(&mut fx, &input, 100)[0], filtered(&input[0], 0.75));
}

#[test]
fn preset_files_shipped_for_the_plugin_follow_its_programs_and_load_like_saved_presets() {
    let dir = Dir::new("factory-files");
    let bundle = install(dir.0.path());
    let plugin = load(&bundle, 2);
    let (mut fx, mut control) = plugin.split();
    let input = signal(2, 300);
    control.set_parameter(0, 0.6);
    let shelf = bundle.join("Contents").join("Resources").join("Presets");
    fs::create_dir_all(shelf.join("Pads")).expect("preset folder");
    fs::write(shelf.join("Pads").join("Warm.vstpreset"), control.save_preset().expect("the preset saves")).expect("preset written");
    let foreign = vstpreset::encode("00000000000000000000000000000000", &amount_state(0.9));
    fs::write(shelf.join("Theirs.vstpreset"), foreign).expect("preset written");
    control.set_parameter(0, 0.1);
    let woken = counted(&mut control);

    assert_eq!(control.factory_presets(), ["Default", "Smooth", "Open", "Pads / Warm", "Theirs"]);
    assert_eq!(control.load_factory_preset(3), Ok(()));
    assert!(control.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 1);
    assert_eq!(control.state(), Ok(amount_state(0.6)));
    fx.reset();
    assert_eq!(run(&mut fx, &input, 100)[0], filtered(&input[0], 0.6));
    assert_eq!(control.load_factory_preset(4), Err(presets::foreign()));
    assert_eq!(control.state(), Ok(amount_state(0.6)));
    assert!(matches!(control.load_factory_preset(5), Err(PluginError::State(_))));
}

#[test]
fn each_listing_reads_the_folders_again_and_loading_follows_the_last_listing() {
    let dir = Dir::new("factory-relist");
    let bundle = install(dir.0.path());
    let plugin = load(&bundle, 2);
    let (_fx, mut control) = plugin.split();
    let shelf = bundle.join("Contents").join("Resources").join("Presets");
    fs::create_dir_all(&shelf).expect("preset folder");
    control.set_parameter(0, 0.6);
    fs::write(shelf.join("Warm.vstpreset"), control.save_preset().expect("the preset saves")).expect("preset written");
    assert_eq!(control.factory_presets(), ["Default", "Smooth", "Open", "Warm"]);

    fs::write(shelf.join("Bright.vstpreset"), control.save_preset().expect("the preset saves")).expect("preset written");
    control.set_parameter(0, 0.1);

    assert_eq!(control.load_factory_preset(3), Ok(()));
    assert_eq!(control.state(), Ok(amount_state(0.6)));
    assert_eq!(control.factory_presets(), ["Default", "Smooth", "Open", "Bright", "Warm"]);
}

#[test]
fn a_shipped_preset_file_removed_after_listing_is_reported() {
    let dir = Dir::new("factory-gone");
    let bundle = install(dir.0.path());
    let plugin = load(&bundle, 2);
    let (_fx, mut control) = plugin.split();
    let file = bundle.join("Contents").join("Resources").join("Presets").join("Warm.vstpreset");
    fs::create_dir_all(file.parent().expect("a folder")).expect("preset folder");
    fs::write(&file, control.save_preset().expect("the preset saves")).expect("preset written");
    assert_eq!(control.factory_presets().len(), 4);

    fs::remove_file(&file).expect("preset removed");

    assert!(matches!(control.load_factory_preset(3), Err(PluginError::State(_))));
}

#[test]
fn a_saved_preset_brings_back_the_settings() {
    let dir = Dir::new("preset");
    let plugin = load(&install(dir.0.path()), 2);
    let (mut fx, mut control) = plugin.split();
    let input = signal(2, 300);
    control.set_parameter(0, 0.6);
    let saved = control.save_preset().expect("the preset saves");
    fx.reset();
    let before = run(&mut fx, &input, 100);
    control.set_parameter(0, 0.1);
    let woken = counted(&mut control);

    let loaded = control.load_preset(&saved);

    assert_eq!(loaded, Ok(()));
    assert!(control.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 1);
    assert_eq!(control.state(), Ok(amount_state(0.6)));
    fx.reset();
    assert_eq!(run(&mut fx, &input, 100), before);
    assert_eq!(&saved[..4], b"VST3");
}

#[test]
fn a_preset_keeps_the_bypass_the_host_set() {
    let dir = Dir::new("preset-bypass");
    let plugin = load(&install(dir.0.path()), 2);
    let (mut fx, mut control) = plugin.split();
    let saved = control.save_preset().expect("the preset saves");
    let input = signal(2, 300);
    control.set_bypass(true);
    fx.set_bypass(true);
    run(&mut fx, &input, 100);

    control.load_preset(&saved).expect("the preset loads");

    assert_eq!(run(&mut fx, &input, 100), input);
}

#[test]
fn a_preset_whose_controller_settings_are_refused_still_marks_the_applied_sound_as_an_edit() {
    let dir = Dir::new("preset-partial");
    let plugin = load(&install(dir.0.path()), 2);
    let (mut fx, mut control) = plugin.split();
    let input = signal(2, 300);
    let partial = PluginState { controller: b"refused".to_vec(), ..amount_state(0.6) };
    let preset = vstpreset::encode(CLASS_ID, &partial);

    let loaded = control.load_preset(&preset);

    assert!(matches!(loaded, Err(PluginError::State(_))));
    assert!(control.take_edited());
    assert_eq!(run(&mut fx, &input, 100)[0], filtered(&input[0], 0.6));
}

#[test]
fn a_damaged_or_foreign_preset_is_refused() {
    let dir = Dir::new("preset-refused");
    let plugin = load(&install(dir.0.path()), 2);
    let (mut fx, mut control) = plugin.split();
    let foreign = vstpreset::encode("00000000000000000000000000000000", &amount_state(0.9));

    assert_eq!(control.load_preset(&foreign), Err(presets::foreign()));
    assert_eq!(control.load_preset(b"not a preset"), Err(presets::damaged()));
    assert!(!control.take_edited());
    let input = signal(2, 300);
    assert_eq!(run(&mut fx, &input, 100)[0], filtered(&input[0], 0.25));
}

#[test]
fn processing_does_not_allocate_on_the_calling_thread() {
    let dir = Dir::new("alloc");
    let bundle = install(dir.0.path());
    for class in [CLASS_ID, MONO_ONLY, NO_INPUT, DOUBLE, SIDECHAIN] {
        let plugin = Plugin::load(&bundle, class, ProcessMode::Offline, RATE, 2, MAX_BLOCK).expect("the test plugin loads");
        let (mut fx, mut control) = plugin.split();
        let mut planar = Planar::new(2, MAX_BLOCK);
        control.set_parameter(0, 0.5);

        let before = ALLOCATIONS.with(Cell::get);
        for i in 0..100 {
            fx.set_bypass(i % 3 == 0);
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
    let plugin = Plugin::load(&install(dir.0.path()), CLASS_ID, ProcessMode::Realtime, RATE, 2, 1024).unwrap();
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
    let bundle = install(dir.0.path());

    let entered = std::thread::spawn(move || {
        let _plugin = load(&bundle, 2);
        // SAFETY: a null reserved pointer is required; the thread already being in COM is what the test reads.
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) }
    })
    .join()
    .expect("the loading thread finishes");

    assert_eq!(entered, S_FALSE);
}

fn class(name: &str, effect: bool, instrument: bool) -> Found {
    let info = PluginInfo { path: PathBuf::new(), class_id: name.into(), name: name.into(), vendor: String::new(), version: String::new() };
    Found { cid: [0; 16], info, effect, instrument }
}

#[test]
fn a_bundle_of_instruments_only_is_refused_as_an_instrument() {
    let names = |r: Result<Vec<PluginInfo>, PluginError>| {
        r.map(|infos| infos.into_iter().map(|i| i.name).collect::<Vec<_>>()).map_err(|e| e.to_string())
    };

    assert_eq!(names(effects(vec![class("Synth", false, true)])), Err("it is an instrument".into()));
    assert_eq!(names(effects(vec![class("Synth", false, true), class("Chorus", true, false)])), Ok(vec!["Chorus".into()]));
    assert_eq!(names(effects(vec![class("Analyzer", false, false)])), Ok(Vec::new()));
}
