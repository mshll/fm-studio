use super::host::guard;
use super::{EditorParent, PluginError};
use std::cell::Cell;
use std::ptr;
use std::rc::Rc;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

const CLASS: windows_sys::core::PCWSTR = w!("FMStudioPluginEditor");
const TICK_ID: usize = 1;
const TICK_MS: u32 = 33;
const REQUEST: u32 = WM_APP + 1;

pub(super) trait Guest {
    fn resized(&self, width: i32, height: i32);
    fn tick(&self);
    fn closing(&self);
}

type Size = Rc<Cell<Option<(i32, i32)>>>;

struct Hosted {
    guest: Box<dyn Guest>,
    open: Rc<Cell<bool>>,
    requested: Size,
    wake: Box<dyn Fn()>,
}

pub(super) struct Window {
    hwnd: HWND,
    open: Rc<Cell<bool>>,
    requested: Size,
}

fn client_size(hwnd: HWND) -> Option<(i32, i32)> {
    let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    (unsafe { GetClientRect(hwnd, &mut client) } != 0).then_some((client.right, client.bottom))
}

fn resize(hwnd: HWND, width: i32, height: i32) -> bool {
    let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
    unsafe { SetWindowPos(hwnd, ptr::null_mut(), 0, 0, width, height, flags) != 0 }
}

pub(super) fn request(hwnd: HWND, width: i32, height: i32) -> bool {
    if hwnd.is_null() || width <= 0 || height <= 0 {
        return false;
    }
    let (wparam, lparam) = (width as WPARAM, height as LPARAM);
    if unsafe { GetWindowThreadProcessId(hwnd, ptr::null_mut()) == GetCurrentThreadId() } {
        unsafe { SendMessageW(hwnd, REQUEST, wparam, lparam) != 0 }
    } else {
        unsafe { PostMessageW(hwnd, REQUEST, wparam, lparam) != 0 }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    guard(0, || {
        let hosted = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Hosted;
        if hosted.is_null() {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        match msg {
            WM_SIZE if wparam != SIZE_MINIMIZED as WPARAM => {
                if let Some((width, height)) = client_size(hwnd) {
                    unsafe { (*hosted).guest.resized(width, height) };
                }
                0
            }
            REQUEST => {
                let size = (wparam as i32, lparam as i32);
                if client_size(hwnd) == Some(size) {
                    return 1;
                }
                if !resize(hwnd, size.0, size.1) {
                    return 0;
                }
                unsafe {
                    (*hosted).requested.set(Some(size));
                    ((*hosted).wake)();
                }
                1
            }
            WM_TIMER if wparam == TICK_ID => {
                unsafe { (*hosted).guest.tick() };
                0
            }
            WM_DESTROY => {
                unsafe { KillTimer(hwnd, TICK_ID) };
                unsafe { (*hosted).guest.closing() };
                0
            }
            WM_NCDESTROY => {
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                // SAFETY: the pointer came from Box::into_raw in `create` and is cleared above, so it is freed once.
                let hosted = unsafe { Box::from_raw(hosted) };
                hosted.open.set(false);
                drop(hosted);
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    })
}

fn register() -> bool {
    static ATOM: OnceLock<u16> = OnceLock::new();
    *ATOM.get_or_init(|| {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: unsafe { GetModuleHandleW(ptr::null()) },
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
            lpszClassName: CLASS,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&class) }
    }) != 0
}

pub(super) fn window_error(reason: &str) -> PluginError {
    PluginError::Editor(format!("the plugin window could not be opened ({reason})"))
}

impl Window {
    pub(super) fn create(
        parent: EditorParent,
        width: i32,
        height: i32,
        guest: Box<dyn Guest>,
        wake: Box<dyn Fn()>,
    ) -> Result<Window, PluginError> {
        let host = parent.handle as HWND;
        if host.is_null() || unsafe { IsWindow(host) } == 0 {
            return Err(window_error("the host window is gone"));
        }
        if !register() {
            return Err(window_error("the window class could not be registered"));
        }
        let style = WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                CLASS,
                ptr::null(),
                style,
                0,
                parent.top,
                width,
                height,
                host,
                ptr::null_mut(),
                GetModuleHandleW(ptr::null()),
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(window_error("the window could not be created"));
        }
        let open = Rc::new(Cell::new(true));
        let requested = Size::default();
        let hosted = Hosted { guest, open: open.clone(), requested: requested.clone(), wake };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(hosted)) as isize) };
        if unsafe { SetTimer(hwnd, TICK_ID, TICK_MS, None) } == 0 {
            log::warn!("the plugin window idle timer could not start");
        }
        Ok(Window { hwnd, open, requested })
    }

    pub(super) fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub(super) fn show(&self) {
        unsafe { ShowWindow(self.hwnd, SW_SHOW) };
    }

    pub(super) fn scale(&self) -> f64 {
        match unsafe { GetDpiForWindow(self.hwnd) } {
            0 => 1.0,
            dpi => f64::from(dpi) / 96.0,
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.get()
    }

    pub(super) fn size(&self) -> Option<(i32, i32)> {
        self.is_open().then(|| client_size(self.hwnd)).flatten()
    }

    pub(super) fn resize(&self, width: i32, height: i32) -> bool {
        self.is_open() && resize(self.hwnd, width, height)
    }

    pub(super) fn take_requested(&self) -> Option<(i32, i32)> {
        self.requested.take()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        if self.open.get() && unsafe { DestroyWindow(self.hwnd) } == 0 {
            log::warn!("could not close the plugin window");
        }
    }
}
