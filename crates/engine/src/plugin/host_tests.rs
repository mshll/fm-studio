use super::*;
use rtrb::RingBuffer;
use std::sync::atomic::AtomicUsize;
use std::ffi::c_char;
use vst3::{ComPtr, ComRef};

fn handler() -> (ComWrapper<Handler>, Consumer<Change>, Arc<AtomicUsize>) {
    let (producer, consumer) = RingBuffer::new(8);
    let handler = ComWrapper::new(Handler::new(producer));
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = wakes.clone();
    handler.set_waker(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    (handler, consumer, wakes)
}

#[test]
fn perform_edit_queues_the_value_without_marking_an_edit() {
    let (handler, mut consumer, wakes) = handler();
    let com = handler.to_com_ptr::<IComponentHandler>().unwrap();

    assert_eq!(unsafe { com.performEdit(7, 0.5) }, kResultOk);

    assert_eq!(consumer.pop(), Ok((7, 0.5, 0)));
    assert!(!handler.take_edited());
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
}

#[test]
fn end_edit_dirty_and_restart_each_mark_one_edit_and_wake() {
    let (handler, _consumer, wakes) = handler();
    let com: ComPtr<IComponentHandler> = handler.to_com_ptr().unwrap();
    let com2: ComPtr<IComponentHandler2> = handler.to_com_ptr().unwrap();
    let reports: [&dyn Fn() -> tresult; 3] =
        [&|| unsafe { com.endEdit(0) }, &|| unsafe { com2.setDirty(1) }, &|| unsafe {
            com.restartComponent(RestartFlags_::kLatencyChanged)
        }];

    for (i, report) in reports.iter().enumerate() {
        assert_eq!(report(), kResultOk);
        assert!(handler.take_edited());
        assert!(!handler.take_edited());
        assert_eq!(wakes.load(Ordering::SeqCst), i + 1);
    }
}

#[test]
fn changes_past_the_queue_count_wait_for_the_next_block() {
    let (mut producer, mut consumer) = RingBuffer::new(QUEUES + 1);
    let changes = Changes::new();
    for id in 0..=QUEUES as ParamID {
        producer.push((id, 0.5, 0)).unwrap();
    }
    let epoch = AtomicU32::new(0);

    changes.drain(&mut consumer, &epoch);
    let first = unsafe { changes.getParameterCount() };
    changes.clear();
    changes.drain(&mut consumer, &epoch);

    assert_eq!(first, QUEUES as int32);
    assert_eq!(unsafe { changes.getParameterCount() }, 1);
    let queue = unsafe { ComRef::from_raw(changes.getParameterData(0)) }.unwrap();
    assert_eq!(unsafe { queue.getParameterId() }, QUEUES as ParamID);
}

fn create(cid: [u8; 16]) -> (tresult, *mut c_void) {
    let host = ComWrapper::new(HostApp);
    let app: ComPtr<IHostApplication> = host.to_com_ptr().unwrap();
    let mut class = cid.map(|b| c_char::from_ne_bytes(b.to_ne_bytes()));
    let mut iid = class;
    let mut obj = ptr::null_mut();
    let result = unsafe { app.createInstance(&mut class, &mut iid, &mut obj) };
    (result, obj)
}

#[test]
fn the_host_creates_messages_that_carry_an_id_and_attributes() {
    let (result, obj) = create(IMessage::IID);
    let message = unsafe { ComPtr::<IMessage>::from_raw(obj.cast()) }.unwrap();
    unsafe { message.setMessageID(c"Hello".as_ptr()) };
    let attributes = unsafe { ComRef::from_raw(message.getAttributes()) }.unwrap();
    let text: Vec<u16> = "Grüße".encode_utf16().chain([0]).collect();
    let bytes = [1u8, 2, 3];
    unsafe {
        attributes.setInt(c"int".as_ptr(), -5);
        attributes.setFloat(c"float".as_ptr(), 0.5);
        attributes.setString(c"text".as_ptr(), text.as_ptr());
        attributes.setBinary(c"data".as_ptr(), bytes.as_ptr().cast(), 3);
    }

    let (mut int, mut float, mut read) = (0, 0.0, [7u16; 16]);
    let (mut data, mut size) = (ptr::null(), 0);
    assert_eq!(result, kResultOk);
    assert_eq!(unsafe { std::ffi::CStr::from_ptr(message.getMessageID()) }, c"Hello");
    assert_eq!(unsafe { attributes.getInt(c"int".as_ptr(), &mut int) }, kResultOk);
    assert_eq!(unsafe { attributes.getFloat(c"float".as_ptr(), &mut float) }, kResultOk);
    assert_eq!(unsafe { attributes.getString(c"text".as_ptr(), read.as_mut_ptr(), 32) }, kResultOk);
    assert_eq!(unsafe { attributes.getBinary(c"data".as_ptr(), &mut data, &mut size) }, kResultOk);
    assert_eq!((int, float), (-5, 0.5));
    assert_eq!(read[..text.len()], text[..]);
    assert_eq!(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size as usize) }, bytes);
    assert_eq!(unsafe { attributes.getInt(c"float".as_ptr(), &mut int) }, kResultFalse);
    assert_eq!(unsafe { attributes.getInt(c"none".as_ptr(), &mut int) }, kResultFalse);
}

#[test]
fn a_short_string_buffer_gets_a_terminated_prefix() {
    let (_, obj) = create(IAttributeList::IID);
    let attributes = unsafe { ComPtr::<IAttributeList>::from_raw(obj.cast()) }.unwrap();
    let text: Vec<u16> = "abcdef".encode_utf16().chain([0]).collect();
    unsafe { attributes.setString(c"text".as_ptr(), text.as_ptr()) };
    let mut read = [7u16; 4];

    assert_eq!(unsafe { attributes.getString(c"text".as_ptr(), read.as_mut_ptr(), 6) }, kResultOk);

    assert_eq!(read, [u16::from(b'a'), u16::from(b'b'), 0, 7]);
}

#[test]
fn the_host_says_which_plugin_interfaces_it_uses() {
    let host = ComWrapper::new(HostApp);
    let support: ComPtr<IPlugInterfaceSupport> = host.to_com_ptr().expect("the host answers interface questions");
    let asks = |iid: [u8; 16]| unsafe { support.isPlugInterfaceSupported(&iid.map(|b| c_char::from_ne_bytes(b.to_ne_bytes()))) };

    let used = [IComponent::IID, IAudioProcessor::IID, IEditController::IID, IConnectionPoint::IID].map(asks);

    assert_eq!(used, [kResultTrue; 4]);
    assert_eq!(asks(IMidiMapping::IID), kResultFalse);
}

#[test]
fn the_host_creates_nothing_else() {
    let (result, obj) = create(IComponentHandler::IID);

    assert_eq!(result, kResultFalse);
    assert!(obj.is_null());
}
