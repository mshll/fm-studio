use super::super::host::guard;
use super::super::window::request;
use super::super::{ProcessMode, Waker};
use super::abi::{AEffect, ENGLISH, HOST_VERSION, TimeInfo, host_op, level, time};
use std::cell::{Cell, UnsafeCell};
use std::ffi::{CStr, c_void};
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};

const TEMPO: f64 = 120.0;
const NAME: &[u8] = b"FM Studio\0";
const VERSION: isize = 1;
const CAN_DO: [&[u8]; 4] = [b"sizeWindow", b"sendVstTimeInfo", b"shellCategory", b"startStopProcess"];

thread_local! {
    static ENTERING: Cell<*const Shared> = const { Cell::new(ptr::null()) };
    static QUIET: Cell<Quiet> = const { Cell::new(Quiet::No) };
}

#[derive(Clone, Copy, PartialEq)]
enum Quiet {
    No,
    Processing,
    Restoring,
}

pub(super) struct Shared {
    rate: f64,
    block: isize,
    level: isize,
    shell_id: i32,
    time: UnsafeCell<TimeInfo>,
    latency: AtomicU64,
    edited: AtomicBool,
    edit_depth: AtomicU32,
    waker: Mutex<Option<Waker>>,
    window: AtomicPtr<c_void>,
}

// SAFETY: every field but `time` is thread-safe; `time` is written only by the thread running process, and VST2 hands the plugin a pointer to it by design.
unsafe impl Sync for Shared {}

impl Shared {
    pub(super) fn new(rate: f64, block: usize, mode: ProcessMode, shell_id: i32) -> Box<Shared> {
        let time = TimeInfo {
            sample_pos: 0.0,
            sample_rate: rate,
            _nanoseconds: 0.0,
            ppq_pos: 0.0,
            tempo: TEMPO,
            bar_start: 0.0,
            _cycle: [0.0; 2],
            numerator: 4,
            denominator: 4,
            _smpte: [0; 2],
            _samples_to_clock: 0,
            flags: time::PLAYING | time::PPQ_VALID | time::TEMPO_VALID | time::BARS_VALID | time::SIGNATURE_VALID,
        };
        Box::new(Shared {
            rate,
            block: isize::try_from(block).unwrap_or(isize::MAX),
            level: match mode {
                ProcessMode::Realtime => level::REALTIME,
                ProcessMode::Offline => level::OFFLINE,
            },
            shell_id,
            time: UnsafeCell::new(time),
            latency: AtomicU64::new(0),
            edited: AtomicBool::new(false),
            edit_depth: AtomicU32::new(0),
            waker: Mutex::new(None),
            window: AtomicPtr::new(ptr::null_mut()),
        })
    }

    pub(super) fn enter<T>(&self, call: impl FnOnce() -> T) -> T {
        let outer = ENTERING.replace(self);
        let result = call();
        ENTERING.set(outer);
        result
    }

    pub(super) fn latency(&self) -> u64 {
        self.latency.load(Ordering::Relaxed)
    }

    pub(super) fn refresh_latency(&self, effect: *const AEffect) {
        // SAFETY: callers pass an effect that is open.
        let delay = unsafe { (*effect).initial_delay };
        self.latency.store(u64::try_from(delay).unwrap_or(0), Ordering::Relaxed);
    }

    pub(super) fn take_edited(&self) -> bool {
        self.edited.swap(false, Ordering::AcqRel)
    }

    pub(super) fn end_edits(&self) {
        if self.edit_depth.swap(0, Ordering::AcqRel) > 0 {
            self.mark_edited();
        }
    }

    pub(super) fn set_waker(&self, wake: Waker) {
        match self.waker.lock() {
            Ok(mut waker) => *waker = Some(wake),
            Err(e) => log::error!("plugin edit waker unusable: {e}"),
        }
    }

    pub(super) fn set_window(&self, hwnd: *mut c_void) {
        self.window.store(hwnd, Ordering::Release);
    }

    pub(super) fn advance(&self, position: u64) {
        let time = self.time.get();
        // SAFETY: only the thread running process writes the time info, and it does so between process calls.
        unsafe {
            let beats = position as f64 / (*time).sample_rate * (*time).tempo / 60.0;
            let bar = f64::from((*time).numerator) * 4.0 / f64::from((*time).denominator);
            (*time).sample_pos = position as f64;
            (*time).ppq_pos = beats;
            (*time).bar_start = (beats / bar).floor() * bar;
        }
    }

    pub(super) fn mark_edited(&self) {
        match QUIET.get() {
            Quiet::Restoring => return,
            Quiet::Processing => {
                self.edited.store(true, Ordering::Release);
                return;
            }
            Quiet::No => self.edited.store(true, Ordering::Release),
        }
        self.wake();
    }

    pub(super) fn wake(&self) {
        let wake = match self.waker.lock() {
            Ok(waker) => waker.clone(),
            Err(e) => {
                log::error!("plugin edit waker unusable: {e}");
                None
            }
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    fn answer(&self, effect: *mut AEffect, opcode: i32, index: i32, value: isize) -> isize {
        match opcode {
            host_op::CURRENT_ID => self.shell_id as isize,
            host_op::TIME => self.time.get() as isize,
            host_op::RATE => self.rate as isize,
            host_op::BLOCK => self.block,
            host_op::PROCESS_LEVEL => self.level,
            host_op::AUTOMATE => {
                if self.edit_depth.load(Ordering::Acquire) == 0 {
                    self.mark_edited();
                }
                1
            }
            host_op::BEGIN_EDIT => {
                self.edit_depth.fetch_add(1, Ordering::AcqRel);
                1
            }
            host_op::END_EDIT => {
                if self.edit_depth.update(Ordering::AcqRel, Ordering::Acquire, |d| d.saturating_sub(1)) <= 1 {
                    self.mark_edited();
                }
                1
            }
            host_op::UPDATE_DISPLAY => 1,
            host_op::IO_CHANGED if !effect.is_null() => {
                self.refresh_latency(effect);
                self.mark_edited();
                1
            }
            host_op::SIZE_WINDOW => {
                let height = i32::try_from(value).unwrap_or(0);
                isize::from(request(self.window.load(Ordering::Acquire), index, height))
            }
            _ => 0,
        }
    }
}

fn quietly<T>(quiet: Quiet, call: impl FnOnce() -> T) -> T {
    let outer = QUIET.replace(quiet);
    let result = call();
    QUIET.set(outer);
    result
}

pub(super) fn processing<T>(call: impl FnOnce() -> T) -> T {
    quietly(Quiet::Processing, call)
}

pub(super) fn restoring<T>(call: impl FnOnce() -> T) -> T {
    quietly(Quiet::Restoring, call)
}

pub(super) unsafe extern "C" fn callback(
    effect: *mut AEffect,
    opcode: i32,
    index: i32,
    value: isize,
    data: *mut c_void,
    _opt: f32,
) -> isize {
    guard(0, || match opcode {
        host_op::VERSION => HOST_VERSION,
        host_op::IDLE => 1,
        host_op::LANGUAGE => ENGLISH,
        host_op::VENDOR | host_op::PRODUCT => write_name(data),
        host_op::VENDOR_VERSION => VERSION,
        host_op::CAN_DO => can_do(data),
        _ => unsafe { shared(effect) }.map_or(0, |shared| shared.answer(effect, opcode, index, value)),
    })
}

unsafe fn shared<'a>(effect: *mut AEffect) -> Option<&'a Shared> {
    let entering = ENTERING.get();
    let shared = if !entering.is_null() || effect.is_null() {
        entering
    } else {
        // SAFETY: the host stores its `Shared` in the field before any call that is not made during the entry call.
        unsafe { (*effect).host_data as *const Shared }
    };
    // SAFETY: a non-null pointer is a `Shared` that outlives the effect calling back.
    unsafe { shared.as_ref() }
}

fn write_name(data: *mut c_void) -> isize {
    if data.is_null() {
        return 0;
    }
    // SAFETY: VST2 gives a buffer of at least 64 bytes for vendor and product names.
    unsafe { ptr::copy_nonoverlapping(NAME.as_ptr(), data.cast::<u8>(), NAME.len()) };
    1
}

fn can_do(data: *mut c_void) -> isize {
    if data.is_null() {
        return 0;
    }
    // SAFETY: VST2 passes a NUL-terminated query string.
    let query = unsafe { CStr::from_ptr(data.cast()) }.to_bytes();
    isize::from(CAN_DO.contains(&query))
}

#[cfg(test)]
#[path = "callback_tests.rs"]
mod tests;
