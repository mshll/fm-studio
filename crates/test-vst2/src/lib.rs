#![cfg(target_os = "windows")]

#[path = "../../engine/src/plugin/vst2/abi.rs"]
pub mod abi;

use abi::{AEffect, HostCallback, MAGIC, Rect, flag, host_op, op, precision};
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::thread::{self, ThreadId};

const GAIN: i32 = i32::from_be_bytes(*b"FMsG");
const WIDE: i32 = i32::from_be_bytes(*b"FMsW");
const LEGACY: i32 = i32::from_be_bytes(*b"FMsL");
const SYNTH: i32 = i32::from_be_bytes(*b"FMsS");
const SHELL: i32 = i32::from_be_bytes(*b"FMsH");
const SILENT: i32 = i32::from_be_bytes(*b"FMsO");
const IDLE: i32 = i32::from_be_bytes(*b"FMsP");
const WINDOWED: i32 = i32::from_be_bytes(*b"FMsE");
const TAIL: i32 = i32::from_be_bytes(*b"FMsT");
const SHELL_PLUGINS: [(i32, &str); 3] = [(GAIN, "FM Studio Test Gain"), (SYNTH, "FM Studio Test Synth"), (SILENT, "FM Studio Test Silent")];
const DEFAULT_GAIN: f32 = 0.25;
const PROGRAMS: [(&str, f32); 3] = [("Default", DEFAULT_GAIN), ("Quiet", 0.1), ("Loud", 0.75)];
const EDITOR_RECT: Rect = Rect { top: 0, left: 0, bottom: 120, right: 240 };
const DELAY: i32 = 32;
const VERSION: isize = 0x0001_0203;
const EFFECT_CATEGORY: isize = 1;
const SYNTH_CATEGORY: isize = 2;
const SHELL_CATEGORY: isize = 10;
const MODULE_FROM_ADDRESS: u32 = 0x4;
const MODULE_UNCHANGED_REFCOUNT: u32 = 0x2;

static OFF_THREAD_POWER: AtomicU32 = AtomicU32::new(0);
static EDITOR: AtomicPtr<AEffect> = AtomicPtr::new(ptr::null_mut());

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut *mut c_void) -> i32;
    fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Gain,
    Wide,
    Legacy,
    Synth,
    Shell,
    Silent,
    Idle,
    Windowed,
    Tail,
}

impl Kind {
    fn id(self) -> i32 {
        match self {
            Kind::Gain => GAIN,
            Kind::Wide => WIDE,
            Kind::Legacy => LEGACY,
            Kind::Synth => SYNTH,
            Kind::Shell => SHELL,
            Kind::Silent => SILENT,
            Kind::Idle => IDLE,
            Kind::Windowed => WINDOWED,
            Kind::Tail => TAIL,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Gain => "FM Studio Test Gain",
            Kind::Wide => "FM Studio Test Wide Gain",
            Kind::Legacy => "FM Studio Test Legacy Gain",
            Kind::Synth => "FM Studio Test Synth",
            Kind::Shell => "FM Studio Test Shell",
            Kind::Silent => "FM Studio Test Silent",
            Kind::Idle => "FM Studio Test Idle",
            Kind::Windowed => "FM Studio Test Windowed",
            Kind::Tail => "FM Studio Test Tail",
        }
    }

    fn channels(self) -> (i32, i32) {
        match self {
            Kind::Gain | Kind::Wide | Kind::Idle | Kind::Windowed | Kind::Tail => (2, 2),
            Kind::Silent => (2, 0),
            Kind::Legacy => (1, 1),
            Kind::Synth => (0, 2),
            Kind::Shell => (0, 0),
        }
    }

    fn flags(self) -> i32 {
        match self {
            Kind::Gain => flag::REPLACING | flag::CHUNKS,
            Kind::Silent | Kind::Tail => flag::REPLACING,
            Kind::Wide => flag::WIDE_REPLACING,
            Kind::Legacy | Kind::Shell | Kind::Idle => 0,
            Kind::Synth => flag::REPLACING | flag::INSTRUMENT,
            Kind::Windowed => flag::REPLACING | flag::EDITOR,
        }
    }

    fn category(self) -> isize {
        match self {
            Kind::Synth => SYNTH_CATEGORY,
            Kind::Shell => SHELL_CATEGORY,
            Kind::Gain | Kind::Wide | Kind::Legacy | Kind::Silent | Kind::Idle | Kind::Windowed | Kind::Tail => EFFECT_CATEGORY,
        }
    }

    fn from_id(id: i32) -> Option<Kind> {
        [Kind::Gain, Kind::Wide, Kind::Legacy, Kind::Synth, Kind::Silent].into_iter().find(|kind| kind.id() == id)
    }

    fn from_file() -> Kind {
        let name = module_file();
        [
            ("Shell", Kind::Shell),
            ("Wide", Kind::Wide),
            ("Legacy", Kind::Legacy),
            ("Synth", Kind::Synth),
            ("Silent", Kind::Silent),
            ("Idle", Kind::Idle),
            ("Window", Kind::Windowed),
            ("Tail", Kind::Tail),
        ]
        .into_iter()
        .find(|(word, _)| name.contains(word))
        .map_or(Kind::Gain, |(_, kind)| kind)
    }
}

fn module_file() -> String {
    let mut module = ptr::null_mut();
    let flags = MODULE_FROM_ADDRESS | MODULE_UNCHANGED_REFCOUNT;
    let address: extern "C" fn(HostCallback) -> *mut AEffect = VSTPluginMain;
    if unsafe { GetModuleHandleExW(flags, (address as *const ()).cast(), &mut module) } == 0 {
        return String::new();
    }
    let mut name = [0u16; 1024];
    let len = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
    String::from_utf16_lossy(&name[..len.min(name.len())])
}

#[repr(C)]
struct Plugin {
    effect: AEffect,
    host: HostCallback,
    kind: Kind,
    gain: f32,
    program: i32,
    precision: isize,
    powered: bool,
    chunk: [u8; 4],
    rect: Rect,
    shell_next: usize,
    opener: ThreadId,
    held: [f32; 2],
}

fn plugin<'a>(effect: *mut AEffect) -> &'a mut Plugin {
    unsafe { &mut *effect.cast::<Plugin>() }
}

fn write_text(data: *mut c_void, text: &str) -> isize {
    let bytes = text.as_bytes();
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast::<u8>(), bytes.len());
        *data.cast::<u8>().add(bytes.len()) = 0;
    }
    1
}

unsafe extern "C" fn dispatcher(effect: *mut AEffect, opcode: i32, index: i32, value: isize, data: *mut c_void, _opt: f32) -> isize {
    let plugin = plugin(effect);
    match opcode {
        op::CLOSE => {
            drop(unsafe { Box::from_raw(effect.cast::<Plugin>()) });
            1
        }
        op::SET_PROGRAM => {
            if let Some(&(_, gain)) = usize::try_from(value).ok().and_then(|p| PROGRAMS.get(p)) {
                plugin.program = value as i32;
                plugin.gain = gain;
            }
            0
        }
        op::GET_PROGRAM => plugin.program as isize,
        op::GET_PROGRAM_NAME => write_text(data, PROGRAMS[plugin.program as usize].0),
        op::GET_PROGRAM_NAME_INDEXED => match usize::try_from(index).ok().and_then(|p| PROGRAMS.get(p)) {
            Some((name, _)) => write_text(data, name),
            None => 0,
        },
        op::EDITOR_RECT if plugin.kind == Kind::Windowed => {
            unsafe { *data.cast::<*mut Rect>() = &mut plugin.rect };
            1
        }
        op::EDITOR_OPEN if plugin.kind == Kind::Windowed => {
            EDITOR.store(effect, Ordering::Release);
            1
        }
        op::EDITOR_CLOSE if plugin.kind == Kind::Windowed => {
            EDITOR.store(ptr::null_mut(), Ordering::Release);
            1
        }
        op::POWER => {
            if thread::current().id() != plugin.opener {
                OFF_THREAD_POWER.fetch_add(1, Ordering::AcqRel);
            }
            plugin.powered = value != 0;
            plugin.held = [0.0; 2];
            0
        }
        op::PRECISION => {
            plugin.precision = value;
            1
        }
        op::GET_CHUNK => {
            plugin.chunk = plugin.gain.to_le_bytes();
            unsafe { *data.cast::<*mut u8>() = plugin.chunk.as_mut_ptr() };
            plugin.chunk.len() as isize
        }
        op::SET_CHUNK if value == 4 => {
            let mut bytes = [0u8; 4];
            unsafe { ptr::copy_nonoverlapping(data.cast::<u8>(), bytes.as_mut_ptr(), 4) };
            plugin.gain = f32::from_le_bytes(bytes);
            unsafe { (plugin.host)(effect, host_op::AUTOMATE, 0, 0, ptr::null_mut(), 0.0) };
            1
        }
        op::GET_PARAM_NAME if index == 0 => write_text(data, "Gain"),
        op::GET_PARAM_LABEL if index == 0 => write_text(data, "x"),
        op::GET_PARAM_DISPLAY if index == 0 => write_text(data, &format!("{:.2}", plugin.gain)),
        op::CATEGORY => plugin.kind.category(),
        op::EFFECT_NAME => write_text(data, plugin.kind.name()),
        op::VENDOR => write_text(data, "FM Studio"),
        op::PRODUCT => write_text(data, "FM Studio Test Effects"),
        op::VENDOR_VERSION => VERSION,
        op::NEXT_IN_SHELL if plugin.kind == Kind::Shell => match SHELL_PLUGINS.get(plugin.shell_next) {
            Some(&(id, name)) => {
                plugin.shell_next += 1;
                write_text(data, name);
                id as isize
            }
            None => 0,
        },
        _ => 0,
    }
}

unsafe extern "C" fn set_parameter(effect: *mut AEffect, index: i32, value: f32) {
    if index == 0 {
        plugin(effect).gain = value;
    }
}

unsafe extern "C" fn get_parameter(effect: *mut AEffect, index: i32) -> f32 {
    if index == 0 { plugin(effect).gain } else { 0.0 }
}

fn channels<'a, T>(buffers: *mut *mut T, count: i32, frames: i32) -> Vec<&'a mut [T]> {
    (0..count as usize).map(|c| unsafe { std::slice::from_raw_parts_mut(*buffers.add(c), frames as usize) }).collect()
}

fn factor(plugin: &Plugin) -> f32 {
    if plugin.powered { plugin.gain * 2.0 } else { 0.0 }
}

unsafe extern "C" fn process_replacing(effect: *mut AEffect, inputs: *mut *mut f32, outputs: *mut *mut f32, frames: i32) {
    let plugin = plugin(effect);
    let gain = factor(plugin);
    let inputs = channels(inputs, plugin.effect.inputs, frames);
    if plugin.kind == Kind::Tail {
        for ((output, input), held) in channels(outputs, plugin.effect.outputs, frames).into_iter().zip(inputs).zip(&mut plugin.held) {
            for (out, x) in output.iter_mut().zip(input.iter()) {
                *out = std::mem::replace(held, *x);
            }
        }
        return;
    }
    for (output, input) in channels(outputs, plugin.effect.outputs, frames).into_iter().zip(inputs) {
        for (out, x) in output.iter_mut().zip(input.iter()) {
            *out = x * gain;
        }
    }
}

unsafe extern "C" fn process_accumulating(effect: *mut AEffect, inputs: *mut *mut f32, outputs: *mut *mut f32, frames: i32) {
    let plugin = plugin(effect);
    let gain = factor(plugin);
    let inputs = channels(inputs, plugin.effect.inputs, frames);
    for (output, input) in channels(outputs, plugin.effect.outputs, frames).into_iter().zip(inputs) {
        for (out, x) in output.iter_mut().zip(input.iter()) {
            *out += x * gain;
        }
    }
}

unsafe extern "C" fn process_wide(effect: *mut AEffect, inputs: *mut *mut f64, outputs: *mut *mut f64, frames: i32) {
    let plugin = plugin(effect);
    let gain = if plugin.precision == precision::DOUBLE { f64::from(factor(plugin)) } else { 0.0 };
    let inputs = channels(inputs, plugin.effect.inputs, frames);
    for (output, input) in channels(outputs, plugin.effect.outputs, frames).into_iter().zip(inputs) {
        for (out, x) in output.iter_mut().zip(input.iter()) {
            *out = x * gain;
        }
    }
}

#[unsafe(export_name = "FMStudioTestOffThreadPower")]
extern "system" fn off_thread_power() -> u32 {
    OFF_THREAD_POWER.load(Ordering::Acquire)
}

#[unsafe(export_name = "FMStudioTestSizeWindow")]
extern "system" fn size_window(width: i32, height: i32) -> isize {
    let effect = EDITOR.load(Ordering::Acquire);
    if effect.is_null() {
        return 0;
    }
    unsafe { (plugin(effect).host)(effect, host_op::SIZE_WINDOW, width, height as isize, ptr::null_mut(), 0.0) }
}

#[unsafe(no_mangle)]
pub extern "C" fn VSTPluginMain(host: HostCallback) -> *mut AEffect {
    let current = unsafe { host(ptr::null_mut(), host_op::CURRENT_ID, 0, 0, ptr::null_mut(), 0.0) } as i32;
    let kind = Kind::from_id(current).unwrap_or_else(Kind::from_file);
    let (inputs, outputs) = kind.channels();
    let wide = kind == Kind::Wide;
    let processes = kind != Kind::Idle;
    let plugin = Box::new(Plugin {
        effect: AEffect {
            magic: MAGIC,
            dispatcher: Some(dispatcher),
            process: if processes { Some(process_accumulating) } else { None },
            set_parameter: Some(set_parameter),
            get_parameter: Some(get_parameter),
            programs: PROGRAMS.len() as i32,
            parameters: 1,
            inputs,
            outputs,
            flags: kind.flags(),
            host_data: 0,
            _host_spare: 0,
            initial_delay: if kind == Kind::Gain { DELAY } else { 0 },
            _qualities: [0; 2],
            _io_ratio: 1.0,
            object: ptr::null_mut(),
            _user: ptr::null_mut(),
            unique_id: kind.id(),
            version: 1,
            process_replacing: if wide || !processes { None } else { Some(process_replacing) },
            process_wide: if wide { Some(process_wide) } else { None },
            _future: [0; 56],
        },
        host,
        kind,
        gain: DEFAULT_GAIN,
        program: 0,
        precision: precision::SINGLE,
        powered: false,
        chunk: [0; 4],
        rect: EDITOR_RECT,
        shell_next: 0,
        opener: thread::current().id(),
        held: [0.0; 2],
    });
    Box::into_raw(plugin).cast::<AEffect>()
}
