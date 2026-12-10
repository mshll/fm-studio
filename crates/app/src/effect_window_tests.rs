use crate::app::State;
use crate::dialog::{Configure, Dialog, Kind, Values};
use crate::theme;
use fm_studio_engine::RackTarget;
use rune::{Env, Key, KeyEvent, Mods, Runtime};

const LIMITER_CEILING: usize = 0;

fn runtime(dialog: Dialog) -> Runtime<State> {
    let mut s = State::new();
    s.dialog = Some(dialog);
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
    rt.frame(0.0);
    rt
}

fn value(rt: &Runtime<State>, i: usize) -> f32 {
    rt.state.dialog.as_ref().map(|d| d.params[i].current()).expect("dialog")
}

fn key(rt: &mut Runtime<State>, key: Key, shift: bool) {
    rt.key(KeyEvent { key, mods: Mods { shift, ..Mods::default() } });
    rt.frame(0.0);
}

fn click(rt: &mut Runtime<State>, x: f32, y: f32) {
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

fn keys(rt: &Runtime<State>) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.key).collect()
}

#[test]
fn every_built_in_effect_opens_in_the_effect_frame() {
    for kind in [
        Kind::Amplify,
        Kind::Normalize,
        Kind::FadeIn,
        Kind::Compressor,
        Kind::Limiter,
        Kind::Dynamics,
        Kind::DynamicsProcessing,
        Kind::Multiband,
        Kind::NoiseReduction,
        Kind::Hum,
        Kind::Eq,
        Kind::Delay,
        Kind::DeEsser,
        Kind::DeReverb,
        Kind::Reverb,
        Kind::Mastering,
    ] {
        let rt = runtime(Dialog::new(kind));
        assert!(keys(&rt).contains(&"effect-presets".to_string()), "{kind:?}");
    }
}

#[test]
fn arrow_keys_nudge_by_the_step_and_shift_nudges_by_the_shown_resolution() {
    let mut rt = runtime(Dialog::new(Kind::Amplify));
    let start = value(&rt, LIMITER_CEILING);
    rt.update(|_, tx| tx.focus("slider-0", true));

    key(&mut rt, Key::Left, false);
    assert!((value(&rt, LIMITER_CEILING) - (start - 0.5)).abs() < 1e-4);
    key(&mut rt, Key::Right, true);
    assert!((value(&rt, LIMITER_CEILING) - (start - 0.4)).abs() < 1e-4);
}

#[test]
fn shift_arrows_on_the_value_nudge_it_too() {
    let mut rt = runtime(Dialog::new(Kind::Amplify));
    rt.update(|_, tx| tx.focus("value-0", true));

    key(&mut rt, Key::Up, true);
    key(&mut rt, Key::Up, false);

    assert!((value(&rt, 0) - 0.6).abs() < 1e-4);
}

#[test]
fn a_double_click_on_the_slider_puts_back_the_default() {
    let mut rt = runtime(Dialog::new(Kind::Limiter));
    let default = value(&rt, LIMITER_CEILING);
    let (x, y) = rt.find("slider-0").expect("slider");

    click(&mut rt, x - 100.0, y + 6.0);
    assert!((value(&rt, LIMITER_CEILING) - default).abs() > 1.0, "the first click moves the thumb");
    click(&mut rt, x - 100.0, y + 6.0);

    assert_eq!(value(&rt, LIMITER_CEILING), default);
}

#[test]
fn a_click_on_the_value_types_it_and_escape_puts_it_back() {
    let mut rt = runtime(Dialog::new(Kind::Amplify));
    let (x, y) = rt.find("value-0").expect("value");

    click(&mut rt, x, y);
    assert_eq!(rt.state.dialog.as_ref().and_then(|d| d.typing), Some(0));
    assert!(keys(&rt).contains(&"value-edit-0".to_string()));
    if let Some(d) = &mut rt.state.dialog {
        d.params[0].edit.replace_text("-12");
    }
    key(&mut rt, Key::Escape, false);

    assert_eq!(rt.state.dialog.as_ref().and_then(|d| d.typing), None);
    assert!(rt.state.dialog.is_some(), "escape leaves the value, not the dialog");
    assert_eq!(value(&rt, 0), 0.0);
}

#[test]
fn return_in_a_typed_value_keeps_it_and_does_not_apply() {
    let mut rt = runtime(Dialog::new(Kind::Amplify));
    let (x, y) = rt.find("value-0").expect("value");
    click(&mut rt, x, y);
    if let Some(d) = &mut rt.state.dialog {
        d.params[0].edit.replace_text("-12 dB");
    }

    key(&mut rt, Key::Enter, false);

    let d = rt.state.dialog.as_ref().expect("still open");
    assert_eq!(d.typing, None);
    assert_eq!(d.params[0].value, -12.0);
}

#[test]
fn return_after_typing_back_to_the_shown_text_keeps_the_finer_stored_value() {
    let mut dialog = Dialog::new(Kind::Compressor);
    dialog.params[3].set(1355.93);
    let mut rt = runtime(dialog);
    let (x, y) = rt.find("value-3").expect("value");
    click(&mut rt, x, y);

    key(&mut rt, Key::End, false);
    rt.key(KeyEvent::from(Key::Text("0".into())));
    key(&mut rt, Key::Backspace, false);
    assert_eq!(rt.state.dialog.as_ref().map(|d| d.params[3].edit.text.as_str()), Some("1355.9"));
    assert_eq!(value(&rt, 3), 1355.93, "the live value while typing");
    key(&mut rt, Key::Enter, false);

    let d = rt.state.dialog.as_ref().expect("still open");
    assert_eq!(d.typing, None);
    assert_eq!(d.params[3].value, 1355.93);
}

#[test]
fn dragging_the_value_scrubs_it_and_a_cancelled_drag_puts_it_back() {
    let mut rt = runtime(Dialog::new(Kind::Amplify));
    let (x, y) = rt.find("value-0").expect("value");

    rt.pointer_down(x, y);
    rt.pointer_move(x + 20.0, y);
    rt.pointer_move(x + 62.0, y);
    rt.frame(0.0);
    let scrubbed = value(&rt, 0);
    rt.cancel_pointer();
    rt.frame(0.0);

    assert!(scrubbed > 10.0, "{scrubbed}");
    assert_eq!(value(&rt, 0), 0.0);
    assert_eq!(rt.state.dialog.as_ref().and_then(|d| d.typing), None);
}

#[test]
fn only_rack_dialogs_show_power_and_the_slot() {
    let footer = |configure: Option<Configure>| {
        let mut d = Dialog::new(Kind::Amplify);
        d.configure = configure;
        keys(&runtime(d)).contains(&"effect-power".to_string())
    };
    assert!(footer(Some(Configure::Insert { target: RackTarget::Master, index: 0 })));
    assert!(!footer(Some(Configure::Step(0))));
    assert!(!footer(None));
}

#[test]
fn the_slider_shows_tick_labels_with_a_true_minus() {
    let rt = runtime(Dialog::configure(&Values::of(Kind::Limiter), Configure::Add));
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "\u{2212}20"), "{texts:?}");
}

#[test]
fn the_delay_window_flips_each_channel_invert_on_its_own() {
    let mut rt = runtime(Dialog::new(Kind::Delay));
    let (x, y) = rt.find("delay-invert-3").expect("right invert");

    click(&mut rt, x, y);

    let values = rt.state.dialog.as_ref().map(Dialog::values).expect("dialog");
    assert_eq!((values.values[1], values.values[4]), (0.0, 1.0));
}

#[test]
fn the_deesser_checkbox_flips_only_output_sibilance_only() {
    let mut rt = runtime(Dialog::new(Kind::DeEsser));
    let before = rt.state.dialog.as_ref().map(Dialog::values).expect("dialog");
    let (x, y) = rt.find("deesser-sibilance-only").expect("checkbox");

    click(&mut rt, x, y);

    let after = rt.state.dialog.as_ref().map(Dialog::values).expect("dialog");
    assert_eq!(after.values[..3], before.values[..3]);
    assert_eq!((before.values[3], after.values[3]), (0.0, 1.0));
}

#[test]
fn picking_broadband_sets_the_deesser_mode() {
    let mut rt = runtime(Dialog::new(Kind::DeEsser));
    let mode = |rt: &Runtime<State>| rt.state.dialog.as_ref().map(|d| d.values().choice);
    assert_eq!(mode(&rt), Some(1));
    let (x, y) = rt.find("choice-0").expect("broadband");

    click(&mut rt, x, y);

    assert_eq!(mode(&rt), Some(0));
}

#[test]
fn every_wide_effect_window_fits_a_small_app_window_with_its_buttons_in_view() {
    let kinds = [Kind::Eq, Kind::Dynamics, Kind::DynamicsProcessing, Kind::Multiband, Kind::Mastering, Kind::Reverb, Kind::Delay];
    for size in [(640.0, 360.0), (720.0, 560.0)] {
        for kind in kinds {
            let mut s = State::new();
            s.dialog = Some(Dialog::new(kind));
            let mut rt = rune::Runtime::new(s, crate::view::view, size, rune::Env::new(true, 1.0));
            for t in [0.0, 1.0, 2.0] {
                rt.frame(t);
            }
            let elements = rt.elements();
            let rect = |key: &str| elements.iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("{key}")).rect;
            let inside = |r: [f32; 4]| r[0] >= 0.0 && r[1] >= 0.0 && r[0] + r[2] <= size.0 && r[1] + r[3] <= size.1;
            for key in ["effect-dialog", "dialog-apply", "dialog-cancel"] {
                assert!(inside(rect(key)), "{} at {size:?}: {key} {:?}", kind.name(), rect(key));
            }
        }
    }
}

#[test]
fn a_long_noise_print_note_truncates_inside_the_window_width() {
    let mut d = Dialog::new(Kind::NoiseReduction);
    d.note = Some(format!("{} 0:01.000–0:02.000", "A very long recording name ".repeat(8)));
    let rt = runtime(d);
    let elements = rt.elements();
    let panel = elements.iter().find(|e| e.key.as_deref() == Some("effect-dialog")).expect("panel").rect;
    let note = elements.iter().find(|e| e.text.as_deref().is_some_and(|t| t.starts_with("Noise print:"))).expect("note").rect;

    assert!(note[0] + note[2] <= panel[0] + panel[2] - theme::SPACE_XL + 0.5, "{note:?} in {panel:?}");
}

#[test]
fn a_delay_slider_reports_its_value_in_the_shown_units() {
    let mut dialog = Dialog::new(Kind::Delay);
    dialog.choose(2);
    let rt = runtime(dialog);

    let tree = rt.accessibility_tree();
    let slider = tree.nodes.iter().map(|(_, n)| n).find(|n| n.role() == rune::accesskit::Role::Slider).expect("slider");

    assert_eq!((slider.numeric_value(), slider.max_numeric_value()), (Some(5760.0), Some(24_000.0)));
}

#[test]
fn a_noise_reduction_slot_on_an_earlier_print_offers_the_current_one() {
    let mut s = State::new();
    s.audio = crate::app::AudioMode::Simulated;
    crate::multi::new_session(&mut s);
    s.multi.add_track();
    let rate = s.multi.session().map(|x| x.rate).expect("session");
    let print = || {
        let noise = fm_studio_engine::Session::single(
            std::sync::Arc::new(fm_studio_engine::Peaks::build(std::sync::Arc::new(fm_studio_engine::AudioData::from_vecs(
                rate,
                vec![vec![0.5; rate as usize]],
            )))),
            "Noise",
        );
        fm_studio_engine::NoisePrint::capture(&noise, fm_studio_engine::Span::between(0, u64::from(rate))).map(std::sync::Arc::new)
    };
    s.multi.insert_effect(RackTarget::Track(0), 0, Values::of(Kind::NoiseReduction), print());
    s.noise_print = print();
    s.noise_from = Some("Room tone".into());
    let id = s.multi.session().map(|x| x.tracks[0].rack.slots[0].id).expect("slot");
    crate::multi::edit_effect(&mut s, RackTarget::Track(0), id);
    let mut rt = Runtime::new(s, crate::view::view, (1280.0, 760.0), Env::new(true, 1.0));
    rt.frame(0.0);

    let (x, y) = rt.find("take-print").expect("Use Current Print");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0);

    assert!(rt.find("take-print").is_none());
    assert_eq!(rt.state.dialog.as_ref().and_then(|d| d.note.as_deref()), Some("Room tone"));
}
