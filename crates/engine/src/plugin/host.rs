use rtrb::{Consumer, Producer};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{self, AssertUnwindSafe};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComWrapper, Interface};

const QUEUES: usize = 128;
const POINTS: usize = 16;

pub(super) type Waker = Arc<dyn Fn() + Send + Sync>;
pub(super) type Change = (ParamID, f64, u32);

pub(super) fn guard<T>(fallback: T, call: impl FnOnce() -> T) -> T {
    panic::catch_unwind(AssertUnwindSafe(call)).unwrap_or_else(|_| {
        log::error!("a plugin callback panicked");
        fallback
    })
}

pub(super) fn raw<C: Class, I: Interface>(object: &ComWrapper<C>) -> *mut I {
    object.as_com_ref::<I>().map_or(ptr::null_mut(), |r| r.as_ptr())
}

pub(super) struct HostApp;

impl Class for HostApp {
    type Interfaces = (IHostApplication, IPlugInterfaceSupport);
}

impl IPlugInterfaceSupportTrait for HostApp {
    unsafe fn isPlugInterfaceSupported(&self, iid: *const TUID) -> tresult {
        guard(kInternalError, || {
            if iid.is_null() {
                return kInvalidArgument;
            }
            let iid = guid(unsafe { &*iid });
            let used = [IComponent::IID, IAudioProcessor::IID, IEditController::IID, IConnectionPoint::IID];
            let viewed = [IPlugView::IID, IPlugViewContentScaleSupport::IID];
            if used.contains(&iid) || super::editor::SUPPORTED && viewed.contains(&iid) { kResultTrue } else { kResultFalse }
        })
    }
}

impl IHostApplicationTrait for HostApp {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        guard(kInternalError, || {
            let name = unsafe { &mut *name };
            for (d, s) in name.iter_mut().zip("FM Studio".encode_utf16().chain([0])) {
                *d = s;
            }
            kResultOk
        })
    }

    unsafe fn createInstance(&self, cid: *mut TUID, iid: *mut TUID, obj: *mut *mut c_void) -> tresult {
        guard(kInternalError, || {
            if cid.is_null() || iid.is_null() || obj.is_null() {
                return kInvalidArgument;
            }
            let (class, interface) = unsafe { (guid(&*cid), guid(&*iid)) };
            let created = if class == IMessage::IID && interface == IMessage::IID {
                ComWrapper::new(Message::new()).to_com_ptr::<IMessage>().map(|p| p.into_raw().cast())
            } else if class == IAttributeList::IID && interface == IAttributeList::IID {
                ComWrapper::new(Attributes::default()).to_com_ptr::<IAttributeList>().map(|p| p.into_raw().cast())
            } else {
                None
            };
            unsafe { *obj = created.unwrap_or(ptr::null_mut()) };
            if created.is_some() { kResultOk } else { kResultFalse }
        })
    }
}

fn guid(tuid: &TUID) -> [u8; 16] {
    tuid.map(|c| u8::from_ne_bytes(c.to_ne_bytes()))
}

struct Message {
    id: RefCell<CString>,
    attributes: ComWrapper<Attributes>,
}

impl Class for Message {
    type Interfaces = (IMessage,);
}

impl Message {
    fn new() -> Message {
        Message { id: RefCell::default(), attributes: ComWrapper::new(Attributes::default()) }
    }
}

impl IMessageTrait for Message {
    unsafe fn getMessageID(&self) -> FIDString {
        self.id.borrow().as_ptr()
    }

    unsafe fn setMessageID(&self, id: FIDString) {
        guard((), || {
            let id = if id.is_null() { CString::default() } else { unsafe { CStr::from_ptr(id) }.to_owned() };
            *self.id.borrow_mut() = id;
        });
    }

    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        raw(&self.attributes)
    }
}

enum Attribute {
    Int(i64),
    Float(f64),
    String(Vec<u16>),
    Binary(Vec<u8>),
}

#[derive(Default)]
struct Attributes {
    values: RefCell<HashMap<CString, Attribute>>,
}

impl Class for Attributes {
    type Interfaces = (IAttributeList,);
}

impl Attributes {
    fn set(&self, id: *const c_char, value: impl FnOnce() -> Attribute) -> tresult {
        guard(kInternalError, || {
            if id.is_null() {
                return kInvalidArgument;
            }
            let key = unsafe { CStr::from_ptr(id) }.to_owned();
            self.values.borrow_mut().insert(key, value());
            kResultOk
        })
    }

    fn get(&self, id: *const c_char, read: impl FnOnce(&Attribute) -> bool) -> tresult {
        guard(kInternalError, || {
            if id.is_null() {
                return kInvalidArgument;
            }
            match self.values.borrow().get(unsafe { CStr::from_ptr(id) }) {
                Some(value) if read(value) => kResultOk,
                _ => kResultFalse,
            }
        })
    }
}

impl IAttributeListTrait for Attributes {
    unsafe fn setInt(&self, id: IAttributeList_::AttrID, value: int64) -> tresult {
        self.set(id, || Attribute::Int(value))
    }

    unsafe fn getInt(&self, id: IAttributeList_::AttrID, value: *mut int64) -> tresult {
        self.get(id, |a| match a {
            Attribute::Int(v) if !value.is_null() => {
                unsafe { *value = *v };
                true
            }
            _ => false,
        })
    }

    unsafe fn setFloat(&self, id: IAttributeList_::AttrID, value: f64) -> tresult {
        self.set(id, || Attribute::Float(value))
    }

    unsafe fn getFloat(&self, id: IAttributeList_::AttrID, value: *mut f64) -> tresult {
        self.get(id, |a| match a {
            Attribute::Float(v) if !value.is_null() => {
                unsafe { *value = *v };
                true
            }
            _ => false,
        })
    }

    unsafe fn setString(&self, id: IAttributeList_::AttrID, string: *const TChar) -> tresult {
        if string.is_null() {
            return kInvalidArgument;
        }
        self.set(id, || {
            let len = (0..).take_while(|&i| unsafe { *string.add(i) } != 0).count();
            Attribute::String(unsafe { std::slice::from_raw_parts(string.cast::<u16>(), len) }.to_vec())
        })
    }

    unsafe fn getString(&self, id: IAttributeList_::AttrID, string: *mut TChar, size_in_bytes: uint32) -> tresult {
        let capacity = size_in_bytes as usize / size_of::<TChar>();
        if string.is_null() || capacity == 0 {
            return kInvalidArgument;
        }
        self.get(id, |a| match a {
            Attribute::String(text) => {
                let n = text.len().min(capacity - 1);
                unsafe {
                    ptr::copy_nonoverlapping(text.as_ptr().cast::<TChar>(), string, n);
                    *string.add(n) = 0;
                }
                true
            }
            _ => false,
        })
    }

    unsafe fn setBinary(&self, id: IAttributeList_::AttrID, data: *const c_void, size_in_bytes: uint32) -> tresult {
        if data.is_null() && size_in_bytes > 0 {
            return kInvalidArgument;
        }
        self.set(id, || {
            let bytes = if size_in_bytes == 0 {
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size_in_bytes as usize) }.to_vec()
            };
            Attribute::Binary(bytes)
        })
    }

    unsafe fn getBinary(
        &self,
        id: IAttributeList_::AttrID,
        data: *mut *const c_void,
        size_in_bytes: *mut uint32,
    ) -> tresult {
        if data.is_null() || size_in_bytes.is_null() {
            return kInvalidArgument;
        }
        self.get(id, |a| match a {
            Attribute::Binary(bytes) => {
                unsafe {
                    *data = bytes.as_ptr().cast();
                    *size_in_bytes = bytes.len() as uint32;
                }
                true
            }
            _ => false,
        })
    }
}

struct Outbox {
    producer: Producer<Change>,
    overflow: Vec<(ParamID, f64)>,
}

impl Outbox {
    fn resend(&mut self, epoch: u32) {
        let sent = self.overflow.iter().take_while(|&&(id, value)| self.producer.push((id, value, epoch)).is_ok()).count();
        self.overflow.drain(..sent);
    }
}

pub(super) struct Handler {
    outbox: Mutex<Outbox>,
    epoch: AtomicU32,
    edited: AtomicBool,
    latency_changed: AtomicBool,
    waker: Mutex<Option<Waker>>,
    bypass: OnceLock<ParamID>,
}

impl Class for Handler {
    type Interfaces = (IComponentHandler, IComponentHandler2);
}

impl Handler {
    pub(super) fn new(producer: Producer<Change>) -> Handler {
        Handler {
            outbox: Mutex::new(Outbox { producer, overflow: Vec::new() }),
            epoch: AtomicU32::new(0),
            edited: AtomicBool::new(false),
            latency_changed: AtomicBool::new(false),
            waker: Mutex::new(None),
            bypass: OnceLock::new(),
        }
    }

    pub(super) fn keep_bypass(&self, id: ParamID) {
        self.bypass.get_or_init(|| id);
    }

    fn outbox(&self) -> std::sync::MutexGuard<'_, Outbox> {
        self.outbox.lock().unwrap_or_else(|e| {
            log::error!("the plugin parameter queue was left mid-change: {e}");
            e.into_inner()
        })
    }

    pub(super) fn push(&self, id: ParamID, value: f64) {
        if self.bypass.get() == Some(&id) {
            return;
        }
        let mut outbox = self.outbox();
        let epoch = self.epoch.load(Ordering::Relaxed);
        outbox.resend(epoch);
        if outbox.overflow.is_empty() && outbox.producer.push((id, value, epoch)).is_ok() {
            return;
        }
        match outbox.overflow.iter_mut().find(|(held, _)| *held == id) {
            Some(held) => held.1 = value,
            None => {
                log::debug!("plugin parameter queue full, holding parameter {id} until it drains");
                outbox.overflow.push((id, value));
            }
        }
    }

    pub(super) fn resend(&self) -> bool {
        let epoch = self.epoch.load(Ordering::Relaxed);
        let mut outbox = self.outbox();
        outbox.resend(epoch);
        !outbox.overflow.is_empty() || outbox.producer.slots() < outbox.producer.buffer().capacity()
    }

    pub(super) fn discard(&self) {
        let mut outbox = self.outbox();
        outbox.overflow.clear();
        self.epoch.fetch_add(1, Ordering::Release);
    }

    pub(super) fn epoch(&self) -> &AtomicU32 {
        &self.epoch
    }

    pub(super) fn take_edited(&self) -> bool {
        self.edited.swap(false, Ordering::AcqRel)
    }

    pub(super) fn take_latency_changed(&self) -> bool {
        self.latency_changed.swap(false, Ordering::AcqRel)
    }

    pub(super) fn set_waker(&self, wake: Waker) {
        match self.waker.lock() {
            Ok(mut waker) => *waker = Some(wake),
            Err(e) => log::error!("plugin edit waker unusable: {e}"),
        }
    }

    pub(super) fn mark_edited(&self) {
        self.edited.store(true, Ordering::Release);
        self.wake();
    }

    pub(super) fn wake(&self) {
        let wake = match self.waker.lock() {
            Ok(waker) => waker.clone(),
            Err(e) => {
                log::error!("plugin edit waker unusable: {e}");
                None
            }
        };
        if let Some(wake) = wake {
            wake();
        }
    }
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
        kResultOk
    }

    unsafe fn performEdit(&self, id: ParamID, value_normalized: ParamValue) -> tresult {
        guard(kInternalError, || {
            self.push(id, value_normalized);
            kResultOk
        })
    }

    unsafe fn endEdit(&self, _id: ParamID) -> tresult {
        guard(kInternalError, || {
            self.mark_edited();
            kResultOk
        })
    }

    unsafe fn restartComponent(&self, flags: int32) -> tresult {
        guard(kInternalError, || {
            if flags & RestartFlags_::kLatencyChanged != 0 {
                self.latency_changed.store(true, Ordering::Release);
            }
            self.mark_edited();
            kResultOk
        })
    }
}

impl IComponentHandler2Trait for Handler {
    unsafe fn setDirty(&self, _state: TBool) -> tresult {
        guard(kInternalError, || {
            self.mark_edited();
            kResultOk
        })
    }

    unsafe fn requestOpenEditor(&self, _name: FIDString) -> tresult {
        kResultFalse
    }

    unsafe fn startGroupEdit(&self) -> tresult {
        kResultOk
    }

    unsafe fn finishGroupEdit(&self) -> tresult {
        kResultOk
    }
}

pub(super) struct Events;

impl Class for Events {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for Events {
    unsafe fn getEventCount(&self) -> int32 {
        0
    }

    unsafe fn getEvent(&self, _index: int32, _event: *mut Event) -> tresult {
        kInvalidArgument
    }

    unsafe fn addEvent(&self, _event: *mut Event) -> tresult {
        kResultFalse
    }
}

pub(super) struct Stream {
    data: RefCell<Vec<u8>>,
    pos: Cell<usize>,
}

impl Class for Stream {
    type Interfaces = (IBStream,);
}

impl Stream {
    pub(super) fn new(data: Vec<u8>) -> ComWrapper<Stream> {
        ComWrapper::new(Stream { data: RefCell::new(data), pos: Cell::new(0) })
    }

    pub(super) fn rewind(&self) {
        self.pos.set(0);
    }

    pub(super) fn bytes(&self) -> Vec<u8> {
        self.data.borrow().clone()
    }
}

impl IBStreamTrait for Stream {
    unsafe fn read(&self, buffer: *mut c_void, num_bytes: int32, num_bytes_read: *mut int32) -> tresult {
        guard(kInternalError, || {
            let data = self.data.borrow();
            let pos = self.pos.get().min(data.len());
            let n = usize::try_from(num_bytes).unwrap_or(0).min(data.len() - pos);
            if n > 0 {
                unsafe { ptr::copy_nonoverlapping(data[pos..].as_ptr(), buffer.cast::<u8>(), n) };
            }
            self.pos.set(pos + n);
            if !num_bytes_read.is_null() {
                unsafe { *num_bytes_read = n as int32 };
            }
            kResultOk
        })
    }

    unsafe fn write(&self, buffer: *mut c_void, num_bytes: int32, num_bytes_written: *mut int32) -> tresult {
        guard(kInternalError, || {
            let n = usize::try_from(num_bytes).unwrap_or(0);
            let mut data = self.data.borrow_mut();
            let pos = self.pos.get();
            if data.len() < pos + n {
                data.resize(pos + n, 0);
            }
            if n > 0 {
                unsafe { ptr::copy_nonoverlapping(buffer.cast::<u8>(), data[pos..].as_mut_ptr(), n) };
            }
            self.pos.set(pos + n);
            if !num_bytes_written.is_null() {
                unsafe { *num_bytes_written = n as int32 };
            }
            kResultOk
        })
    }

    unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
        guard(kInternalError, || {
            let base = match mode as IBStream_::IStreamSeekMode {
                IBStream_::IStreamSeekMode_::kIBSeekSet => 0,
                IBStream_::IStreamSeekMode_::kIBSeekCur => self.pos.get() as int64,
                IBStream_::IStreamSeekMode_::kIBSeekEnd => self.data.borrow().len() as int64,
                _ => return kInvalidArgument,
            };
            let Ok(target) = usize::try_from(base + pos) else { return kInvalidArgument };
            self.pos.set(target);
            if !result.is_null() {
                unsafe { *result = target as int64 };
            }
            kResultOk
        })
    }

    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        guard(kInternalError, || {
            if pos.is_null() {
                return kInvalidArgument;
            }
            unsafe { *pos = self.pos.get() as int64 };
            kResultOk
        })
    }
}

pub(super) struct Queue {
    id: Cell<ParamID>,
    points: [Cell<(int32, ParamValue)>; POINTS],
    count: Cell<usize>,
}

impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id.get()
    }

    unsafe fn getPointCount(&self) -> int32 {
        self.count.get() as int32
    }

    unsafe fn getPoint(&self, index: int32, sample_offset: *mut int32, value: *mut ParamValue) -> tresult {
        guard(kInternalError, || {
            let point = usize::try_from(index).ok().filter(|&i| i < self.count.get()).map(|i| self.points[i].get());
            let Some((offset, v)) = point else { return kInvalidArgument };
            unsafe {
                *sample_offset = offset;
                *value = v;
            }
            kResultOk
        })
    }

    unsafe fn addPoint(&self, sample_offset: int32, value: ParamValue, index: *mut int32) -> tresult {
        guard(kInternalError, || {
            let count = self.count.get();
            if count == POINTS {
                return kResultFalse;
            }
            self.points[count].set((sample_offset, value));
            self.count.set(count + 1);
            if !index.is_null() {
                unsafe { *index = count as int32 };
            }
            kResultOk
        })
    }
}

pub(super) struct Changes {
    queues: Vec<ComWrapper<Queue>>,
    used: Cell<usize>,
}

impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}

impl Changes {
    pub(super) fn new() -> ComWrapper<Changes> {
        let queue = || {
            ComWrapper::new(Queue {
                id: Cell::new(0),
                points: std::array::from_fn(|_| Cell::new((0, 0.0))),
                count: Cell::new(0),
            })
        };
        ComWrapper::new(Changes { queues: (0..QUEUES).map(|_| queue()).collect(), used: Cell::new(0) })
    }

    pub(super) fn clear(&self) {
        self.used.set(0);
    }

    pub(super) fn drain(&self, consumer: &mut Consumer<Change>, epoch: &AtomicU32) {
        while let Ok(&(id, value, stamp)) = consumer.peek() {
            if stamp == epoch.load(Ordering::Acquire) && !self.set(id, value) {
                return;
            }
            if consumer.pop().is_err() {
                return;
            }
        }
    }

    pub(super) fn set(&self, id: ParamID, value: ParamValue) -> bool {
        let Some(slot) = self.slot(id) else { return false };
        let queue = &self.queues[slot];
        queue.points[0].set((0, value));
        queue.count.set(1);
        true
    }

    fn slot(&self, id: ParamID) -> Option<usize> {
        let used = self.used.get();
        if let Some(slot) = self.queues[..used].iter().position(|q| q.id.get() == id) {
            return Some(slot);
        }
        let queue = self.queues.get(used)?;
        queue.id.set(id);
        queue.count.set(0);
        self.used.set(used + 1);
        Some(used)
    }

    fn pointer(&self, index: usize) -> *mut IParamValueQueue {
        self.queues.get(index).and_then(|q| q.as_com_ref::<IParamValueQueue>()).map_or(ptr::null_mut(), |q| q.as_ptr())
    }
}

impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> int32 {
        self.used.get() as int32
    }

    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        guard(ptr::null_mut(), || match usize::try_from(index) {
            Ok(i) if i < self.used.get() => self.pointer(i),
            _ => ptr::null_mut(),
        })
    }

    unsafe fn addParameterData(&self, id: *const ParamID, index: *mut int32) -> *mut IParamValueQueue {
        guard(ptr::null_mut(), || {
            let id = unsafe { *id };
            let Some(slot) = self.slot(id) else { return ptr::null_mut() };
            if !index.is_null() {
                unsafe { *index = slot as int32 };
            }
            self.pointer(slot)
        })
    }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
