#[cfg(target_os = "windows")]
pub(super) use win32::{Editor, SUPPORTED};

#[cfg(not(target_os = "windows"))]
pub(super) use unsupported::{Editor, SUPPORTED};

#[cfg(not(target_os = "windows"))]
mod unsupported {
    use super::super::{EditorParent, PluginError};
    use vst3::ComPtr;
    use vst3::Steinberg::Vst::{IEditController, IEditControllerTrait, ViewType};

    pub(in super::super) const SUPPORTED: bool = false;

    pub(in super::super) struct Editor;

    impl Editor {
        pub(in super::super) fn open(
            controller: &ComPtr<IEditController>,
            _parent: EditorParent,
            _wake: Box<dyn Fn()>,
        ) -> Result<(Editor, (i32, i32)), PluginError> {
            unsafe { ComPtr::from_raw(controller.createView(ViewType::kEditor)) }.ok_or(PluginError::NoEditor)?;
            Err(PluginError::Editor("plugin windows are not supported on this system".into()))
        }

        pub(in super::super) fn size(&self) -> Option<(i32, i32)> {
            None
        }

        pub(in super::super) fn resizable(&self) -> bool {
            false
        }

        pub(in super::super) fn resize(&self, _width: i32, _height: i32) -> Option<(i32, i32)> {
            None
        }

        pub(in super::super) fn take_resized(&self) -> Option<(i32, i32)> {
            None
        }

        pub(in super::super) fn is_open(&self) -> bool {
            false
        }
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use super::super::host::{guard, raw};
    use super::super::window::{Guest, Window, request, window_error};
    use super::super::{EditorParent, PluginError, logged};
    use std::cell::Cell;
    use std::ptr;
    use std::rc::Rc;
    use vst3::Steinberg::Vst::{IEditController, IEditControllerTrait, ViewType};
    use vst3::Steinberg::*;
    use vst3::{Class, ComPtr, ComWrapper};
    use windows_sys::Win32::Foundation::HWND;

    pub(in super::super) const SUPPORTED: bool = true;

    struct Frame {
        hwnd: Cell<HWND>,
    }

    impl Class for Frame {
        type Interfaces = (IPlugFrame,);
    }

    impl IPlugFrameTrait for Frame {
        unsafe fn resizeView(&self, _view: *mut IPlugView, new_size: *mut ViewRect) -> tresult {
            guard(kInternalError, || {
                let hwnd = self.hwnd.get();
                if hwnd.is_null() || new_size.is_null() {
                    return kInvalidArgument;
                }
                let size = unsafe { *new_size };
                if request(hwnd, size.right - size.left, size.bottom - size.top) { kResultTrue } else { kResultFalse }
            })
        }
    }

    struct View {
        view: ComPtr<IPlugView>,
        frame: ComWrapper<Frame>,
        attached: Rc<Cell<bool>>,
        sizing: Rc<Cell<bool>>,
    }

    impl Guest for View {
        fn resized(&self, width: i32, height: i32) {
            if self.sizing.get() {
                return;
            }
            let mut size = ViewRect { left: 0, top: 0, right: width, bottom: height };
            logged("onSize", unsafe { self.view.onSize(&mut size) });
        }

        fn tick(&self) {}

        fn closing(&self) {
            if self.attached.replace(false) {
                logged("removed", unsafe { self.view.removed() });
            }
            logged("setFrame", unsafe { self.view.setFrame(ptr::null_mut()) });
            self.frame.hwnd.set(ptr::null_mut());
        }
    }

    pub(in super::super) struct Editor {
        window: Window,
        view: ComPtr<IPlugView>,
        resizable: bool,
    }

    impl Editor {
        pub(in super::super) fn open(
            controller: &ComPtr<IEditController>,
            parent: EditorParent,
            wake: Box<dyn Fn()>,
        ) -> Result<(Editor, (i32, i32)), PluginError> {
            super::super::module::enter_com();
            let view = unsafe { ComPtr::from_raw(controller.createView(ViewType::kEditor)) }
                .ok_or(PluginError::NoEditor)?;
            if unsafe { view.isPlatformTypeSupported(kPlatformTypeHWND) } != kResultTrue {
                return Err(window_error("the plugin window does not support Windows"));
            }
            let mut size = ViewRect { left: 0, top: 0, right: 400, bottom: 300 };
            let resizable = unsafe { view.canResize() } == kResultTrue;
            let frame = ComWrapper::new(Frame { hwnd: Cell::new(ptr::null_mut()) });
            let (attached, sizing) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
            let guest =
                View { view: view.clone(), frame: frame.clone(), attached: attached.clone(), sizing: sizing.clone() };
            let window = Window::create(parent, size.right, size.bottom, Box::new(guest), wake)?;
            frame.hwnd.set(window.hwnd());
            logged("setFrame", unsafe { view.setFrame(raw::<_, IPlugFrame>(&frame)) });
            if let Some(scaled) = view.cast::<IPlugViewContentScaleSupport>() {
                logged("setContentScaleFactor", unsafe { scaled.setContentScaleFactor(window.scale() as f32) });
            }
            if unsafe { view.getSize(&mut size) } != kResultOk {
                log::debug!("plugin view gave no size, using {}x{}", size.right, size.bottom);
            }
            sizing.set(true);
            let sized = window.resize(size.right - size.left, size.bottom - size.top);
            sizing.set(false);
            if !sized {
                log::warn!("could not size the plugin window");
            }
            if unsafe { view.attached(window.hwnd().cast(), kPlatformTypeHWND) } != kResultOk {
                return Err(window_error("the plugin refused the window"));
            }
            attached.set(true);
            window.show();
            window.take_requested();
            let opened = window.size().ok_or_else(|| window_error("the plugin closed it while opening"))?;
            Ok((Editor { window, view, resizable }, opened))
        }

        pub(in super::super) fn size(&self) -> Option<(i32, i32)> {
            self.window.size()
        }

        pub(in super::super) fn resizable(&self) -> bool {
            self.resizable && self.window.is_open()
        }

        pub(in super::super) fn resize(&self, width: i32, height: i32) -> Option<(i32, i32)> {
            if !self.resizable() {
                return self.size();
            }
            let mut size = ViewRect { left: 0, top: 0, right: width, bottom: height };
            logged("checkSizeConstraint", unsafe { self.view.checkSizeConstraint(&mut size) });
            if !self.window.resize(size.right - size.left, size.bottom - size.top) {
                log::warn!("could not resize the plugin window");
            }
            self.size()
        }

        pub(in super::super) fn take_resized(&self) -> Option<(i32, i32)> {
            self.window.take_requested()
        }

        pub(in super::super) fn is_open(&self) -> bool {
            self.window.is_open()
        }
    }
}
