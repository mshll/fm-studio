mod channels;
mod editor;
mod host;
mod lifecycle;
mod module;
mod parameters;
mod preset_folders;
mod presets;
mod processor;
#[cfg(test)]
pub(crate) mod test_plugin;
mod vst2;
mod vstpreset;
#[cfg(all(test, target_os = "windows"))]
pub(crate) use vst2::test_effect;
#[cfg(target_os = "windows")]
mod window;

use crate::{EffectSettings, Planar, RackEffect};
use host::{Handler, HostApp, Stream, Waker, raw};
use lifecycle::lifecycle;
use module::Module;
use processor::Feed;
use rtrb::RingBuffer;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::ffi::c_char;
use std::fmt;
use std::fs;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{ComPtr, ComWrapper, Interface};

pub use parameters::PluginParameter;
use processor::Vst3Processor;

const RING: usize = 1024;
const MAX_DEPTH: usize = 8;

pub const BLOCKED: &str = "it closed FM Studio the last time it ran";

static BLOCKED_BUNDLES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

thread_local! {
    static RUNNING: Cell<*const [u8]> = const { Cell::new(ptr::slice_from_raw_parts(ptr::null(), 0)) };
}

pub fn running_plugin(write: &mut dyn FnMut(&[u8])) {
    let running = RUNNING.get();
    if !running.is_null() {
        // SAFETY: a non-null pointer is the name of a processor that is running on this thread and outlives its `Running`.
        write(unsafe { &*running });
    }
}

struct Running(*const [u8]);

impl Running {
    fn enter(name: &[u8]) -> Running {
        Running(RUNNING.replace(name))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.set(self.0);
    }
}

pub fn set_blocked_plugins(bundles: Vec<PathBuf>) {
    *BLOCKED_BUNDLES.lock().unwrap_or_else(PoisonError::into_inner) = bundles;
}

fn blocked(bundle: &Path) -> bool {
    BLOCKED_BUNDLES.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|b| b == bundle)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginInfo {
    pub path: PathBuf,
    pub class_id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginFormat {
    Vst3,
    Vst2,
}

impl PluginFormat {
    pub fn of(path: &Path) -> PluginFormat {
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vst3")) { PluginFormat::Vst3 } else { PluginFormat::Vst2 }
    }

    pub fn name(self) -> &'static str {
        match self {
            PluginFormat::Vst3 => "VST3",
            PluginFormat::Vst2 => "VST2",
        }
    }
}

impl PluginInfo {
    pub fn format(&self) -> PluginFormat {
        PluginFormat::of(&self.path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Precheck {
    Scan,
    Skip,
    Unusable(PluginError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorParent {
    pub handle: isize,
    pub top: i32,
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
    NoEditor,
    Unsupported(String),
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PluginError::Missing(_) => f.write_str("the plugin file is missing"),
            PluginError::NoClass(_) => f.write_str("the plugin no longer has this effect"),
            PluginError::NoEditor => f.write_str("the effect has no window of its own"),
            PluginError::Load(e) | PluginError::Setup(e) | PluginError::State(e) | PluginError::Editor(e) | PluginError::Unsupported(e) => {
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

pub fn default_plugin_dirs() -> Vec<PathBuf> {
    let env = |key: &str| std::env::var_os(key).map(PathBuf::from);
    let dirs = if cfg!(target_os = "windows") {
        vec![
            env("COMMONPROGRAMFILES").map(|p| p.join("VST3")),
            env("LOCALAPPDATA").map(|p| p.join("Programs").join("Common").join("VST3")),
            env("PROGRAMFILES").map(|p| p.join("VSTPlugins")),
            env("PROGRAMFILES").map(|p| p.join("Steinberg").join("VSTPlugins")),
            env("COMMONPROGRAMFILES").map(|p| p.join("VST2")),
        ]
    } else if cfg!(target_os = "macos") {
        vec![Some(PathBuf::from("/Library/Audio/Plug-Ins/VST3")), env("HOME").map(|h| h.join("Library/Audio/Plug-Ins/VST3"))]
    } else {
        vec![env("HOME").map(|h| h.join(".vst3")), Some("/usr/lib/vst3".into()), Some("/usr/local/lib/vst3".into())]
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
        let library = cfg!(target_os = "windows") && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"));
        if bundle && (path.is_dir() || cfg!(target_os = "windows") && path.is_file()) || library && path.is_file() {
            found.push(path);
        } else if !bundle && depth > 0 && path.is_dir() {
            collect(&path, depth - 1, found);
        }
    }
}

pub fn precheck(path: &Path) -> Precheck {
    match PluginFormat::of(path) {
        PluginFormat::Vst3 => module::precheck(path),
        PluginFormat::Vst2 => vst2::precheck(path),
    }
}

pub fn scan_bundle(bundle: &Path) -> Result<Vec<PluginInfo>, PluginError> {
    match PluginFormat::of(bundle) {
        PluginFormat::Vst3 => scan_vst3(bundle),
        PluginFormat::Vst2 => vst2::scan(bundle),
    }
}

fn scan_vst3(bundle: &Path) -> Result<Vec<PluginInfo>, PluginError> {
    let module = Module::open(bundle)?;
    let factory = module.factory()?;
    effects(audio_classes(&factory, bundle))
}

const INSTRUMENT: &str = "it is an instrument";

fn instrument() -> PluginError {
    PluginError::Unsupported(INSTRUMENT.into())
}

fn effects(classes: Vec<Found>) -> Result<Vec<PluginInfo>, PluginError> {
    let instruments = classes.iter().any(|c| c.instrument);
    let found: Vec<PluginInfo> = classes.into_iter().filter(|c| c.effect).map(|c| c.info).collect();
    if found.is_empty() && instruments {
        return Err(instrument());
    }
    Ok(found)
}

struct Found {
    cid: TUID,
    info: PluginInfo,
    effect: bool,
    instrument: bool,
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
    let vendor = if unsafe { factory.getFactoryInfo(&mut factory_info) } == kResultOk { text(&factory_info.vendor) } else { String::new() };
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
                instrument: sub.split('|').any(|s| s == "Instrument"),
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
    inputs: usize,
    outputs: usize,
    input_buses: usize,
    output_buses: usize,
    aux_inputs: Vec<usize>,
    aux_outputs: Vec<usize>,
}

struct Instance {
    info: PluginInfo,
    latency: AtomicU64,
    restores: AtomicU32,
    active: bool,
    processing: bool,
    separate: bool,
    mode: int32,
    sample_size: int32,
    feed: Feed,
    // WARNING: `drop` releases `points`, then `controller`, before the component stops; the rest drop in field order, all before `_module` unloads the plugin code.
    points: Option<(ComPtr<IConnectionPoint>, ComPtr<IConnectionPoint>)>,
    controller: Option<ComPtr<IEditController>>,
    processor: ComPtr<IAudioProcessor>,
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
        let info =
            audio_classes(&factory, bundle).into_iter().find(|c| c.cid == cid).ok_or_else(|| PluginError::NoClass(class_id.into()))?.info;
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
            restores: AtomicU32::new(0),
            active: false,
            processing: false,
            separate: false,
            mode: process_mode(ProcessMode::Realtime),
            sample_size: SymbolicSampleSizes_::kSample32 as int32,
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
        logged("setComponentHandler", unsafe { controller.setComponentHandler(raw::<_, IComponentHandler>(&self.handler)) });
        if self.separate
            && let (Some(a), Some(b)) = (self.component.cast::<IConnectionPoint>(), controller.cast::<IConnectionPoint>())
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
        let width = |arrangement: SpeakerArrangement| arrangement.count_ones() as usize;
        let propose = |arrangement: SpeakerArrangement| {
            let mut ins_arr = current(input, ins);
            let mut outs_arr = current(output, outs);
            ins_arr.iter_mut().take(1).for_each(|a| *a = arrangement);
            outs_arr[0] = arrangement;
            logged("setBusArrangements", unsafe {
                self.processor.setBusArrangements(ins_arr.as_mut_ptr(), ins, outs_arr.as_mut_ptr(), outs)
            });
            let main_input = current(input, ins.min(1)).first().map_or(0, |&a| width(a));
            (main_input, width(current(output, 1)[0]))
        };
        let preferred = if channels == 1 { [SpeakerArr::kMono, SpeakerArr::kStereo] } else { [SpeakerArr::kStereo, SpeakerArr::kMono] };
        let (inputs, outputs) = preferred
            .into_iter()
            .map(propose)
            .find(|(_, outputs)| (1..=2).contains(outputs))
            .ok_or_else(|| setup("the effect works in neither mono nor stereo"))?;
        for (dir, count) in [(input, ins), (output, outs)] {
            for i in 0..count {
                logged("activateBus", unsafe { self.component.activateBus(audio, dir, i, u8::from(i == 0)) });
            }
        }
        let aux = |dir: BusDirection, count: i32| current(dir, count).into_iter().skip(1).map(width).collect();
        Ok(Layout {
            inputs,
            outputs,
            input_buses: ins as usize,
            output_buses: outs as usize,
            aux_inputs: aux(input, ins),
            aux_outputs: aux(output, outs),
        })
    }

    fn start(&mut self, mode: ProcessMode, rate: u32, max_block: usize) -> Result<(), PluginError> {
        self.sample_size = [SymbolicSampleSizes_::kSample32, SymbolicSampleSizes_::kSample64]
            .into_iter()
            .map(|size| size as int32)
            .find(|&size| unsafe { self.processor.canProcessSampleSize(size) } == kResultTrue)
            .ok_or_else(|| setup("the effect takes neither 32-bit nor 64-bit audio"))?;
        self.mode = process_mode(mode);
        let mut process_setup = ProcessSetup {
            processMode: self.mode,
            symbolicSampleSize: self.sample_size,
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

    fn double(&self) -> bool {
        self.sample_size == SymbolicSampleSizes_::kSample64 as int32
    }

    fn refresh_latency(&self) {
        self.latency.store(u64::from(unsafe { self.processor.getLatencySamples() }), Ordering::Relaxed);
    }

    fn reported_latency(&self) -> u64 {
        if self.handler.take_latency_changed() {
            self.restart();
        }
        self.latency()
    }

    fn restart(&self) {
        let _claim = self.feed.wait();
        unsafe {
            logged("setProcessing", self.processor.setProcessing(0));
            logged("setActive", self.component.setActive(0));
            logged("setActive", self.component.setActive(1));
            logged("setProcessing", self.processor.setProcessing(1));
        }
        self.refresh_latency();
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
        self.apply(state).map_err(|(error, _)| error)
    }

    fn apply(&self, state: &PluginState) -> Result<(), (PluginError, bool)> {
        let restored = self.restore(state);
        self.restores.fetch_add(1, Ordering::Release);
        self.refresh_latency();
        restored
    }

    fn restore(&self, state: &PluginState) -> Result<(), (PluginError, bool)> {
        self.handler.discard();
        let component = !state.component.is_empty();
        if component {
            let stream = Stream::new(state.component.clone());
            if unsafe { self.component.setState(raw::<_, IBStream>(&stream)) } != kResultOk {
                return Err((state_error("restored"), false));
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
                return Err((state_error("restored"), component));
            }
        }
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
            if let Some((a, b)) = self.points.take() {
                logged("disconnect", a.disconnect(b.as_ptr()));
                logged("disconnect", b.disconnect(a.as_ptr()));
            }
            if let Some(controller) = self.controller.take()
                && self.separate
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
        if blocked(bundle) {
            return Err(PluginError::Load(BLOCKED.into()));
        }
        let _lifecycle = lifecycle();
        let (processor, control) = match PluginFormat::of(bundle) {
            PluginFormat::Vst3 => {
                let (processor, control) = load_vst3(bundle, class_id, mode, rate, channels, max_block)?;
                (ProcessorKind::Vst3(Box::new(processor)), ControlKind::Vst3(control))
            }
            PluginFormat::Vst2 => {
                let (processor, control) = vst2::load(bundle, class_id, mode, rate, channels, max_block)?;
                (ProcessorKind::Vst2(Box::new(processor)), ControlKind::Vst2(control))
            }
        };
        let name = format!("{}\n", bundle.to_string_lossy()).into_bytes().into_boxed_slice();
        Ok(Plugin {
            processor: PluginProcessor { kind: ManuallyDrop::new(processor), name },
            control: PluginControl { kind: ManuallyDrop::new(control), last: None },
        })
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

fn load_vst3(
    bundle: &Path,
    class_id: &str,
    mode: ProcessMode,
    rate: u32,
    channels: usize,
    max_block: usize,
) -> Result<(Vst3Processor, Vst3Control), PluginError> {
    let mut instance = Instance::open(bundle, class_id)?;
    let layout = instance.arrange(channels)?;
    instance.start(mode, rate, max_block)?;
    let special = presets::Special::scan(instance.controller.as_ref());
    if let Some(id) = special.bypass {
        instance.handler.keep_bypass(id);
    }
    let instance = Arc::new(instance);
    let processor = Vst3Processor::new(instance.clone(), &layout, special.bypass, rate, channels, max_block);
    Ok((processor, Vst3Control { editor: None, special, shelved: Vec::new(), bypassed: None, instance }))
}

enum ProcessorKind {
    Vst3(Box<Vst3Processor>),
    Vst2(Box<vst2::Processor>),
}

pub struct PluginProcessor {
    kind: ManuallyDrop<ProcessorKind>,
    name: Box<[u8]>,
}

impl Drop for PluginProcessor {
    fn drop(&mut self) {
        let _lifecycle = lifecycle();
        // SAFETY: the value is dropped once, here, and never used again.
        unsafe { ManuallyDrop::drop(&mut self.kind) };
    }
}

impl RackEffect for PluginProcessor {
    fn prepare(&mut self, _rate: u32, _channels: usize, _max_block: usize) {}

    fn latency(&self) -> u64 {
        match &*self.kind {
            ProcessorKind::Vst3(p) => p.latency(),
            ProcessorKind::Vst2(p) => p.latency(),
        }
    }

    fn set(&mut self, _settings: &EffectSettings) {}

    fn reset(&mut self) {
        let _running = Running::enter(&self.name);
        match &mut *self.kind {
            ProcessorKind::Vst3(p) => p.reset(),
            ProcessorKind::Vst2(p) => p.reset(),
        }
    }

    fn process(&mut self, block: &mut Planar) {
        let _running = Running::enter(&self.name);
        match &mut *self.kind {
            ProcessorKind::Vst3(p) => p.process(block),
            ProcessorKind::Vst2(p) => p.process(block),
        }
    }

    fn has_bypass(&self) -> bool {
        match &*self.kind {
            ProcessorKind::Vst3(p) => p.has_bypass(),
            ProcessorKind::Vst2(_) => false,
        }
    }

    fn set_bypass(&mut self, bypassed: bool) {
        if let ProcessorKind::Vst3(p) = &mut *self.kind {
            p.set_bypass(bypassed);
        }
    }
}

enum ControlKind {
    Vst3(Vst3Control),
    Vst2(vst2::Control),
}

pub struct PluginControl {
    kind: ManuallyDrop<ControlKind>,
    last: Option<PluginState>,
}

impl Drop for PluginControl {
    fn drop(&mut self) {
        let _lifecycle = lifecycle();
        // SAFETY: the value is dropped once, here, and never used again.
        unsafe { ManuallyDrop::drop(&mut self.kind) };
    }
}

impl PluginControl {
    pub fn info(&self) -> &PluginInfo {
        match &*self.kind {
            ControlKind::Vst3(c) => &c.instance.info,
            ControlKind::Vst2(c) => c.info(),
        }
    }

    pub fn latency(&self) -> u64 {
        match &*self.kind {
            ControlKind::Vst3(c) => c.instance.reported_latency(),
            ControlKind::Vst2(c) => c.latency(),
        }
    }

    pub fn state(&mut self) -> Result<PluginState, PluginError> {
        let state = match &mut *self.kind {
            ControlKind::Vst3(c) => c.state()?,
            ControlKind::Vst2(c) => c.state()?,
        };
        self.last = Some(state.clone());
        Ok(state)
    }

    pub fn set_state(&mut self, state: &PluginState) -> Result<(), PluginError> {
        self.last = Some(state.clone());
        match &mut *self.kind {
            ControlKind::Vst3(c) => c.instance.set_state(state),
            ControlKind::Vst2(c) => c.set_state(state),
        }
    }

    pub(crate) fn last_state(&self) -> Option<&PluginState> {
        self.last.as_ref()
    }

    pub fn set_parameter(&mut self, id: u32, normalized: f64) {
        match &mut *self.kind {
            ControlKind::Vst3(c) => c.set_parameter(id, normalized),
            ControlKind::Vst2(c) => c.set_parameter(id, normalized),
        }
    }

    pub fn take_edited(&self) -> bool {
        match &*self.kind {
            ControlKind::Vst3(c) => c.instance.handler.take_edited(),
            ControlKind::Vst2(c) => c.take_edited(),
        }
    }

    pub fn set_edit_waker(&mut self, wake: Waker) {
        match &mut *self.kind {
            ControlKind::Vst3(c) => c.instance.handler.set_waker(wake),
            ControlKind::Vst2(c) => c.set_edit_waker(wake),
        }
    }

    pub fn has_editor(&self) -> bool {
        match &*self.kind {
            ControlKind::Vst3(c) => editor::SUPPORTED && c.instance.controller.is_some(),
            ControlKind::Vst2(c) => c.has_editor(),
        }
    }

    pub fn open_editor(&mut self, parent: EditorParent) -> Result<(i32, i32), PluginError> {
        match &mut *self.kind {
            ControlKind::Vst3(c) => c.open_editor(parent),
            ControlKind::Vst2(c) => c.open_editor(parent),
        }
    }

    pub fn editor_size(&self) -> Option<(i32, i32)> {
        match &*self.kind {
            ControlKind::Vst3(c) => c.editor.as_ref()?.size(),
            ControlKind::Vst2(c) => c.editor_size(),
        }
    }

    pub fn editor_resizable(&self) -> bool {
        match &*self.kind {
            ControlKind::Vst3(c) => c.editor.as_ref().is_some_and(editor::Editor::resizable),
            ControlKind::Vst2(_) => false,
        }
    }

    pub fn resize_editor(&mut self, width: i32, height: i32) -> Option<(i32, i32)> {
        match &mut *self.kind {
            ControlKind::Vst3(c) => c.editor.as_ref()?.resize(width, height),
            ControlKind::Vst2(c) => c.editor_size(),
        }
    }

    pub fn take_editor_resized(&self) -> Option<(i32, i32)> {
        match &*self.kind {
            ControlKind::Vst3(c) => c.editor.as_ref()?.take_resized(),
            ControlKind::Vst2(c) => c.take_editor_resized(),
        }
    }

    pub fn close_editor(&mut self) {
        match &mut *self.kind {
            ControlKind::Vst3(c) => c.editor = None,
            ControlKind::Vst2(c) => c.close_editor(),
        }
    }

    pub fn clear_tail(&self) {
        if let ControlKind::Vst2(c) = &*self.kind {
            c.clear_tail();
        }
    }

    pub fn editor_open(&self) -> bool {
        match &*self.kind {
            ControlKind::Vst3(c) => c.editor.as_ref().is_some_and(editor::Editor::is_open),
            ControlKind::Vst2(c) => c.editor_open(),
        }
    }
}

struct Vst3Control {
    // WARNING: `editor` must drop before `instance` so the view is removed before the controller terminates.
    editor: Option<editor::Editor>,
    special: presets::Special,
    shelved: Vec<preset_folders::Shelved>,
    bypassed: Option<bool>,
    instance: Arc<Instance>,
}

impl Vst3Control {
    fn state(&mut self) -> Result<PluginState, PluginError> {
        self.instance.flush();
        self.instance.state()
    }

    fn set_parameter(&mut self, id: u32, normalized: f64) {
        if let Some(c) = &self.instance.controller {
            logged("setParamNormalized", unsafe { c.setParamNormalized(id, normalized) });
        }
        self.instance.handler.push(id, normalized);
    }

    fn open_editor(&mut self, parent: EditorParent) -> Result<(i32, i32), PluginError> {
        if let Some(size) = self.editor.as_ref().and_then(editor::Editor::size) {
            return Ok(size);
        }
        self.editor = None;
        let controller = self.instance.controller.as_ref().ok_or(PluginError::NoEditor)?;
        let handler = self.instance.handler.clone();
        let (editor, size) = editor::Editor::open(controller, parent, Box::new(move || handler.wake()))?;
        self.editor = Some(editor);
        Ok(size)
    }
}

#[cfg(test)]
#[path = "plugin_tests.rs"]
pub(crate) mod tests;
