#![forbid(unsafe_code)]
#![cfg_attr(all(not(debug_assertions), not(feature = "tooling")), windows_subsystem = "windows")]

mod app;
#[cfg(windows)]
mod assoc;
mod dialog;
mod editor;
mod keys;
mod multi;
mod multi_view;
mod record;
mod scenes;
mod theme;
mod update;
mod view;
mod wave;

use app::{Mode, Pending, State};
use keys::Command;
use rune::{App, AppSpec, Chrome, CloseResponse, Key, KeyEvent, LaunchArgs, QuitResponse, Tx, Waker};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(16);
const INSTANCE_ID: &str = "com.mshll.fmstudio";

fn init() -> State {
    let mut s = State::new();
    if let Some(path) = rune::extra_args().first() {
        s.open(path.into());
    }
    s
}

fn setup(s: &mut State, waker: Waker) {
    let _ = s.shared.waker.set(waker.clone());
    s.check_for_updates();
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
    let changed = s.poll(tx);
    multi::poll(s) || changed
}

fn on_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    let handled = handle_key(s, e, tx);
    if handled {
        s.sync_title(tx);
    }
    handled
}

fn handle_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(command) = keys::command(e) else {
        return handle_plain_key(s, e, tx);
    };
    if s.mode == Mode::Multitrack && multi::on_command(s, command, tx) {
        return true;
    }
    match command {
        Command::Open => view::open_dialog(tx),
        Command::NewFile => multi::new_session(s),
        Command::SelectAll => s.select_all(),
        Command::Split => return false,
        _ if s.doc.is_none() => return false,
        Command::Cut => s.cut(),
        Command::Copy => s.copy(),
        Command::Paste => s.paste(),
        Command::Undo => s.undo(),
        Command::Redo => s.redo(),
        Command::Save if s.can_save() => s.save(tx),
        Command::Save => {}
        Command::SaveAs if s.can_save_as() => s.save_as(tx),
        Command::SaveAs => {}
    }
    true
}

fn handle_plain_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    match &e.key {
        Key::Text(t) if t == "8" => s.set_mode(Mode::Waveform),
        Key::Text(t) if t == "9" => s.set_mode(Mode::Multitrack),
        Key::Escape if s.dialog.is_some() => s.dialog = None,
        _ if s.mode == Mode::Multitrack && multi::on_key(s, e) => {}
        _ if s.doc.is_none() && s.mode == Mode::Waveform => return false,
        Key::Text(t) if t == " " && e.mods.shift => s.toggle_record(tx),
        Key::Text(t) if t == " " => s.toggle_play(),
        Key::Text(t) if t.eq_ignore_ascii_case("p") && e.mods.shift => {}
        _ if s.mode == Mode::Multitrack => return false,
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

fn on_quit_request(s: &mut State, tx: &mut Tx) -> QuitResponse {
    s.quit_request(tx)
}

fn on_open_files(s: &mut State, paths: &[PathBuf], tx: &mut Tx) {
    if let Some(path) = paths.iter().find(|p| p.is_file()) {
        s.request(Pending::Open(path.clone()), tx);
    }
}

fn main() {
    update::startup();
    if !rune::single_instance(INSTANCE_ID) {
        return;
    }
    std::thread::spawn(fm_studio_engine::sweep_cache);
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    let app = App::new(AppSpec::<State> {
        min_size: Some((640.0, 360.0)),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: scenes::SCENES,
        ..AppSpec::new("FM Studio", (1280.0, 760.0), init, view::view)
    })
    .chrome(Chrome { full_size_content: false, ..Chrome::DEFAULT })
    .on_close_request(on_close_request)
    .on_quit_request(on_quit_request)
    .on_open_files(on_open_files);
    let window = app.handle();
    app.on_open_args(move |s: &mut State, launch: LaunchArgs, tx: &mut Tx| {
        window.open();
        if let Some(path) = app::launch_path(launch.args(), launch.cwd()).filter(|p| p.is_file()) {
            s.request(Pending::Open(path), tx);
        }
    })
    .run();
}
