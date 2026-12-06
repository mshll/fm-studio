use super::PluginError;
use super::host::guard;
use std::cell::Cell;
use std::ptr;
use std::rc::Rc;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

const CLASS: windows_sys::core::PCWSTR = w!("FMStudioPluginEditor");
const TICK_ID: usize = 1;
const TICK_MS: u32 = 33;

pub(super) trait Guest {
    fn resized(&self, width: i32, height: i32);
    fn tick(&self);
    fn closing(&self);
}

struct Hosted {
    guest: Box<dyn Guest>,
    open: Rc<Cell<bool>>,
}

pub(super) struct Window {
    hwnd: HWND,
    open: Rc<Cell<bool>>,
}

fn outer_size(style: WINDOW_STYLE, width: i32, height: i32) -> (i32, i32) {
    let mut rect = RECT { left: 0, top: 0, right: width, bottom: height };
    if unsafe { AdjustWindowRectEx(&mut rect, style, 0, 0) } == 0 {
        log::warn!("could not size the plugin window frame");
    }
    (rect.right - rect.left, rect.bottom - rect.top)
}

pub(super) fn resize_client(hwnd: HWND, width: i32, height: i32) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as WINDOW_STYLE;
    let (width, height) = outer_size(style, width, height);
    let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
    unsafe { SetWindowPos(hwnd, ptr::null_mut(), 0, 0, width, height, flags) != 0 }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    guard(0, || {
        let hosted = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Hosted;
        if hosted.is_null() {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        match msg {
            WM_SIZE if wparam != SIZE_MINIMIZED as WPARAM => {
                let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                if unsafe { GetClientRect(hwnd, &mut client) } != 0 {
                    unsafe { (*hosted).guest.resized(client.right, client.bottom) };
                }
                0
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
        title: &str,
        width: i32,
        height: i32,
        resizable: bool,
        guest: Box<dyn Guest>,
    ) -> Result<Window, PluginError> {
        if !register() {
            return Err(window_error("the window class could not be registered"));
        }
        let style = if resizable { WS_OVERLAPPEDWINDOW } else { WS_OVERLAPPEDWINDOW & !(WS_THICKFRAME | WS_MAXIMIZEBOX) };
        let (outer_w, outer_h) = outer_size(style, width, height);
        let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
        let owner = unsafe { GetActiveWindow() };
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                CLASS,
                title.as_ptr(),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                outer_w,
                outer_h,
                owner,
                ptr::null_mut(),
                GetModuleHandleW(ptr::null()),
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(window_error("the window could not be created"));
        }
        let open = Rc::new(Cell::new(true));
        let hosted = Box::into_raw(Box::new(Hosted { guest, open: open.clone() }));
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, hosted as isize) };
        if unsafe { SetTimer(hwnd, TICK_ID, TICK_MS, None) } == 0 {
            log::warn!("the plugin window idle timer could not start");
        }
        Ok(Window { hwnd, open })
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
}

impl Drop for Window {
    fn drop(&mut self) {
        if self.open.get() && unsafe { DestroyWindow(self.hwnd) } == 0 {
            log::warn!("could not close the plugin window");
        }
    }
}
