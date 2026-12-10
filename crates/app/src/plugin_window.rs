use crate::app::State;
use crate::dialog::CUSTOM_PRESET;
use crate::icons::{self, Glyph};
use crate::multi;
use crate::plugins::{self, Status};
use crate::preset_bar::{self, Actions, Bar};
use crate::presets;
use crate::theme;
use fm_studio_engine::{EditorParent, PluginControl, PluginInfo, PluginParameter, PluginSlot, RackTarget};
use rune::raw_window_handle::RawWindowHandle;
use rune::{
    AppHandle, Chrome, ColorScheme, Cx, Drag, El, KeyEvent, Phase, PopupItem, PopupMenu, ScrollSpec, SharedWindowSpec, TextEdit, Tx,
    WindowHandle, WindowOptions, WindowPlacement, canvas, col, el, row, text,
};
use std::cell::OnceCell;
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const HEADER_H: f32 = 36.0;
pub const FOOTER_H: f32 = 40.0;
const CHROME_H: f32 = HEADER_H + FOOTER_H;
const MIN_W: f32 = 360.0;
const KEY: &str = "plugin-";
const FACTORY: &str = "factory:";
const USER: &str = "user:";
const PLACEHOLDER: &str = "Presets";
const PARAM_PAD: f32 = theme::SPACE_L;
const PARAM_GAP: f32 = theme::SPACE_L;
const PARAM_HEAD_H: f32 = 16.0;
const TRACK_H: f32 = 16.0;
const PARAM_H: f32 = PARAM_HEAD_H + theme::SPACE_S + TRACK_H;
const TRACK_INSET: f32 = 6.0;
const THUMB: f32 = 12.0;
const MAX_BODY_H: f32 = 480.0;
const FINE_STEP: f64 = 0.01;

thread_local! {
    static APP: OnceCell<AppHandle<State>> = const { OnceCell::new() };
}

pub fn connect(app: AppHandle<State>) {
    APP.with(|cell| {
        if cell.set(app).is_err() {
            log::warn!("plugin windows: connected twice");
        }
    });
}

#[derive(Default)]
pub struct Windows {
    open: Vec<Window>,
}

struct Window {
    slot: u64,
    generation: u64,
    handle: Option<WindowHandle>,
    attached: bool,
    hosting: bool,
    report: bool,
    scale: f64,
    editor: Option<(i32, i32)>,
    resizable: bool,
    naming: Option<TextEdit>,
    preset: Option<(String, Option<PathBuf>)>,
    sound: Option<Vec<u8>>,
    factory: Vec<String>,
    params: Option<Vec<PluginParameter>>,
    read: Option<Arc<PluginSlot>>,
}

impl Windows {
    pub fn slots(&self) -> Vec<u64> {
        self.open.iter().map(|w| w.slot).collect()
    }

    fn get(&self, slot: u64) -> Option<&Window> {
        self.open.iter().find(|w| w.slot == slot)
    }

    fn get_mut(&mut self, slot: u64) -> Option<&mut Window> {
        self.open.iter_mut().find(|w| w.slot == slot)
    }

    fn take(&mut self, slot: u64) -> Option<Window> {
        let i = self.open.iter().position(|w| w.slot == slot)?;
        Some(self.open.remove(i))
    }
}

pub fn open(s: &mut State, slot: u64, title: String, report: bool) {
    if s.plugin_windows.get(slot).is_some() {
        let open = control(s, slot).is_some_and(|c| c.editor_open());
        if let Some(w) = s.plugin_windows.get_mut(slot) {
            w.attached &= open;
            if let Some(handle) = &w.handle {
                handle.focus();
            }
        }
        return;
    }
    let shared = s.shared.clone();
    let spec = SharedWindowSpec::new(format!("{KEY}{slot}"), title, (MIN_W, CHROME_H), view)
        .options(WindowOptions { visible: cfg!(not(target_os = "windows")), ..WindowOptions::default() })
        .chrome(Chrome { full_size_content: false, ..Chrome::DEFAULT })
        .color_scheme(ColorScheme::Dark)
        .on_created(move |_| shared.wake())
        .on_key(on_key)
        .on_close(on_close)
        .on_placement(on_placement);
    let handle = APP.with(|cell| cell.get().map(|app| app.open_shared_window(spec)));
    let generation = s.multi.generation();
    s.plugin_windows.open.push(Window {
        slot,
        generation,
        handle,
        attached: false,
        hosting: false,
        report,
        scale: 1.0,
        editor: None,
        resizable: false,
        naming: None,
        preset: None,
        sound: None,
        factory: Vec::new(),
        params: None,
        read: None,
    });
}

pub fn poll(s: &mut State) -> bool {
    let (mut closed, mut changed) = (false, false);
    for slot in s.plugin_windows.slots() {
        let replaced = s.plugin_windows.get(slot).is_some_and(|w| w.generation != s.multi.generation());
        if replaced || target(s, slot).is_none() || failed(s, slot) {
            close(s, slot);
            closed = true;
            continue;
        }
        attach(s, slot);
        follow_editor(s, slot);
        changed |= follow_params(s, slot);
    }
    closed || changed
}

fn close(s: &mut State, slot: u64) {
    let Some(w) = s.plugin_windows.take(slot) else { return };
    if let Some(control) = control(s, slot) {
        control.close_editor();
    }
    if let Some(handle) = w.handle {
        handle.close();
    }
}

fn on_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if s.plugin_windows.open.iter().any(|w| w.naming.as_ref().is_some_and(|e| e.focused)) {
        return false;
    }
    let handled = crate::handle_key(s, e, tx);
    if handled {
        s.shared.wake();
    }
    handled
}

pub fn is_window_key(key: &str) -> bool {
    slot_of(key).is_some()
}

fn on_close(s: &mut State, tx: &mut Tx) {
    let Some(slot) = tx.window_key().and_then(slot_of) else { return };
    if s.plugin_windows.take(slot).is_some()
        && let Some(control) = control(s, slot)
    {
        control.close_editor();
    }
}

fn failed(s: &State, slot: u64) -> bool {
    let path = s.multi.session().and_then(|x| x.slots().find(|(_, x)| x.id == slot)?.1.plugin.as_ref().map(|p| p.info.path.clone()));
    path.is_some_and(|path| matches!(s.plugins.status(slot, &path), Some(Status::Failed(_))))
}

fn slot_of(key: &str) -> Option<u64> {
    key.strip_prefix(KEY)?.parse().ok()
}

fn control(s: &mut State, slot: u64) -> Option<&mut PluginControl> {
    s.player.as_mut()?.plugin(slot)
}

fn committed(s: &State, slot: u64) -> Option<Arc<PluginSlot>> {
    s.multi.session()?.slots().find(|(_, x)| x.id == slot)?.1.plugin.clone()
}

fn target(s: &State, slot: u64) -> Option<RackTarget> {
    s.multi.session()?.slots().find(|(_, x)| x.id == slot && x.plugin.is_some()).map(|(t, _)| t)
}

fn hwnd(raw: RawWindowHandle) -> Option<isize> {
    match raw {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

fn lost(s: &mut State, slot: u64) -> bool {
    s.plugin_windows.get(slot).is_some_and(|w| w.hosting) && control(s, slot).is_some_and(|c| !c.editor_open())
}

fn attach(s: &mut State, slot: u64) {
    let Some((first, handle)) = s.plugin_windows.get(slot).and_then(|w| Some((!w.attached, w.handle.clone()?))) else { return };
    if !first && !lost(s, slot) {
        return;
    }
    let (Some(scale), Ok(parent)) = (handle.scale(), handle.with_raw_handle(|h| hwnd(h.as_raw()))) else { return };
    if first
        && let Some(parent) = parent
        && !fm_studio_native::set_caption_colors(parent, theme::GROUND_SRGB, theme::INK_SRGB)
    {
        log::debug!("plugin windows: the title bar colours were not applied");
    }
    host(s, slot, &handle, parent, scale);
    if first {
        handle.show();
        handle.focus();
    }
}

fn host(s: &mut State, slot: u64, handle: &WindowHandle, parent: Option<isize>, scale: f64) {
    if let Some(control) = control(s, slot) {
        control.close_editor();
    }
    let opened = parent.and_then(|parent| open_editor(s, slot, EditorParent { handle: parent, top: physical(HEADER_H, scale) }));
    let Some(w) = s.plugin_windows.get_mut(slot) else { return };
    w.attached = true;
    w.hosting = opened.is_some();
    w.scale = scale;
    w.editor = opened.map(|(size, _)| size).filter(|&(w, h)| w > 0 && h > 0);
    w.resizable = opened.is_some_and(|(_, resizable)| resizable);
    if w.hosting {
        (w.params, w.read) = (None, None);
    }
    fit(w, handle);
}

fn open_editor(s: &mut State, slot: u64, parent: EditorParent) -> Option<((i32, i32), bool)> {
    let control = control(s, slot).filter(|c| c.has_editor())?;
    let (opened, resizable, info) = (control.open_editor(parent), control.editor_resizable(), control.info().clone());
    match opened {
        Ok(size) => Some((size, resizable)),
        Err(e) => {
            let report = s.plugin_windows.get(slot).is_some_and(|w| w.report);
            plugins::opened(s, &info, e, report);
            None
        }
    }
}

fn physical(logical: f32, scale: f64) -> i32 {
    (f64::from(logical) * scale).round() as i32
}

fn size(w: &Window) -> (f32, f32) {
    match w.editor {
        Some((width, height)) => (((f64::from(width) / w.scale) as f32).max(MIN_W), CHROME_H + (f64::from(height) / w.scale) as f32),
        None => (MIN_W, CHROME_H + params_h(w.params.as_ref().map_or(0, Vec::len))),
    }
}

fn params_h(count: usize) -> f32 {
    match count {
        0 => 0.0,
        n => (2.0 * PARAM_PAD + n as f32 * PARAM_H + (n - 1) as f32 * PARAM_GAP).min(MAX_BODY_H),
    }
}

fn fit(w: &Window, handle: &WindowHandle) {
    let size = size(w);
    if w.resizable {
        handle.set_size_limits(Some((MIN_W, CHROME_H)), None);
    } else {
        handle.set_size_limits(Some(size), Some(size));
    }
    handle.resize_instant(size);
}

fn follow_editor(s: &mut State, slot: u64) {
    let Some(size) = control(s, slot).and_then(|c| c.take_editor_resized()) else { return };
    let Some(w) = s.plugin_windows.get_mut(slot) else { return };
    w.editor = Some(size);
    if let Some(handle) = &w.handle {
        fit(w, handle);
    }
}

fn on_placement(s: &mut State, placement: WindowPlacement, tx: &mut Tx) -> bool {
    let Some(slot) = tx.window_key().and_then(slot_of) else { return false };
    let rescaled = s.plugin_windows.get(slot).filter(|w| w.hosting && w.scale != placement.scale).and_then(|w| w.handle.clone());
    if let Some(handle) = rescaled
        && control(s, slot).is_some()
    {
        let parent = handle.with_raw_handle(|h| hwnd(h.as_raw())).ok().flatten();
        host(s, slot, &handle, parent, placement.scale);
        return false;
    }
    let Some(w) = s.plugin_windows.get_mut(slot) else { return false };
    w.scale = placement.scale;
    let (width, height) = placement.content_size;
    let offered = (width as i32, height as i32 - physical(CHROME_H, placement.scale));
    if !w.resizable || placement.minimized || offered.0 <= 0 || offered.1 <= 0 || w.editor == Some(offered) {
        return false;
    }
    let Some(applied) = control(s, slot).and_then(|c| c.resize_editor(offered.0, offered.1)) else { return false };
    let Some(w) = s.plugin_windows.get_mut(slot) else { return false };
    w.editor = Some(applied);
    if applied != offered
        && let Some(handle) = &w.handle
    {
        fit(w, handle);
    }
    false
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let page = col().w_full().h_full().fill(theme::GROUND);
    let Some(slot) = cx.window_key().and_then(slot_of) else { return page };
    let Some(session) = s.multi.session() else { return page };
    let Some((target, x)) = session.slots().find(|(_, x)| x.id == slot) else { return page };
    let Some(plugin) = x.plugin.as_ref() else { return page };
    let index = session.rack(target).and_then(|r| r.slots.iter().position(|x| x.id == slot)).unwrap_or_default();
    let place = format!("{} · Slot {}", multi::target_name(session, target), index + 1);
    let body = match s.plugin_windows.get(slot).filter(|w| !w.hosting) {
        Some(w) if w.params.as_ref().is_some_and(|p| !p.is_empty()) => params(slot, w.params.as_deref().unwrap_or_default()),
        _ => el().w_full().grow(1.0),
    };
    page.child(header(s, slot)).child(body).child(footer(&plugin.info.name, !x.bypass, slot, place))
}

fn params(slot: u64, params: &[PluginParameter]) -> El {
    let rows = params.iter().enumerate().fold(col().w_full().padding(PARAM_PAD).gap(PARAM_GAP), |c, (i, p)| c.child(param(slot, i, p)));
    col().key("plugin-params").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(rows)
}

fn param(slot: u64, i: usize, p: &PluginParameter) -> El {
    let shown = if p.unit.is_empty() { p.text.clone() } else { format!("{} {}", p.text, p.unit) };
    let head = row()
        .w_full()
        .h(PARAM_HEAD_H)
        .gap(theme::SPACE_M)
        .items_center()
        .child(el().grow(1.0).min_w(0.0).child(text(p.name.clone()).font(theme::LABEL).color(theme::INK_DIM).truncate()))
        .child(text(shown).font(theme::NUM).color(theme::INK));
    col().key(format!("plugin-param-{i}")).w_full().gap(theme::SPACE_S).child(head).child(track(slot, i, p))
}

fn track_w() -> f32 {
    MIN_W - 2.0 * PARAM_PAD - 2.0 * TRACK_INSET
}

fn track(slot: u64, i: usize, p: &PluginParameter) -> El {
    let at = TRACK_INSET + p.value as f32 * track_w();
    let mid = TRACK_H / 2.0;
    el().key(format!("plugin-param-slider-{i}"))
        .role("slider")
        .label(p.name.clone())
        .range_value(p.value, 0.0, 1.0)
        .range_step(step(p))
        .w_full()
        .h(TRACK_H)
        .focusable(true)
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| slide(s, slot, i, d))
        .on_step(move |s: &mut State, steps, _| nudge(s, slot, i, steps))
        .on_step_limit(move |s: &mut State, max, _| set(s, slot, i, if max { 1.0 } else { 0.0 }, true))
        .child(el().absolute(TRACK_INSET, mid - 1.0).w(track_w()).h(2.0).radius(1.0).fill(theme::CONTROL_PRESS))
        .child(el().absolute(at - THUMB / 2.0, mid - THUMB / 2.0).w(THUMB).h(THUMB).radius(THUMB / 2.0).fill(theme::INK))
}

fn step(p: &PluginParameter) -> f64 {
    if p.steps > 0 { 1.0 / f64::from(p.steps) } else { FINE_STEP }
}

fn slide(s: &mut State, slot: u64, i: usize, d: &Drag) {
    let value = f64::from((d.x - TRACK_INSET) / track_w());
    set(s, slot, i, value, d.phase == Phase::Up);
}

fn nudge(s: &mut State, slot: u64, i: usize, steps: i32) {
    let Some(p) = s.plugin_windows.get(slot).and_then(|w| w.params.as_ref()?.get(i)) else { return };
    let value = p.value + f64::from(steps) * step(p);
    set(s, slot, i, value, true);
}

pub fn set(s: &mut State, slot: u64, i: usize, value: f64, done: bool) {
    let Some(mut p) = s.plugin_windows.get(slot).and_then(|w| w.params.as_ref()?.get(i).cloned()) else { return };
    let value = value.clamp(0.0, 1.0);
    let value = if p.steps > 0 { (value * f64::from(p.steps)).round() / f64::from(p.steps) } else { value };
    let Some(control) = control(s, slot) else { return };
    control.set_parameter(p.id, value);
    control.read_parameter(&mut p);
    if done {
        control.mark_edited();
    }
    if let Some(w) = s.plugin_windows.get_mut(slot)
        && let Some(shown) = w.params.as_mut().and_then(|p| p.get_mut(i))
    {
        (*shown, w.read) = (p, None);
    }
}

pub fn show_parameters(s: &mut State, slot: u64, params: Vec<PluginParameter>) {
    if let Some(w) = s.plugin_windows.get_mut(slot) {
        w.params = Some(params);
        if let Some(handle) = &w.handle {
            fit(w, handle);
        }
    }
}

fn follow_params(s: &mut State, slot: u64) -> bool {
    let read = committed(s, slot);
    let Some(w) = s.plugin_windows.get_mut(slot).filter(|w| w.attached && !w.hosting) else { return false };
    if w.params.is_some() && same(&w.read, &read) {
        return false;
    }
    let mut params = w.params.take();
    let Some(control) = s.player.as_mut().and_then(|p| p.plugin(slot)) else {
        if let Some(w) = s.plugin_windows.get_mut(slot) {
            w.params = params;
        }
        return false;
    };
    let built = params.is_some();
    match &mut params {
        Some(list) => list.iter_mut().for_each(|p| control.read_parameter(p)),
        None => params = Some(control.parameters()),
    }
    let Some(w) = s.plugin_windows.get_mut(slot) else { return false };
    (w.params, w.read) = (params, read);
    if !built && let Some(handle) = &w.handle {
        fit(w, handle);
    }
    true
}

fn same(a: &Option<Arc<PluginSlot>>, b: &Option<Arc<PluginSlot>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn header(s: &State, slot: u64) -> El {
    let w = s.plugin_windows.get(slot);
    let preset = w.and_then(|w| w.preset.as_ref());
    let bar = Bar {
        prefix: KEY,
        current: preset.map_or(PLACEHOLDER, |(name, _)| name.as_str()),
        placeholder: preset.is_none(),
        naming: w.and_then(|w| w.naming.as_ref()),
        can_save: s.data_dir.is_some(),
        can_delete: preset.is_some_and(|(_, path)| path.is_some()),
    };
    let actions = Actions {
        owner: slot,
        menu: show_presets,
        name: |s, slot, tx| {
            start_naming(s, slot);
            tx.focus_when_shown(preset_bar::name_key(KEY), true);
        },
        delete: |s, slot| delete_current(s, slot, preset_bar::confirm),
        edit: naming,
        save,
        cancel: stop_naming,
    };
    let bar = row()
        .key("plugin-header")
        .w_full()
        .h(HEADER_H - 1.0)
        .px(theme::SPACE_M)
        .items_center()
        .fill(theme::PANEL)
        .child(preset_bar::view(bar, actions));
    col().w_full().child(bar).child(el().w_full().h(1.0).fill(theme::OUTLINE))
}

fn footer(name: &str, on: bool, slot: u64, place: String) -> El {
    let bar = row()
        .key("plugin-footer")
        .w_full()
        .h(FOOTER_H - 1.0)
        .px(theme::SPACE_M)
        .gap(theme::SPACE_M)
        .items_center()
        .fill(theme::PANEL)
        .child(power(name, on, slot))
        .child(text(place).font(theme::LABEL).color(theme::INK_DIM).truncate());
    col().w_full().child(el().w_full().h(1.0).fill(theme::OUTLINE)).child(bar)
}

fn power(name: &str, on: bool, slot: u64) -> El {
    el().key("plugin-power")
        .role("checkbox")
        .label(format!("{name} on"))
        .checked(on)
        .w(theme::CONTROL_H)
        .h(theme::CONTROL_H)
        .center()
        .radius(theme::RADIUS)
        .focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press(move |s: &mut State| toggle(s, slot))
        .child(canvas(icons::glyph(Glyph::Power, if on { theme::WAVE } else { theme::INK_DIM })).w(icons::SIZE).h(icons::SIZE))
}

pub fn toggle(s: &mut State, slot: u64) {
    if let Some(target) = target(s, slot) {
        multi::rack_edit(s, |m| m.toggle_bypass(target, slot));
    }
}

fn naming(s: &mut State, slot: u64) -> &mut TextEdit {
    match s.plugin_windows.open.iter_mut().find(|w| w.slot == slot).and_then(|w| w.naming.as_mut()) {
        Some(edit) => edit,
        None => &mut s.spare_edit,
    }
}

pub fn start_naming(s: &mut State, slot: u64) {
    if let Some(w) = s.plugin_windows.get_mut(slot) {
        let name = w.preset.as_ref().filter(|(_, path)| path.is_some()).map(|(name, _)| name.clone()).unwrap_or_default();
        w.naming = Some(TextEdit::new(name));
    }
}

fn stop_naming(s: &mut State, slot: u64) {
    if let Some(w) = s.plugin_windows.get_mut(slot) {
        w.naming = None;
    }
}

fn user_folder(s: &State, info: &PluginInfo) -> Option<PathBuf> {
    s.data_dir.as_deref().map(|dir| presets::folder(dir, &info.name))
}

fn show_presets(s: &mut State, slot: u64, tx: &mut Tx) {
    let Some(menu) = menu(s, slot) else { return };
    tx.popup_menu(menu, preset_bar::menu_key(KEY), move |s: &mut State, picked, _| {
        if let Some(id) = picked {
            pick(s, slot, id);
        }
    });
}

pub fn menu(s: &mut State, slot: u64) -> Option<PopupMenu> {
    let info = control(s, slot)?.info().clone();
    let factory = control(s, slot)?.factory_presets();
    let user = user_folder(s, &info).map(|f| presets::list(&f, info.format().preset_extension())).unwrap_or_default();
    if let Some(w) = s.plugin_windows.get_mut(slot) {
        w.factory = factory.clone();
    }
    let separated = factory.is_empty() || user.is_empty();
    let menu = PopupMenu::new().items(factory.into_iter().enumerate().map(|(i, name)| PopupItem::new(format!("{FACTORY}{i}"), name)));
    let menu = if separated { menu } else { menu.separator() };
    Some(menu.items(user.into_iter().map(|p| PopupItem::new(format!("{USER}{}", p.path.display()), p.name))))
}

fn shown(s: &mut State, slot: u64, preset: Option<(String, Option<PathBuf>)>) {
    let sound = preset.as_ref().and(control(s, slot)).and_then(|c| c.state().ok()).map(|state| state.component);
    if let Some(w) = s.plugin_windows.get_mut(slot) {
        (w.preset, w.sound) = (preset, sound);
    }
}

pub fn follow_sound(s: &mut State) {
    let Some(session) = s.multi.session().cloned() else { return };
    for w in &mut s.plugin_windows.open {
        let Some(sound) = &w.sound else { continue };
        let committed = session.slots().find(|(_, x)| x.id == w.slot).and_then(|(_, x)| x.plugin.as_ref()).map(|p| &p.state.component);
        if committed.is_some_and(|c| c != sound) {
            (w.preset, w.sound) = (Some((CUSTOM_PRESET.to_string(), None)), None);
        }
    }
}

pub fn pick(s: &mut State, slot: u64, id: &str) {
    if let Some(index) = id.strip_prefix(FACTORY).and_then(|i| i.parse::<usize>().ok()) {
        let preset = s.plugin_windows.get(slot).and_then(|w| w.factory.get(index).cloned());
        let Some(control) = control(s, slot) else { return };
        let (name, loaded) = (control.info().name.clone(), control.load_factory_preset(index));
        if report(s, &name, loaded) {
            shown(s, slot, preset.map(|p| (p, None)));
        }
    } else if let Some(preset) = id.strip_prefix(USER) {
        load(s, slot, Path::new(preset));
    }
}

fn report<E: Display>(s: &mut State, plugin: &str, result: Result<(), E>) -> bool {
    if let Err(e) = &result {
        s.plugins.notice = Some(format!("{plugin}: {e}"));
        s.shared.wake();
    }
    result.is_ok()
}

fn load(s: &mut State, slot: u64, preset: &Path) {
    let Some(info) = control(s, slot).map(|c| c.info().clone()) else { return };
    let bytes = match std::fs::read(preset) {
        Ok(bytes) => bytes,
        Err(e) => {
            report(s, &info.name, Err(e));
            return;
        }
    };
    let Some(control) = control(s, slot) else { return };
    let loaded = control.load_preset(&bytes);
    if report(s, &info.name, loaded) {
        shown(s, slot, Some((stem(preset), Some(preset.to_path_buf()))));
    }
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn delete_current(s: &mut State, slot: u64, confirm: impl FnOnce(String, &str) -> bool) {
    let Some(path) = s.plugin_windows.get(slot).and_then(|w| w.preset.as_ref()?.1.clone()) else { return };
    delete(s, slot, &path, confirm);
}

pub fn delete(s: &mut State, slot: u64, preset: &Path, confirm: impl FnOnce(String, &str) -> bool) {
    let Some(info) = control(s, slot).map(|c| c.info().clone()) else { return };
    if !confirm(format!("Delete {}?", stem(preset)), "Delete") || !report(s, &info.name, std::fs::remove_file(preset)) {
        return;
    }
    if let Some(w) = s.plugin_windows.get_mut(slot).filter(|w| w.preset.as_ref().and_then(|(_, p)| p.as_deref()) == Some(preset)) {
        w.preset = None;
    }
}

fn save(s: &mut State, slot: u64) {
    save_as(s, slot, preset_bar::confirm);
}

pub fn save_as(s: &mut State, slot: u64, confirm: impl FnOnce(String, &str) -> bool) {
    let Some(name) = s.plugin_windows.get(slot).and_then(|w| w.naming.as_ref()).map(|e| e.text.trim().to_string()) else { return };
    let Some(info) = control(s, slot).map(|c| c.info().clone()) else { return };
    let Some(folder) = user_folder(s, &info) else { return };
    let extension = info.format().preset_extension();
    if name.is_empty() {
        return;
    }
    if presets::path(&folder, &name, extension).exists() && !confirm(format!("Replace {}?", presets::file_name(&name)), "Replace") {
        return;
    }
    let Some(control) = control(s, slot) else { return };
    let saved = control
        .save_preset()
        .map_err(|e| e.to_string())
        .and_then(|bytes| presets::save(&folder, &name, extension, &bytes).map_err(|e| e.to_string()));
    match saved {
        Ok(path) => {
            shown(s, slot, Some((stem(&path), Some(path))));
            stop_naming(s, slot);
        }
        Err(e) => {
            report::<String>(s, &info.name, Err(e));
        }
    }
}

#[cfg(test)]
#[path = "plugin_window_tests.rs"]
mod tests;
