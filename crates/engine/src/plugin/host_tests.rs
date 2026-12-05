use super::*;
use rtrb::RingBuffer;
use std::sync::atomic::AtomicUsize;
use vst3::{ComPtr, ComRef};

fn handler() -> (ComWrapper<Handler>, Consumer<(ParamID, f64)>, Arc<AtomicUsize>) {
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

    assert_eq!(consumer.pop(), Ok((7, 0.5)));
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
        producer.push((id, 0.5)).unwrap();
    }

    changes.drain(&mut consumer);
    let first = unsafe { changes.getParameterCount() };
    changes.clear();
    changes.drain(&mut consumer);

    assert_eq!(first, QUEUES as int32);
    assert_eq!(unsafe { changes.getParameterCount() }, 1);
    let queue = unsafe { ComRef::from_raw(changes.getParameterData(0)) }.unwrap();
    assert_eq!(unsafe { queue.getParameterId() }, QUEUES as ParamID);
}
