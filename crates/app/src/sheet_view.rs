use crate::app::{Mode, State, file_name};
use crate::dialog::{GROUPS, Kind, TOP, Values};
use crate::dialog_view;
use crate::editor::timecode;
use crate::param_control::{self, Access};
use crate::sheet::{self, FORMATS, Field, Open, Output};
use crate::{favorites, plugins, theme};
use rune::{El, LineCap, PopupItem, PopupMenu, ScrollSpec, Shape, TextEdit, Tx, canvas, col, el, row, text, text_input};

const EXPORT_W: f32 = 580.0;
const BATCH_W: f32 = 600.0;
const PREFERENCES_W: f32 = 520.0;
const PLUGIN_NAME_W: f32 = 160.0;
const FAVORITES_W: f32 = 520.0;
const NAME_W: f32 = 280.0;
const LABEL_W: f32 = 128.0;
const LIST_MAX_H: f32 = 120.0;
const ROW_H: f32 = 26.0;
const EDIT_W: f32 = 40.0;
const GLYPH_W: f32 = 24.0;
const LOCKED_OPACITY: f32 = 0.5;

pub fn view(s: &State) -> Option<El> {
    let panel = match s.sheets.open? {
        Open::Export => export(s),
        Open::Batch => batch(s),
        Open::Preferences => preferences(s),
        Open::Favorites => favorites_sheet(s),
    };
    Some(
        col()
            .key("sheet-scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .padding(16.0)
            .fill(theme::SCRIM)
            .items_center()
            .justify_center()
            .child(panel.modal(false, sheet::cancel)),
    )
}

pub fn frame(key: &str, label: &str, w: f32, body: El, footer: El) -> El {
    col()
        .key(key.to_string())
        .role("dialog")
        .label(label)
        .w(w)
        .shrink()
        .min_h(0.0)
        .radius(theme::PANEL_RADIUS)
        .fill(theme::PANEL)
        .border(1.0, theme::OUTLINE)
        .child(
            body.w_full()
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .padding(theme::SPACE_XL)
                .pb(theme::SPACE_L)
                .gap(theme::SPACE_XL),
        )
        .child(footer)
}

fn title(label: &str) -> El {
    text(label.to_string()).font(theme::TITLE).color(theme::INK)
}

pub fn labeled(label: &str, child: El) -> El {
    row()
        .min_h(ROW_H)
        .gap(theme::SPACE_L)
        .items_center()
        .child(text(label.to_string()).font(theme::LABEL).color(theme::INK_DIM).w(LABEL_W))
        .child(child)
}

fn group() -> El {
    col().gap(theme::SPACE_S)
}

pub fn footer() -> El {
    row()
        .w_full()
        .px(theme::SPACE_XL)
        .pt(theme::SPACE_L)
        .pb(theme::SPACE_XL)
        .gap(theme::SPACE_M)
        .items_center()
        .border_sides([1.0, 0.0, 0.0, 0.0], theme::OUTLINE)
}

fn segmented(key: &str, options: &[&str], index: usize, on: fn(&mut State, usize)) -> El {
    options.iter().enumerate().fold(
        row()
            .key(key.to_string())
            .role("radiogroup")
            .h(theme::CONTROL_H)
            .padding(theme::SEGMENT_PAD)
            .gap(theme::SEGMENT_PAD)
            .items_center()
            .radius(theme::RADIUS)
            .fill(theme::CONTROL),
        |r, (i, label)| {
            let selected = i == index;
            let b = el()
                .key(format!("{key}-{i}"))
                .role("radio")
                .label(*label)
                .checked(selected)
                .h(theme::SEGMENT_H)
                .px(8.0)
                .items_center()
                .radius(theme::RADIUS_SEGMENT)
                .focusable(true)
                .child(text(label.to_string()).font(theme::LABEL).color(if selected { theme::INK } else { theme::INK_DIM }));
            let b = if selected { b.fill(theme::CONTROL_PRESS) } else { b.hover_fill(theme::CONTROL_HOVER) };
            r.child(b.on_press(move |s: &mut State| on(s, i)))
        },
    )
}

fn small_button(key: String, a11y: &str) -> El {
    el().key(key).role("button").label(a11y).h(theme::SMALL_CONTROL_H).px(theme::SPACE_M).items_center().radius(theme::RADIUS_SM)
}

fn action_button(key: String, label: &str, a11y: &str, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    small_button(key, a11y)
        .fill(theme::CONTROL)
        .focusable(true)
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(on)
        .child(text(label.to_string()).font(theme::LABEL).color(theme::INK))
}

fn glyph_button(key: String, label: &str, a11y: &str, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    small_button(key, a11y)
        .min_w(theme::SMALL_CONTROL_H)
        .justify_center()
        .focusable(true)
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(on)
        .child(text(label.to_string()).font(theme::LABEL).color(theme::INK_DIM))
}

fn cell(w: f32, button: Option<El>) -> El {
    button.map_or_else(|| el().w(w), |b| b.w(w))
}

fn disabled_button(key: &str, label: &str) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .disabled(true)
        .h(theme::CONTROL_H)
        .min_w(theme::DIALOG_BUTTON_MIN_W)
        .px(theme::DIALOG_BUTTON_PX)
        .items_center()
        .justify_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL)
        .child(text(label.to_string()).font(theme::LABEL).color(theme::INK_DISABLED))
}

fn sheet_param(s: &mut State, i: usize) -> Option<&mut crate::dialog::Param> {
    Some(s.sheets.field(FIELDS[i]))
}

fn sheet_edit(s: &mut State, i: usize) -> &mut TextEdit {
    &mut s.sheets.field(FIELDS[i]).edit
}

const FIELDS: [Field; 3] = [Field::Vorbis, Field::Ceiling, Field::Extra];

const SHEET: Access = Access {
    prefix: "sheet-",
    label_w: LABEL_W,
    slider_w: param_control::SLIDER_W,
    param: sheet_param,
    edit: sheet_edit,
    typing: |s| Some(&mut s.sheets.typing),
    changed: |_| {},
    reset: None,
};

fn index(f: Field) -> usize {
    FIELDS.iter().position(|x| *x == f).unwrap_or(0)
}

fn param(f: Field, p: &crate::dialog::Param, typing: Option<usize>) -> El {
    param_control::control(SHEET, index(f), p, typing == Some(index(f)))
}

fn output(o: &Output, typing: Option<usize>) -> El {
    let mut c = group().child(labeled("Format", segmented("format", &FORMATS, o.format, sheet::set_format)));
    c = match o.option() {
        Some((label, options, index)) => {
            c.child(labeled(label, segmented("format-option", &options, index, |s, i| s.sheets.output_mut().set_option(i))))
        }
        None => c.child(param(Field::Vorbis, &o.vorbis, typing)),
    };
    c = c.child(labeled(
        "Loudness",
        segmented("loudness", &sheet::loudness_options(), o.loudness, |s, i| s.sheets.output_mut().loudness = i),
    ));
    if o.loudness > 0 {
        c = c.child(param(Field::Ceiling, &o.ceiling, typing));
    }
    c
}

fn export(s: &State) -> El {
    let mut heading = group().child(title("Export"));
    let rate = match s.mode {
        Mode::Waveform => s.doc.as_ref().map(|d| d.rate()),
        Mode::Multitrack => s.multi.session().map(|x| x.rate),
    };
    let scope = match (&s.sheets.range, s.mode) {
        (Some((span, name)), _) => Some(format!("{name}, {}", timecode(span.len(), rate.unwrap_or(1)))),
        (None, Mode::Multitrack) => {
            s.multi.selection.filter(|x| !x.is_empty()).map(|sel| format!("Selection, {}", timecode(sel.len(), rate.unwrap_or(1))))
        }
        (None, Mode::Waveform) => None,
    };
    if let Some(scope) = scope {
        heading = heading.child(text(scope).font(theme::NUM).color(theme::INK_DIM));
    }
    let footer = footer()
        .child(el().grow(1.0))
        .child(dialog_view::button("export-cancel", "Cancel", |s, _| sheet::cancel(s)))
        .child(dialog_view::primary_button("export-confirm", "Export", |s, _| sheet::confirm_export(s)));
    let body = col().child(heading).child(target(&s.sheets.target)).child(output(&s.sheets.export, s.sheets.typing));
    frame("export-sheet", "Export", EXPORT_W, body, footer)
}

fn target(t: &sheet::Target) -> El {
    let field = |key: &str, label: &str, edit: &TextEdit, on: fn(&mut State) -> &mut TextEdit| {
        let input = text_input(edit, theme::NUM).key(key.to_string()).label(label.to_string()).single_line().w_full().on_edit(on);
        el().grow(1.0).min_w(0.0).h(theme::FIELD_H).px(6.0).items_center().radius(theme::RADIUS_SM).fill(theme::LANE).child(input)
    };
    let name = field("export-name", "File Name", &t.name, |s| &mut s.sheets.target.name);
    let location = row()
        .grow(1.0)
        .gap(theme::SPACE_M)
        .items_center()
        .child(field("export-location", "Location", &t.location, |s| &mut s.sheets.target.location))
        .child(action_button("export-browse".into(), "Browse…", "Choose where to export", sheet::browse_export));
    let mut c = group().child(labeled("File Name", name)).child(labeled("Location", location));
    if let Some(e) = &t.error {
        c = c.child(text(e.clone()).font(theme::NUM).color(theme::DANGER).wrap());
    }
    c
}

fn section(label: &str, actions: impl IntoIterator<Item = El>) -> El {
    actions.into_iter().fold(
        row()
            .w_full()
            .min_h(theme::SMALL_CONTROL_H)
            .gap(theme::SPACE_S)
            .items_center()
            .child(text(label.to_string()).font(theme::LABEL).color(theme::INK))
            .child(el().grow(1.0)),
        El::child,
    )
}

fn list(key: &str, rows: Vec<El>, empty: &str) -> El {
    let shell = col().key(key.to_string()).w_full().radius(theme::RADIUS_SM).fill(theme::LANE);
    if rows.is_empty() {
        return shell.h(ROW_H + 8.0).px(10.0).justify_center().child(text(empty.to_string()).font(theme::NUM).color(theme::INK_DIM));
    }
    rows.into_iter().fold(shell.max_h(LIST_MAX_H).py(theme::SPACE_S).scroll(ScrollSpec::default()), El::child)
}

fn list_row(key: String) -> El {
    row().key(key).w_full().h(ROW_H).px(10.0).gap(theme::SPACE_S).items_center()
}

fn locked(e: El, running: bool) -> El {
    if running { e.inert().opacity(LOCKED_OPACITY) } else { e }
}

pub fn effect_menu(has_print: bool) -> PopupMenu {
    let item = move |k: &Kind| PopupItem::new(k.id(), k.name()).enabled(*k != Kind::NoiseReduction || has_print);
    let top = PopupMenu::new().items(TOP.iter().filter(|k| sheet::is_batch_step(**k)).map(item)).separator();
    GROUPS.iter().fold(top, |menu, (title, kinds)| {
        menu.submenu(*title, PopupMenu::new().items(kinds.iter().filter(|k| sheet::is_batch_step(**k)).map(item)))
    })
}

fn steps_editor(s: &State, key: &str, steps: &[Values], running: bool, actions: Vec<El>) -> El {
    let count = steps.len();
    let rows = steps
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let mut r = list_row(format!("{key}-step-{i}"))
                .child(text(format!("{}", i + 1)).font(theme::NUM).color(theme::INK_DIM).w(18.0))
                .child(text(v.kind.name()).font(theme::NUM).color(theme::INK).truncate().grow(1.0));
            if running {
                return r;
            }
            let edit = v
                .kind
                .has_settings()
                .then(|| glyph_button(format!("{key}-step-edit-{i}"), "Edit", "Edit", move |s, _| sheet::edit_step(s, i)));
            let up = (i > 0).then(|| {
                glyph_button(format!("{key}-step-up-{i}"), "↑", "Move up", move |s, _| {
                    sheet::move_step(s.sheets.steps_mut(), i, true);
                })
            });
            let down = (i + 1 < count).then(|| {
                glyph_button(format!("{key}-step-down-{i}"), "↓", "Move down", move |s, _| {
                    sheet::move_step(s.sheets.steps_mut(), i, false);
                })
            });
            let remove = glyph_button(format!("{key}-step-remove-{i}"), "×", "Remove", move |s, _| {
                let steps = s.sheets.steps_mut();
                if i < steps.len() {
                    steps.remove(i);
                }
            });
            r = r.child(cell(EDIT_W, edit)).child(cell(GLYPH_W, up)).child(cell(GLYPH_W, down));
            r.child(cell(GLYPH_W, Some(remove)))
        })
        .collect();
    let has_print = s.noise_print.is_some();
    let add_key = format!("{key}-add-effect");
    let anchor = add_key.clone();
    let add_effect = action_button(add_key, "Add effect ▾", "Add effect", move |_, tx| {
        tx.popup_menu(effect_menu(has_print), anchor.clone(), |s: &mut State, picked, _| {
            if let Some(kind) = picked.and_then(Kind::from_id) {
                sheet::add_step(s, kind);
            }
        });
    });
    let actions = actions.into_iter().chain([add_effect]).map(|a| locked(a, running));
    col().gap(theme::SPACE_M).child(section("Effects", actions)).child(list(&format!("{key}-steps"), rows, "No effects"))
}

fn batch(s: &State) -> El {
    let b = &s.sheets.batch;
    let running = b.run.is_some();
    let files = b
        .inputs
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let r = list_row(format!("batch-file-{i}")).child(text(file_name(p)).font(theme::NUM).color(theme::INK).truncate().grow(1.0));
            if running {
                return r;
            }
            r.child(glyph_button(format!("batch-file-remove-{i}"), "×", "Remove", move |s, _| {
                if i < s.sheets.batch.inputs.len() {
                    s.sheets.batch.inputs.remove(i);
                }
            }))
        })
        .collect();
    let mut actions = Vec::new();
    if !s.settings.favorites.is_empty() {
        actions.push(favorite_picker(s));
    }
    if !b.steps.is_empty() {
        actions.push(action_button("batch-save-favorite".into(), "Save as Favorite…", "Save as Favorite", |s, _| {
            let steps = s.sheets.batch.steps.clone();
            favorites::open_new(s, steps);
        }));
    }
    let steps = steps_editor(s, "batch", &b.steps, running, actions);
    let folder =
        b.folder.as_ref().map_or(el().grow(1.0), |f| text(f.display().to_string()).font(theme::NUM).color(theme::INK).truncate().grow(1.0));
    let folder =
        row().grow(1.0).gap(theme::SPACE_M).items_center().child(folder).child(locked(
            action_button("batch-folder".into(), "Choose…", "Choose output folder", |_, tx| sheet::choose_folder(tx)),
            running,
        ));
    let mut panel = col()
        .child(title("Batch Process"))
        .child(
            col()
                .gap(theme::SPACE_M)
                .child(section(
                    "Files",
                    [
                        action_button("batch-add-files".into(), "Add files…", "Add files", |_, tx| sheet::add_files(tx)),
                        action_button("batch-add-folder".into(), "Add folder…", "Add folder", |_, tx| sheet::add_folder(tx)),
                    ]
                    .map(|b| locked(b, running)),
                ))
                .child(list("batch-files", files, "No files yet")),
        )
        .child(steps)
        .child(
            group().child(locked(output(&b.output, s.sheets.typing), running)).child(labeled("Folder", folder)).child(
                row().min_h(ROW_H).items_center().child(locked(
                    checkbox("batch-overwrite", "Overwrite existing files, originals included", b.overwrite, |s| {
                        s.sheets.batch.overwrite = !s.sheets.batch.overwrite;
                    })
                    .grow(1.0),
                    running,
                )),
            ),
        );
    if let Some(e) = &b.error {
        panel = panel.child(text(e.clone()).font(theme::NUM).color(theme::DANGER).wrap());
    }
    if let Some(report) = b.report.as_ref().filter(|_| !running) {
        let failures = report.failed.iter().fold(col().gap(2.0), |c, (path, e)| {
            c.child(text(format!("{}: {e}", file_name(path))).font(theme::NUM).color(theme::DANGER).truncate())
        });
        panel = panel.child(col().gap(4.0).child(text(sheet::summary(report)).font(theme::NUM).color(theme::INK)).child(failures));
    }
    frame("batch-sheet", "Batch Process", BATCH_W, panel, batch_footer(s))
}

fn favorite_picker(s: &State) -> El {
    let names: Vec<String> = s.settings.favorites.iter().map(|f| f.name.clone()).collect();
    action_button("batch-favorite".into(), "Use Favorite ▾", "Use Favorite", move |_, tx| {
        let items = names.iter().enumerate().map(|(i, name)| PopupItem::new(i.to_string(), name.clone()));
        tx.popup_menu(PopupMenu::new().items(items), "batch-favorite", |s: &mut State, picked, _| {
            if let Some(i) = picked.and_then(|id| id.parse().ok()) {
                sheet::use_favorite(s, i);
            }
        });
    })
}

fn batch_footer(s: &State) -> El {
    let b = &s.sheets.batch;
    let footer = footer();
    if let Some(run) = &b.run {
        let line = run.at.map(sheet::progress_line).unwrap_or_default();
        let bar = el()
            .w(160.0)
            .h(4.0)
            .radius(2.0)
            .fill(theme::LANE)
            .child(el().w(160.0 * run.percent as f32 / 100.0).h(4.0).radius(2.0).fill(theme::WAVE));
        let cancel = if run.stopping() {
            disabled_button("batch-cancel", "Stopping…")
        } else {
            dialog_view::button("batch-cancel", "Cancel", |s, _| sheet::cancel(s))
        };
        return footer.child(text(line).font(theme::NUM).color(theme::INK)).child(bar).child(el().grow(1.0)).child(cancel);
    }
    let run = if b.can_run() {
        dialog_view::primary_button("batch-run", "Run", |s, _| sheet::run_batch_sheet(s))
    } else {
        disabled_button("batch-run", "Run")
    };
    footer.child(el().grow(1.0)).child(dialog_view::button("batch-close", "Close", |s, _| sheet::cancel(s))).child(run)
}

pub fn checkbox(key: &str, label: &str, on: bool, toggle: impl Fn(&mut State) + 'static) -> El {
    check_row(key, label, on, toggle, text(label.to_string()).font(theme::LABEL).color(theme::INK)).items_center()
}

fn check_row(key: &str, label: &str, on: bool, toggle: impl Fn(&mut State) + 'static, caption: El) -> El {
    let check = el().w(theme::CHECK).h(theme::CHECK).radius(theme::RADIUS_SM);
    let check = if on {
        check.fill(theme::INK).child(
            canvas(Shape::new().stroke_svg("M3 6.2 L5.2 8.4 L9 3.8", 1.5, LineCap::Round, theme::GROUND)).w(theme::CHECK).h(theme::CHECK),
        )
    } else {
        check.fill(theme::LANE).border(1.0, theme::INK_DIM)
    };
    row()
        .key(key.to_string())
        .role("checkbox")
        .label(label)
        .checked(on)
        .focusable(true)
        .gap(theme::SPACE_M)
        .child(check)
        .child(caption)
        .on_press(toggle)
}

fn favorites_sheet(s: &State) -> El {
    let d = &s.sheets.favorite;
    let rows =
        d.list
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let on = d.editing == Some(i);
                let r =
                    list_row(format!("favorite-{i}")).role("button").label(f.name.clone()).checked(on).focusable(true).child(
                        text(f.name.clone()).font(theme::NUM).color(if on { theme::INK } else { theme::INK_DIM }).truncate().grow(1.0),
                    );
                if on {
                    r.fill(theme::CONTROL_PRESS)
                } else {
                    r.hover_fill(theme::CONTROL_HOVER).on_press(move |s: &mut State| favorites::select(s, i))
                }
            })
            .collect::<Vec<_>>();
    let mut panel = col().child(row().w_full().items_center().child(title("Favorites")).child(el().grow(1.0)).child(action_button(
        "favorite-new".into(),
        "New",
        "New favorite",
        |s, _| favorites::open_new(s, Vec::new()),
    )));
    if !rows.is_empty() {
        panel = panel.child(list("favorites", rows, ""));
    }
    let name = text_input(&d.name, theme::NUM)
        .key("favorite-name")
        .label("Name")
        .single_line()
        .w_full()
        .on_edit(|s: &mut State| &mut s.sheets.favorite.name);
    let field = el().w(NAME_W).h(theme::FIELD_H).px(6.0).items_center().radius(theme::RADIUS_SM).fill(theme::LANE).child(name);
    panel = panel.child(labeled("Name", field)).child(steps_editor(s, "favorite", &d.steps, false, Vec::new()));
    if let Some(e) = &d.error {
        panel = panel.child(text(e.clone()).font(theme::NUM).color(theme::DANGER).wrap());
    }
    let mut footer = footer();
    if d.editing.is_some() {
        footer = footer.child(dialog_view::button("favorite-delete", "Delete", |s, _| favorites::delete(s)));
    }
    let save = if d.can_save() {
        dialog_view::primary_button("favorite-save", "Save", |s, _| favorites::save(s))
    } else {
        disabled_button("favorite-save", "Save")
    };
    footer = footer.child(el().grow(1.0)).child(dialog_view::button("favorite-cancel", "Cancel", |s, _| favorites::close(s))).child(save);
    frame("favorites-sheet", "Favorites", FAVORITES_W, panel, footer)
}

fn fact(label: &str, value: String) -> El {
    labeled(label, text(value).font(theme::NUM).color(theme::INK))
}

fn preferences(s: &State) -> El {
    let report = s.latency_report();
    let extra = &s.sheets.extra;
    let mut latency = group()
        .child(fact("Output", sheet::latency(report.output_ms)))
        .child(fact("Input", sheet::latency(report.input_ms)))
        .child(labeled(
            extra.label,
            row()
                .gap(theme::SPACE_M)
                .items_center()
                .child(dialog_view::field(SHEET, index(Field::Extra), extra, 72.0))
                .child(text(extra.unit).font(theme::NUM).color(theme::INK_DIM)),
        ))
        .child(fact("Total", format!("{:.1} ms", sheet::total_ms(&report, extra.current()))));
    if let Some(ms) = report.last_take_ms {
        latency = latency.child(fact("Last take", format!("{ms:.1} ms")));
    }
    let hosts = &s.sheets.hosts;
    let host = (hosts.len() > 1).then(|| {
        let names: Vec<&str> = hosts.iter().map(|h| h.name()).collect();
        let index = hosts.iter().position(|h| *h == s.sheets.host).unwrap_or(0);
        labeled("Device Class", segmented("audio-host", &names, index, |s, i| s.sheets.host = s.sheets.hosts[i]))
    });
    let footer = footer()
        .child(text(sheet::version()).font(theme::NUM).color(theme::INK_DIM))
        .child(el().grow(1.0))
        .child(dialog_view::button("preferences-cancel", "Cancel", |s, _| sheet::cancel(s)))
        .child(dialog_view::primary_button("preferences-ok", "OK", |s, _| sheet::confirm_preferences(s)));
    let body = col()
        .child(title("Preferences"))
        .children(host)
        .child(col().gap(theme::SPACE_M).child(section("Recording latency", Vec::new())).child(latency))
        .child(plugin_folders(s))
        .children(plugin_failures(s));
    frame("preferences-sheet", "Preferences", PREFERENCES_W, body, footer)
}

fn plugin_folders(s: &State) -> El {
    let rows = s
        .sheets
        .plugin_folders()
        .iter()
        .enumerate()
        .map(|(i, folder)| {
            list_row(format!("plugin-folder-{i}"))
                .child(text(folder.display().to_string()).font(theme::NUM).color(theme::INK).truncate().grow(1.0))
                .child(glyph_button(format!("plugin-folder-remove-{i}"), "×", "Remove", move |s, _| s.sheets.remove_plugin_folder(i)))
        })
        .collect();
    let scan = if s.plugins.scanning() {
        small_button("plugin-scan".into(), "Scanning")
            .disabled(true)
            .fill(theme::CONTROL)
            .child(text("Scanning…").font(theme::LABEL).color(theme::INK_DISABLED))
    } else {
        action_button("plugin-scan".into(), "Scan again", "Scan again", |s, _| plugins::scan(s, true))
    };
    let actions = [
        action_button("plugin-folder-add".into(), "Add folder…", "Add folder", |_, tx| sheet::add_plugin_folder(tx)),
        action_button("plugin-folder-defaults".into(), "Restore defaults", "Restore defaults", |s, _| s.sheets.default_plugin_folders()),
        scan,
    ];
    col().gap(theme::SPACE_M).child(section("Plugin folders", actions)).child(list("plugin-folders", rows, "No folders"))
}

fn plugin_failures(s: &State) -> Option<El> {
    let failures = s.plugins.failures();
    if failures.is_empty() {
        return None;
    }
    let rows = failures.into_iter().enumerate().fold(group(), |c, (i, (name, why))| {
        c.child(
            row()
                .key(format!("plugin-failed-{i}"))
                .w_full()
                .gap(theme::SPACE_L)
                .items_start()
                .child(text(name).font(theme::LABEL).color(theme::INK).truncate().w(PLUGIN_NAME_W))
                .child(text(why).font(theme::NUM).color(theme::INK_DIM).wrap().grow(1.0)),
        )
    });
    Some(col().key("plugin-failures").gap(theme::SPACE_S).child(section("Could not be used", Vec::new())).child(rows))
}
