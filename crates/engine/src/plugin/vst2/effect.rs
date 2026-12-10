use super::super::module::enter_com;
use super::super::{PluginError, PluginInfo};
use super::abi::{AEffect, Entry, MAGIC, Process, ProcessWide, Rect, category, flag, op};
use super::callback::{Shared, callback};
use libloading::Library;
use libloading::os::windows::{self, LOAD_WITH_ALTERED_SEARCH_PATH};
use std::ffi::c_void;
use std::path::Path;
use std::ptr;

const TEXT: usize = 256;
const SHELL_LIMIT: usize = 4096;

pub(super) struct Effect {
    effect: *mut AEffect,
    started: bool,
    // WARNING: fields drop in this order; the plugin may call back into `shared` until it closes, and its code lives in `_library`.
    shared: Box<Shared>,
    _library: Library,
}

fn load_error(e: impl std::fmt::Display) -> PluginError {
    PluginError::Load(format!("the plugin could not be loaded ({e})"))
}

fn not_vst2() -> PluginError {
    PluginError::Load("not a VST2 plugin".into())
}

fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
}

pub(super) fn class_id(id: i32) -> String {
    format!("{:08X}", u32::from_ne_bytes(id.to_ne_bytes()))
}

pub(super) fn parse_class_id(hex: &str) -> Option<i32> {
    if hex.len() != 8 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().map(|id| i32::from_ne_bytes(id.to_ne_bytes()))
}

fn version_text(version: i32) -> String {
    if version >= 0x10000 { format!("{}.{}.{}", version >> 16, (version >> 8) & 0xFF, version & 0xFF) } else { version.to_string() }
}

impl Effect {
    pub(super) fn open(path: &Path, shared: Box<Shared>) -> Result<Effect, PluginError> {
        enter_com();
        if !path.exists() {
            return Err(PluginError::Missing(path.to_path_buf()));
        }
        let path = std::path::absolute(path).map_err(load_error)?;
        // SAFETY: loading runs the library's start-up code, which is what loading a plugin means; the altered search path lets it find DLLs beside it.
        let library =
            Library::from(unsafe { windows::Library::load_with_flags(&path, LOAD_WITH_ALTERED_SEARCH_PATH) }.map_err(load_error)?);
        // SAFETY: both names are the VST2 entry, which takes the host callback and returns the effect.
        let entry = unsafe { library.get::<Entry>(b"VSTPluginMain").or_else(|_| library.get::<Entry>(b"main")) }
            .map(|entry| *entry)
            .map_err(|_| not_vst2())?;
        // SAFETY: `library` stays loaded for as long as the copied entry pointer is used.
        let effect = shared.enter(|| unsafe { entry(callback) });
        if effect.is_null() {
            return Err(PluginError::Load("the plugin failed to start".into()));
        }
        // SAFETY: a non-null entry result points at the plugin's effect struct, whose first field is the magic.
        if unsafe { (*effect).magic } != MAGIC {
            return Err(not_vst2());
        }
        // SAFETY: the effect is a valid VST2 effect, and VST2 reserves this field for the host.
        unsafe { (*effect).host_data = ptr::from_ref::<Shared>(&shared) as isize };
        let effect = Effect { effect, started: false, shared, _library: library };
        effect.call(op::OPEN);
        Ok(effect)
    }

    pub(super) fn dispatch(&self, opcode: i32, index: i32, value: isize, data: *mut c_void, opt: f32) -> isize {
        // SAFETY: the effect stays open while `self` lives, and each caller passes the arguments VST2 defines for the opcode.
        match unsafe { (*self.effect).dispatcher } {
            Some(dispatcher) => unsafe { dispatcher(self.effect, opcode, index, value, data, opt) },
            None => 0,
        }
    }

    pub(super) fn call(&self, opcode: i32) -> isize {
        self.dispatch(opcode, 0, 0, ptr::null_mut(), 0.0)
    }

    pub(super) fn raw(&self) -> *mut AEffect {
        self.effect
    }

    fn fields(&self) -> &AEffect {
        // SAFETY: the plugin owns the struct and keeps it alive until it is closed in `drop`.
        unsafe { &*self.effect }
    }

    pub(super) fn shared(&self) -> &Shared {
        &self.shared
    }

    pub(super) fn has(&self, flag: i32) -> bool {
        self.fields().flags & flag != 0
    }

    pub(super) fn unique_id(&self) -> i32 {
        self.fields().unique_id
    }

    pub(super) fn inputs(&self) -> usize {
        usize::try_from(self.fields().inputs).unwrap_or(0)
    }

    pub(super) fn outputs(&self) -> usize {
        usize::try_from(self.fields().outputs).unwrap_or(0)
    }

    pub(super) fn programs(&self) -> i32 {
        self.fields().programs
    }

    pub(super) fn parameters(&self) -> i32 {
        self.fields().parameters.max(0)
    }

    pub(super) fn process(&self) -> Option<Process> {
        self.fields().process
    }

    pub(super) fn process_replacing(&self) -> Option<Process> {
        self.fields().process_replacing.filter(|_| self.has(flag::REPLACING))
    }

    pub(super) fn process_wide(&self) -> Option<ProcessWide> {
        self.fields().process_wide.filter(|_| self.has(flag::WIDE_REPLACING))
    }

    pub(super) fn parameter(&self, index: i32) -> f32 {
        match self.fields().get_parameter {
            Some(get) => unsafe { get(self.effect, index) },
            None => 0.0,
        }
    }

    pub(super) fn set_parameter(&self, index: i32, value: f32) {
        if let Some(set) = self.fields().set_parameter {
            unsafe { set(self.effect, index, value) };
        }
    }

    fn text(&self, opcode: i32) -> String {
        self.text_at(opcode, 0)
    }

    pub(super) fn text_at(&self, opcode: i32, index: i32) -> String {
        let mut buffer = [0u8; TEXT];
        self.dispatch(opcode, index, 0, buffer.as_mut_ptr().cast(), 0.0);
        text(&buffer)
    }

    pub(super) fn is_shell(&self) -> bool {
        self.call(op::CATEGORY) == category::SHELL
    }

    pub(super) fn is_instrument(&self) -> bool {
        self.has(flag::INSTRUMENT) || self.call(op::CATEGORY) == category::INSTRUMENT
    }

    pub(super) fn shell_plugins(&self) -> Vec<(i32, String)> {
        let mut found = Vec::new();
        while found.len() < SHELL_LIMIT {
            let mut buffer = [0u8; TEXT];
            match self.dispatch(op::NEXT_IN_SHELL, 0, 0, buffer.as_mut_ptr().cast(), 0.0) {
                0 => break,
                id => found.push((id as i32, text(&buffer))),
            }
        }
        found
    }

    pub(super) fn info(&self, path: &Path, listed: &str) -> PluginInfo {
        let stem = || path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let name = [listed.to_owned(), self.text(op::EFFECT_NAME), self.text(op::PRODUCT)]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or_else(stem);
        let version = self.version();
        PluginInfo {
            path: path.to_path_buf(),
            class_id: class_id(self.unique_id()),
            name,
            vendor: self.text(op::VENDOR),
            version: version_text(version),
        }
    }

    pub(super) fn version(&self) -> i32 {
        match self.call(op::VENDOR_VERSION) as i32 {
            0 => self.fields().version,
            version => version,
        }
    }

    pub(super) fn start(&mut self, rate: u32, block: usize, precision: isize) {
        self.dispatch(op::SET_RATE, 0, 0, ptr::null_mut(), rate as f32);
        self.dispatch(op::SET_BLOCK, 0, isize::try_from(block).unwrap_or(isize::MAX), ptr::null_mut(), 0.0);
        self.dispatch(op::PRECISION, 0, precision, ptr::null_mut(), 0.0);
        self.resume();
        self.started = true;
        self.shared.refresh_latency(self.effect);
    }

    pub(super) fn resume(&self) {
        self.dispatch(op::POWER, 0, 1, ptr::null_mut(), 0.0);
        self.call(op::START);
    }

    pub(super) fn suspend(&self) {
        self.call(op::STOP);
        self.dispatch(op::POWER, 0, 0, ptr::null_mut(), 0.0);
    }

    pub(super) fn chunk(&self, program: bool) -> Option<Vec<u8>> {
        let mut data: *mut c_void = ptr::null_mut();
        let size = self.dispatch(op::GET_CHUNK, i32::from(program), 0, (&raw mut data).cast(), 0.0);
        let size = usize::try_from(size).ok().filter(|&size| size > 0 && !data.is_null())?;
        // SAFETY: the plugin returned a buffer of `size` bytes that stays valid until its next call.
        Some(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) }.to_vec())
    }

    pub(super) fn set_chunk(&self, bytes: &[u8], program: bool) {
        let mut copy = bytes.to_vec();
        let size = isize::try_from(copy.len()).unwrap_or(isize::MAX);
        self.dispatch(op::SET_CHUNK, i32::from(program), size, copy.as_mut_ptr().cast(), 0.0);
    }

    pub(super) fn program(&self) -> i32 {
        self.call(op::GET_PROGRAM) as i32
    }

    pub(super) fn set_program(&self, program: i32) {
        self.dispatch(op::SET_PROGRAM, 0, program as isize, ptr::null_mut(), 0.0);
    }

    pub(super) fn program_name(&self) -> String {
        self.text(op::GET_PROGRAM_NAME)
    }

    pub(super) fn program_name_at(&self, index: i32) -> Option<String> {
        let mut buffer = [0u8; TEXT];
        let found = self.dispatch(op::GET_PROGRAM_NAME_INDEXED, index, -1, buffer.as_mut_ptr().cast(), 0.0) != 0;
        Some(text(&buffer)).filter(|name| found && !name.is_empty())
    }

    pub(super) fn editor_size(&self) -> Option<(i32, i32)> {
        let mut rect: *mut Rect = ptr::null_mut();
        self.dispatch(op::EDITOR_RECT, 0, 0, (&raw mut rect).cast(), 0.0);
        // SAFETY: a non-null rect points at the plugin's own rect, valid until its next call.
        let rect = unsafe { rect.as_ref() }?;
        let width = i32::from(rect.right) - i32::from(rect.left);
        let height = i32::from(rect.bottom) - i32::from(rect.top);
        (width > 0 && height > 0).then_some((width, height))
    }
}

impl Drop for Effect {
    fn drop(&mut self) {
        if self.started {
            self.suspend();
        }
        self.call(op::CLOSE);
    }
}
