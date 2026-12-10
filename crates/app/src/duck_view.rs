use crate::app::State;
use crate::dialog::Param;
use crate::dialog_view;
use crate::icons::{self, Glyph};
use crate::param_control::{self, Access};
use crate::multi::{self, DuckForm};
use crate::sheet_view::{footer, frame, labeled};
use crate::theme;
use crate::view::shortcut_tip;
use fm_studio_engine::Session;
use rune::{El, Key, KeyEvent, PopupMenu, TextEdit, Tx, canvas, col, el, text};

const WIDTH: f32 = 560.0;
const LABEL_W: f32 = 128.0;
const PICKER_W: f32 = 200.0;

fn field(s: &mut State, i: usize) -> Option<&mut Param> {
    s.multi.duck.as_mut().and_then(|d| d.fields.get_mut(i))
}

fn edit(s: &mut State, i: usize) -> &mut TextEdit {
    let State { multi, spare_edit, .. } = s;
    match multi.duck.as_mut().and_then(|d| d.fields.get_mut(i)) {
        Some(p) => &mut p.edit,
        None => spare_edit,
    }
}

const DUCK: Access = Access {
    prefix: "duck-",
    label_w: LABEL_W,
    slider_w: param_control::SLIDER_W,
    param: field,
    edit,
    typing: |s| s.multi.duck.as_mut().map(|d| &mut d.typing),
    changed: |_| {},
    reset: None,
};

fn keys(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    match e.key {
        Key::Tab | Key::Escape => false,
        Key::Enter => {
            multi::run_duck(s);
            s.sync_title(tx);
            true
        }
        _ => true,
    }
}

pub fn form(session: &Session, form: &DuckForm) -> El {
    let music = session.tracks.get(form.music).map_or_else(String::new, |t| t.name.clone());
    let voice = form.voice.and_then(|v| session.tracks.get(v)).map_or_else(String::new, |t| t.name.clone());
    let others: Vec<(String, String)> = session
        .tracks
        .iter()
        .enumerate()
        .filter(|(t, _)| *t != form.music)
        .map(|(t, track)| (t.to_string(), track.name.clone()))
        .collect();
    let selected = form.voice.map_or_else(String::new, |v| v.to_string());
    let picker = el()
        .key("duck-voice")
        .role("button")
        .label("Duck under")
        .help("Track to duck under")
        .w(PICKER_W)
        .h(theme::CONTROL_H)
        .pl(10.0)
        .pr(6.0)
        .gap(6.0)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL)
        .focusable(true)
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(move |_: &mut State, tx: &mut Tx| {
            tx.popup_menu(PopupMenu::picker(others.clone(), &selected), "duck-voice", |s: &mut State, picked, _| {
                if let (Some(form), Some(t)) = (s.multi.duck.as_mut(), picked.and_then(|p| p.parse().ok())) {
                    form.voice = Some(t);
                }
            });
        })
        .child(el().grow(1.0).min_w(0.0).child(text(voice).font(theme::BODY).color(theme::INK).truncate()))
        .child(canvas(icons::glyph(Glyph::Chevron, theme::INK_DIM)).w(icons::SIZE).h(icons::SIZE));
    let rows = form
        .fields
        .iter()
        .enumerate()
        .fold(col().gap(theme::SPACE_S).child(labeled("Duck under", picker)), |c, (i, p)| c.child(param_control::control(DUCK, i, p, form.typing == Some(i))));
    let run = if form.running {
        el().h(theme::CONTROL_H).px(theme::DIALOG_BUTTON_PX).items_center().child(text("Ducking…").font(theme::LABEL).color(theme::INK_DIM))
    } else {
        shortcut_tip(
            dialog_view::primary_button("duck-run", "Duck", |s, tx| {
                multi::run_duck(s);
                s.sync_title(tx);
            }),
            "enter",
        )
    };
    let footer = footer()
        .child(el().grow(1.0))
        .child(shortcut_tip(dialog_view::button("duck-cancel", "Cancel", |s, _| s.multi.duck = None), "escape"))
        .child(run);
    let body = col().child(text(format!("Auto-Duck {music}")).font(theme::TITLE).color(theme::INK)).child(rows);
    let panel = frame("duck-form", "Auto-Duck", WIDTH, body, footer).modal(false, |s: &mut State| s.multi.duck = None).key_layer(keys);
    col()
        .key("duck-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .padding(16.0)
        .fill(theme::SCRIM)
        .items_center()
        .justify_center()
        .child(panel)
}
