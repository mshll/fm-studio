#![forbid(unsafe_code)]

mod app;
mod editor;
mod theme;
mod view;
mod wave;

use app::State;
use rune::{App, AppSpec, CloseResponse, Key, KeyEvent, Tx, Waker};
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

fn poll(s: &mut State, _: f64, tx: &mut Tx) -> bool {
    s.poll(tx)
}

fn on_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    let handled = handle_key(s, e, tx);
    if handled {
        s.sync_title(tx);
    }
    handled
}

fn handle_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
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
    if e.mods.shift {
        if e.is_command('z') {
            s.redo();
            return true;
        }
        if e.is_command('s') {
            s.save_as(tx);
            return true;
        }
    }
    match ['x', 'c', 'v', 'z', 's'].into_iter().find(|c| e.is_command(*c)) {
        Some('x') => s.cut(),
        Some('c') => s.copy(),
        Some('v') => s.paste(),
        Some('z') => s.undo(),
        Some(_) if s.is_dirty() => s.save(tx),
        Some(_) => {}
        None => return handle_plain_key(s, e),
    }
    true
}

fn handle_plain_key(s: &mut State, e: &KeyEvent) -> bool {
    match &e.key {
        Key::Text(t) if t == " " => s.toggle_play(),
        Key::Text(t) if t == "=" => s.zoom(0.5),
        Key::Text(t) if t == "-" => s.zoom(2.0),
        Key::Home => s.move_cursor(0),
        Key::End => s.move_cursor(s.frames()),
        Key::Escape => s.selection = None,
        Key::Delete => s.delete(),
        _ => return false,
    }
    true
}

fn on_close_request(s: &mut State, tx: &mut Tx) -> CloseResponse {
    s.close_request(tx)
}

fn main() {
    App::new(AppSpec::<State> {
        min_size: Some((640.0, 360.0)),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Takes", (1280.0, 760.0), init, view::view)
    })
    .on_close_request(on_close_request)
    .run();
}
