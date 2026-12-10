use std::ffi::c_void;

pub const MAGIC: i32 = i32::from_be_bytes(*b"VstP");
pub const HOST_VERSION: isize = 2400;

pub type HostCallback = unsafe extern "C" fn(*mut AEffect, i32, i32, isize, *mut c_void, f32) -> isize;
pub type Dispatcher = unsafe extern "C" fn(*mut AEffect, i32, i32, isize, *mut c_void, f32) -> isize;
pub type Process = unsafe extern "C" fn(*mut AEffect, *mut *mut f32, *mut *mut f32, i32);
pub type ProcessWide = unsafe extern "C" fn(*mut AEffect, *mut *mut f64, *mut *mut f64, i32);
pub type SetParameter = unsafe extern "C" fn(*mut AEffect, i32, f32);
pub type GetParameter = unsafe extern "C" fn(*mut AEffect, i32) -> f32;
pub type Entry = unsafe extern "C" fn(HostCallback) -> *mut AEffect;

#[repr(C)]
pub struct AEffect {
    pub magic: i32,
    pub dispatcher: Option<Dispatcher>,
    pub process: Option<Process>,
    pub set_parameter: Option<SetParameter>,
    pub get_parameter: Option<GetParameter>,
    pub programs: i32,
    pub parameters: i32,
    pub inputs: i32,
    pub outputs: i32,
    pub flags: i32,
    pub host_data: isize,
    pub _host_spare: isize,
    pub initial_delay: i32,
    pub _qualities: [i32; 2],
    pub _io_ratio: f32,
    pub object: *mut c_void,
    pub _user: *mut c_void,
    pub unique_id: i32,
    pub version: i32,
    pub process_replacing: Option<Process>,
    pub process_wide: Option<ProcessWide>,
    pub _future: [u8; 56],
}

pub mod flag {
    pub const EDITOR: i32 = 1;
    pub const REPLACING: i32 = 1 << 4;
    pub const CHUNKS: i32 = 1 << 5;
    pub const INSTRUMENT: i32 = 1 << 8;
    pub const WIDE_REPLACING: i32 = 1 << 12;
}

pub mod op {
    pub const OPEN: i32 = 0;
    pub const CLOSE: i32 = 1;
    pub const SET_PROGRAM: i32 = 2;
    pub const GET_PROGRAM: i32 = 3;
    pub const GET_PROGRAM_NAME: i32 = 5;
    pub const GET_PARAM_LABEL: i32 = 6;
    pub const GET_PARAM_DISPLAY: i32 = 7;
    pub const GET_PARAM_NAME: i32 = 8;
    pub const SET_RATE: i32 = 10;
    pub const SET_BLOCK: i32 = 11;
    pub const POWER: i32 = 12;
    pub const EDITOR_RECT: i32 = 13;
    pub const EDITOR_OPEN: i32 = 14;
    pub const EDITOR_CLOSE: i32 = 15;
    pub const EDITOR_IDLE: i32 = 19;
    pub const GET_CHUNK: i32 = 23;
    pub const SET_CHUNK: i32 = 24;
    pub const GET_PROGRAM_NAME_INDEXED: i32 = 29;
    pub const CATEGORY: i32 = 35;
    pub const EFFECT_NAME: i32 = 45;
    pub const VENDOR: i32 = 47;
    pub const PRODUCT: i32 = 48;
    pub const VENDOR_VERSION: i32 = 49;
    pub const VENDOR_SPECIFIC: i32 = 50;
    pub const NEXT_IN_SHELL: i32 = 70;
    pub const START: i32 = 71;
    pub const STOP: i32 = 72;
    pub const PRECISION: i32 = 77;
}

pub mod host_op {
    pub const AUTOMATE: i32 = 0;
    pub const VERSION: i32 = 1;
    pub const CURRENT_ID: i32 = 2;
    pub const IDLE: i32 = 3;
    pub const TIME: i32 = 7;
    pub const IO_CHANGED: i32 = 13;
    pub const SIZE_WINDOW: i32 = 15;
    pub const RATE: i32 = 16;
    pub const BLOCK: i32 = 17;
    pub const PROCESS_LEVEL: i32 = 23;
    pub const VENDOR: i32 = 32;
    pub const PRODUCT: i32 = 33;
    pub const VENDOR_VERSION: i32 = 34;
    pub const CAN_DO: i32 = 37;
    pub const LANGUAGE: i32 = 38;
    pub const UPDATE_DISPLAY: i32 = 42;
    pub const BEGIN_EDIT: i32 = 43;
    pub const END_EDIT: i32 = 44;
}

pub mod category {
    pub const INSTRUMENT: isize = 2;
    pub const SHELL: isize = 10;
}

pub mod level {
    pub const REALTIME: isize = 2;
    pub const OFFLINE: isize = 4;
}

pub mod precision {
    pub const SINGLE: isize = 0;
    pub const DOUBLE: isize = 1;
}

pub const ENGLISH: isize = 1;

pub mod time {
    pub const PLAYING: i32 = 1 << 1;
    pub const PPQ_VALID: i32 = 1 << 9;
    pub const TEMPO_VALID: i32 = 1 << 10;
    pub const BARS_VALID: i32 = 1 << 11;
    pub const SIGNATURE_VALID: i32 = 1 << 13;
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TimeInfo {
    pub sample_pos: f64,
    pub sample_rate: f64,
    pub _nanoseconds: f64,
    pub ppq_pos: f64,
    pub tempo: f64,
    pub bar_start: f64,
    pub _cycle: [f64; 2],
    pub numerator: i32,
    pub denominator: i32,
    pub _smpte: [i32; 2],
    pub _samples_to_clock: i32,
    pub flags: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Rect {
    pub top: i16,
    pub left: i16,
    pub bottom: i16,
    pub right: i16,
}
