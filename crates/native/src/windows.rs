use crate::{Culprit, Text};
use std::fmt::Write;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, HMODULE, HWND, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute};
use windows_sys::Win32::Storage::FileSystem::{CREATE_ALWAYS, CreateFileW, FILE_ATTRIBUTE_NORMAL, GetDiskFreeSpaceExW, WriteFile};
use windows_sys::Win32::System::Diagnostics::Debug::{
    EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER, SetUnhandledExceptionFilter,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
};

static REPORT: OnceLock<Vec<u16>> = OnceLock::new();
static PREVIOUS: OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = OnceLock::new();
static CULPRIT: OnceLock<(Vec<u16>, Culprit)> = OnceLock::new();

pub fn free_space(folder: &Path) -> io::Result<u64> {
    let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: `path` is NUL-terminated and outlives the call; the unused totals may be null.
    let done = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    if done == 0 { Err(io::Error::last_os_error()) } else { Ok(free) }
}

pub fn set_culprit(path: PathBuf, culprit: Culprit) {
    let _ = CULPRIT.set((path.as_os_str().encode_wide().chain([0]).collect(), culprit));
}

pub fn install(report: PathBuf) {
    if REPORT.set(report.as_os_str().encode_wide().chain([0]).collect()).is_err() {
        return;
    }
    // SAFETY: `on_exception` has the filter signature and only reads statics set before this call.
    let previous = unsafe { SetUnhandledExceptionFilter(Some(on_exception)) };
    PREVIOUS.get_or_init(|| previous);
}

unsafe extern "system" fn on_exception(info: *const EXCEPTION_POINTERS) -> i32 {
    // SAFETY: the system passes a valid EXCEPTION_POINTERS whose record outlives the filter.
    let record = unsafe { &*(*info).ExceptionRecord };
    let code = u32::from_ne_bytes(record.ExceptionCode.to_ne_bytes());
    let address = record.ExceptionAddress.addr();
    let mut module = Text::new();
    let base = module_of(record.ExceptionAddress, &mut module);
    let name = module.as_str();
    let mut text = Text::new();
    match base {
        Some(_) => text.header(format_args!("exception {code:#010X} in {name}")),
        None => text.header(format_args!("exception {code:#010X}")),
    }
    let _ = write!(text, "Exception: {code:#010X}\nAddress: {address:#018X}\n");
    if let Some(base) = base {
        let _ = writeln!(text, "Module: {name} +{:#X}", address.wrapping_sub(base));
    }
    if let Some(path) = REPORT.get() {
        write_file(path, text.as_bytes());
    }
    if let Some((path, culprit)) = CULPRIT.get() {
        culprit(&mut |bytes| write_file(path, bytes));
    }
    match PREVIOUS.get() {
        // SAFETY: the previous filter was installed by someone else for this same callback contract.
        Some(Some(previous)) => unsafe { previous(info) },
        _ => EXCEPTION_CONTINUE_SEARCH,
    }
}

fn module_of(address: *mut core::ffi::c_void, name: &mut Text) -> Option<usize> {
    let mut handle: HMODULE = std::ptr::null_mut();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    // SAFETY: FROM_ADDRESS reads `address` as a code address, never as a string; UNCHANGED_REFCOUNT takes no reference.
    if unsafe { GetModuleHandleExW(flags, address.cast_const().cast(), &mut handle) } == 0 {
        return None;
    }
    let mut path = [0u16; 1024];
    // SAFETY: the buffer and its length match.
    let len = unsafe { GetModuleFileNameW(handle, path.as_mut_ptr(), 1024) };
    let path = &path[..usize::try_from(len).unwrap_or(0).min(path.len())];
    let file = path.rsplit(|&c| c == u16::from(b'\\')).next().unwrap_or(path);
    for c in char::decode_utf16(file.iter().copied()) {
        let _ = name.write_char(c.unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    Some(handle.addr())
}

fn write_file(path: &[u16], bytes: &[u8]) {
    // SAFETY: `path` is NUL-terminated and lives in a static.
    let file = unsafe {
        CreateFileW(path.as_ptr(), GENERIC_WRITE, 0, std::ptr::null(), CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut())
    };
    if file == INVALID_HANDLE_VALUE {
        return;
    }
    let mut written = 0u32;
    // SAFETY: `file` is an open handle and `bytes` outlives the call.
    unsafe {
        WriteFile(file, bytes.as_ptr(), u32::try_from(bytes.len()).unwrap_or(0), &mut written, std::ptr::null_mut());
        CloseHandle(file);
    }
}

pub fn caption_colors(window: isize, caption: [u8; 3], text: [u8; 3]) -> bool {
    let hwnd: HWND = std::ptr::with_exposed_provenance_mut(window.cast_unsigned());
    [(DWMWA_CAPTION_COLOR, caption), (DWMWA_TEXT_COLOR, text)].into_iter().all(|(attribute, [r, g, b])| {
        let color = u32::from_le_bytes([r, g, b, 0]);
        // SAFETY: DWM reads a COLORREF of the given size; a closed window or an older Windows only returns an error.
        unsafe { DwmSetWindowAttribute(hwnd, attribute as u32, (&raw const color).cast(), size_of::<u32>() as u32) >= 0 }
    })
}
