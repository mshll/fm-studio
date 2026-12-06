use crate::app::State;
use crate::icons::{self, Glyph};
use crate::multi;
use crate::plugins::{self, Status};
use crate::presets;
use crate::theme;
use fm_studio_engine::{EditorParent, PluginControl, PluginInfo, RackTarget};
use rune::raw_window_handle::RawWindowHandle;
use rune::{
    AppHandle, Chrome, ColorScheme, Cx, El, Key, KeyEvent, MessageButton, MessageDialog, MessageResult, PopupItem, PopupMenu, SharedWindowSpec, TextEdit,
    Tx, WindowHandle, WindowOptions, WindowPlacement, canvas, col, el, row, text, text_input,
};
use std::cell::OnceCell;
use std::fmt::Display;
use std::path::{Path, PathBuf};

pub const HEADER_H: f32 = 36.0;
const MIN_W: f32 = 360.0;
const CONTROL_H: f32 = 28.0;
const KEY: &str = "plugin-";
const NAME_FIELD: &str = "plugin-preset-name";
const PRESETS: &str = "plugin-presets";
const FACTORY: &str = "factory:";
const USER: &str = "user:";
const DELETE: &str = "delete:";
const SAVE: &str = "save";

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
    let spec = SharedWindowSpec::new(format!("{KEY}{slot}"), title, (MIN_W, HEADER_H), view)
        .options(WindowOptions { visible: cfg!(not(target_os = "windows")), ..WindowOptions::default() })
        .chrome(Chrome { full_size_content: false, ..Chrome::DEFAULT })
        .color_scheme(ColorScheme::Dark)
        .on_created(move |_| shared.wake())
        .on_key(on_key)
        .on_close(on_close)
        .on_placement(on_placement);
    let handle = APP.with(|cell| cell.get().map(|app| app.open_shared_window(spec)));
    let generation = s.multi.generation();
    s.plugin_windows.open.push(Window { slot, generation, handle, attached: false, hosting: false, report, scale: 1.0, editor: None, resizable: false, naming: None });
}

pub fn poll(s: &mut State) -> bool {
    let mut closed = false;
    for slot in s.plugin_windows.slots() {
        let replaced = s.plugin_windows.get(slot).is_some_and(|w| w.generation != s.multi.generation());
        if replaced || target(s, slot).is_none() || failed(s, slot) {
            close(s, slot);
            closed = true;
            continue;
        }
        attach(s, slot);
        follow_editor(s, slot);
    }
    closed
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
        Some((width, height)) => (((f64::from(width) / w.scale) as f32).max(MIN_W), HEADER_H + (f64::from(height) / w.scale) as f32),
        None => (MIN_W, HEADER_H),
    }
}

fn fit(w: &Window, handle: &WindowHandle) {
    let size = size(w);
    if w.resizable {
        handle.set_size_limits(Some((MIN_W, HEADER_H)), None);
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
    let offered = (width as i32, height as i32 - physical(HEADER_H, placement.scale));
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
    let Some(x) = s.multi.session().and_then(|x| x.slots().find(|(_, x)| x.id == slot).map(|(_, x)| x.clone())) else { return page };
    let Some(plugin) = x.plugin.as_ref() else { return page };
    page.child(header(&plugin.info.name, !x.bypass, slot, s.plugin_windows.get(slot).and_then(|w| w.naming.as_ref())))
}

pub fn header(name: &str, on: bool, slot: u64, naming: Option<&TextEdit>) -> El {
    let bar = row().key("plugin-header").w_full().h(HEADER_H - 1.0).px(6.0).gap(6.0).items_center().child(power(name, on, slot));
    let bar = match naming {
        Some(edit) => bar
            .child(name_field(edit, slot))
            .child(button("plugin-preset-save", "Save", !edit.text.trim().is_empty(), move |s, _| save(s, slot)))
            .child(button("plugin-preset-cancel", "Cancel", true, move |s, _| stop_naming(s, slot))),
        None => bar
            .child(el().grow(1.0).min_w(0.0).child(text(name.to_string()).font(theme::TITLE).color(theme::INK).truncate()))
            .child(button(PRESETS, "Presets", true, move |s, tx| show_presets(s, slot, tx))),
    };
    col().w_full().child(bar).child(el().w_full().h(1.0).fill(theme::HAIRLINE))
}

fn power(name: &str, on: bool, slot: u64) -> El {
    el().key("plugin-power")
        .role("checkbox")
        .label(format!("{name} on"))
        .checked(on)
        .w(CONTROL_H)
        .h(CONTROL_H)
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

fn button(key: &str, label: &str, enabled: bool, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let b = el().key(key).role("button").label(label).h(CONTROL_H).px(10.0).items_center().radius(theme::RADIUS).fill(theme::CONTROL);
    if !enabled {
        return b.disabled(true).child(text(label.to_string()).font(theme::LABEL).color(theme::INK_DIM));
    }
    b.focusable(true)
        .keyboard_focus_only()
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(on)
        .child(text(label.to_string()).font(theme::LABEL).color(theme::INK))
}

fn name_field(edit: &TextEdit, slot: u64) -> El {
    let field = text_input(edit, theme::BODY)
        .key(NAME_FIELD)
        .single_line()
        .w_full()
        .placeholder("Preset name", theme::INK_DIM)
        .on_edit(move |s: &mut State| naming(s, slot))
        .on_submit(move |s: &mut State, _: &mut Tx| save(s, slot))
        .on_input_key(move |s: &mut State, e: &KeyEvent, _: &mut Tx| {
            let escape = e.key == Key::Escape;
            if escape {
                stop_naming(s, slot);
            }
            escape
        });
    el().grow(1.0).min_w(0.0).h(CONTROL_H).px(8.0).items_center().radius(theme::RADIUS).fill(theme::CONTROL).clip_rounded(theme::RADIUS).child(field)
}

fn naming(s: &mut State, slot: u64) -> &mut TextEdit {
    match s.plugin_windows.open.iter_mut().find(|w| w.slot == slot).and_then(|w| w.naming.as_mut()) {
        Some(edit) => edit,
        None => &mut s.spare_edit,
    }
}

pub fn start_naming(s: &mut State, slot: u64) {
    if let Some(w) = s.plugin_windows.get_mut(slot) {
        w.naming = Some(TextEdit::new(""));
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
    tx.popup_menu(menu, PRESETS, move |s: &mut State, picked, tx| {
        if let Some(id) = picked {
            pick(s, slot, id, tx);
        }
    });
}

pub fn menu(s: &mut State, slot: u64) -> Option<PopupMenu> {
    let info = control(s, slot)?.info().clone();
    let folder = user_folder(s, &info);
    let factory = control(s, slot)?.factory_presets();
    let user = folder.as_deref().map(|f| presets::list(f, info.format().preset_extension())).unwrap_or_default();
    let separated = factory.is_empty();
    let menu = PopupMenu::new().items(factory.into_iter().enumerate().map(|(i, name)| PopupItem::new(format!("{FACTORY}{i}"), name)));
    let menu = if separated { menu } else { menu.separator() };
    let menu = menu.items(user.iter().map(|p| PopupItem::new(format!("{USER}{}", p.path.display()), p.name.clone())));
    let menu = if user.is_empty() { menu } else { menu.separator() };
    let menu = menu.item(PopupItem::new(SAVE, "Save Preset…").enabled(folder.is_some()));
    let deletes = user.iter().map(|p| PopupItem::new(format!("{DELETE}{}", p.path.display()), p.name.clone()));
    Some(if user.is_empty() { menu } else { menu.submenu("Delete Preset", PopupMenu::new().items(deletes)) })
}

pub fn pick(s: &mut State, slot: u64, id: &str, tx: &mut Tx) {
    if id == SAVE {
        start_naming(s, slot);
        tx.focus_when_shown(NAME_FIELD, true);
    } else if let Some(index) = id.strip_prefix(FACTORY).and_then(|i| i.parse().ok()) {
        let Some(control) = control(s, slot) else { return };
        let (name, loaded) = (control.info().name.clone(), control.load_factory_preset(index));
        report(s, &name, loaded);
    } else if let Some(preset) = id.strip_prefix(USER) {
        load(s, slot, Path::new(preset));
    } else if let Some(preset) = id.strip_prefix(DELETE) {
        delete(s, slot, Path::new(preset), confirm);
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
    report(s, &info.name, loaded);
}

fn confirm(question: String, action: &str) -> bool {
    let answer = MessageDialog::warning(question).button(MessageButton::destructive(action)).button(MessageButton::cancel("Cancel")).try_show();
    answer == MessageResult::Clicked(0)
}

pub fn delete(s: &mut State, slot: u64, preset: &Path, confirm: impl FnOnce(String, &str) -> bool) {
    let Some(info) = control(s, slot).map(|c| c.info().clone()) else { return };
    let name = preset.file_stem().unwrap_or_default().to_string_lossy();
    if confirm(format!("Delete {name}?"), "Delete") {
        report(s, &info.name, std::fs::remove_file(preset));
    }
}

fn save(s: &mut State, slot: u64) {
    save_as(s, slot, confirm);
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
    let saved = control.save_preset().map_err(|e| e.to_string()).and_then(|bytes| presets::save(&folder, &name, extension, &bytes).map_err(|e| e.to_string()));
    if report(s, &info.name, saved.map(drop)) {
        stop_naming(s, slot);
    }
}

#[cfg(test)]
#[path = "plugin_window_tests.rs"]
mod tests;
