use std::sync::{Mutex, MutexGuard, PoisonError};

static LIFECYCLE: Mutex<()> = Mutex::new(());

pub(super) struct Lifecycle(Option<MutexGuard<'static, ()>>);

impl Drop for Lifecycle {
    fn drop(&mut self) {
        drop(self.0.take());
        waiting::released();
    }
}

fn interrupted<T>(e: PoisonError<T>) -> T {
    log::error!("a plugin start or shutdown was interrupted: {e}");
    e.into_inner()
}

#[cfg(not(target_os = "windows"))]
pub(super) fn lifecycle() -> Lifecycle {
    Lifecycle(Some(LIFECYCLE.lock().unwrap_or_else(interrupted)))
}

#[cfg(target_os = "windows")]
pub(super) fn lifecycle() -> Lifecycle {
    use std::sync::TryLockError;
    loop {
        match LIFECYCLE.try_lock() {
            Ok(guard) => return Lifecycle(Some(guard)),
            Err(TryLockError::Poisoned(e)) => return Lifecycle(Some(interrupted(e))),
            Err(TryLockError::WouldBlock) => waiting::answer_messages_until_released(),
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod waiting {
    pub(super) fn released() {}
}

#[cfg(target_os = "windows")]
mod waiting {
    use std::ptr;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{HANDLE, WAIT_FAILED};
    use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, PostQuitMessage, QS_ALLINPUT,
        TranslateMessage, WM_QUIT,
    };

    struct Event(HANDLE);

    // SAFETY: an event handle may be waited on and set from any thread.
    unsafe impl Send for Event {}
    // SAFETY: as above.
    unsafe impl Sync for Event {}

    fn event() -> HANDLE {
        static RELEASED: OnceLock<Event> = OnceLock::new();
        // SAFETY: an unnamed auto-reset event, never closed while the process runs.
        RELEASED.get_or_init(|| Event(unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) })).0
    }

    pub(super) fn released() {
        // SAFETY: the event lives for the whole process.
        unsafe { SetEvent(event()) };
    }

    pub(super) fn answer_messages_until_released() {
        let handle = event();
        // SAFETY: one valid handle; the call returns on the event or on any message for this thread.
        let woke = unsafe { MsgWaitForMultipleObjectsEx(1, &handle, INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        if woke == WAIT_FAILED {
            log::warn!("waiting for a plugin to start or stop failed");
            std::thread::yield_now();
            return;
        }
        // SAFETY: MSG is plain data; Peek fills it before Translate and Dispatch read it.
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        while unsafe { PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if msg.message == WM_QUIT {
                // SAFETY: hands the quit request back to the thread's own message loop.
                unsafe { PostQuitMessage(msg.wParam as i32) };
                return;
            }
            // SAFETY: `msg` came from PeekMessageW on this thread.
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
