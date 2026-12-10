use super::super::presets::{damaged, foreign};
use super::super::tests::{ALLOCATIONS, Parent};
use super::super::{EditorParent, Plugin, PluginError, PluginInfo, PluginParameter, PluginState, Precheck, ProcessMode};
use super::test_effect::{GAIN_ID, LEGACY_ID, TAIL_ID, WIDE_ID, WINDOWED_ID, install};
use super::{Control, Processor, load, precheck, scan};
use crate::{Planar, RackEffect};
use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

const RATE: u32 = 48_000;
const MAX_BLOCK: usize = 256;

struct Dir(tempfile::TempDir);

impl Dir {
    fn new(name: &str) -> Dir {
        Dir(tempfile::Builder::new().prefix(&format!("fm-studio-vst2-{name}-")).tempdir().expect("temp dir"))
    }
}

fn open(file: &Path, class_id: &str, channels: usize) -> (Processor, Control) {
    load(file, class_id, ProcessMode::Offline, RATE, channels, MAX_BLOCK).expect("the test effect loads")
}

fn signal(channels: usize, frames: usize) -> Vec<Vec<f32>> {
    (0..channels).map(|c| (0..frames).map(|i| (i as f32 * 0.05 + c as f32).sin() * 0.8).collect()).collect()
}

fn gained(input: &[f32], gain: f32) -> Vec<f32> {
    input.iter().map(|x| x * (gain * 2.0)).collect()
}

fn run(fx: &mut Processor, input: &[Vec<f32>], block: usize) -> Vec<Vec<f32>> {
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

fn counted(control: &mut Control) -> Arc<AtomicUsize> {
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = woken.clone();
    control.set_edit_waker(Arc::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    }));
    woken
}

#[test]
fn scan_lists_the_test_effect() {
    let dir = Dir::new("scan");
    let file = install(dir.0.path(), "Gain");

    let infos = scan(&file);

    assert_eq!(
        infos,
        Ok(vec![PluginInfo {
            path: file,
            class_id: GAIN_ID.into(),
            name: "FM Studio Test Gain".into(),
            vendor: "FM Studio".into(),
            version: "1.2.3".into(),
        }])
    );
}

#[test]
fn scan_lists_the_effects_of_a_shell_and_leaves_out_its_instruments_and_unusable_effects() {
    let dir = Dir::new("shell");
    let file = install(dir.0.path(), "Test Shell");

    let infos = scan(&file).expect("scans");

    assert_eq!(infos.iter().map(|i| (i.class_id.as_str(), i.name.as_str())).collect::<Vec<_>>(), [(GAIN_ID, "FM Studio Test Gain")]);
}

#[test]
fn scan_refuses_an_instrument_saying_so() {
    let dir = Dir::new("synth");
    let file = install(dir.0.path(), "Test Synth");

    assert_eq!(scan(&file).map_err(|e| e.to_string()), Err("it is an instrument".into()));
}

#[test]
fn scan_refuses_an_effect_that_would_fail_to_load() {
    let dir = Dir::new("unusable");
    let refused = |name: &str| scan(&install(dir.0.path(), name)).err().map(|e| e.to_string());

    assert_eq!(refused("Test Silent"), Some("the plugin could not be set up (the effect has no audio output)".into()));
    assert_eq!(refused("Test Idle"), Some("the plugin could not be set up (the effect cannot process audio)".into()));
}

#[test]
fn an_effect_inside_a_shell_loads() {
    let dir = Dir::new("shell-load");
    let file = install(dir.0.path(), "Test Shell");
    let (mut fx, control) = open(&file, GAIN_ID, 2);
    let input = signal(2, 300);

    assert_eq!(control.info().name, "FM Studio Test Gain");
    assert_eq!(run(&mut fx, &input, 100)[1], gained(&input[1], 0.25));
}

#[test]
fn stereo_output_matches_the_gain() {
    let dir = Dir::new("stereo");
    let (mut fx, _control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);
    let input = signal(2, 1000);

    let output = run(&mut fx, &input, 100);

    assert_eq!(output[0], gained(&input[0], 0.25));
    assert_eq!(output[1], gained(&input[1], 0.25));
}

#[test]
fn mono_output_matches_the_gain() {
    let dir = Dir::new("mono");
    let (mut fx, _control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 1);
    let input = signal(1, 1000);

    assert_eq!(run(&mut fx, &input, 100)[0], gained(&input[0], 0.25));
}

#[test]
fn blocks_longer_than_the_maximum_are_processed_in_pieces() {
    let dir = Dir::new("long");
    let (mut fx, _control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);
    let input = signal(2, 1500);

    assert_eq!(run(&mut fx, &input, 700)[0], gained(&input[0], 0.25));
}

#[test]
fn an_effect_with_only_64_bit_processing_runs_in_64_bits() {
    let dir = Dir::new("wide");
    let (mut fx, _control) = open(&install(dir.0.path(), "Wide Gain"), WIDE_ID, 2);
    let input = signal(2, 500);

    let output = run(&mut fx, &input, 100);

    assert_eq!(output[1], gained(&input[1], 0.25));
}

#[test]
fn a_mono_effect_with_only_accumulating_processing_feeds_both_channels() {
    let dir = Dir::new("legacy");
    let (mut fx, _control) = open(&install(dir.0.path(), "Legacy Gain"), LEGACY_ID, 2);
    let input = signal(2, 500);
    let mixed: Vec<f32> = input[0].iter().zip(&input[1]).map(|(l, r)| (l + r) * 0.5).collect();

    let output = run(&mut fx, &input, 100);

    assert_eq!(output, vec![gained(&mixed, 0.25), gained(&mixed, 0.25)]);
}

#[test]
fn a_chunk_state_moves_to_a_second_instance() {
    let dir = Dir::new("chunk");
    let file = install(dir.0.path(), "Gain");
    let (_a, mut first) = open(&file, GAIN_ID, 2);
    let (mut b, mut second) = open(&file, GAIN_ID, 2);
    first.set_parameter(0, 0.6);

    let state = first.state().expect("state reads");
    second.set_state(&state).expect("state restores");

    assert!(state.controller.is_empty());
    assert!(!second.take_edited());
    assert_eq!(second.state(), Ok(state));
    let input = signal(2, 300);
    assert_eq!(run(&mut b, &input, 100)[0], gained(&input[0], 0.6));
}

#[test]
fn a_parameter_state_moves_to_a_second_instance() {
    let dir = Dir::new("parameters");
    let file = install(dir.0.path(), "Legacy Gain");
    let (_a, mut first) = open(&file, LEGACY_ID, 1);
    let (mut b, mut second) = open(&file, LEGACY_ID, 1);
    first.set_parameter(0, 0.75);

    let state = first.state().expect("state reads");
    second.set_state(&state).expect("state restores");

    let input = signal(1, 300);
    assert_eq!(run(&mut b, &input, 100)[0], gained(&input[0], 0.75));
}

#[test]
fn an_empty_state_changes_nothing_and_a_damaged_one_is_refused() {
    let dir = Dir::new("bad-state");
    let (mut fx, mut control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);
    let damaged = PluginState { component: b"not a state".to_vec(), controller: Vec::new() };

    assert_eq!(control.set_state(&PluginState::default()), Ok(()));
    assert!(matches!(control.set_state(&damaged), Err(PluginError::State(_))));
    let input = signal(2, 200);
    assert_eq!(run(&mut fx, &input, 100)[0], gained(&input[0], 0.25));
}

#[test]
fn latency_is_the_initial_delay() {
    let dir = Dir::new("latency");
    let (fx, control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);

    assert_eq!((fx.latency(), control.latency()), (32, 32));
}

#[test]
fn set_parameter_reaches_the_processor_without_marking_an_edit() {
    let dir = Dir::new("parameter");
    let (mut fx, mut control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = woken.clone();
    control.set_edit_waker(Arc::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    }));
    let input = signal(2, 300);

    control.set_parameter(0, 0.9);

    assert_eq!(run(&mut fx, &input, 100)[0], gained(&input[0], 0.9));
    assert!(!control.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 0);
}

#[test]
fn reset_keeps_the_effect_running() {
    let dir = Dir::new("reset");
    let (mut fx, _control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);
    let input = signal(2, 200);

    fx.reset();

    assert_eq!(run(&mut fx, &input, 100)[0], gained(&input[0], 0.25));
}

#[test]
fn reset_on_the_audio_thread_leaves_the_mains_alone() {
    let dir = Dir::new("reset-thread");
    let file = install(dir.0.path(), "Gain");
    let library = unsafe { libloading::Library::new(&file) }.expect("the test effect opens");
    let (fx, _control) = open(&file, GAIN_ID, 2);
    let input = signal(2, 200);

    let mut fx = std::thread::spawn(move || {
        let mut fx = fx;
        fx.reset();
        fx
    })
    .join()
    .expect("the audio thread finishes");

    let switched = unsafe { library.get::<unsafe extern "system" fn() -> u32>(b"FMStudioTestOffThreadPower") };
    assert_eq!(unsafe { switched.expect("the test effect counts mains changes")() }, 0);
    assert_eq!(run(&mut fx, &input, 100)[0], gained(&input[0], 0.25));
}

#[test]
fn clearing_the_tail_silences_what_the_last_block_left_behind() {
    let dir = Dir::new("tail");
    let (mut fx, control) = open(&install(dir.0.path(), "Tail"), TAIL_ID, 2);
    let ones = vec![vec![1.0; 64]; 2];
    let silence = vec![vec![0.0; 64]; 2];
    run(&mut fx, &ones, 64);

    control.clear_tail();
    fx.reset();

    assert!(run(&mut fx, &silence, 64).iter().flatten().all(|&x| x == 0.0));
}

#[test]
fn the_tail_left_by_the_last_block_plays_without_clearing() {
    let dir = Dir::new("tail-kept");
    let (mut fx, _control) = open(&install(dir.0.path(), "Tail"), TAIL_ID, 2);
    let ones = vec![vec![1.0; 64]; 2];
    let silence = vec![vec![0.0; 64]; 2];
    run(&mut fx, &ones, 64);

    fx.reset();

    assert_eq!(run(&mut fx, &silence, 64)[0][0], 1.0);
}

#[test]
fn an_effect_without_an_editor_says_so() {
    let dir = Dir::new("editor");
    let (_fx, mut control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);

    assert!(!control.has_editor());
    assert_eq!(control.open_editor(EditorParent { handle: 0, top: 0 }), Err(PluginError::NoEditor));
    assert!(!control.editor_open());
}

#[test]
fn an_effect_window_sits_inside_the_host_below_the_header_at_its_size() {
    let dir = Dir::new("editor-placed");
    let (_fx, mut control) = open(&install(dir.0.path(), "Window"), WINDOWED_ID, 2);
    let parent = Parent::new();

    let opened = control.open_editor(parent.at(30));

    assert_eq!(opened, Ok((240, 120)));
    assert_eq!(parent.placed(), Some((0, 30, 240, 120)));
    assert_eq!(control.editor_size(), Some((240, 120)));
    assert_eq!(control.take_editor_resized(), None);
}

#[test]
fn a_size_the_effect_asks_for_is_reported_once_and_wakes_the_host() {
    let dir = Dir::new("editor-request");
    let file = install(dir.0.path(), "Window");
    let library = unsafe { libloading::Library::new(&file) }.expect("the test effect opens");
    let (_fx, mut control) = open(&file, WINDOWED_ID, 2);
    let parent = Parent::new();
    control.open_editor(parent.at(0)).expect("the window opens");
    let woken = counted(&mut control);
    let size_window = unsafe { library.get::<unsafe extern "system" fn(i32, i32) -> isize>(b"FMStudioTestSizeWindow") };

    let answer = unsafe { size_window.expect("the test effect asks for sizes")(300, 200) };

    assert_eq!(answer, 1);
    assert_eq!(control.take_editor_resized(), Some((300, 200)));
    assert_eq!(control.take_editor_resized(), None);
    assert_eq!(parent.placed(), Some((0, 0, 300, 200)));
    assert_eq!(woken.load(Ordering::Relaxed), 1);
    assert!(!control.take_edited());
}

fn pump() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
    // SAFETY: MSG is a plain C struct; PeekMessageW fills it before DispatchMessageW reads it.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
        unsafe { DispatchMessageW(&msg) };
    }
}

#[test]
fn a_size_the_effect_asks_for_off_the_window_thread_never_waits_for_the_window_thread() {
    let dir = Dir::new("editor-request-off-thread");
    let file = install(dir.0.path(), "Window");
    let library = unsafe { libloading::Library::new(&file) }.expect("the test effect opens");
    let (_fx, mut control) = open(&file, WINDOWED_ID, 2);
    let parent = Parent::new();
    control.open_editor(parent.at(0)).expect("the window opens");
    let size_window = unsafe { library.get::<unsafe extern "system" fn(i32, i32) -> isize>(b"FMStudioTestSizeWindow") };
    let size_window = *size_window.expect("the test effect asks for sizes");
    let (sent, answered) = mpsc::channel();

    std::thread::spawn(move || sent.send(unsafe { size_window(300, 200) }));
    let answer = answered.recv_timeout(Duration::from_secs(10));
    pump();

    assert_eq!(answer, Ok(1));
    assert_eq!(control.take_editor_resized(), Some((300, 200)));
    assert_eq!(parent.placed(), Some((0, 0, 300, 200)));
}

#[test]
fn closing_the_host_window_closes_the_effect_window() {
    let dir = Dir::new("editor-host-closed");
    let (_fx, mut control) = open(&install(dir.0.path(), "Window"), WINDOWED_ID, 2);
    let parent = Parent::new();
    control.open_editor(parent.at(0)).expect("the window opens");

    parent.close();

    assert!(!control.editor_open());
    assert_eq!(control.editor_size(), None);
}

#[test]
fn each_program_changes_the_output_and_marks_an_edit() {
    let dir = Dir::new("programs");
    let (mut fx, mut control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);
    let woken = counted(&mut control);
    let input = signal(2, 300);
    control.set_parameter(0, 0.9);

    assert_eq!(control.factory_presets(), ["Default", "Quiet", "Loud"]);
    for (index, gain) in [0.25, 0.1, 0.75].into_iter().enumerate() {
        assert_eq!(control.load_factory_preset(index), Ok(()));
        assert!(control.take_edited());
        assert_eq!(run(&mut fx, &input, 100)[0], gained(&input[0], gain), "program {index}");
    }
    assert_eq!(woken.load(Ordering::Relaxed), 3);
    assert!(matches!(control.load_factory_preset(3), Err(PluginError::State(_))));
}

#[test]
fn a_saved_program_brings_back_the_settings_as_a_chunk_or_as_parameters() {
    let dir = Dir::new("preset");
    for (name, id, magic) in [("Gain", GAIN_ID, b"FPCh"), ("Legacy Gain", LEGACY_ID, b"FxCk")] {
        let (mut fx, mut control) = open(&install(dir.0.path(), name), id, 1);
        let input = signal(1, 300);
        control.set_parameter(0, 0.6);
        let saved = control.save_preset().expect("the preset saves");
        let before = run(&mut fx, &input, 100);
        control.set_parameter(0, 0.1);
        let woken = counted(&mut control);

        let loaded = control.load_preset(&saved);

        assert_eq!(loaded, Ok(()), "{name}");
        assert!(control.take_edited(), "{name}");
        assert_eq!(woken.load(Ordering::Relaxed), 1, "{name}");
        assert_eq!(run(&mut fx, &input, 100), before, "{name}");
        assert_eq!(&saved[8..12], magic, "{name}");
    }
}

#[test]
fn a_damaged_or_foreign_program_is_refused() {
    let dir = Dir::new("preset-refused");
    let (_a, mut gain) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);
    let (mut fx, mut legacy) = open(&install(dir.0.path(), "Legacy Gain"), LEGACY_ID, 1);
    let saved = gain.save_preset().expect("the preset saves");

    assert_eq!(legacy.load_preset(&saved), Err(foreign()));
    assert_eq!(legacy.load_preset(b"CcnK"), Err(damaged()));
    assert!(!legacy.take_edited());
    let input = signal(1, 300);
    assert_eq!(run(&mut fx, &input, 100)[0], gained(&input[0], 0.25));
}

#[test]
fn a_missing_file_or_unknown_class_is_reported() {
    let dir = Dir::new("errors");
    let file = install(dir.0.path(), "Gain");
    let missing = dir.0.path().join("Gone.dll");
    let failed = |path: &Path, class_id: &str| load(path, class_id, ProcessMode::Realtime, RATE, 2, MAX_BLOCK).err();

    assert_eq!(failed(&missing, GAIN_ID), Some(PluginError::Missing(missing.clone())));
    assert_eq!(failed(&file, "00000001"), Some(PluginError::NoClass("00000001".into())));
    assert_eq!(failed(&file, "not a class"), Some(PluginError::NoClass("not a class".into())));
    assert_eq!(scan(&missing), Err(PluginError::Missing(missing)));
}

#[test]
fn a_dll_that_is_not_a_plugin_is_refused() {
    let dir = Dir::new("not-plugin");
    let file = dir.0.path().join("helper.dll");
    fs::write(&file, b"MZ but not really").unwrap();

    assert!(matches!(scan(&file), Err(PluginError::Load(_))));
}

#[test]
fn the_built_test_effect_passes_the_precheck() {
    let dir = Dir::new("precheck");

    assert_eq!(precheck(&install(dir.0.path(), "Gain")), Precheck::Scan);
}

#[test]
fn processing_does_not_allocate_on_the_calling_thread() {
    let dir = Dir::new("alloc");
    let files = [("Gain", GAIN_ID), ("Wide Gain", WIDE_ID), ("Legacy Gain", LEGACY_ID)];
    let mut effects: Vec<_> = files.iter().map(|(name, id)| open(&install(dir.0.path(), name), id, 2)).collect();
    let mut planar = Planar::new(2, MAX_BLOCK);

    let before = ALLOCATIONS.with(Cell::get);
    for (fx, _control) in &mut effects {
        for _ in 0..100 {
            fx.process(&mut planar);
        }
        fx.reset();
    }
    let after = ALLOCATIONS.with(Cell::get);

    assert_eq!(after, before);
}

#[test]
fn the_public_plugin_api_loads_a_dll() {
    let dir = Dir::new("public");
    let file = install(dir.0.path(), "Gain");

    let plugin = Plugin::load(&file, GAIN_ID, ProcessMode::Realtime, RATE, 2, MAX_BLOCK).expect("loads");

    assert_eq!(plugin.info().name, "FM Studio Test Gain");
    assert_eq!(plugin.latency(), 32);
    let (mut fx, _control) = plugin.split();
    let mut planar = Planar::new(2, 64);
    planar.channel_mut(0).fill(0.5);
    fx.process(&mut planar);
    assert_eq!(planar.channel(0)[0], 0.25);
}

#[test]
fn the_parameters_carry_the_name_label_and_display_the_effect_gives() {
    let dir = Dir::new("parameters");
    let (_fx, mut control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);

    control.set_parameter(0, 0.5);

    let gain = PluginParameter { id: 0, name: "Gain".into(), unit: "x".into(), steps: 0, value: 0.5, text: "0.5".into() };
    assert_eq!(control.parameters(), vec![gain]);
}

#[test]
fn reading_a_parameter_follows_a_set() {
    let dir = Dir::new("parameter-read");
    let (_fx, mut control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);
    let mut gain = control.parameters().remove(0);

    control.set_parameter(0, 0.75);
    control.read_parameter(&mut gain);

    assert_eq!((gain.value, gain.text.as_str()), (0.75, "0.75"));
}

#[test]
fn marking_an_edit_is_taken_once_and_wakes_the_host() {
    let dir = Dir::new("mark-edit");
    let (_fx, mut control) = open(&install(dir.0.path(), "Gain"), GAIN_ID, 2);
    let woken = counted(&mut control);

    control.mark_edited();

    assert_eq!((control.take_edited(), control.take_edited(), woken.load(Ordering::Relaxed)), (true, false, 1));
}
