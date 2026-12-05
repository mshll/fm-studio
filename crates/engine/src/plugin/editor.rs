#[cfg(target_os = "windows")]
pub(super) use win32::{Editor, SUPPORTED};

#[cfg(not(target_os = "windows"))]
pub(super) use unsupported::{Editor, SUPPORTED};

#[cfg(not(target_os = "windows"))]
mod unsupported {
    use super::super::PluginError;
    use vst3::ComPtr;
    use vst3::Steinberg::Vst::IEditController;

    pub(in super::super) const SUPPORTED: bool = false;

    pub(in super::super) struct Editor;

    impl Editor {
        pub(in super::super) fn open(
            _controller: &ComPtr<IEditController>,
            _title: &str,
        ) -> Result<Editor, PluginError> {
            Err(PluginError::Editor("plugin windows are not supported on this system".into()))
        }

        pub(in super::super) fn is_open(&self) -> bool {
            false
        }
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use super::super::PluginError;
    use super::super::host::{guard, raw};
    use super::super::logged;
    use std::cell::Cell;
    use std::ptr;
    use std::rc::Rc;
    use std::sync::OnceLock;
    use vst3::Steinberg::Vst::{IEditController, IEditControllerTrait, ViewType};
    use vst3::Steinberg::*;
    use vst3::{Class, ComPtr, ComWrapper};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::w;

    pub(in super::super) const SUPPORTED: bool = true;

    const CLASS: windows_sys::core::PCWSTR = w!("FMStudioPluginEditor");

    struct Frame {
        hwnd: Cell<HWND>,
    }

    impl Class for Frame {
        type Interfaces = (IPlugFrame,);
    }

    fn outer_size(style: WINDOW_STYLE, width: i32, height: i32) -> (i32, i32) {
        let mut rect = RECT { left: 0, top: 0, right: width, bottom: height };
        if unsafe { AdjustWindowRectEx(&mut rect, style, 0, 0) } == 0 {
            log::warn!("could not size the plugin window frame");
        }
        (rect.right - rect.left, rect.bottom - rect.top)
    }

    impl IPlugFrameTrait for Frame {
        unsafe fn resizeView(&self, _view: *mut IPlugView, new_size: *mut ViewRect) -> tresult {
            guard(kInternalError, || {
                let hwnd = self.hwnd.get();
                if hwnd.is_null() || new_size.is_null() {
                    return kInvalidArgument;
                }
                let size = unsafe { *new_size };
                let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as WINDOW_STYLE;
                let (width, height) = outer_size(style, size.right - size.left, size.bottom - size.top);
                let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
                if unsafe { SetWindowPos(hwnd, ptr::null_mut(), 0, 0, width, height, flags) } == 0 {
                    return kResultFalse;
                }
                kResultTrue
            })
        }
    }

    struct Window {
        view: ComPtr<IPlugView>,
        frame: ComWrapper<Frame>,
        open: Rc<Cell<bool>>,
    }

    unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        guard(0, || {
            let window = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Window;
            if window.is_null() {
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            match msg {
                WM_SIZE if wparam != SIZE_MINIMIZED as WPARAM => {
                    let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                    if unsafe { GetClientRect(hwnd, &mut client) } != 0 {
                        let mut size = ViewRect { left: 0, top: 0, right: client.right, bottom: client.bottom };
                        unsafe { (*window).view.onSize(&mut size) };
                    }
                    0
                }
                WM_DESTROY => {
                    logged("removed", unsafe { (*window).view.removed() });
                    logged("setFrame", unsafe { (*window).view.setFrame(ptr::null_mut()) });
                    0
                }
                WM_NCDESTROY => {
                    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                    // SAFETY: the pointer came from Box::into_raw in `open` and is cleared above, so it is freed once.
                    let window = unsafe { Box::from_raw(window) };
                    window.open.set(false);
                    window.frame.hwnd.set(ptr::null_mut());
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

    fn editor_error(reason: &str) -> PluginError {
        PluginError::Editor(format!("the plugin window could not be opened ({reason})"))
    }

    pub(in super::super) struct Editor {
        hwnd: HWND,
        open: Rc<Cell<bool>>,
    }

    impl Editor {
        pub(in super::super) fn open(controller: &ComPtr<IEditController>, title: &str) -> Result<Editor, PluginError> {
            super::super::module::enter_com();
            let view = unsafe { ComPtr::from_raw(controller.createView(ViewType::kEditor)) }
                .ok_or_else(|| editor_error("the plugin has no window"))?;
            if unsafe { view.isPlatformTypeSupported(kPlatformTypeHWND) } != kResultTrue {
                return Err(editor_error("the plugin window does not support Windows"));
            }
            if !register() {
                return Err(editor_error("the window class could not be registered"));
            }
            let mut size = ViewRect { left: 0, top: 0, right: 400, bottom: 300 };
            if unsafe { view.getSize(&mut size) } != kResultOk {
                log::debug!("plugin view gave no size, using {}x{}", size.right, size.bottom);
            }
            let resizable = unsafe { view.canResize() } == kResultTrue;
            let style =
                if resizable { WS_OVERLAPPEDWINDOW } else { WS_OVERLAPPEDWINDOW & !(WS_THICKFRAME | WS_MAXIMIZEBOX) };
            let (width, height) = outer_size(style, size.right - size.left, size.bottom - size.top);
            let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    CLASS,
                    title.as_ptr(),
                    style,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    width,
                    height,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    GetModuleHandleW(ptr::null()),
                    ptr::null(),
                )
            };
            if hwnd.is_null() {
                return Err(editor_error("the window could not be created"));
            }
            let frame = ComWrapper::new(Frame { hwnd: Cell::new(hwnd) });
            logged("setFrame", unsafe { view.setFrame(raw::<_, IPlugFrame>(&frame)) });
            let open = Rc::new(Cell::new(true));
            let window = Box::into_raw(Box::new(Window { view, frame, open: open.clone() }));
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, window as isize) };
            if unsafe { (*window).view.attached(hwnd, kPlatformTypeHWND) } != kResultOk {
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                // SAFETY: the pointer came from Box::into_raw above and the window no longer holds it.
                let window = unsafe { Box::from_raw(window) };
                logged("setFrame", unsafe { window.view.setFrame(ptr::null_mut()) });
                if unsafe { DestroyWindow(hwnd) } == 0 {
                    log::warn!("could not close the plugin window");
                }
                return Err(editor_error("the plugin refused the window"));
            }
            unsafe { ShowWindow(hwnd, SW_SHOW) };
            Ok(Editor { hwnd, open })
        }

        pub(in super::super) fn is_open(&self) -> bool {
            self.open.get()
        }
    }

    impl Drop for Editor {
        fn drop(&mut self) {
            if self.open.get() && unsafe { DestroyWindow(self.hwnd) } == 0 {
                log::warn!("could not close the plugin window");
            }
        }
    }
}
