mod editor;
mod host;
mod module;
mod processor;
#[cfg(test)]
pub(crate) mod test_plugin;

use host::{Handler, HostApp, Stream, Waker, raw};
use module::Module;
use processor::Feed;
use rtrb::RingBuffer;
use serde::{Deserialize, Serialize};
use std::ffi::c_char;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{ComPtr, ComWrapper, Interface};

pub use processor::PluginProcessor;

const RING: usize = 1024;
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginInfo {
    pub path: PathBuf,
    pub class_id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginState {
    pub component: Vec<u8>,
    pub controller: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginError {
    Missing(PathBuf),
    Load(String),
    NoClass(String),
    Setup(String),
    State(String),
    Editor(String),
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PluginError::Missing(_) => f.write_str("the plugin file is missing"),
            PluginError::NoClass(_) => f.write_str("the plugin no longer has this effect"),
            PluginError::Load(e) | PluginError::Setup(e) | PluginError::State(e) | PluginError::Editor(e) => {
                f.write_str(e)
            }
        }
    }
}

impl std::error::Error for PluginError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessMode {
    Realtime,
    Offline,
}

pub fn plugin_dirs() -> Vec<PathBuf> {
    let env = |key: &str| std::env::var_os(key).map(PathBuf::from);
    let dirs = if cfg!(target_os = "windows") {
        [
            env("COMMONPROGRAMFILES").map(|p| p.join("VST3")),
            env("LOCALAPPDATA").map(|p| p.join("Programs").join("Common").join("VST3")),
            None,
        ]
    } else if cfg!(target_os = "macos") {
        [
            Some(PathBuf::from("/Library/Audio/Plug-Ins/VST3")),
            env("HOME").map(|h| h.join("Library/Audio/Plug-Ins/VST3")),
            None,
        ]
    } else {
        [env("HOME").map(|h| h.join(".vst3")), Some("/usr/lib/vst3".into()), Some("/usr/local/lib/vst3".into())]
    };
    dirs.into_iter().flatten().collect()
}

pub fn find_bundles(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in roots {
        collect(root, MAX_DEPTH, &mut found);
    }
    found.sort();
    found.dedup();
    found
}

fn collect(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            log::debug!("skipped plugin folder {}: {e}", dir.display());
            return;
        }
    };
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(e) => {
                log::debug!("skipped an entry in {}: {e}", dir.display());
                continue;
            }
        };
        let bundle = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vst3"));
        if bundle && (path.is_dir() || cfg!(target_os = "windows") && path.is_file()) {
            found.push(path);
        } else if !bundle && depth > 0 && path.is_dir() {
            collect(&path, depth - 1, found);
        }
    }
}

pub fn scan_bundle(bundle: &Path) -> Result<Vec<PluginInfo>, PluginError> {
    let module = Module::open(bundle)?;
    let factory = module.factory()?;
    Ok(audio_classes(&factory, bundle).into_iter().filter(|c| c.effect).map(|c| c.info).collect())
}

struct Found {
    cid: TUID,
    info: PluginInfo,
    effect: bool,
}

fn text(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars.iter().map(|c| u8::from_ne_bytes(c.to_ne_bytes())).take_while(|&b| b != 0).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn canonical(bytes: [u8; 16]) -> [u8; 16] {
    let b = bytes;
    if cfg!(target_os = "windows") {
        [b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]
    } else {
        b
    }
}

fn class_hex(cid: &TUID) -> String {
    canonical(cid.map(|c| u8::from_ne_bytes(c.to_ne_bytes()))).iter().map(|b| format!("{b:02X}")).collect()
}

fn parse_class_id(hex: &str) -> Option<TUID> {
    if hex.len() != 32 || !hex.is_ascii() {
        return None;
    }
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(canonical(bytes).map(|b| c_char::from_ne_bytes(b.to_ne_bytes())))
}

fn audio_classes(factory: &ComPtr<IPluginFactory>, bundle: &Path) -> Vec<Found> {
    // SAFETY: PFactoryInfo, PClassInfo and PClassInfo2 are plain C structs of integers and char arrays.
    let mut factory_info: PFactoryInfo = unsafe { std::mem::zeroed() };
    let vendor = if unsafe { factory.getFactoryInfo(&mut factory_info) } == kResultOk {
        text(&factory_info.vendor)
    } else {
        String::new()
    };
    let factory2 = factory.cast::<IPluginFactory2>();
    (0..unsafe { factory.countClasses() })
        .filter_map(|i| {
            let mut c: PClassInfo2 = unsafe { std::mem::zeroed() };
            match &factory2 {
                Some(f) if unsafe { f.getClassInfo2(i, &mut c) } == kResultOk => {}
                _ => {
                    let mut basic: PClassInfo = unsafe { std::mem::zeroed() };
                    if unsafe { factory.getClassInfo(i, &mut basic) } != kResultOk {
                        return None;
                    }
                    c.cid = basic.cid;
                    c.category = basic.category;
                    c.name = basic.name;
                }
            }
            if text(&c.category) != "Audio Module Class" {
                return None;
            }
            let sub = text(&c.subCategories);
            let class_vendor = text(&c.vendor);
            Some(Found {
                cid: c.cid,
                info: PluginInfo {
                    path: bundle.to_path_buf(),
                    class_id: class_hex(&c.cid),
                    name: text(&c.name),
                    vendor: if class_vendor.is_empty() { vendor.clone() } else { class_vendor },
                    version: text(&c.version),
                },
                effect: sub.is_empty() || sub.split('|').any(|s| s == "Fx"),
            })
        })
        .collect()
}

fn create<I: Interface>(factory: &ComPtr<IPluginFactory>, cid: &TUID) -> Option<ComPtr<I>> {
    let mut obj = ptr::null_mut();
    let result = unsafe { factory.createInstance(cid.as_ptr(), I::IID.as_ptr().cast(), &mut obj) };
    if result != kResultOk {
        return None;
    }
    unsafe { ComPtr::from_raw(obj.cast::<I>()) }
}

fn setup(reason: &str) -> PluginError {
    PluginError::Setup(format!("the plugin could not be set up ({reason})"))
}

fn state_error(reason: &str) -> PluginError {
    PluginError::State(format!("the plugin settings could not be {reason}"))
}

fn logged(step: &str, result: tresult) {
    if result != kResultOk {
        log::debug!("plugin {step} returned {result}");
    }
}

struct Layout {
    channels: usize,
    inputs: usize,
    outputs: usize,
}

struct Instance {
    info: PluginInfo,
    latency: AtomicU64,
    active: bool,
    processing: bool,
    separate: bool,
    mode: int32,
    feed: Feed,
    // WARNING: fields drop in this order; every COM pointer must be released before `_module` unloads the plugin code.
    processor: ComPtr<IAudioProcessor>,
    controller: Option<ComPtr<IEditController>>,
    points: Option<(ComPtr<IConnectionPoint>, ComPtr<IConnectionPoint>)>,
    component: ComPtr<IComponent>,
    handler: ComWrapper<Handler>,
    host: ComWrapper<HostApp>,
    factory: ComPtr<IPluginFactory>,
    _module: Module,
}

// SAFETY: VST3 lets the audio thread use the processor while the UI thread uses the controller and component state calls.
unsafe impl Send for Instance {}
// SAFETY: as above; the host never calls one interface from two threads at once.
unsafe impl Sync for Instance {}

impl Instance {
    fn open(bundle: &Path, class_id: &str) -> Result<Instance, PluginError> {
        let cid = parse_class_id(class_id).ok_or_else(|| PluginError::NoClass(class_id.into()))?;
        let module = Module::open(bundle)?;
        let factory = module.factory()?;
        let info = audio_classes(&factory, bundle)
            .into_iter()
            .find(|c| c.cid == cid)
            .ok_or_else(|| PluginError::NoClass(class_id.into()))?
            .info;
        let host = ComWrapper::new(HostApp);
        if let Some(factory3) = factory.cast::<IPluginFactory3>() {
            logged("setHostContext", unsafe { factory3.setHostContext(raw::<_, FUnknown>(&host)) });
        }
        let component = create::<IComponent>(&factory, &cid).ok_or_else(|| setup("the effect could not be created"))?;
        let processor = component.cast::<IAudioProcessor>().ok_or_else(|| setup("not an audio effect"))?;
        if unsafe { component.initialize(raw::<_, FUnknown>(&host)) } != kResultOk {
            return Err(setup("the effect failed to start"));
        }
        let (producer, consumer) = RingBuffer::new(RING);
        let mut instance = Instance {
            info,
            latency: AtomicU64::new(0),
            active: false,
            processing: false,
            separate: false,
            mode: process_mode(ProcessMode::Realtime),
            feed: Feed::new(consumer),
            processor,
            controller: None,
            points: None,
            component,
            handler: ComWrapper::new(Handler::new(producer)),
            host,
            factory,
            _module: module,
        };
        instance.attach_controller();
        Ok(instance)
    }

    fn attach_controller(&mut self) {
        let context = raw::<_, FUnknown>(&self.host);
        let controller = self.component.cast::<IEditController>().or_else(|| {
            let mut cid: TUID = [0; 16];
            if unsafe { self.component.getControllerClassId(&mut cid) } != kResultOk {
                return None;
            }
            let controller = create::<IEditController>(&self.factory, &cid)?;
            if unsafe { controller.initialize(context) } != kResultOk {
                log::warn!("{}: the plugin controls failed to start", self.info.name);
                return None;
            }
            self.separate = true;
            Some(controller)
        });
        let Some(controller) = controller else { return };
        logged("setComponentHandler", unsafe {
            controller.setComponentHandler(raw::<_, IComponentHandler>(&self.handler))
        });
        if self.separate
            && let (Some(a), Some(b)) =
                (self.component.cast::<IConnectionPoint>(), controller.cast::<IConnectionPoint>())
        {
            logged("connect", unsafe { a.connect(b.as_ptr()) });
            logged("connect", unsafe { b.connect(a.as_ptr()) });
            self.points = Some((a, b));
        }
        let stream = Stream::new(Vec::new());
        if unsafe { self.component.getState(raw::<_, IBStream>(&stream)) } == kResultOk {
            stream.rewind();
            logged("setComponentState", unsafe { controller.setComponentState(raw::<_, IBStream>(&stream)) });
        }
        self.controller = Some(controller);
    }

    fn arrange(&self, channels: usize) -> Result<Layout, PluginError> {
        let audio = MediaTypes_::kAudio as MediaType;
        let (input, output) = (BusDirections_::kInput as BusDirection, BusDirections_::kOutput as BusDirection);
        let ins = unsafe { self.component.getBusCount(audio, input) }.max(0);
        let outs = unsafe { self.component.getBusCount(audio, output) }.max(0);
        if outs == 0 {
            return Err(setup("the effect has no audio output"));
        }
        let current = |dir: BusDirection, count: i32| -> Vec<SpeakerArrangement> {
            (0..count)
                .map(|i| {
                    let mut arrangement = 0;
                    logged("getBusArrangement", unsafe { self.processor.getBusArrangement(dir, i, &mut arrangement) });
                    arrangement
                })
                .collect()
        };
        let accepts = |arrangement: SpeakerArrangement| {
            let mut ins_arr = current(input, ins);
            let mut outs_arr = current(output, outs);
            ins_arr.iter_mut().take(1).for_each(|a| *a = arrangement);
            outs_arr[0] = arrangement;
            let result =
                unsafe { self.processor.setBusArrangements(ins_arr.as_mut_ptr(), ins, outs_arr.as_mut_ptr(), outs) };
            result == kResultTrue
                && current(output, 1)[0] == arrangement
                && current(input, ins.min(1)).iter().all(|&a| a == arrangement)
        };
        let plugin_channels = if channels == 1 && accepts(SpeakerArr::kMono) {
            1
        } else if accepts(SpeakerArr::kStereo) {
            2
        } else {
            return Err(setup("the effect works in neither mono nor stereo"));
        };
        for (dir, count) in [(input, ins), (output, outs)] {
            for i in 0..count {
                logged("activateBus", unsafe { self.component.activateBus(audio, dir, i, u8::from(i == 0)) });
            }
        }
        Ok(Layout { channels: plugin_channels, inputs: ins as usize, outputs: outs as usize })
    }

    fn start(&mut self, mode: ProcessMode, rate: u32, max_block: usize) -> Result<(), PluginError> {
        if unsafe { self.processor.canProcessSampleSize(SymbolicSampleSizes_::kSample32 as int32) } != kResultTrue {
            return Err(setup("the effect does not support 32-bit audio"));
        }
        self.mode = process_mode(mode);
        let mut process_setup = ProcessSetup {
            processMode: self.mode,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as int32,
            maxSamplesPerBlock: i32::try_from(max_block).map_err(|_| setup("the block size is too large"))?,
            sampleRate: f64::from(rate),
        };
        if unsafe { self.processor.setupProcessing(&mut process_setup) } != kResultOk {
            return Err(setup("the effect refused the sample rate or block size"));
        }
        if unsafe { self.component.setActive(1) } != kResultOk {
            return Err(setup("the effect failed to switch on"));
        }
        self.active = true;
        self.refresh_latency();
        logged("setProcessing", unsafe { self.processor.setProcessing(1) });
        self.processing = true;
        Ok(())
    }

    fn latency(&self) -> u64 {
        self.latency.load(Ordering::Relaxed)
    }

    fn refresh_latency(&self) {
        self.latency.store(u64::from(unsafe { self.processor.getLatencySamples() }), Ordering::Relaxed);
    }

    fn state(&self) -> Result<PluginState, PluginError> {
        let component = Stream::new(Vec::new());
        if unsafe { self.component.getState(raw::<_, IBStream>(&component)) } != kResultOk {
            return Err(state_error("read"));
        }
        let controller = Stream::new(Vec::new());
        if let Some(c) = &self.controller {
            logged("getState", unsafe { c.getState(raw::<_, IBStream>(&controller)) });
        }
        Ok(PluginState { component: component.bytes(), controller: controller.bytes() })
    }

    fn set_state(&self, state: &PluginState) -> Result<(), PluginError> {
        self.handler.discard();
        if !state.component.is_empty() {
            let stream = Stream::new(state.component.clone());
            if unsafe { self.component.setState(raw::<_, IBStream>(&stream)) } != kResultOk {
                return Err(state_error("restored"));
            }
            if let Some(c) = &self.controller {
                let stream = Stream::new(state.component.clone());
                logged("setComponentState", unsafe { c.setComponentState(raw::<_, IBStream>(&stream)) });
            }
        }
        if !state.controller.is_empty()
            && let Some(c) = &self.controller
        {
            let stream = Stream::new(state.controller.clone());
            if unsafe { c.setState(raw::<_, IBStream>(&stream)) } != kResultOk {
                return Err(state_error("restored"));
            }
        }
        self.refresh_latency();
        Ok(())
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            if self.processing {
                logged("setProcessing", self.processor.setProcessing(0));
            }
            if self.active {
                logged("setActive", self.component.setActive(0));
            }
            if let Some((a, b)) = &self.points {
                logged("disconnect", a.disconnect(b.as_ptr()));
                logged("disconnect", b.disconnect(a.as_ptr()));
            }
            if self.separate
                && let Some(controller) = &self.controller
            {
                logged("terminate", controller.terminate());
            }
            logged("terminate", self.component.terminate());
        }
    }
}

fn process_mode(mode: ProcessMode) -> int32 {
    match mode {
        ProcessMode::Realtime => ProcessModes_::kRealtime as int32,
        ProcessMode::Offline => ProcessModes_::kOffline as int32,
    }
}

pub struct Plugin {
    processor: PluginProcessor,
    control: PluginControl,
}

impl Plugin {
    pub fn load(
        bundle: &Path,
        class_id: &str,
        mode: ProcessMode,
        rate: u32,
        channels: usize,
        max_block: usize,
    ) -> Result<Plugin, PluginError> {
        if !(1..=2).contains(&channels) || max_block == 0 || rate == 0 {
            return Err(setup("unsupported channel count, block size or sample rate"));
        }
        let mut instance = Instance::open(bundle, class_id)?;
        let layout = instance.arrange(channels)?;
        instance.start(mode, rate, max_block)?;
        let instance = Arc::new(instance);
        let processor = PluginProcessor::new(instance.clone(), &layout, rate, channels, max_block);
        Ok(Plugin { processor, control: PluginControl { editor: None, instance, last: None } })
    }

    pub fn info(&self) -> &PluginInfo {
        self.control.info()
    }

    pub fn latency(&self) -> u64 {
        self.control.latency()
    }

    pub fn state(&mut self) -> Result<PluginState, PluginError> {
        self.control.state()
    }

    pub fn set_state(&mut self, state: &PluginState) -> Result<(), PluginError> {
        self.control.set_state(state)
    }

    pub fn split(self) -> (PluginProcessor, PluginControl) {
        (self.processor, self.control)
    }
}

pub struct PluginControl {
    // WARNING: `editor` must drop before `instance` so the view is removed before the controller terminates.
    editor: Option<editor::Editor>,
    instance: Arc<Instance>,
    last: Option<PluginState>,
}

impl PluginControl {
    pub fn info(&self) -> &PluginInfo {
        &self.instance.info
    }

    pub fn latency(&self) -> u64 {
        self.instance.latency()
    }

    pub fn state(&mut self) -> Result<PluginState, PluginError> {
        self.instance.flush();
        let state = self.instance.state()?;
        self.last = Some(state.clone());
        Ok(state)
    }

    pub fn set_state(&mut self, state: &PluginState) -> Result<(), PluginError> {
        self.last = Some(state.clone());
        self.instance.set_state(state)
    }

    pub(crate) fn last_state(&self) -> Option<&PluginState> {
        self.last.as_ref()
    }

    pub fn set_parameter(&mut self, id: u32, normalized: f64) {
        if let Some(c) = &self.instance.controller {
            logged("setParamNormalized", unsafe { c.setParamNormalized(id, normalized) });
        }
        self.instance.handler.push(id, normalized);
    }

    pub fn take_edited(&self) -> bool {
        self.instance.handler.take_edited()
    }

    pub fn set_edit_waker(&mut self, wake: Waker) {
        self.instance.handler.set_waker(wake);
    }

    pub fn has_editor(&self) -> bool {
        editor::SUPPORTED && self.instance.controller.is_some()
    }

    pub fn open_editor(&mut self, title: &str) -> Result<(), PluginError> {
        if self.editor_open() {
            return Ok(());
        }
        let controller =
            self.instance.controller.as_ref().ok_or_else(|| PluginError::Editor("the plugin has no window".into()))?;
        self.editor = Some(editor::Editor::open(controller, title)?);
        Ok(())
    }

    pub fn close_editor(&mut self) {
        self.editor = None;
    }

    pub fn editor_open(&self) -> bool {
        self.editor.as_ref().is_some_and(editor::Editor::is_open)
    }
}

#[cfg(test)]
#[path = "plugin_tests.rs"]
pub(crate) mod tests;
