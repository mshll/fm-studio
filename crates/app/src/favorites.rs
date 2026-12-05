use crate::app::State;
use crate::dialog::{Kind, Values};
use crate::fx;
use crate::settings::Favorite;
use crate::sheet::{self, Open};
use crate::view;
use fm_studio_engine::{Chain, Session};
use rune::{El, PopupItem, PopupMenu, TextEdit, Tx};
use std::sync::atomic::AtomicBool;

pub const SHORTCUTS: usize = 9;

pub struct Draft {
    pub editing: Option<usize>,
    pub name: TextEdit,
    pub steps: Vec<Values>,
    pub back: Option<Open>,
    pub error: Option<String>,
    pub list: Vec<Favorite>,
    pub removed: bool,
}

impl Default for Draft {
    fn default() -> Draft {
        Draft { editing: None, name: TextEdit::new(""), steps: Vec::new(), back: None, error: None, list: Vec::new(), removed: false }
    }
}

impl Draft {
    pub fn can_save(&self) -> bool {
        self.removed || self.is_complete()
    }

    fn is_complete(&self) -> bool {
        !self.name.text.trim().is_empty() && !self.steps.is_empty()
    }
}

pub fn apply(s: &mut State, i: usize) {
    if !s.can_apply_effect() {
        return;
    }
    let Some(Favorite { name, chain }) = s.settings.favorites.get(i).cloned() else { return };
    let print = s.noise_print.clone();
    if chain.steps.iter().any(|v| v.kind == Kind::NoiseReduction) {
        let problem = match &print {
            None => Some("Capture a noise print first (Shift+P)".to_string()),
            Some(p) => s.print_mismatch(p),
        };
        if let Some(e) = problem {
            s.error = Some(e);
            return;
        }
    }
    let work = fx::edit(move |session, span| chain.apply(Session::clone(session), span, print, &AtomicBool::new(false)));
    let span = s.effect_span();
    s.start_job(&name, span, work, false);
}

pub fn new_name(favorites: &[Favorite]) -> String {
    (1..).map(|n| format!("Favorite {n}")).find(|name| favorites.iter().all(|f| f.name != *name)).unwrap_or_default()
}

pub fn open_new(s: &mut State, steps: Vec<Values>) {
    let (list, removed) = match s.sheets.open {
        Some(Open::Favorites) => (std::mem::take(&mut s.sheets.favorite.list), s.sheets.favorite.removed),
        _ => (s.settings.favorites.clone(), false),
    };
    let name = TextEdit::new(new_name(&list));
    let back = return_to(s);
    s.sheets.favorite = Draft { editing: None, name, steps, back, error: None, list, removed };
    sheet::open(s, Open::Favorites);
}

pub fn open_edit(s: &mut State) {
    if s.settings.favorites.is_empty() {
        open_new(s, Vec::new());
        return;
    }
    s.sheets.favorite.back = return_to(s);
    s.sheets.favorite.list = s.settings.favorites.clone();
    s.sheets.favorite.removed = false;
    select(s, 0);
    sheet::open(s, Open::Favorites);
}

fn return_to(s: &State) -> Option<Open> {
    match s.sheets.open {
        Some(Open::Favorites) => s.sheets.favorite.back,
        open => open,
    }
}

pub fn select(s: &mut State, i: usize) {
    let d = &mut s.sheets.favorite;
    let Some(favorite) = d.list.get(i) else { return };
    d.name = TextEdit::new(favorite.name.clone());
    d.steps = favorite.chain.steps.clone();
    d.editing = Some(i);
    d.error = None;
}

pub fn save(s: &mut State) {
    let d = &mut s.sheets.favorite;
    if d.is_complete() {
        let name = d.name.text.trim().to_string();
        let editing = d.editing.filter(|i| *i < d.list.len());
        if d.list.iter().enumerate().any(|(i, f)| Some(i) != editing && f.name.eq_ignore_ascii_case(&name)) {
            d.error = Some(format!("A favorite named {name} already exists"));
            return;
        }
        let favorite = Favorite { name, chain: Chain { steps: d.steps.clone() } };
        match editing {
            Some(i) => d.list[i] = favorite,
            None => d.list.push(favorite),
        }
    } else if !d.removed {
        return;
    }
    s.settings.favorites = std::mem::take(&mut d.list);
    store(s);
    close(s);
}

pub fn delete(s: &mut State) {
    let d = &mut s.sheets.favorite;
    let Some(i) = d.editing.filter(|i| *i < d.list.len()) else { return };
    d.list.remove(i);
    d.removed = true;
    if d.list.is_empty() {
        d.editing = None;
        d.name = TextEdit::new(new_name(&d.list));
        d.steps.clear();
        d.error = None;
    } else {
        let next = i.min(d.list.len() - 1);
        select(s, next);
    }
}

pub fn close(s: &mut State) {
    match s.sheets.favorite.back.take() {
        Some(back) => sheet::open(s, back),
        None => sheet::close(s),
    }
}

fn store(s: &mut State) {
    let Some(dir) = &s.data_dir else { return };
    if let Err(e) = s.settings.save(dir) {
        s.error = Some(format!("The favorites could not be saved: {e}"));
    }
}

pub fn menu(s: &State) -> PopupMenu {
    let can_apply = s.can_apply_effect();
    let favorites = &s.settings.favorites;
    let items = favorites.iter().enumerate().map(|(i, f)| {
        let item = PopupItem::new(format!("favorite-{i}"), f.name.clone()).enabled(can_apply);
        match (i < SHORTCUTS).then(|| format!("alt+{}", i + 1).parse()) {
            Some(Ok(keys)) => item.key_equivalent(keys),
            _ => item,
        }
    });
    let menu = PopupMenu::new().items(items);
    let menu = if favorites.is_empty() { menu } else { menu.separator() };
    menu.item(PopupItem::new("new-favorite", "New Favorite…"))
        .item(PopupItem::new("edit-favorites", "Edit Favorites…").enabled(!favorites.is_empty()))
}

pub fn pick(s: &mut State, id: &str) {
    match id {
        "new-favorite" => open_new(s, Vec::new()),
        "edit-favorites" => open_edit(s),
        _ => {
            if let Some(i) = id.strip_prefix("favorite-").and_then(|i| i.parse().ok()) {
                apply(s, i);
            }
        }
    }
}

pub fn button(s: &State) -> El {
    let b = view::button("favorites", "Favorites", !s.rec.is_recording(), |s, tx: &mut Tx| {
        tx.popup_menu(menu(s), "favorites", |s: &mut State, picked, tx| {
            if let Some(id) = picked {
                pick(s, id);
                s.sync_title(tx);
            }
        });
    });
    b.help("Apply a favorite").help_keys(shortcut_keys())
}

pub fn shortcut_keys() -> Vec<String> {
    let mut caps = view::keycaps("alt+1");
    if let Some(digit) = caps.last_mut() {
        *digit = format!("1–{SHORTCUTS}");
    }
    caps
}

#[cfg(test)]
#[path = "favorites_tests.rs"]
mod tests;
