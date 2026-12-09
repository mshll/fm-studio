use fm_studio_engine::{
    AudioData, Peaks, Player, PluginEvent, PluginInfo, PluginSlot, PluginState, ProcessMode, RackTarget, Renderer,
    Session, scan_bundle,
};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SECONDS: usize = 3;
const PULL: usize = 512;

fn tone(rate: u32, channels: usize) -> Arc<Peaks> {
    let frames = rate as usize * SECONDS;
    let make = |c: usize| -> Vec<f32> {
        (0..frames)
            .map(|i| {
                let t = i as f32 / rate as f32;
                let burst = if (t * 2.0).fract() < 0.5 { 1.0 } else { 0.2 };
                burst * 0.25 * (t * (330.0 + 110.0 * c as f32) * std::f32::consts::TAU).sin()
            })
            .collect()
    };
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(rate, (0..channels).map(make).collect()))))
}

fn stats(samples: &[f32]) -> (bool, f32) {
    let finite = samples.iter().all(|s| s.is_finite());
    let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt();
    (finite, rms)
}

fn diff(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len()).max(1);
    (a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f32>() / n as f32).sqrt()
}

fn dry(rate: u32, channels: usize, frames: usize) -> Vec<f32> {
    let session = Session::single(tone(rate, channels), "dry");
    let mut out = vec![0.0; frames * channels];
    Renderer::new(&session, 0, channels).expect("dry renderer").render(&mut out);
    out
}

fn verdict(finite: bool, rms: f32) -> &'static str {
    if !finite {
        "NONFINITE"
    } else if rms < 1e-6 {
        "SILENT"
    } else {
        "ok"
    }
}

fn session(info: &PluginInfo, rate: u32, channels: usize) -> (Session, u64) {
    let mut session = Session::single(tone(rate, channels), "probe");
    let plugin = PluginSlot { info: info.clone(), state: PluginState::default(), latency: 0 };
    let id = session.insert_plugin(RackTarget::Track(0), 0, plugin).expect("slot");
    (session, id)
}

fn rack(info: &PluginInfo, rate: u32, channels: usize, editor: bool) -> String {
    let (session, id) = session(info, rate, channels);
    let race = std::env::var_os("PROBE_RACE").is_some();
    let spawn_export = || {
        let info = info.clone();
        std::thread::spawn(move || export(&info, rate, channels))
    };
    let early = race.then(spawn_export);
    let (mut player, mut pull) = Player::manual(rate, 2);
    player.set_session(Arc::new(session));
    for event in player.take_plugin_events() {
        if let PluginEvent::Failed { error, .. } = event {
            return format!("FAIL({error})");
        }
    }
    let exported = early.unwrap_or_else(spawn_export);
    let mut window = String::new();
    let mut host = None;
    if editor {
        (window, host) = open_editor(&mut player, id, &info.name);
    }
    player.play(0);
    let mut out = vec![0.0; PULL * 2];
    let mut all = Vec::new();
    let frames = rate as usize * (SECONDS - 1);
    while all.len() < frames * 2 {
        let started = Instant::now();
        while !pull.ready() {
            if started.elapsed() > Duration::from_secs(5) {
                return "FAIL(stalled)".into();
            }
            std::thread::yield_now();
        }
        pull.fill(&mut out);
        all.extend_from_slice(&out);
        pump();
    }
    if editor {
        window.push_str(&close_editor(&mut player, id, host));
    }
    let (finite, rms) = stats(&all);
    let live_dry = {
        let session = Session::single(tone(rate, channels), "dry");
        let (mut player, mut pull) = Player::manual(rate, 2);
        player.set_session(Arc::new(session));
        player.play(0);
        let mut dry = Vec::new();
        while dry.len() < all.len() {
            while !pull.ready() {
                std::thread::yield_now();
            }
            pull.fill(&mut out);
            dry.extend_from_slice(&out);
        }
        dry
    };
    let exported = exported.join().unwrap_or_else(|_| "FAIL(export thread panicked)".into());
    let rack = format!("{} {rms:.4} d{:.4}", verdict(finite, rms), diff(&all, &live_dry));
    let rack = if editor { format!("{rack} | editor {window}") } else { rack };
    format!("{rack} | export(worker, live open) {exported}")
}

fn export(info: &PluginInfo, rate: u32, channels: usize) -> String {
    let (session, _) = session(info, rate, channels);
    let mut renderer = match Renderer::new(&session, 0, channels) {
        Ok(r) => r,
        Err(e) => return format!("FAIL({e})"),
    };
    let mut out = vec![0.0; rate as usize * SECONDS * channels];
    renderer.render(&mut out);
    let (finite, rms) = stats(&out);
    let reference = dry(rate, channels, rate as usize * SECONDS);
    format!("{} {rms:.4} d{:.4}", verdict(finite, rms), diff(&out, &reference))
}

fn state(info: &PluginInfo, rate: u32, channels: usize) -> String {
    let loaded = fm_studio_engine::Plugin::load(&info.path, &info.class_id, ProcessMode::Offline, rate, channels, 1024);
    let mut plugin = match loaded {
        Ok(p) => p,
        Err(e) => return format!("FAIL({e})"),
    };
    let saved = match plugin.state() {
        Ok(s) => s,
        Err(e) => return format!("FAIL(read {e})"),
    };
    match plugin.set_state(&saved) {
        Ok(()) => format!("ok {}+{} bytes", saved.component.len(), saved.controller.len()),
        Err(e) => format!("FAIL(write {e})"),
    }
}

fn presets(info: &PluginInfo) -> String {
    match fm_studio_engine::Plugin::load(&info.path, &info.class_id, ProcessMode::Offline, 48_000, 2, 1024) {
        Ok(plugin) => {
            let names = plugin.split().1.factory_presets();
            format!("{} {names:?}", names.len())
        }
        Err(e) => format!("FAIL({e})"),
    }
}

#[cfg(target_os = "windows")]
fn pump() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage};
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn pump() {}

#[cfg(target_os = "windows")]
struct Host(windows_sys::Win32::Foundation::HWND);

#[cfg(target_os = "windows")]
impl Drop for Host {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0) };
    }
}

#[cfg(target_os = "windows")]
const HOST_STYLE: windows_sys::Win32::UI::WindowsAndMessaging::WINDOW_STYLE =
    windows_sys::Win32::UI::WindowsAndMessaging::WS_OVERLAPPEDWINDOW;

#[cfg(target_os = "windows")]
fn fit(host: &Host, (width, height): (i32, i32)) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{AdjustWindowRectEx, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos};
    let mut frame = RECT { left: 0, top: 0, right: width, bottom: height };
    unsafe { AdjustWindowRectEx(&mut frame, HOST_STYLE, 0, 0) };
    let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
    unsafe { SetWindowPos(host.0, std::ptr::null_mut(), 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER) };
}

#[cfg(target_os = "windows")]
fn open_editor(player: &mut Player, id: u64, name: &str) -> (String, Option<Host>) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{CW_USEDEFAULT, CreateWindowExW, EnumChildWindows, GetClientRect, WS_VISIBLE};
    let Some(control) = player.plugin(id) else { return ("FAIL(no live plugin)".into(), None) };
    if !control.has_editor() {
        return ("none".into(), None);
    }
    let title: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            windows_sys::w!("STATIC"),
            title.as_ptr(),
            HOST_STYLE | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            400,
            300,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return ("FAIL(no host window)".into(), None);
    }
    let host = Host(hwnd);
    match control.open_editor(fm_studio_engine::EditorParent { handle: hwnd as isize, top: 0 }) {
        Ok(size) => fit(&host, size),
        Err(e) => return (format!("FAIL({e})"), Some(host)),
    }
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(1500) {
        pump();
        if let Some(size) = player.plugin(id).and_then(|c| c.take_editor_resized()) {
            fit(&host, size);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    unsafe extern "system" fn count(_child: HWND, n: LPARAM) -> i32 {
        unsafe { *(n as *mut usize) += 1 };
        1
    }
    let mut children = 0usize;
    unsafe { EnumChildWindows(hwnd, Some(count), &mut children as *mut usize as LPARAM) };
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(hwnd, &mut rect) };
    if let Ok(dir) = std::env::var("PROBE_SHOTS") {
        shot(hwnd, &Path::new(&dir).join(format!("{}.bmp", name.replace(|c: char| !c.is_alphanumeric(), "_"))));
    }
    let open = player.plugin(id).is_some_and(|c| c.editor_open());
    (format!("open={open} {}x{} children={children}", rect.right, rect.bottom), Some(host))
}

#[cfg(target_os = "windows")]
fn shot(hwnd: windows_sys::Win32::Foundation::HWND, path: &Path) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos,
    };
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let raise = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
    unsafe { SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, raise) };
    std::thread::sleep(Duration::from_millis(300));
    pump();
    unsafe { GetWindowRect(hwnd, &mut r) };
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 {
        return;
    }
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(dc, bmp);
        BitBlt(dc, 0, 0, w, h, screen, r.left, r.top, SRCCOPY);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        GetDIBits(dc, bmp, 0, h as u32, pixels.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, raise);
        let mut file = Vec::new();
        let size = 54 + pixels.len() as u32;
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&size.to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&54u32.to_le_bytes());
        file.extend_from_slice(&40u32.to_le_bytes());
        file.extend_from_slice(&w.to_le_bytes());
        file.extend_from_slice(&h.to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&32u16.to_le_bytes());
        file.extend_from_slice(&[0; 24]);
        file.extend_from_slice(&pixels);
        if let Err(e) = std::fs::write(path, file) {
            eprintln!("shot {}: {e}", path.display());
        }
    }
}

#[cfg(target_os = "windows")]
fn close_editor(player: &mut Player, id: u64, host: Option<Host>) -> String {
    let Some(control) = player.plugin(id) else { return String::new() };
    let still = control.editor_open();
    control.close_editor();
    drop(host);
    pump();
    if still { String::new() } else { " closed-early".into() }
}

#[cfg(not(target_os = "windows"))]
type Host = ();

#[cfg(not(target_os = "windows"))]
fn open_editor(_player: &mut Player, _id: u64, _name: &str) -> (String, Option<Host>) {
    ("unsupported".into(), None)
}

#[cfg(not(target_os = "windows"))]
fn close_editor(_player: &mut Player, _id: u64, _host: Option<Host>) -> String {
    String::new()
}

struct Trace;

impl log::Log for Trace {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        eprintln!("[{}] {}", record.level(), record.args());
    }

    fn flush(&self) {}
}

static TRACE: Trace = Trace;

fn main() {
    if std::env::var_os("PROBE_TRACE").is_some() {
        log::set_logger(&TRACE).expect("logger");
        log::set_max_level(log::LevelFilter::Trace);
    }
    if std::env::var_os("PROBE_STATE_ONLY").is_some() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        for info in scan_bundle(Path::new(&args[0])).expect("scan") {
            eprintln!("state {}: {}", info.name, state(&info, 48_000, 2));
        }
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(bundle) = args.first() else {
        eprintln!("usage: plugin_probe BUNDLE [CLASS_FILTER]");
        std::process::exit(2);
    };
    let filter = args.get(1).cloned().unwrap_or_default();
    let classes = match scan_bundle(Path::new(bundle)) {
        Ok(c) if c.is_empty() => {
            println!("{bundle}: scan ok, no effects");
            return;
        }
        Ok(c) => c,
        Err(e) => {
            println!("{bundle}: scan FAIL({e})");
            return;
        }
    };
    println!("{bundle}: scan ok, {} effect(s)", classes.len());
    for info in classes.iter().filter(|c| c.name.contains(&filter)).take(3) {
        println!("  {} [{}] {} {}", info.name, info.class_id, info.vendor, info.version);
        println!("    factory presets: {}", presets(info));
        for rate in [44_100, 48_000] {
            for channels in [1, 2] {
                let editor = rate == 48_000 && channels == 2;
                println!(
                    "    {rate} {}: rack {} | state {}",
                    if channels == 1 { "mono  " } else { "stereo" },
                    rack(info, rate, channels, editor),
                    state(info, rate, channels),
                );
            }
        }
    }
}
