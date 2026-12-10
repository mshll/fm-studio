use super::*;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

struct Fixture {
    effect: Box<AEffect>,
    shared: Box<Shared>,
}

impl Fixture {
    fn new() -> Fixture {
        let shared = Shared::new(44_100.0, 512, ProcessMode::Offline, 77);
        // SAFETY: AEffect is a C struct of integers, floats, nullable pointers and optional functions; all zero is valid.
        let mut effect: Box<AEffect> = Box::new(unsafe { std::mem::zeroed() });
        effect.host_data = ptr::from_ref::<Shared>(&shared) as isize;
        Fixture { effect, shared }
    }

    fn woken(&self) -> Arc<AtomicUsize> {
        let woken = Arc::new(AtomicUsize::new(0));
        let counter = woken.clone();
        self.shared.set_waker(Arc::new(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }));
        woken
    }

    fn call(&mut self, opcode: i32, index: i32, value: isize, data: *mut c_void) -> isize {
        unsafe { callback(&mut *self.effect, opcode, index, value, data, 0.0) }
    }
}

#[test]
fn the_host_reports_its_version_name_and_language() {
    let mut fixture = Fixture::new();
    let mut name = [0u8; 64];

    assert_eq!(fixture.call(host_op::VERSION, 0, 0, ptr::null_mut()), 2400);
    assert_eq!(fixture.call(host_op::VENDOR, 0, 0, name.as_mut_ptr().cast()), 1);
    assert_eq!(&name[..10], b"FM Studio\0");
    assert_eq!(fixture.call(host_op::LANGUAGE, 0, 0, ptr::null_mut()), 1);
}

#[test]
fn the_host_answers_its_rate_block_level_and_shell_id() {
    let mut fixture = Fixture::new();

    assert_eq!(fixture.call(host_op::RATE, 0, 0, ptr::null_mut()), 44_100);
    assert_eq!(fixture.call(host_op::BLOCK, 0, 0, ptr::null_mut()), 512);
    assert_eq!(fixture.call(host_op::PROCESS_LEVEL, 0, 0, ptr::null_mut()), level::OFFLINE);
    assert_eq!(fixture.call(host_op::CURRENT_ID, 0, 0, ptr::null_mut()), 77);
}

#[test]
fn the_host_says_yes_only_to_what_it_does() {
    let mut fixture = Fixture::new();
    let mut ask = |query: &[u8]| fixture.call(host_op::CAN_DO, 0, 0, query.as_ptr().cast_mut().cast());

    assert_eq!(ask(b"sizeWindow\0"), 1);
    assert_eq!(ask(b"sendVstTimeInfo\0"), 1);
    assert_eq!(ask(b"shellCategory\0"), 1);
    assert_eq!(ask(b"startStopProcess\0"), 1);
    assert_eq!(ask(b"offline\0"), 0);
}

#[test]
fn time_info_follows_the_processed_position() {
    let mut fixture = Fixture::new();
    fixture.shared.advance(88_200);

    let pointer = fixture.call(host_op::TIME, 0, 0, ptr::null_mut()) as *const TimeInfo;

    let info = unsafe { *pointer };
    assert_eq!((info.sample_pos, info.sample_rate, info.tempo), (88_200.0, 44_100.0, 120.0));
    assert_eq!((info.ppq_pos, info.bar_start), (4.0, 4.0));
    assert_eq!((info.numerator, info.denominator), (4, 4));
    assert_ne!(info.flags & time::TEMPO_VALID, 0);
}

#[test]
fn an_automated_change_marks_an_edit_and_wakes_the_app() {
    let mut fixture = Fixture::new();
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = woken.clone();
    fixture.shared.set_waker(Arc::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    }));

    fixture.call(host_op::AUTOMATE, 0, 0, ptr::null_mut());

    assert!(fixture.shared.take_edited());
    assert!(!fixture.shared.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 1);
}

#[test]
fn an_edit_during_processing_wakes_nobody() {
    let mut fixture = Fixture::new();
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = woken.clone();
    fixture.shared.set_waker(Arc::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    }));

    processing(|| fixture.call(host_op::END_EDIT, 0, 0, ptr::null_mut()));

    assert!(fixture.shared.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 0);
}

#[test]
fn an_edit_while_a_state_is_restored_is_not_an_edit() {
    let mut fixture = Fixture::new();
    let woken = Arc::new(AtomicUsize::new(0));
    let counter = woken.clone();
    fixture.shared.set_waker(Arc::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    }));

    restoring(|| fixture.call(host_op::AUTOMATE, 0, 0, ptr::null_mut()));

    assert!(!fixture.shared.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 0);
}

#[test]
fn a_knob_drag_marks_one_edit_when_it_ends() {
    let mut fixture = Fixture::new();
    let woken = fixture.woken();

    fixture.call(host_op::BEGIN_EDIT, 0, 0, ptr::null_mut());
    for _ in 0..3 {
        fixture.call(host_op::AUTOMATE, 0, 0, ptr::null_mut());
    }
    let during = fixture.shared.take_edited();
    fixture.call(host_op::END_EDIT, 0, 0, ptr::null_mut());

    assert!(!during);
    assert!(fixture.shared.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 1);
}

#[test]
fn nested_edits_mark_one_edit_when_the_outer_one_ends() {
    let mut fixture = Fixture::new();
    let woken = fixture.woken();

    fixture.call(host_op::BEGIN_EDIT, 0, 0, ptr::null_mut());
    fixture.call(host_op::BEGIN_EDIT, 1, 0, ptr::null_mut());
    fixture.call(host_op::END_EDIT, 1, 0, ptr::null_mut());
    let inner = fixture.shared.take_edited();
    fixture.call(host_op::END_EDIT, 0, 0, ptr::null_mut());

    assert!(!inner);
    assert!(fixture.shared.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 1);
}

#[test]
fn an_update_display_request_is_not_an_edit() {
    let mut fixture = Fixture::new();
    let woken = fixture.woken();

    assert_eq!(fixture.call(host_op::UPDATE_DISPLAY, 0, 0, ptr::null_mut()), 1);

    assert!(!fixture.shared.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 0);
}

#[test]
fn a_changed_initial_delay_updates_the_latency() {
    let mut fixture = Fixture::new();
    fixture.effect.initial_delay = 128;

    assert_eq!(fixture.call(host_op::IO_CHANGED, 0, 0, ptr::null_mut()), 1);

    assert_eq!(fixture.shared.latency(), 128);
}

#[test]
fn a_call_during_the_entry_reaches_the_entering_instance() {
    let shared = Shared::new(48_000.0, 256, ProcessMode::Realtime, 5);

    let id = shared.enter(|| unsafe { callback(ptr::null_mut(), host_op::CURRENT_ID, 0, 0, ptr::null_mut(), 0.0) });

    assert_eq!(id, 5);
    assert_eq!(unsafe { callback(ptr::null_mut(), host_op::CURRENT_ID, 0, 0, ptr::null_mut(), 0.0) }, 0);
}

#[test]
fn an_unknown_request_gets_zero() {
    let mut fixture = Fixture::new();

    assert_eq!(fixture.call(9999, 0, 0, ptr::null_mut()), 0);
}

#[test]
fn ending_edits_left_open_marks_one_edit_and_lets_later_automation_count() {
    let mut fixture = Fixture::new();
    let woken = fixture.woken();
    fixture.call(host_op::BEGIN_EDIT, 0, 0, ptr::null_mut());

    fixture.shared.end_edits();
    assert!(fixture.shared.take_edited());
    fixture.call(host_op::AUTOMATE, 0, 0, ptr::null_mut());

    assert!(fixture.shared.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 2);
}

#[test]
fn ending_edits_with_none_open_marks_nothing() {
    let fixture = Fixture::new();
    let woken = fixture.woken();

    fixture.shared.end_edits();

    assert!(!fixture.shared.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 0);
}

#[test]
fn a_latency_change_is_read_and_wakes_the_host() {
    let mut fixture = Fixture::new();
    let woken = fixture.woken();
    fixture.effect.initial_delay = 128;

    fixture.call(host_op::IO_CHANGED, 0, 0, ptr::null_mut());

    assert_eq!(fixture.shared.latency(), 128);
    assert!(fixture.shared.take_edited());
    assert_eq!(woken.load(Ordering::Relaxed), 1);
}
