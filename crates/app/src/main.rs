#![forbid(unsafe_code)]

mod app;
mod editor;
mod theme;
mod view;
mod wave;

use app::State;
use rune::{AppSpec, Key, KeyEvent, Tx, Waker};
use std::sync::atomic::Ordering;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(16);

fn init() -> State {
    let mut s = State::new();
    if let Some(path) = rune::extra_args().first() {
        s.open(path.into());
    }
    s
}

fn setup(s: &mut State, waker: Waker) {
    let _ = s.shared.waker.set(waker.clone());
    let shared = s.shared.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(TICK);
            if shared.ticking.load(Ordering::Relaxed) {
                waker();
            }
        }
    });
}

fn poll(s: &mut State, _: f64, _: &mut Tx) -> bool {
    s.poll()
}

fn on_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if e.is_command('o') {
        view::open_dialog(tx);
        return true;
    }
    if e.is_command('a') {
        s.select_all();
        return true;
    }
    if s.doc.is_none() {
        return false;
    }
    match &e.key {
        Key::Text(t) if t == " " => s.toggle_play(),
        Key::Text(t) if t == "=" => s.zoom(0.5),
        Key::Text(t) if t == "-" => s.zoom(2.0),
        Key::Home => s.move_cursor(0),
        Key::End => s.move_cursor(s.frames()),
        Key::Escape => s.selection = None,
        _ => return false,
    }
    true
}

fn main() {
    rune::run(AppSpec::<State> {
        min_size: Some((640.0, 360.0)),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Takes", (1280.0, 760.0), init, view::view)
    });
}
