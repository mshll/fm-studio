use super::PluginError;
use libloading::Library;
use std::path::{Path, PathBuf};
use vst3::ComPtr;
use vst3::Steinberg::IPluginFactory;

type Exit = unsafe extern "system" fn() -> bool;

pub(super) struct Module {
    exit: Option<Exit>,
    #[cfg(target_os = "macos")]
    _bundle: mac::Bundle,
    library: Library,
}

fn load_error(e: impl std::fmt::Display) -> PluginError {
    PluginError::Load(format!("the plugin could not be loaded ({e})"))
}

fn binary(bundle: &Path) -> PathBuf {
    let name = bundle.file_stem().unwrap_or_default();
    let file = |extension: &str| {
        let mut file = name.to_os_string();
        file.push(extension);
        file
    };
    if cfg!(target_os = "windows") {
        if bundle.is_file() {
            return bundle.to_path_buf();
        }
        let arch = if cfg!(target_arch = "aarch64") { "arm64-win" } else { "x86_64-win" };
        bundle.join("Contents").join(arch).join(file(".vst3"))
    } else if cfg!(target_os = "macos") {
        bundle.join("Contents").join("MacOS").join(name)
    } else {
        let arch = format!("{}-linux", std::env::consts::ARCH);
        bundle.join("Contents").join(arch).join(file(".so"))
    }
}

impl Module {
    pub(super) fn open(bundle: &Path) -> Result<Module, PluginError> {
        if !bundle.exists() {
            return Err(PluginError::Missing(bundle.to_path_buf()));
        }
        let binary = binary(bundle);
        if !binary.is_file() {
            return Err(PluginError::Load("the plugin has no version for this computer".into()));
        }
        Module::enter(bundle, &binary)
    }

    #[cfg(target_os = "windows")]
    fn enter(_bundle: &Path, binary: &Path) -> Result<Module, PluginError> {
        let library = unsafe { Library::new(binary) }.map_err(load_error)?;
        let started = match unsafe { library.get::<unsafe extern "system" fn() -> bool>(b"InitDll") } {
            Ok(init) => unsafe { init() },
            Err(_) => true,
        };
        if !started {
            return Err(PluginError::Load("the plugin failed to start".into()));
        }
        let exit = unsafe { library.get::<Exit>(b"ExitDll") }.ok().map(|f| *f);
        Ok(Module { exit, library })
    }

    #[cfg(target_os = "macos")]
    fn enter(bundle: &Path, binary: &Path) -> Result<Module, PluginError> {
        let handle = mac::Bundle::create(bundle).ok_or_else(|| load_error("not a bundle"))?;
        let library = unsafe { Library::new(binary) }.map_err(load_error)?;
        let entry = unsafe { library.get::<unsafe extern "system" fn(*mut std::ffi::c_void) -> bool>(b"bundleEntry") };
        let started = match entry {
            Ok(entry) => unsafe { entry(handle.as_ptr()) },
            Err(_) => true,
        };
        if !started {
            return Err(PluginError::Load("the plugin failed to start".into()));
        }
        let exit = unsafe { library.get::<Exit>(b"bundleExit") }.ok().map(|f| *f);
        Ok(Module { exit, _bundle: handle, library })
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    fn enter(_bundle: &Path, binary: &Path) -> Result<Module, PluginError> {
        use libloading::os::unix;
        let raw = unsafe { unix::Library::open(Some(binary), unix::RTLD_LAZY | unix::RTLD_LOCAL) }
            .map_err(load_error)?
            .into_raw();
        let library = Library::from(unsafe { unix::Library::from_raw(raw) });
        let entry = unsafe { library.get::<unsafe extern "system" fn(*mut std::ffi::c_void) -> bool>(b"ModuleEntry") };
        let started = match entry {
            Ok(entry) => unsafe { entry(raw) },
            Err(_) => true,
        };
        if !started {
            return Err(PluginError::Load("the plugin failed to start".into()));
        }
        let exit = unsafe { library.get::<Exit>(b"ModuleExit") }.ok().map(|f| *f);
        Ok(Module { exit, library })
    }

    pub(super) fn factory(&self) -> Result<ComPtr<IPluginFactory>, PluginError> {
        let get =
            unsafe { self.library.get::<unsafe extern "system" fn() -> *mut IPluginFactory>(b"GetPluginFactory") }
                .map_err(|_| PluginError::Load("not a VST3 plugin".into()))?;
        unsafe { ComPtr::from_raw(get()) }.ok_or_else(|| PluginError::Load("the plugin has no effects".into()))
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        if let Some(exit) = self.exit
            && !unsafe { exit() }
        {
            log::warn!("a plugin reported an error while shutting down");
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use core_foundation_sys::base::{CFRelease, kCFAllocatorDefault};
    use core_foundation_sys::bundle::{CFBundleCreate, CFBundleRef};
    use core_foundation_sys::url::CFURLCreateFromFileSystemRepresentation;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    pub(super) struct Bundle(CFBundleRef);

    impl Bundle {
        pub(super) fn create(path: &Path) -> Option<Bundle> {
            let bytes = path.as_os_str().as_bytes();
            let len = isize::try_from(bytes.len()).ok()?;
            let url = unsafe { CFURLCreateFromFileSystemRepresentation(kCFAllocatorDefault, bytes.as_ptr(), len, 1) };
            if url.is_null() {
                return None;
            }
            let bundle = unsafe { CFBundleCreate(kCFAllocatorDefault, url) };
            unsafe { CFRelease(url.cast()) };
            (!bundle.is_null()).then_some(Bundle(bundle))
        }

        pub(super) fn as_ptr(&self) -> *mut std::ffi::c_void {
            self.0.cast()
        }
    }

    impl Drop for Bundle {
        fn drop(&mut self) {
            unsafe { CFRelease(self.0.cast_const().cast()) };
        }
    }
}
