use crate::app::{Mode, State, file_name};
use crate::dialog::{GROUPS, Kind};
use crate::dialog_view::{self, Access};
use crate::editor::timecode;
use crate::sheet::{self, Field, FORMATS, Open, Output};
use crate::theme;
use rune::{El, PopupItem, PopupMenu, ScrollSpec, TextEdit, Tx, col, el, row, text};

const EXPORT_W: f32 = 560.0;
const BATCH_W: f32 = 600.0;
const PREFERENCES_W: f32 = 400.0;
const LABEL_W: f32 = 128.0;
const LIST_MAX_H: f32 = 120.0;
const ROW_H: f32 = 26.0;
const SMALL_BUTTON_H: f32 = 22.0;
const LOCKED_OPACITY: f32 = 0.5;

pub fn view(s: &State) -> Option<El> {
    let panel = match s.sheets.open? {
        Open::Export => export(s),
        Open::Batch => batch(s),
        Open::Preferences => preferences(s),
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
            .child(
                panel
                    .role("dialog")
                    .shrink()
                    .min_h(0.0)
                    .scroll(ScrollSpec::default())
                    .padding(20.0)
                    .gap(14.0)
                    .radius(theme::PANEL_RADIUS)
                    .fill(theme::PANEL)
                    .border(1.0, theme::HAIRLINE)
                    .modal(false, sheet::cancel),
            ),
    )
}

fn title(label: &str) -> El {
    text(label.to_string()).font(theme::TITLE).color(theme::INK)
}

fn labeled(label: &str, child: El) -> El {
    row().min_h(ROW_H).items_center().child(text(label.to_string()).font(theme::LABEL).color(theme::INK_DIM).w(LABEL_W)).child(child)
}

fn segmented(key: &str, options: &[&str], index: usize, on: fn(&mut State, usize)) -> El {
    options.iter().enumerate().fold(
        row().key(key.to_string()).role("radiogroup").h(28.0).padding(2.0).gap(2.0).items_center().radius(theme::RADIUS).fill(theme::CONTROL),
        |r, (i, label)| {
            let selected = i == index;
            let b = el()
                .key(format!("{key}-{i}"))
                .role("radio")
                .label(*label)
                .checked(selected)
                .h(24.0)
                .px(8.0)
                .items_center()
                .radius(theme::RADIUS - 2.0)
                .focusable(true)
                .child(text(label.to_string()).font(theme::LABEL).color(if selected { theme::INK } else { theme::INK_DIM }));
            let b = if selected { b.fill(theme::CONTROL_PRESS) } else { b.hover_fill(theme::CONTROL_HOVER) };
            r.child(b.on_press(move |s: &mut State| on(s, i)))
        },
    )
}

fn small_button(key: String, label: &str, a11y: &str, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    el().key(key)
        .role("button")
        .label(a11y)
        .h(SMALL_BUTTON_H)
        .px(8.0)
        .items_center()
        .radius(theme::RADIUS)
        .focusable(true)
        .hover_fill(theme::CONTROL_HOVER)
        .press_fill(theme::CONTROL_PRESS)
        .on_press_tx(on)
        .child(text(label.to_string()).font(theme::LABEL).color(theme::INK))
}

fn disabled_button(key: &str, label: &str) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .disabled(true)
        .h(28.0)
        .px(12.0)
        .items_center()
        .radius(theme::RADIUS)
        .fill(theme::CONTROL)
        .child(text(label.to_string()).font(theme::LABEL).color(theme::INK_DIM))
}

fn sheet_param(s: &mut State, i: usize) -> Option<&mut crate::dialog::Param> {
    Some(s.sheets.field(FIELDS[i]))
}

fn sheet_edit(s: &mut State, i: usize) -> &mut TextEdit {
    &mut s.sheets.field(FIELDS[i]).edit
}

const FIELDS: [Field; 3] = [Field::Vorbis, Field::Ceiling, Field::Extra];

fn access(f: Field) -> Access {
    let i = FIELDS.iter().position(|x| *x == f).unwrap_or(0);
    Access { key: "sheet-", i, param: sheet_param, edit: sheet_edit, changed: |_| {} }
}

fn output(o: &Output) -> El {
    let mut c = col()
        .gap(10.0)
        .child(labeled("Format", segmented("format", &FORMATS, o.format, |s, i| s.sheets.output_mut().format = i)));
    c = match o.option() {
        Some((label, options, index)) => {
            c.child(labeled(label, segmented("format-option", &options, index, |s, i| s.sheets.output_mut().set_option(i))))
        }
        None => c.child(dialog_view::param_row(access(Field::Vorbis), &o.vorbis, LABEL_W)),
    };
    c = c.child(labeled(
        "Loudness",
        segmented("loudness", &sheet::loudness_options(), o.loudness, |s, i| s.sheets.output_mut().loudness = i),
    ));
    if o.loudness > 0 {
        c = c.child(dialog_view::param_row(access(Field::Ceiling), &o.ceiling, LABEL_W));
    }
    c
}

fn export(s: &State) -> El {
    let mut panel = col().key("export-sheet").label("Export").w(EXPORT_W).child(title("Export"));
    if s.mode == Mode::Multitrack
        && let (Some(sel), Some(session)) = (s.multi.selection.filter(|x| !x.is_empty()), s.multi.session())
    {
        panel = panel.child(text(format!("Selection, {}", timecode(sel.len(), session.rate))).font(theme::NUM).color(theme::INK_DIM));
    }
    let footer = row()
        .gap(8.0)
        .items_center()
        .child(el().grow(1.0))
        .child(dialog_view::button("export-cancel", "Cancel", |s, _| sheet::cancel(s)))
        .child(dialog_view::button("export-confirm", "Export…", sheet::choose_export).default_button());
    panel.child(output(&s.sheets.export)).child(footer)
}

fn section(label: &str, actions: impl IntoIterator<Item = El>) -> El {
    actions.into_iter().fold(
        row().w_full().gap(4.0).items_center().child(text(label.to_string()).font(theme::LABEL).color(theme::INK)).child(el().grow(1.0)),
        El::child,
    )
}

fn list(key: &str, rows: Vec<El>, empty: &str) -> El {
    let shell = col().key(key.to_string()).w_full().radius(4.0).fill(theme::LANE).border(1.0, theme::HAIRLINE);
    if rows.is_empty() {
        return shell.h(ROW_H + 8.0).px(10.0).justify_center().child(text(empty.to_string()).font(theme::NUM).color(theme::INK_DIM));
    }
    rows.into_iter().fold(shell.max_h(LIST_MAX_H).py(4.0).scroll(ScrollSpec::default()), El::child)
}

fn list_row(key: String) -> El {
    row().key(key).w_full().h(ROW_H).px(10.0).gap(4.0).items_center()
}

fn locked(e: El, running: bool) -> El {
    if running { e.inert().opacity(LOCKED_OPACITY) } else { e }
}

pub fn effect_menu(has_print: bool) -> PopupMenu {
    GROUPS.iter().fold(PopupMenu::new(), |menu, (title, kinds)| {
        let items = kinds
            .iter()
            .filter(|k| sheet::is_batch_step(**k))
            .map(|k| PopupItem::new(k.id(), k.name()).enabled(*k != Kind::NoiseReduction || has_print));
        menu.submenu(*title, PopupMenu::new().items(items))
    })
}

fn batch(s: &State) -> El {
    let b = &s.sheets.batch;
    let running = b.run.is_some();
    let files = b
        .inputs
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let r = list_row(format!("batch-file-{i}"))
                .child(text(file_name(p)).font(theme::NUM).color(theme::INK).truncate().grow(1.0));
            if running {
                return r;
            }
            r.child(small_button(format!("batch-file-remove-{i}"), "×", "Remove", move |s, _| {
                if i < s.sheets.batch.inputs.len() {
                    s.sheets.batch.inputs.remove(i);
                }
            }))
        })
        .collect();
    let count = b.steps.len();
    let steps = b
        .steps
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let mut r = list_row(format!("batch-step-{i}"))
                .child(text(format!("{}", i + 1)).font(theme::NUM).color(theme::INK_DIM).w(18.0))
                .child(text(v.kind.name()).font(theme::NUM).color(theme::INK).truncate().grow(1.0));
            if running {
                return r;
            }
            if v.kind.has_settings() {
                r = r.child(small_button(format!("batch-step-edit-{i}"), "Edit", "Edit", move |s, _| sheet::edit_step(s, i)));
            }
            if i > 0 {
                r = r.child(small_button(format!("batch-step-up-{i}"), "↑", "Move up", move |s, _| s.sheets.batch.move_step(i, true)));
            }
            if i + 1 < count {
                r = r.child(small_button(format!("batch-step-down-{i}"), "↓", "Move down", move |s, _| s.sheets.batch.move_step(i, false)));
            }
            r.child(small_button(format!("batch-step-remove-{i}"), "×", "Remove", move |s, _| {
                if i < s.sheets.batch.steps.len() {
                    s.sheets.batch.steps.remove(i);
                }
            }))
        })
        .collect();
    let has_print = s.noise_print.is_some();
    let add_effect = small_button("batch-add-effect".into(), "Add effect ▾", "Add effect", move |_, tx| {
        tx.popup_menu(effect_menu(has_print), "batch-add-effect", |s: &mut State, picked, _| {
            if let Some(kind) = picked.and_then(Kind::from_id) {
                sheet::add_step(s, kind);
            }
        });
    });
    let add_effect = locked(add_effect, running);
    let folder = b.folder.as_ref().map_or(el().grow(1.0), |f| {
        text(f.display().to_string()).font(theme::NUM).color(theme::INK).truncate().grow(1.0)
    });
    let folder = row()
        .grow(1.0)
        .gap(8.0)
        .items_center()
        .child(folder)
        .child(locked(
            small_button("batch-folder".into(), "Choose…", "Choose output folder", |_, tx| sheet::choose_folder(tx)),
            running,
        ));
    let mut panel = col()
        .key("batch-sheet")
        .label("Batch Process")
        .w(BATCH_W)
        .child(title("Batch Process"))
        .child(
            col()
                .gap(6.0)
                .child(section(
                    "Files",
                    [
                        small_button("batch-add-files".into(), "Add files…", "Add files", |_, tx| sheet::add_files(tx)),
                        small_button("batch-add-folder".into(), "Add folder…", "Add folder", |_, tx| sheet::add_folder(tx)),
                    ]
                    .map(|b| locked(b, running)),
                ))
                .child(list("batch-files", files, "No files yet")),
        )
        .child(col().gap(6.0).child(section("Effects", [add_effect])).child(list("batch-steps", steps, "No effects")))
        .child(locked(output(&b.output), running))
        .child(labeled("Folder", folder))
        .child(locked(
            checkbox("batch-overwrite", "Overwrite existing files, originals included", b.overwrite, |s| {
                s.sheets.batch.overwrite = !s.sheets.batch.overwrite;
            }),
            running,
        ));
    if let Some(e) = &b.error {
        panel = panel.child(text(e.clone()).font(theme::NUM).color(theme::DANGER).wrap());
    }
    if let Some(report) = b.report.as_ref().filter(|_| !running) {
        let failures = report.failed.iter().fold(col().gap(2.0), |c, (path, e)| {
            c.child(text(format!("{}: {e}", file_name(path))).font(theme::NUM).color(theme::DANGER).truncate())
        });
        panel = panel.child(col().gap(4.0).child(text(sheet::summary(report)).font(theme::NUM).color(theme::INK)).child(failures));
    }
    panel.child(batch_footer(s))
}

fn batch_footer(s: &State) -> El {
    let b = &s.sheets.batch;
    let footer = row().gap(8.0).items_center();
    if let Some(run) = &b.run {
        let line = run.at.map(sheet::progress_line).unwrap_or_default();
        let bar = el()
            .w(160.0)
            .h(4.0)
            .radius(2.0)
            .fill(theme::CONTROL)
            .child(el().w(160.0 * run.percent as f32 / 100.0).h(4.0).radius(2.0).fill(theme::WAVE));
        return footer
            .child(text(line).font(theme::NUM).color(theme::INK))
            .child(bar)
            .child(el().grow(1.0))
            .child(dialog_view::button("batch-cancel", "Cancel", |s, _| sheet::cancel(s)));
    }
    let run = if b.can_run() {
        dialog_view::button("batch-run", "Run", |s, _| sheet::run_batch_sheet(s)).default_button()
    } else {
        disabled_button("batch-run", "Run")
    };
    footer.child(el().grow(1.0)).child(dialog_view::button("batch-close", "Close", |s, _| sheet::cancel(s))).child(run)
}

fn checkbox(key: &str, label: &str, on: bool, toggle: fn(&mut State)) -> El {
    let check = el().w(12.0).h(12.0).radius(3.0).border(1.0, theme::INK_DIM).fill(if on { theme::WAVE } else { theme::LANE });
    row()
        .key(key.to_string())
        .role("checkbox")
        .label(label)
        .checked(on)
        .focusable(true)
        .gap(8.0)
        .items_center()
        .child(check)
        .child(text(label.to_string()).font(theme::LABEL).color(theme::INK))
        .on_press(toggle)
}

fn fact(label: &str, value: String) -> El {
    labeled(label, text(value).font(theme::NUM).color(theme::INK))
}

fn preferences(s: &State) -> El {
    let report = s.latency_report();
    let extra = &s.sheets.extra;
    let mut latency = col()
        .gap(6.0)
        .child(text("Recording latency").font(theme::LABEL).color(theme::INK))
        .child(fact("Output", sheet::latency(report.output_ms)))
        .child(fact("Input", sheet::latency(report.input_ms)))
        .child(labeled(
            extra.label,
            row().gap(8.0).items_center().child(dialog_view::field(access(Field::Extra), extra, 72.0)).child(text(extra.unit).font(theme::NUM).color(theme::INK_DIM)),
        ))
        .child(fact("Total", format!("{:.1} ms", sheet::total_ms(&report, extra.current()))));
    if let Some(ms) = report.last_take_ms {
        latency = latency.child(fact("Last take", format!("{ms:.1} ms")));
    }
    let footer = row()
        .gap(8.0)
        .items_center()
        .child(text(sheet::version()).font(theme::NUM).color(theme::INK_DIM))
        .child(el().grow(1.0))
        .child(dialog_view::button("preferences-cancel", "Cancel", |s, _| sheet::cancel(s)))
        .child(dialog_view::button("preferences-ok", "OK", |s, _| sheet::confirm_preferences(s)).default_button());
    col().key("preferences-sheet").label("Preferences").w(PREFERENCES_W).child(title("Preferences")).child(latency).child(footer)
}
