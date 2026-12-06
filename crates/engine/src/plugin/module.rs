use super::{PluginError, Precheck};
use libloading::Library;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use vst3::ComPtr;
use vst3::Steinberg::IPluginFactory;

type Exit = unsafe extern "system" fn() -> bool;

struct Loaded {
    exit: Option<Exit>,
    #[cfg(target_os = "macos")]
    _bundle: mac::Bundle,
    library: Library,
}

pub(super) struct Module {
    bundle: PathBuf,
    loaded: Arc<Loaded>,
}

static OPEN: Mutex<BTreeMap<PathBuf, (Arc<Loaded>, usize)>> = Mutex::new(BTreeMap::new());

fn open_modules() -> MutexGuard<'static, BTreeMap<PathBuf, (Arc<Loaded>, usize)>> {
    OPEN.lock().unwrap_or_else(|e| {
        log::error!("the plugin module table was left mid-change: {e}");
        e.into_inner()
    })
}

fn load_error(e: impl std::fmt::Display) -> PluginError {
    PluginError::Load(format!("the plugin could not be loaded ({e})"))
}

const NO_VERSION: &str = "the plugin has no version for this computer";

fn native_extension() -> Option<&'static str> {
    if cfg!(target_os = "windows") {
        Some("vst3")
    } else if cfg!(target_os = "macos") {
        None
    } else {
        Some("so")
    }
}

fn native_folder() -> String {
    if cfg!(target_os = "windows") {
        (if cfg!(target_arch = "aarch64") { "arm64-win" } else { "x86_64-win" }).into()
    } else if cfg!(target_os = "macos") {
        "MacOS".into()
    } else {
        format!("{}-linux", std::env::consts::ARCH)
    }
}

fn binary_name(stem: &OsStr) -> OsString {
    let mut name = stem.to_os_string();
    if let Some(extension) = native_extension() {
        name.push(".");
        name.push(extension);
    }
    name
}

pub(super) fn binary(bundle: &Path) -> Option<PathBuf> {
    if cfg!(target_os = "windows") && bundle.is_file() {
        return Some(bundle.to_path_buf());
    }
    let folder = bundle.join("Contents").join(native_folder());
    let named = folder.join(binary_name(bundle.file_stem()?));
    if named.is_file() {
        return Some(named);
    }
    let native = |path: &PathBuf| {
        path.is_file() && native_extension().is_none_or(|e| path.extension().is_some_and(|x| x.eq_ignore_ascii_case(e)))
    };
    let mut found = fs::read_dir(&folder).ok()?.filter_map(|entry| entry.ok().map(|e| e.path())).filter(native);
    let only = found.next()?;
    found.next().is_none().then_some(only)
}

pub(super) fn precheck(bundle: &Path) -> Precheck {
    if !bundle.exists() || binary(bundle).is_some() {
        return Precheck::Scan;
    }
    let contents = bundle.join("Contents");
    let only_32_bit =
        cfg!(target_os = "windows") && contents.join("x86-win").is_dir() && !contents.join(native_folder()).is_dir();
    let reason = if only_32_bit { "the plugin has only a 32-bit version" } else { NO_VERSION };
    Precheck::Unusable(PluginError::Unsupported(reason.into()))
}

impl Module {
    pub(super) fn open(bundle: &Path) -> Result<Module, PluginError> {
        #[cfg(target_os = "windows")]
        enter_com();
        if !bundle.exists() {
            return Err(PluginError::Missing(bundle.to_path_buf()));
        }
        let mut open = open_modules();
        if let Some((loaded, users)) = open.get_mut(bundle) {
            *users += 1;
            return Ok(Module { bundle: bundle.to_path_buf(), loaded: loaded.clone() });
        }
        let binary = binary(bundle).ok_or_else(|| PluginError::Load(NO_VERSION.into()))?;
        let loaded = Arc::new(Loaded::enter(bundle, &binary)?);
        open.insert(bundle.to_path_buf(), (loaded.clone(), 1));
        Ok(Module { bundle: bundle.to_path_buf(), loaded })
    }

    pub(super) fn factory(&self) -> Result<ComPtr<IPluginFactory>, PluginError> {
        let get = unsafe {
            self.loaded.library.get::<unsafe extern "system" fn() -> *mut IPluginFactory>(b"GetPluginFactory")
        }
        .map_err(|_| PluginError::Load("not a VST3 plugin".into()))?;
        unsafe { ComPtr::from_raw(get()) }.ok_or_else(|| PluginError::Load("the plugin has no effects".into()))
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        let mut open = open_modules();
        let last = open.get_mut(&self.bundle).is_some_and(|(_, users)| {
            *users -= 1;
            *users == 0
        });
        if !last {
            return;
        }
        open.remove(&self.bundle);
        if let Some(exit) = self.loaded.exit
            && !unsafe { exit() }
        {
            log::warn!("a plugin reported an error while shutting down");
        }
    }
}

#[cfg(target_os = "windows")]
pub(super) fn enter_com() {
    use windows_sys::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    // WARNING: never balanced with CoUninitialize: plugins keep COM objects (e.g. VSTGUI's imaging factory) for the thread's life.
    let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    if hr < 0 && hr != RPC_E_CHANGED_MODE {
        log::warn!("COM could not start on this thread ({hr:#x})");
    }
}

impl Loaded {
    #[cfg(target_os = "windows")]
    fn enter(_bundle: &Path, binary: &Path) -> Result<Loaded, PluginError> {
        use libloading::os::windows::{self, LOAD_WITH_ALTERED_SEARCH_PATH};
        let binary = std::path::absolute(binary).map_err(load_error)?;
        // SAFETY: loading runs the plugin's start-up code; the altered search path lets it find DLLs beside it.
        let library = Library::from(
            unsafe { windows::Library::load_with_flags(&binary, LOAD_WITH_ALTERED_SEARCH_PATH) }.map_err(load_error)?,
        );
        let started = match unsafe { library.get::<unsafe extern "system" fn() -> bool>(b"InitDll") } {
            Ok(init) => unsafe { init() },
            Err(_) => true,
        };
        if !started {
            return Err(PluginError::Load("the plugin failed to start".into()));
        }
        let exit = unsafe { library.get::<Exit>(b"ExitDll") }.ok().map(|f| *f);
        Ok(Loaded { exit, library })
    }

    #[cfg(target_os = "macos")]
    fn enter(bundle: &Path, binary: &Path) -> Result<Loaded, PluginError> {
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
        Ok(Loaded { exit, _bundle: handle, library })
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    fn enter(_bundle: &Path, binary: &Path) -> Result<Loaded, PluginError> {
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
        Ok(Loaded { exit, library })
    }
}

#[cfg(test)]
#[path = "module_tests.rs"]
mod tests;

#[cfg(target_os = "macos")]
mod mac {
    use core_foundation_sys::base::{CFRelease, kCFAllocatorDefault};
    use core_foundation_sys::bundle::{CFBundleCreate, CFBundleRef};
    use core_foundation_sys::url::CFURLCreateFromFileSystemRepresentation;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    pub(super) struct Bundle(CFBundleRef);

    // SAFETY: the bundle is only retained, passed to the plugin entry and released; Core Foundation reference counting is thread-safe.
    unsafe impl Send for Bundle {}
    // SAFETY: as above; no method mutates through a shared reference.
    unsafe impl Sync for Bundle {}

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
