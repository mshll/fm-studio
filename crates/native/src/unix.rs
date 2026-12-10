use crate::{Culprit, Text};
use libc::{c_int, c_void, siginfo_t};
use std::ffi::CString;
use std::fmt::Write;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const SIGNALS: [(c_int, &str); 5] =
    [(libc::SIGSEGV, "SIGSEGV"), (libc::SIGBUS, "SIGBUS"), (libc::SIGILL, "SIGILL"), (libc::SIGFPE, "SIGFPE"), (libc::SIGABRT, "SIGABRT")];

static REPORT: OnceLock<CString> = OnceLock::new();
static CULPRIT: OnceLock<(CString, Culprit)> = OnceLock::new();

pub fn free_space(folder: &Path) -> io::Result<u64> {
    let path = CString::new(folder.as_os_str().as_bytes())?;
    // SAFETY: a zeroed statvfs is a valid out value and `path` is a NUL-terminated string that outlives the call.
    let stat = unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(path.as_ptr(), &mut stat) != 0 {
            return Err(io::Error::last_os_error());
        }
        stat
    };
    Ok(widen(stat.f_bavail) * widen(stat.f_frsize))
}

fn widen(count: impl Into<u64>) -> u64 {
    count.into()
}

pub fn set_culprit(path: PathBuf, culprit: Culprit) {
    let Ok(path) = CString::new(path.into_os_string().into_vec()) else { return };
    let _ = CULPRIT.set((path, culprit));
}

pub fn install(report: PathBuf) {
    let Ok(path) = CString::new(report.into_os_string().into_vec()) else { return };
    if REPORT.set(path).is_err() {
        return;
    }
    let handler: extern "C" fn(c_int, *mut siginfo_t, *mut c_void) = on_signal;
    for (signal, _) in SIGNALS {
        // SAFETY: a zeroed sigaction is a valid starting value; the handler only makes async-signal-safe calls.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handler as libc::sighandler_t;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_RESETHAND;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

extern "C" fn on_signal(signal: c_int, info: *mut siginfo_t, _: *mut c_void) {
    let name = SIGNALS.iter().find(|(s, _)| *s == signal).map_or("", |(_, n)| n);
    // SAFETY: SA_SIGINFO handlers get a valid siginfo_t.
    let address = unsafe { (*info).si_addr() }.addr();
    let mut text = Text::new();
    text.header(format_args!("signal {signal} ({name})"));
    let _ = write!(text, "Signal: {signal} ({name})\nFault address: {address:#X}\n");
    if let Some(path) = REPORT.get() {
        write_file(path, text.as_bytes());
    }
    if let Some((path, culprit)) = CULPRIT.get() {
        culprit(&mut |bytes| write_file(path, bytes));
    }
    // SAFETY: restoring the default action and re-raising ends the process as the signal would have.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

fn write_file(path: &CString, bytes: &[u8]) {
    // SAFETY: open, write and close are async-signal-safe; `path` is NUL-terminated and static.
    unsafe {
        let fd = libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC, 0o644 as libc::c_uint);
        if fd >= 0 {
            libc::write(fd, bytes.as_ptr().cast(), bytes.len());
            libc::close(fd);
        }
    }
}
