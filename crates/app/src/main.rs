#![forbid(unsafe_code)]
#![cfg_attr(all(not(debug_assertions), not(feature = "tooling")), windows_subsystem = "windows")]

mod amplify_window;
mod app;
#[cfg(windows)]
mod assoc;
mod crash;
mod curve_graph;
mod deesser_window;
mod delay_window;
mod dereverb_window;
#[cfg(target_os = "linux")]
mod desktop;
mod dialog;
mod dialog_view;
mod disk;
mod dynamics_processing_window;
mod dynamics_window;
mod editor;
mod effect_presets;
mod effect_window;
mod eq_graph;
mod eq_window;
mod favorites;
mod fx;
mod handles;
mod icons;
mod keys;
mod limiter_window;
mod marker_view;
mod markers_ui;
mod mastering_window;
mod message;
mod multi;
mod multi_view;
mod multiband_window;
mod param_control;
mod plugin_window;
mod plugins;
mod preset_bar;
mod presets;
mod rack_presets;
mod record;
mod recovery;
mod reverb_window;
mod ruler;
mod scenes;
mod settings;
mod sheet;
mod sheet_view;
mod spectral;
#[cfg(test)]
#[path = "../../engine/src/plugin/test_plugin.rs"]
mod test_plugin;
mod theme;
mod update;
mod view;
mod wave;

use app::{Mode, Pending, State};
use keys::Command;
use rune::{App, AppSpec, Chrome, CloseResponse, Key, KeyEvent, LaunchArgs, QuitResponse, Tx, Waker};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(16);
const INSTANCE_ID: &str = "com.mshll.fmstudio";

fn init() -> State {
    let mut s = State::new();
    let found = s.launch();
    s.offer_recovery(&found);
    plugins::scan(&mut s, false);
    if let Some(path) = rune::extra_args().first() {
        s.open_at_launch(path.into());
    }
    s
}

fn setup(s: &mut State, waker: Waker) {
    let _ = s.shared.waker.set(waker.clone());
    s.shared.wake();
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
    crash::offer::<State>(tx);
    plugins::show_notice(s);
    let changed = s.poll(tx);
    let multi = multi::poll(s);
    let plugins = plugins::poll(s);
    let windows = plugin_window::poll(s);
    let sheets = sheet::poll(s);
    multi::finish(s, tx);
    s.autosave();
    let spectral = s.spectral.poll();
    let free = disk::poll(s);
    multi || plugins || windows || sheets || changed || spectral || free
}

fn on_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    let handled = handle_key(s, e, tx);
    if handled {
        s.sync_title(tx);
    }
    handled
}

fn handle_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if sheet::is_open(s) {
        return sheet::on_key(s, e, tx);
    }
    if s.dialog.is_some() {
        return false;
    }
    if keys::ignores_repeat(e, tx.key_repeat(), keys::typing(s)) {
        return true;
    }
    if keys::delete_key(s, e) || markers_ui::on_key(s, e) {
        return true;
    }
    if let Some(i) = keys::favorite(e) {
        let applies = s.mode == Mode::Waveform && !s.rec.is_recording() && !keys::typing(s);
        if applies {
            favorites::apply(s, i);
        }
        return applies;
    }
    if let Some(zoom) = keys::vertical_zoom(e) {
        if s.rec.is_recording() || keys::typing(s) {
            return false;
        }
        match s.mode {
            Mode::Multitrack if s.multi.session().is_some() => s.multi.vertical_zoom(zoom),
            Mode::Waveform if s.doc.is_some() => s.zoom_amplitude(zoom),
            _ => return false,
        }
        return true;
    }
    if let Some(right) = keys::clip_nudge(e) {
        return s.mode == Mode::Multitrack && !s.rec.is_recording() && !keys::typing(s) && multi::nudge_clip(s, right);
    }
    if let Some(tool) = keys::tool(e)
        && s.mode == Mode::Waveform
        && s.doc.is_some()
        && !s.rec.is_recording()
        && !keys::typing(s)
    {
        s.spectral.tool = tool;
        return true;
    }
    let Some(command) = keys::command(e) else {
        return handle_plain_key(s, e, tx);
    };
    if s.mode == Mode::Multitrack && multi::on_command(s, command, tx) {
        return true;
    }
    match command {
        Command::Open => view::open_dialog(tx),
        Command::NewFile => s.request(Pending::NewFile, tx),
        Command::NewSession => s.request(Pending::NewSession, tx),
        Command::Quit => s.exit(tx),
        Command::Close => s.close(tx),
        Command::Split | Command::SplitAll => return false,
        _ if s.rec.is_recording() => return false,
        Command::Export => sheet::open_export(s),
        Command::Loop => s.toggle_loop(),
        Command::SelectAll => s.select_all(),
        Command::DeselectAll => s.deselect_all(),
        _ if s.doc.is_none() => return false,
        Command::Crop if s.mode == Mode::Waveform => s.crop(),
        Command::Crop => return false,
        Command::AutoHeal if s.mode == Mode::Waveform => s.auto_heal(),
        Command::AutoHeal => return false,
        Command::Repeat => s.repeat_last(),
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
    let space = matches!(&e.key, Key::Text(t) if t == " ");
    match &e.key {
        _ if e.mods.cmd || e.mods.ctrl || e.mods.alt => return false,
        _ if space && (e.mods.shift || s.rec.is_recording()) => s.toggle_record(tx),
        _ if s.rec.is_recording() => return false,
        _ if let Some(mode) = keys::view(e).filter(|_| !keys::typing(s)) => s.set_mode(mode),
        _ if s.mode == Mode::Multitrack && multi::on_key(s, e) => {}
        Key::Text(t) if t.eq_ignore_ascii_case("d") && e.mods.shift && s.mode == Mode::Waveform => s.spectral.toggle(),
        _ if s.doc.is_none() && s.mode == Mode::Waveform => return false,
        _ if s.multi.session().is_none() && s.mode == Mode::Multitrack => return false,
        _ if space => s.toggle_play(),
        Key::Text(t) if t.eq_ignore_ascii_case("p") && e.mods.shift && s.mode == Mode::Waveform => s.capture_noise_print(),
        Key::Text(t) if t == "\\" => s.fit(),
        Key::Left | Key::Right if keys::typing(s) => return false,
        Key::Left => s.nudge(false),
        Key::Right => s.nudge(true),
        Key::Escape => s.escape(),
        _ if s.mode == Mode::Multitrack => return false,
        Key::Text(t) if t == "=" => s.zoom(0.5),
        Key::Text(t) if t == "-" => s.zoom(2.0),
        Key::Home => s.go_to_start(),
        Key::End => s.move_cursor(s.frames()),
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
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let [flag, bundle] = args.as_slice()
        && flag == plugins::SCAN_FLAG
    {
        std::process::exit(plugins::scan_main(Path::new(bundle)));
    }
    update::startup();
    if !rune::is_headless() && !rune::single_instance(INSTANCE_ID) {
        return;
    }
    crash::start();
    std::thread::spawn(fm_studio_engine::sweep_cache);
    #[cfg(target_os = "linux")]
    std::thread::spawn(desktop::integrate);
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    let app = App::new(AppSpec::<State> {
        min_size: Some(theme::WINDOW_MIN),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: scenes::SCENES,
        ..AppSpec::new("FM Studio", (1280.0, 760.0), init, view::view)
    })
    .chrome(Chrome { full_size_content: false, ..Chrome::DEFAULT })
    .on_close_request(on_close_request)
    .on_quit_request(on_quit_request)
    .on_quit(|_: &mut State, _: &mut Tx| crash::quit())
    .on_open_files(on_open_files);
    let window = app.handle();
    plugin_window::connect(app.handle());
    app.on_open_args(move |s: &mut State, launch: LaunchArgs, tx: &mut Tx| {
        window.open();
        if let Some(path) = app::launch_path(launch.args(), launch.cwd()).filter(|p| p.is_file()) {
            s.request(Pending::Open(path), tx);
        }
    })
    .run();
    plugins::stop_scans();
}
