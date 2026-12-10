// Adapted from examples/gain.rs of the vst3 crate 0.3.0 (MIT OR Apache-2.0, Micah Johnston).

use std::cell::Cell;
use std::ffi::{c_char, c_void};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper, uid};

const NAME: &str = "FM Studio Test Filter";
const VENDOR: &str = "FM Studio";
const AMOUNT: ParamID = 0;
const BYPASS: ParamID = 1;
const PROGRAM: ParamID = 2;
const METER: ParamID = 3;
const HIDDEN: ParamID = 4;
const REPORT_LATENCY: ParamID = 99;
const DEFAULT_AMOUNT: f64 = 0.25;
const PROGRAMS: [(&str, f64); 3] = [("Default", DEFAULT_AMOUNT), ("Smooth", 0.1), ("Open", 0.75)];
const PROGRAM_LIST: ProgramListID = 1;
const PROGRAM_UNIT: UnitID = 1;
const PROGRAM_STEPS: i32 = 4;
const MIN_VIEW: (i32, i32) = (200, 150);

static BUSY: AtomicBool = AtomicBool::new(false);
static OVERLAPS: AtomicU32 = AtomicU32::new(0);
static EVENTS: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static FRAME: AtomicPtr<IPlugFrame> = AtomicPtr::new(ptr::null_mut());
static HANDLER: AtomicPtr<IComponentHandler> = AtomicPtr::new(ptr::null_mut());
static REPORTED_LATENCY: AtomicU32 = AtomicU32::new(u32::MAX);
static GATE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static GATE_WINDOW: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

#[cfg(target_os = "windows")]
#[link(name = "user32")]
unsafe extern "system" {
    fn SendMessageW(window: *mut c_void, message: u32, wparam: usize, lparam: isize) -> isize;
}

fn wait_at_gate() {
    let (lock, changed) = &GATE;
    if let Ok(mut entered) = lock.lock() {
        *entered = true;
        changed.notify_all();
    }
    let window = GATE_WINDOW.load(Ordering::Acquire);
    #[cfg(target_os = "windows")]
    if !window.is_null() {
        unsafe { SendMessageW(window, 0, 0, 0) };
    }
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

fn record(event: u8) {
    if let Ok(mut events) = EVENTS.lock() {
        events.push(event);
    }
}

fn lifecycle_step(slow: bool) {
    if BUSY.swap(true, Ordering::AcqRel) {
        OVERLAPS.fetch_add(1, Ordering::AcqRel);
    }
    if slow {
        std::thread::sleep(Duration::from_millis(1));
    }
    BUSY.store(false, Ordering::Release);
}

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

fn program_amount(value: f64) -> f64 {
    let step = (value.clamp(0.0, 1.0) * f64::from(PROGRAM_STEPS)).round() as usize;
    PROGRAMS[step.min(PROGRAMS.len() - 1)].1
}

fn width(arrangement: SpeakerArrangement) -> i32 {
    arrangement.count_ones() as i32
}

unsafe fn read_state(stream: *mut IBStream) -> Option<(f64, u32, bool)> {
    let stream = unsafe { ComRef::from_raw(stream) }?;
    let mut amount = [0u8; 8];
    let mut read = 0;
    let result = unsafe { stream.read(amount.as_mut_ptr().cast(), 8, &mut read) };
    if result != kResultOk || read != 8 {
        return None;
    }
    let mut rest = [0u8; 6];
    let result = unsafe { stream.read(rest.as_mut_ptr().cast(), 6, &mut read) };
    let (latency, bypass) = match (result == kResultOk, read) {
        (true, 0) => (0, false),
        (true, 4 | 5) => (u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]), read == 5 && rest[4] != 0),
        _ => return None,
    };
    Some((f64::from_le_bytes(amount).clamp(0.0, 1.0), latency, bypass))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Filter,
    Lifecycle,
    FixedStereo,
    MonoOnly,
    MonoToStereo,
    NoInput,
    Timed,
    Double,
    Windowed,
    Sidechain,
    Settling,
    Units,
    Gate,
    Crash,
}

const fn class(tag: u32) -> TUID {
    uid(0x464D5374, 0x7564696F, 0x54657374, tag)
}

const COMPONENTS: [(TUID, Kind); 14] = [
    (class(0x46696C74), Kind::Filter),
    (class(0x4C696665), Kind::Lifecycle),
    (class(0x46697832), Kind::FixedStereo),
    (class(0x4D6F6E6F), Kind::MonoOnly),
    (class(0x4D325374), Kind::MonoToStereo),
    (class(0x4E6F496E), Kind::NoInput),
    (class(0x43747874), Kind::Timed),
    (class(0x44626C36), Kind::Double),
    (class(0x57696E64), Kind::Windowed),
    (class(0x53696465), Kind::Sidechain),
    (class(0x5374746C), Kind::Settling),
    (class(0x556E6974), Kind::Units),
    (class(0x47617465), Kind::Gate),
    (class(0x43726173), Kind::Crash),
];
const SIDECHAIN: SpeakerArrangement = SpeakerArr::kMono;
const AUX: SpeakerArrangement = SpeakerArr::kStereo;

impl Kind {
    fn flexible(self) -> bool {
        matches!(
            self,
            Kind::Filter
                | Kind::Lifecycle
                | Kind::Timed
                | Kind::Double
                | Kind::Windowed
                | Kind::Sidechain
                | Kind::Settling
                | Kind::Units
                | Kind::Gate
                | Kind::Crash
        )
    }

    fn layout(self) -> (Option<SpeakerArrangement>, SpeakerArrangement) {
        match self {
            Kind::MonoOnly => (Some(SpeakerArr::kMono), SpeakerArr::kMono),
            Kind::MonoToStereo => (Some(SpeakerArr::kMono), SpeakerArr::kStereo),
            Kind::NoInput => (None, SpeakerArr::kStereo),
            _ => (Some(SpeakerArr::kStereo), SpeakerArr::kStereo),
        }
    }

    fn buses(self) -> i32 {
        if self == Kind::Sidechain { 2 } else { 1 }
    }

    fn sample_size(self) -> SymbolicSampleSizes {
        if self == Kind::Double { SymbolicSampleSizes_::kSample64 } else { SymbolicSampleSizes_::kSample32 }
    }
}

struct Filter {
    kind: Kind,
    amount: Cell<f64>,
    bypass: Cell<bool>,
    latency: Cell<u32>,
    applied_latency: Cell<u32>,
    input: Cell<Option<SpeakerArrangement>>,
    output: Cell<SpeakerArrangement>,
    memory: [Cell<f32>; 2],
    wide: [Cell<f64>; 2],
}

impl Class for Filter {
    type Interfaces = (IComponent, IAudioProcessor, IConnectionPoint);
}

impl Filter {
    fn new(kind: Kind) -> Filter {
        let (input, output) = kind.layout();
        Filter {
            kind,
            amount: Cell::new(DEFAULT_AMOUNT),
            bypass: Cell::new(false),
            latency: Cell::new(0),
            applied_latency: Cell::new(0),
            input: Cell::new(input),
            output: Cell::new(output),
            memory: [Cell::new(0.0), Cell::new(0.0)],
            wide: [Cell::new(0.0), Cell::new(0.0)],
        }
    }

    fn arrangement(&self, dir: BusDirection, index: i32) -> Option<SpeakerArrangement> {
        let input = is(dir, BusDirections_::kInput);
        match index {
            0 if input => self.input.get(),
            0 => Some(self.output.get()),
            1 if self.kind.buses() == 2 => Some(if input { SIDECHAIN } else { AUX }),
            _ => None,
        }
    }

    fn accepts(&self, input: SpeakerArrangement, output: SpeakerArrangement) -> bool {
        match self.kind {
            _ if self.kind.flexible() => input == output && (input == SpeakerArr::kMono || input == SpeakerArr::kStereo),
            Kind::MonoOnly => input == SpeakerArr::kMono && output == SpeakerArr::kMono,
            _ => false,
        }
    }

    unsafe fn in_time(data: &ProcessData) -> bool {
        let Some(context) = (unsafe { data.processContext.as_ref() }) else { return false };
        let needed = (ProcessContext_::StatesAndFlags_::kPlaying
            | ProcessContext_::StatesAndFlags_::kTempoValid
            | ProcessContext_::StatesAndFlags_::kTimeSigValid) as uint32;
        let events = unsafe { ComRef::from_raw(data.inputEvents) };
        context.state & needed == needed
            && context.tempo > 0.0
            && context.timeSigNumerator > 0
            && !data.outputEvents.is_null()
            && events.is_some_and(|e| unsafe { e.getEventCount() } == 0)
    }

    unsafe fn aux_bus(buses: *mut AudioBusBuffers, count: i32, arrangement: SpeakerArrangement, frames: usize) -> Option<Vec<*mut f32>> {
        if count != 2 || buses.is_null() {
            return None;
        }
        let bus = unsafe { &*buses.add(1) };
        let channels = unsafe { bus.__field0.channelBuffers32 };
        if bus.numChannels != width(arrangement) || channels.is_null() {
            return None;
        }
        let lanes: Vec<*mut f32> = (0..bus.numChannels as usize).map(|c| unsafe { *channels.add(c) }).collect();
        lanes.iter().all(|lane| !lane.is_null() && frames > 0).then_some(lanes)
    }

    unsafe fn aux_buses_usable(data: &ProcessData) -> bool {
        let frames = data.numSamples as usize;
        let sidechain = unsafe { Filter::aux_bus(data.inputs, data.numInputs, SIDECHAIN, frames) };
        let aux = unsafe { Filter::aux_bus(data.outputs, data.numOutputs, AUX, frames) };
        let (Some(sidechain), Some(aux)) = (sidechain, aux) else { return false };
        let silent = sidechain.iter().all(|&lane| unsafe { std::slice::from_raw_parts(lane, frames) }.iter().all(|&x| x == 0.0));
        for lane in sidechain.into_iter().chain(aux) {
            unsafe { std::slice::from_raw_parts_mut(lane, frames) }.fill(1.0);
        }
        silent
    }

    unsafe fn process32(&self, data: &ProcessData, outputs: usize, silent: bool) {
        let output = unsafe { &*data.outputs };
        let inputs = if data.numInputs > 0 { unsafe { (*data.inputs).numChannels.clamp(0, 2) as usize } } else { 0 };
        let a = self.amount.get() as f32;
        for (c, memory) in self.memory.iter().enumerate().take(outputs) {
            // SAFETY: the host gives the arranged buffers of `numSamples` each; raw access allows in-place buffers.
            let out = unsafe { *output.__field0.channelBuffers32.add(c) };
            let x = (inputs > 0).then(|| unsafe { *(*data.inputs).__field0.channelBuffers32.add(c.min(inputs - 1)) });
            let mut y = memory.get();
            for i in 0..data.numSamples as usize {
                let sample = x.map_or(1.0, |x| unsafe { *x.add(i) });
                y += a * (sample - y);
                unsafe {
                    *out.add(i) = if silent {
                        0.0
                    } else if self.bypass.get() {
                        sample
                    } else {
                        y
                    }
                };
            }
            memory.set(y);
        }
    }

    unsafe fn process64(&self, data: &ProcessData, outputs: usize) {
        let output = unsafe { &*data.outputs };
        let inputs = if data.numInputs > 0 { unsafe { (*data.inputs).numChannels.clamp(0, 2) as usize } } else { 0 };
        let a = self.amount.get();
        for (c, memory) in self.wide.iter().enumerate().take(outputs) {
            let out = unsafe { *output.__field0.channelBuffers64.add(c) };
            let x = (inputs > 0).then(|| unsafe { *(*data.inputs).__field0.channelBuffers64.add(c.min(inputs - 1)) });
            let mut y = memory.get();
            for i in 0..data.numSamples as usize {
                let sample = x.map_or(1.0, |x| unsafe { *x.add(i) });
                y += a * (sample - y);
                unsafe { *out.add(i) = if self.bypass.get() { sample } else { y } };
            }
            memory.set(y);
        }
    }
}

impl IPluginBaseTrait for Filter {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        lifecycle_step(self.kind == Kind::Lifecycle);
        if self.kind == Kind::Gate {
            wait_at_gate();
        }
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        lifecycle_step(self.kind == Kind::Lifecycle);
        record(b't');
        kResultOk
    }
}

impl IComponentTrait for Filter {
    unsafe fn getControllerClassId(&self, class_id: *mut TUID) -> tresult {
        let controller = match self.kind {
            Kind::Windowed => Controller::WINDOWED,
            Kind::Units => Controller::UNITS,
            _ => Controller::CID,
        };
        unsafe { *class_id = controller };
        kResultOk
    }

    unsafe fn setIoMode(&self, _mode: IoMode) -> tresult {
        kResultOk
    }

    unsafe fn getBusCount(&self, media_type: MediaType, dir: BusDirection) -> i32 {
        if is(media_type, MediaTypes_::kAudio) && self.arrangement(dir, 0).is_some() { self.kind.buses() } else { 0 }
    }

    unsafe fn getBusInfo(&self, media_type: MediaType, dir: BusDirection, index: i32, bus: *mut BusInfo) -> tresult {
        let Some(arrangement) = self.arrangement(dir, index) else { return kInvalidArgument };
        if !is(media_type, MediaTypes_::kAudio) {
            return kInvalidArgument;
        }
        let bus = unsafe { &mut *bus };
        bus.mediaType = media_type;
        bus.direction = dir;
        bus.channelCount = width(arrangement);
        copy_wstring(if is(dir, BusDirections_::kInput) { "Input" } else { "Output" }, &mut bus.name);
        bus.busType = if index == 0 { BusTypes_::kMain } else { BusTypes_::kAux } as BusType;
        bus.flags = if index == 0 { BusInfo_::BusFlags_::kDefaultActive as uint32 } else { 0 };
        kResultOk
    }

    unsafe fn getRoutingInfo(&self, _in_info: *mut RoutingInfo, _out_info: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }

    unsafe fn activateBus(&self, _media_type: MediaType, _dir: BusDirection, _index: i32, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn setActive(&self, state: TBool) -> tresult {
        if state != 0 {
            self.applied_latency.set(self.latency.get());
        }
        kResultOk
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        match unsafe { read_state(state) } {
            Some((amount, latency, bypass)) => {
                self.amount.set(amount);
                self.latency.set(latency);
                self.bypass.set(bypass);
                kResultOk
            }
            None => kResultFalse,
        }
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let Some(stream) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let mut bytes = self.amount.get().to_le_bytes().to_vec();
        if self.latency.get() > 0 || self.bypass.get() {
            bytes.extend(self.latency.get().to_le_bytes());
        }
        if self.bypass.get() {
            bytes.push(1);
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
        let buses = self.kind.buses();
        if num_ins != buses || num_outs != buses {
            return kResultFalse;
        }
        let (input, output) = unsafe { (*inputs, *outputs) };
        let aux = buses == 1 || unsafe { (*inputs.add(1), *outputs.add(1)) } == (SIDECHAIN, AUX);
        if !aux || !self.accepts(input, output) {
            return kResultFalse;
        }
        self.input.set(Some(input));
        self.output.set(output);
        kResultTrue
    }

    unsafe fn getBusArrangement(&self, dir: BusDirection, index: i32, arr: *mut SpeakerArrangement) -> tresult {
        let Some(arrangement) = self.arrangement(dir, index) else { return kInvalidArgument };
        unsafe { *arr = arrangement };
        kResultOk
    }

    unsafe fn canProcessSampleSize(&self, symbolic_sample_size: i32) -> tresult {
        if is(symbolic_sample_size, self.kind.sample_size()) { kResultTrue } else { kResultFalse }
    }

    unsafe fn getLatencySamples(&self) -> u32 {
        let reported = REPORTED_LATENCY.load(Ordering::Acquire);
        if reported != u32::MAX {
            return reported;
        }
        if self.kind == Kind::Settling { self.applied_latency.get() } else { self.latency.get() }
    }

    unsafe fn setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        if is(unsafe { (*setup).symbolicSampleSize }, self.kind.sample_size()) { kResultOk } else { kResultFalse }
    }

    unsafe fn setProcessing(&self, state: TBool) -> tresult {
        if state == 0 {
            self.memory.iter().for_each(|m| m.set(0.0));
            self.wide.iter().for_each(|m| m.set(0.0));
        }
        kResultOk
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        if self.kind == Kind::Crash {
            // SAFETY: none; this kind exists to fault while the host runs it.
            unsafe { ptr::write_volatile(ptr::without_provenance_mut::<u8>(16), 1) };
        }
        let data = unsafe { &*data };
        if let Some(changes) = unsafe { ComRef::from_raw(data.inputParameterChanges) } {
            for index in 0..unsafe { changes.getParameterCount() } {
                let Some(queue) = (unsafe { ComRef::from_raw(changes.getParameterData(index)) }) else { continue };
                let points = unsafe { queue.getPointCount() };
                let (mut offset, mut value) = (0, 0.0);
                if points < 1 || unsafe { queue.getPoint(points - 1, &mut offset, &mut value) } != kResultTrue {
                    continue;
                }
                match unsafe { queue.getParameterId() } {
                    AMOUNT => self.amount.set(value.clamp(0.0, 1.0)),
                    BYPASS => self.bypass.set(value >= 0.5),
                    PROGRAM => self.amount.set(program_amount(value)),
                    _ => {}
                }
            }
        }
        if data.numOutputs < 1 || data.numSamples < 1 {
            return kResultOk;
        }
        if !is(data.symbolicSampleSize, self.kind.sample_size()) {
            return kInvalidArgument;
        }
        let outputs = unsafe { (*data.outputs).numChannels.clamp(0, 2) as usize };
        if self.kind == Kind::Sidechain && !unsafe { Filter::aux_buses_usable(data) } {
            return kResultFalse;
        }
        if self.kind == Kind::Double {
            unsafe { self.process64(data, outputs) };
        } else {
            let silent = self.kind == Kind::Timed && !unsafe { Filter::in_time(data) };
            unsafe { self.process32(data, outputs, silent) };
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
        record(b'd');
        kResultOk
    }

    unsafe fn notify(&self, _message: *mut IMessage) -> tresult {
        kResultOk
    }
}

struct Controller {
    amount: Cell<f64>,
    bypass: Cell<f64>,
    program: Cell<f64>,
    windowed: bool,
    program_unit: UnitID,
}

impl Class for Controller {
    type Interfaces = (IEditController, IConnectionPoint, IUnitInfo);
}

impl Controller {
    const CID: TUID = class(0x4374726C);
    const WINDOWED: TUID = class(0x5643746C);
    const UNITS: TUID = class(0x55437472);
}

impl Drop for Controller {
    fn drop(&mut self) {
        record(b'~');
    }
}

impl IPluginBaseTrait for Controller {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        lifecycle_step(false);
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        lifecycle_step(false);
        record(b'T');
        kResultOk
    }
}

impl IEditControllerTrait for Controller {
    unsafe fn setComponentState(&self, state: *mut IBStream) -> tresult {
        match unsafe { read_state(state) } {
            Some((amount, _, bypass)) => {
                self.amount.set(amount);
                self.bypass.set(f64::from(u8::from(bypass)));
                kResultOk
            }
            None => kResultFalse,
        }
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        let Some(stream) = (unsafe { ComRef::from_raw(state) }) else { return kInvalidArgument };
        let (mut byte, mut read) = (0u8, 0);
        let result = unsafe { stream.read((&raw mut byte).cast(), 1, &mut read) };
        if result == kResultOk && read == 0 { kResultOk } else { kResultFalse }
    }

    unsafe fn getState(&self, _state: *mut IBStream) -> tresult {
        kResultOk
    }

    unsafe fn getParameterCount(&self) -> i32 {
        5
    }

    unsafe fn getParameterInfo(&self, param_index: i32, info: *mut ParameterInfo) -> tresult {
        use ParameterInfo_::ParameterFlags_::{kCanAutomate, kIsBypass, kIsHidden, kIsList, kIsProgramChange, kIsReadOnly};
        let (id, title, steps, default, flags) = match param_index {
            0 => (AMOUNT, "Amount", 0, DEFAULT_AMOUNT, kCanAutomate),
            1 => (BYPASS, "Bypass", 1, 0.0, kCanAutomate | kIsBypass),
            2 => (PROGRAM, "Program", PROGRAM_STEPS, 0.0, kIsProgramChange | kIsList),
            3 => (METER, "Meter", 0, 0.0, kIsReadOnly),
            4 => (HIDDEN, "Hidden", 0, 0.0, kCanAutomate | kIsHidden),
            _ => return kInvalidArgument,
        };
        let info = unsafe { &mut *info };
        info.id = id;
        copy_wstring(title, &mut info.title);
        copy_wstring(title, &mut info.shortTitle);
        copy_wstring(if id == AMOUNT { "x" } else { "" }, &mut info.units);
        info.stepCount = steps;
        info.defaultNormalizedValue = default;
        info.unitId = if id == PROGRAM { self.program_unit } else { kRootUnitId };
        info.flags = flags as int32;
        kResultOk
    }

    unsafe fn getParamStringByValue(&self, id: u32, value_normalized: f64, string: *mut String128) -> tresult {
        if id > PROGRAM {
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
        match id {
            AMOUNT => self.amount.get(),
            BYPASS => self.bypass.get(),
            PROGRAM => self.program.get(),
            _ => 0.0,
        }
    }

    unsafe fn setParamNormalized(&self, id: u32, value: f64) -> tresult {
        let value = value.clamp(0.0, 1.0);
        if id == REPORT_LATENCY {
            let Some(handler) = (unsafe { ComRef::from_raw(HANDLER.load(Ordering::Acquire)) }) else { return kResultFalse };
            REPORTED_LATENCY.store((value * 1000.0).round() as u32, Ordering::Release);
            return unsafe { handler.restartComponent(RestartFlags_::kLatencyChanged) };
        }
        match id {
            AMOUNT => self.amount.set(value),
            BYPASS => self.bypass.set(value),
            PROGRAM => {
                self.program.set(value);
                self.amount.set(program_amount(value));
            }
            _ => return kInvalidArgument,
        }
        kResultOk
    }

    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        HANDLER.store(handler, Ordering::Release);
        kResultOk
    }

    unsafe fn createView(&self, _name: FIDString) -> *mut IPlugView {
        if !self.windowed {
            return ptr::null_mut();
        }
        let view = View { frame: Cell::new(ptr::null_mut()) };
        ComWrapper::new(view).to_com_ptr::<IPlugView>().map_or(ptr::null_mut(), ComPtr::into_raw)
    }
}

impl IConnectionPointTrait for Controller {
    unsafe fn connect(&self, other: *mut IConnectionPoint) -> tresult {
        if other.is_null() { kInvalidArgument } else { kResultOk }
    }

    unsafe fn disconnect(&self, _other: *mut IConnectionPoint) -> tresult {
        record(b'D');
        kResultOk
    }

    unsafe fn notify(&self, _message: *mut IMessage) -> tresult {
        kResultOk
    }
}

impl IUnitInfoTrait for Controller {
    unsafe fn getUnitCount(&self) -> i32 {
        if self.program_unit == kRootUnitId { 1 } else { 2 }
    }

    unsafe fn getUnitInfo(&self, unit_index: i32, info: *mut UnitInfo) -> tresult {
        let (id, parent, name) = match unit_index {
            0 => (kRootUnitId, kNoParentUnitId, "Root"),
            1 if self.program_unit != kRootUnitId => (self.program_unit, kRootUnitId, "Sound"),
            _ => return kInvalidArgument,
        };
        let info = unsafe { &mut *info };
        info.id = id;
        info.parentUnitId = parent;
        copy_wstring(name, &mut info.name);
        info.programListId = if id == self.program_unit { PROGRAM_LIST } else { kNoProgramListId };
        kResultOk
    }

    unsafe fn getProgramListCount(&self) -> i32 {
        1
    }

    unsafe fn getProgramListInfo(&self, list_index: i32, info: *mut ProgramListInfo) -> tresult {
        if list_index != 0 {
            return kInvalidArgument;
        }
        let info = unsafe { &mut *info };
        info.id = PROGRAM_LIST;
        copy_wstring("Programs", &mut info.name);
        info.programCount = PROGRAMS.len() as i32;
        kResultOk
    }

    unsafe fn getProgramName(&self, list_id: ProgramListID, program_index: i32, name: *mut String128) -> tresult {
        let program = usize::try_from(program_index).ok().and_then(|i| PROGRAMS.get(i));
        let Some((program, _)) = program.filter(|_| list_id == PROGRAM_LIST) else { return kInvalidArgument };
        copy_wstring(program, unsafe { &mut *name });
        kResultOk
    }

    unsafe fn getProgramInfo(
        &self,
        _list_id: ProgramListID,
        _index: i32,
        _id: vst3::Steinberg::Vst::CString,
        _value: *mut String128,
    ) -> tresult {
        kNotImplemented
    }

    unsafe fn hasProgramPitchNames(&self, _list_id: ProgramListID, _index: i32) -> tresult {
        kResultFalse
    }

    unsafe fn getProgramPitchName(&self, _list_id: ProgramListID, _index: i32, _pitch: i16, _name: *mut String128) -> tresult {
        kNotImplemented
    }

    unsafe fn getSelectedUnit(&self) -> UnitID {
        kRootUnitId
    }

    unsafe fn selectUnit(&self, _unit_id: UnitID) -> tresult {
        kResultOk
    }

    unsafe fn getUnitByBus(&self, _type: MediaType, _dir: BusDirection, _bus: i32, _channel: i32, _unit_id: *mut UnitID) -> tresult {
        kResultFalse
    }

    unsafe fn setUnitProgramData(&self, _list_or_unit_id: i32, _index: i32, _data: *mut IBStream) -> tresult {
        kNotImplemented
    }
}

struct View {
    frame: Cell<*mut IPlugFrame>,
}

impl Drop for View {
    fn drop(&mut self) {
        record(b'v');
    }
}

impl Class for View {
    type Interfaces = (IPlugView, IPlugViewContentScaleSupport);
}

impl IPlugViewTrait for View {
    unsafe fn isPlatformTypeSupported(&self, _type: FIDString) -> tresult {
        kResultTrue
    }

    unsafe fn attached(&self, _parent: *mut c_void, _type: FIDString) -> tresult {
        record(b'a');
        if let Some(frame) = unsafe { ComRef::from_raw(self.frame.get()) } {
            let mut size = ViewRect { left: 0, top: 0, right: 360, bottom: 240 };
            unsafe { frame.resizeView(ptr::null_mut(), &mut size) };
            record(b'r');
        }
        kResultOk
    }

    unsafe fn removed(&self) -> tresult {
        kResultOk
    }

    unsafe fn onWheel(&self, _distance: f32) -> tresult {
        kResultFalse
    }

    unsafe fn onKeyDown(&self, _key: char16, _key_code: int16, _modifiers: int16) -> tresult {
        kResultFalse
    }

    unsafe fn onKeyUp(&self, _key: char16, _key_code: int16, _modifiers: int16) -> tresult {
        kResultFalse
    }

    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        record(b'g');
        unsafe { *size = ViewRect { left: 0, top: 0, right: 320, bottom: 200 } };
        kResultOk
    }

    unsafe fn onSize(&self, _new_size: *mut ViewRect) -> tresult {
        record(b'o');
        kResultOk
    }

    unsafe fn onFocus(&self, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        self.frame.set(frame);
        FRAME.store(frame, Ordering::Release);
        kResultOk
    }

    unsafe fn canResize(&self) -> tresult {
        kResultTrue
    }

    unsafe fn checkSizeConstraint(&self, rect: *mut ViewRect) -> tresult {
        let rect = unsafe { &mut *rect };
        rect.right = rect.right.max(rect.left + MIN_VIEW.0);
        rect.bottom = rect.bottom.max(rect.top + MIN_VIEW.1);
        kResultTrue
    }
}

impl IPlugViewContentScaleSupportTrait for View {
    unsafe fn setContentScaleFactor(&self, factor: IPlugViewContentScaleSupport_::ScaleFactor) -> tresult {
        record(if factor > 0.0 { b's' } else { b'0' });
        kResultOk
    }
}

struct Factory;

impl Class for Factory {
    type Interfaces = (IPluginFactory2,);
}

struct Listed {
    cid: TUID,
    category: &'static str,
    sub: &'static str,
}

fn class_info(index: i32) -> Option<Listed> {
    let index = usize::try_from(index).ok()?;
    if let Some((cid, kind)) = COMPONENTS.get(index) {
        let sub = if *kind == Kind::Filter { "Fx" } else { "Test" };
        return Some(Listed { cid: *cid, category: "Audio Module Class", sub });
    }
    let controller = [Controller::CID, Controller::WINDOWED, Controller::UNITS].get(index - COMPONENTS.len())?;
    Some(Listed { cid: *controller, category: "Component Controller Class", sub: "" })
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
        COMPONENTS.len() as i32 + 3
    }

    unsafe fn getClassInfo(&self, index: i32, info: *mut PClassInfo) -> tresult {
        let Some(listed) = class_info(index) else { return kInvalidArgument };
        let info = unsafe { &mut *info };
        info.cid = listed.cid;
        info.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as int32;
        copy_cstring(listed.category, &mut info.category);
        copy_cstring(NAME, &mut info.name);
        kResultOk
    }

    unsafe fn createInstance(&self, cid: FIDString, iid: FIDString, obj: *mut *mut c_void) -> tresult {
        let cid = unsafe { *cid.cast::<TUID>() };
        let instance = if let Some((_, kind)) = COMPONENTS.iter().find(|(c, _)| *c == cid) {
            ComWrapper::new(Filter::new(*kind)).to_com_ptr::<FUnknown>()
        } else if [Controller::CID, Controller::WINDOWED, Controller::UNITS].contains(&cid) {
            let controller = Controller {
                amount: Cell::new(DEFAULT_AMOUNT),
                bypass: Cell::new(0.0),
                program: Cell::new(0.0),
                windowed: cid == Controller::WINDOWED,
                program_unit: if cid == Controller::UNITS { PROGRAM_UNIT } else { kRootUnitId },
            };
            ComWrapper::new(controller).to_com_ptr::<FUnknown>()
        } else {
            None
        };
        let Some(instance) = instance else { return kInvalidArgument };
        let ptr = instance.as_ptr();
        unsafe { ((*(*ptr).vtbl).queryInterface)(ptr, iid.cast::<TUID>(), obj) }
    }
}

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, index: i32, info: *mut PClassInfo2) -> tresult {
        let Some(listed) = class_info(index) else { return kInvalidArgument };
        let info = unsafe { &mut *info };
        info.cid = listed.cid;
        info.cardinality = PClassInfo_::ClassCardinality_::kManyInstances as int32;
        copy_cstring(listed.category, &mut info.category);
        copy_cstring(NAME, &mut info.name);
        info.classFlags = 0;
        copy_cstring(listed.sub, &mut info.subCategories);
        copy_cstring(VENDOR, &mut info.vendor);
        copy_cstring(env!("CARGO_PKG_VERSION"), &mut info.version);
        copy_cstring("VST 3.8.0", &mut info.sdkVersion);
        kResultOk
    }
}

#[unsafe(export_name = "FMStudioTestOverlaps")]
extern "system" fn overlaps() -> u32 {
    OVERLAPS.load(Ordering::Acquire)
}

#[unsafe(export_name = "FMStudioTestEvents")]
extern "system" fn events(buffer: *mut u8, capacity: usize) -> usize {
    let Ok(events) = EVENTS.lock() else { return 0 };
    let n = events.len().min(capacity);
    if n > 0 {
        unsafe { ptr::copy_nonoverlapping(events.as_ptr(), buffer, n) };
    }
    n
}

#[unsafe(export_name = "FMStudioTestWaitAtGate")]
extern "system" fn wait_for_gate_entry() {
    let (lock, changed) = &GATE;
    let Ok(mut entered) = lock.lock() else { return };
    while !*entered {
        let Ok(next) = changed.wait(entered) else { return };
        entered = next;
    }
}

#[unsafe(export_name = "FMStudioTestGateWindow")]
extern "system" fn gate_window(window: *mut c_void) {
    GATE_WINDOW.store(window, Ordering::Release);
}

#[unsafe(export_name = "FMStudioTestResizeView")]
extern "system" fn resize_view(width: i32, height: i32) -> tresult {
    let Some(frame) = (unsafe { ComRef::from_raw(FRAME.load(Ordering::Acquire)) }) else { return kResultFalse };
    let mut size = ViewRect { left: 0, top: 0, right: width, bottom: height };
    unsafe { frame.resizeView(ptr::null_mut(), &mut size) }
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
