// Adapted from examples/gain.rs of the vst3 crate 0.3.0 (MIT OR Apache-2.0, Micah Johnston).

use std::cell::Cell;
use std::ffi::{c_char, c_void};
use std::ptr;

use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper, uid};

const NAME: &str = "FM Studio Test Filter";
const VENDOR: &str = "FM Studio";
const AMOUNT: ParamID = 0;
const DEFAULT_AMOUNT: f64 = 0.25;

fn copy_cstring(src: &str, dst: &mut [c_char]) {
    for (d, s) in dst.iter_mut().zip(src.bytes().chain([0])) {
        *d = s as c_char;
    }
}

fn copy_wstring(src: &str, dst: &mut [TChar]) {
    for (d, s) in dst.iter_mut().zip(src.encode_utf16().chain([0])) {
        *d = s;
    }
}

fn is(value: i32, constant: impl Into<i64>) -> bool {
    i64::from(value) == constant.into()
}

unsafe fn read_state(stream: *mut IBStream) -> Option<(f64, u32)> {
    let stream = unsafe { ComRef::from_raw(stream) }?;
    let mut amount = [0u8; 8];
    let mut read = 0;
    let result = unsafe { stream.read(amount.as_mut_ptr().cast(), 8, &mut read) };
    if result != kResultOk || read != 8 {
        return None;
    }
    let mut latency = [0u8; 5];
    let result = unsafe { stream.read(latency.as_mut_ptr().cast(), 5, &mut read) };
    let latency = match (result == kResultOk, read) {
        (true, 0) => 0,
        (true, 4) => u32::from_le_bytes([latency[0], latency[1], latency[2], latency[3]]),
        _ => return None,
    };
    Some((f64::from_le_bytes(amount).clamp(0.0, 1.0), latency))
}

struct Filter {
    amount: Cell<f64>,
    latency: Cell<u32>,
    arrangement: Cell<SpeakerArrangement>,
    memory: [Cell<f32>; 2],
}

impl Class for Filter {
    type Interfaces = (IComponent, IAudioProcessor, IConnectionPoint);
}

impl Filter {
    const CID: TUID = uid(0x464D5374, 0x7564696F, 0x54657374, 0x46696C74);

    fn channels(&self) -> usize {
        if self.arrangement.get() == SpeakerArr::kMono { 1 } else { 2 }
    }
}

impl IPluginBaseTrait for Filter {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

impl IComponentTrait for Filter {
    unsafe fn getControllerClassId(&self, class_id: *mut TUID) -> tresult {
        unsafe { *class_id = Controller::CID };
        kResultOk
    }

    unsafe fn setIoMode(&self, _mode: IoMode) -> tresult {
        kResultOk
    }

    unsafe fn getBusCount(&self, media_type: MediaType, _dir: BusDirection) -> i32 {
        i32::from(is(media_type, MediaTypes_::kAudio))
    }

    unsafe fn getBusInfo(&self, media_type: MediaType, dir: BusDirection, index: i32, bus: *mut BusInfo) -> tresult {
        if !is(media_type, MediaTypes_::kAudio) || index != 0 {
            return kInvalidArgument;
        }
        let bus = unsafe { &mut *bus };
        bus.mediaType = media_type;
        bus.direction = dir;
        bus.channelCount = if self.channels() == 1 { 1 } else { 2 };
        copy_wstring(if is(dir, BusDirections_::kInput) { "Input" } else { "Output" }, &mut bus.name);
        bus.busType = BusTypes_::kMain as BusType;
        bus.flags = BusInfo_::BusFlags_::kDefaultActive as uint32;
        kResultOk
    }

    unsafe fn getRoutingInfo(&self, _in_info: *mut RoutingInfo, _out_info: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }

    unsafe fn activateBus(&self, _media_type: MediaType, _dir: BusDirection, _index: i32, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn setActive(&self, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        match unsafe { read_state(state) } {
            Some((amount, latency)) => {
                self.amount.set(amount);
                self.latency.set(latency);
                kResultOk
            }
            None => kResultFalse,
        }
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let Some(stream) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let mut bytes = self.amount.get().to_le_bytes().to_vec();
        if self.latency.get() > 0 {
            bytes.extend(self.latency.get().to_le_bytes());
        }
        let size = bytes.len() as i32;
        let mut written = 0;
        let result = unsafe { stream.write(bytes.as_mut_ptr().cast(), size, &mut written) };
        if result == kResultOk && written == size { kResultOk } else { kResultFalse }
    }
}

impl IAudioProcessorTrait for Filter {
    unsafe fn setBusArrangements(
        &self,
        inputs: *mut SpeakerArrangement,
        num_ins: i32,
        outputs: *mut SpeakerArrangement,
        num_outs: i32,
    ) -> tresult {
        if num_ins != 1 || num_outs != 1 {
            return kResultFalse;
        }
        let (input, output) = unsafe { (*inputs, *outputs) };
        if input != output || (input != SpeakerArr::kMono && input != SpeakerArr::kStereo) {
            return kResultFalse;
        }
        self.arrangement.set(input);
        kResultTrue
    }

    unsafe fn getBusArrangement(&self, _dir: BusDirection, index: i32, arr: *mut SpeakerArrangement) -> tresult {
        if index != 0 {
            return kInvalidArgument;
        }
        unsafe { *arr = self.arrangement.get() };
        kResultOk
    }

    unsafe fn canProcessSampleSize(&self, symbolic_sample_size: i32) -> tresult {
        if is(symbolic_sample_size, SymbolicSampleSizes_::kSample32) { kResultTrue } else { kResultFalse }
    }

    unsafe fn getLatencySamples(&self) -> u32 {
        self.latency.get()
    }

    unsafe fn setupProcessing(&self, _setup: *mut ProcessSetup) -> tresult {
        kResultOk
    }

    unsafe fn setProcessing(&self, state: TBool) -> tresult {
        if state == 0 {
            self.memory.iter().for_each(|m| m.set(0.0));
        }
        kResultOk
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        let data = unsafe { &*data };
        if let Some(changes) = unsafe { ComRef::from_raw(data.inputParameterChanges) } {
            for index in 0..unsafe { changes.getParameterCount() } {
                let Some(queue) = (unsafe { ComRef::from_raw(changes.getParameterData(index)) }) else { continue };
                let points = unsafe { queue.getPointCount() };
                if unsafe { queue.getParameterId() } != AMOUNT || points < 1 {
                    continue;
                }
                let (mut offset, mut value) = (0, 0.0);
                if unsafe { queue.getPoint(points - 1, &mut offset, &mut value) } == kResultTrue {
                    self.amount.set(value.clamp(0.0, 1.0));
                }
            }
        }
        if data.numInputs < 1 || data.numOutputs < 1 || data.numSamples < 1 {
            return kResultOk;
        }
        let (input, output) = unsafe { (&*data.inputs, &*data.outputs) };
        let channels = input.numChannels.min(output.numChannels).clamp(0, 2) as usize;
        let a = self.amount.get() as f32;
        for (c, memory) in self.memory.iter().enumerate().take(channels) {
            // SAFETY: the host gives `channels` buffers of `numSamples` each; raw access allows in-place buffers.
            let (x, out) =
                unsafe { (*input.__field0.channelBuffers32.add(c), *output.__field0.channelBuffers32.add(c)) };
            let mut y = memory.get();
            for i in 0..data.numSamples as usize {
                y += a * (unsafe { *x.add(i) } - y);
                unsafe { *out.add(i) = y };
            }
            memory.set(y);
        }
        kResultOk
    }

    unsafe fn getTailSamples(&self) -> u32 {
        0
    }
}

impl IConnectionPointTrait for Filter {
    unsafe fn connect(&self, other: *mut IConnectionPoint) -> tresult {
        if other.is_null() { kInvalidArgument } else { kResultOk }
    }

    unsafe fn disconnect(&self, _other: *mut IConnectionPoint) -> tresult {
        kResultOk
    }

    unsafe fn notify(&self, _message: *mut IMessage) -> tresult {
        kResultOk
    }
}

struct Controller {
    amount: Cell<f64>,
}

impl Class for Controller {
    type Interfaces = (IEditController, IConnectionPoint);
}

impl Controller {
    const CID: TUID = uid(0x464D5374, 0x7564696F, 0x54657374, 0x4374726C);
}

impl IPluginBaseTrait for Controller {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

impl IEditControllerTrait for Controller {
    unsafe fn setComponentState(&self, state: *mut IBStream) -> tresult {
        match unsafe { read_state(state) } {
            Some((amount, _)) => {
                self.amount.set(amount);
                kResultOk
            }
            None => kResultFalse,
        }
    }

    unsafe fn setState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }

    unsafe fn getState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }

    unsafe fn getParameterCount(&self) -> i32 {
        1
    }

    unsafe fn getParameterInfo(&self, param_index: i32, info: *mut ParameterInfo) -> tresult {
        if param_index != 0 {
            return kInvalidArgument;
        }
        let info = unsafe { &mut *info };
        info.id = AMOUNT;
        copy_wstring("Amount", &mut info.title);
        copy_wstring("Amount", &mut info.shortTitle);
        copy_wstring("", &mut info.units);
        info.stepCount = 0;
        info.defaultNormalizedValue = DEFAULT_AMOUNT;
        info.unitId = 0;
        info.flags = ParameterInfo_::ParameterFlags_::kCanAutomate as int32;
        kResultOk
    }

    unsafe fn getParamStringByValue(&self, id: u32, value_normalized: f64, string: *mut String128) -> tresult {
        if id != AMOUNT {
            return kInvalidArgument;
        }
        copy_wstring(&format!("{value_normalized:.2}"), unsafe { &mut *string });
        kResultOk
    }

    unsafe fn getParamValueByString(&self, _id: u32, _string: *mut TChar, _value_normalized: *mut f64) -> tresult {
        kNotImplemented
    }

    unsafe fn normalizedParamToPlain(&self, _id: u32, value_normalized: f64) -> f64 {
        value_normalized
    }

    unsafe fn plainParamToNormalized(&self, _id: u32, plain_value: f64) -> f64 {
        plain_value
    }

    unsafe fn getParamNormalized(&self, id: u32) -> f64 {
        if id == AMOUNT { self.amount.get() } else { 0.0 }
    }

    unsafe fn setParamNormalized(&self, id: u32, value: f64) -> tresult {
        if id != AMOUNT {
            return kInvalidArgument;
        }
        self.amount.set(value.clamp(0.0, 1.0));
        kResultOk
    }

    unsafe fn setComponentHandler(&self, _handler: *mut IComponentHandler) -> tresult {
        kResultOk
    }

    unsafe fn createView(&self, _name: FIDString) -> *mut IPlugView {
        ptr::null_mut()
    }
}

impl IConnectionPointTrait for Controller {
    unsafe fn connect(&self, other: *mut IConnectionPoint) -> tresult {
        if other.is_null() { kInvalidArgument } else { kResultOk }
    }

    unsafe fn disconnect(&self, _other: *mut IConnectionPoint) -> tresult {
        kResultOk
    }

    unsafe fn notify(&self, _message: *mut IMessage) -> tresult {
        kResultOk
    }
}

struct Factory;

impl Class for Factory {
    type Interfaces = (IPluginFactory2,);
}

fn class_info(index: i32) -> Option<(TUID, &'static str)> {
    match index {
        0 => Some((Filter::CID, "Audio Module Class")),
        1 => Some((Controller::CID, "Component Controller Class")),
        _ => None,
    }
}

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        let info = unsafe { &mut *info };
        copy_cstring(VENDOR, &mut info.vendor);
        copy_cstring("", &mut info.url);
        copy_cstring("", &mut info.email);
        info.flags = PFactoryInfo_::FactoryFlags_::kUnicode as int32;
        kResultOk
    }

    unsafe fn countClasses(&self) -> i32 {
        2
    }

    unsafe fn getClassInfo(&self, index: i32, info: *mut PClassInfo) -> tresult {
        let Some((cid, category)) = class_info(index) else { return kInvalidArgument };
        let info = unsafe { &mut *info };
        info.cid = cid;
        info.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as int32;
        copy_cstring(category, &mut info.category);
        copy_cstring(NAME, &mut info.name);
        kResultOk
    }

    unsafe fn createInstance(&self, cid: FIDString, iid: FIDString, obj: *mut *mut c_void) -> tresult {
        let instance = match unsafe { *cid.cast::<TUID>() } {
            Filter::CID => ComWrapper::new(Filter {
                amount: Cell::new(DEFAULT_AMOUNT),
                latency: Cell::new(0),
                arrangement: Cell::new(SpeakerArr::kStereo),
                memory: [Cell::new(0.0), Cell::new(0.0)],
            })
            .to_com_ptr::<FUnknown>(),
            Controller::CID => {
                ComWrapper::new(Controller { amount: Cell::new(DEFAULT_AMOUNT) }).to_com_ptr::<FUnknown>()
            }
            _ => None,
        };
        let Some(instance) = instance else { return kInvalidArgument };
        let ptr = instance.as_ptr();
        unsafe { ((*(*ptr).vtbl).queryInterface)(ptr, iid.cast::<TUID>(), obj) }
    }
}

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, index: i32, info: *mut PClassInfo2) -> tresult {
        let Some((cid, category)) = class_info(index) else { return kInvalidArgument };
        let info = unsafe { &mut *info };
        info.cid = cid;
        info.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as int32;
        copy_cstring(category, &mut info.category);
        copy_cstring(NAME, &mut info.name);
        info.classFlags = 0;
        copy_cstring("Fx", &mut info.subCategories);
        copy_cstring(VENDOR, &mut info.vendor);
        copy_cstring(env!("CARGO_PKG_VERSION"), &mut info.version);
        copy_cstring("VST 3.8.0", &mut info.sdkVersion);
        kResultOk
    }
}

#[cfg(target_os = "windows")]
#[unsafe(export_name = "InitDll")]
extern "system" fn init_dll() -> bool {
    true
}

#[cfg(target_os = "windows")]
#[unsafe(export_name = "ExitDll")]
extern "system" fn exit_dll() -> bool {
    true
}

#[cfg(target_os = "macos")]
#[unsafe(export_name = "bundleEntry")]
extern "system" fn bundle_entry(_bundle: *mut c_void) -> bool {
    true
}

#[cfg(target_os = "macos")]
#[unsafe(export_name = "bundleExit")]
extern "system" fn bundle_exit() -> bool {
    true
}

#[cfg(target_os = "linux")]
#[unsafe(export_name = "ModuleEntry")]
extern "system" fn module_entry(_library: *mut c_void) -> bool {
    true
}

#[cfg(target_os = "linux")]
#[unsafe(export_name = "ModuleExit")]
extern "system" fn module_exit() -> bool {
    true
}

#[unsafe(export_name = "GetPluginFactory")]
extern "system" fn get_plugin_factory() -> *mut IPluginFactory {
    ComWrapper::new(Factory).to_com_ptr::<IPluginFactory>().map_or(ptr::null_mut(), ComPtr::into_raw)
}
