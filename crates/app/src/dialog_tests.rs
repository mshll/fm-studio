use super::*;

#[test]
fn every_menu_id_maps_back_to_its_effect() {
    for (_, kinds) in GROUPS {
        for k in kinds {
            assert_eq!(Kind::from_id(k.id()), Some(*k));
        }
    }
    assert_eq!(Kind::from_id("in:Simulated input"), None);
}

#[test]
fn effects_with_settings_open_a_dialog_and_the_rest_run_at_once() {
    assert!(Kind::Eq.has_settings());
    assert!(Kind::FadeIn.has_settings());
    assert!(!Kind::Reverse.has_settings());
    assert!(!Kind::CapturePrint.has_settings());
    assert!(instant_work(Kind::Reverse).is_some());
    assert!(instant_work(Kind::Amplify).is_none());
}

#[test]
fn a_typed_value_drops_its_unit_and_accepts_a_comma() {
    assert_eq!(parse_value("-3.5 dB", -48.0, 48.0), Some(-3.5));
    assert_eq!(parse_value(" 2,5", 0.0, 10.0), Some(2.5));
    assert_eq!(parse_value("−6", -48.0, 48.0), Some(-6.0));
}

#[test]
fn a_typed_value_is_clamped_to_the_range() {
    assert_eq!(parse_value("90", -48.0, 48.0), Some(48.0));
    assert_eq!(parse_value("-200", -60.0, 0.0), Some(-60.0));
}

#[test]
fn text_without_a_number_is_refused() {
    assert_eq!(parse_value("loud", 0.0, 1.0), None);
    assert_eq!(parse_value("", 0.0, 1.0), None);
}

#[test]
fn a_param_keeps_its_last_value_when_the_text_is_not_a_number() {
    let mut d = Dialog::new(Kind::Amplify);
    d.params[0].edit.replace_text("abc");
    d.params[0].commit_text();
    assert_eq!(d.params[0].value, 0.0);
    assert_eq!(d.params[0].edit.text, "0.0");
}

#[test]
fn normalize_shows_only_the_field_of_the_chosen_target() {
    let mut d = Dialog::new(Kind::Normalize);
    assert_eq!(d.shown(), vec![0]);
    assert_eq!(d.values().target(), Some(NormalizeTarget::Peak(-1.0)));
    if let Some(c) = &mut d.choice {
        c.index = 1;
    }
    assert_eq!(d.shown(), vec![1]);
    assert_eq!(d.values().target(), Some(NormalizeTarget::Loudness(-23.0)));
}

#[test]
fn the_eq_dialog_reads_each_band_from_its_three_fields() {
    let mut d = Dialog::new(Kind::Eq);
    d.params[4].set(-6.0);
    d.bands_on[2] = false;
    let eq = d.values().eq();
    assert_eq!(eq.bands[1].gain_db, -6.0);
    assert_eq!(eq.bands[1].freq, 250.0);
    assert!(!eq.bands[2].enabled);
}

#[test]
fn noise_reduction_needs_a_print() {
    assert!(Values::of(Kind::NoiseReduction).effect(None).is_none());
}

#[test]
fn a_slider_position_snaps_to_the_step() {
    let mut d = Dialog::new(Kind::Amplify);
    d.params[0].set_frac(0.75);
    assert_eq!(d.params[0].value, 24.0);
    d.params[0].set_frac(0.5104);
    assert!((d.params[0].value - 1.0).abs() < 1e-4);
}

#[test]
fn stepping_moves_by_whole_steps_and_stops_at_the_ends() {
    let mut d = Dialog::new(Kind::Hum);
    d.params[0].step_by(2);
    assert_eq!(d.params[0].value, 7.0);
    d.params[0].step_by(50);
    assert_eq!(d.params[0].value, 10.0);
}

#[test]
fn normalizing_silence_asks_for_a_louder_range() {
    let silence = fm_studio_engine::AudioData::from_vecs(48_000, vec![vec![0.0; 48_000]]);
    let session = Session::single(Arc::new(fm_studio_engine::Peaks::build(Arc::new(silence))), "Silence");
    let work = Dialog::new(Kind::Normalize).apply_work(None).expect("normalize has work");
    let span = Span::between(0, 48_000);
    let job = fx::Job { generation: 1, doc: 1, base: Arc::new(session), span, name: "Normalize".into(), work };
    assert_eq!(job.run().result.err(), Some("Normalize failed: select a longer or louder range".to_string()));
}

fn tone() -> Session {
    let wave: Vec<f32> = (0..48_000).map(|i| 0.25 * (i as f32 * 0.05).sin()).collect();
    Session::single(Arc::new(fm_studio_engine::Peaks::build(Arc::new(fm_studio_engine::AudioData::from_vecs(48_000, vec![wave])))), "Tone")
}

fn edited(values: &Values, session: &Session) -> Session {
    let span = Span::between(0, session.frames());
    match work(values, None).expect("work")(session, span).expect("runs") {
        Outcome::Edit(next, _) => next,
        _ => panic!("an edit"),
    }
}

#[test]
fn a_configured_dialog_shows_the_values_it_was_given() {
    let mut d = Dialog::new(Kind::Hum);
    d.params[0].set(3.0);
    if let Some(c) = &mut d.choice {
        c.index = 1;
    }
    let values = d.values();
    let again = Dialog::configure(&values, Configure::Step(2));
    assert_eq!(again.values(), values);
    assert_eq!(again.configure, Some(Configure::Step(2)));
}

#[test]
fn values_build_a_fresh_edit_for_every_effect_a_batch_can_run() {
    let session = tone();
    let kinds = GROUPS.iter().flat_map(|(_, kinds)| kinds.iter().copied());
    for kind in kinds.filter(|k| !matches!(k, Kind::CapturePrint | Kind::Silence | Kind::NoiseReduction)) {
        let values = Values::of(kind);
        assert_eq!(edited(&values, &session).frames(), session.frames(), "{kind:?}");
        assert_eq!(edited(&values, &session).frames(), session.frames(), "{kind:?} again");
    }
}

#[test]
fn amplify_values_change_the_level_by_their_gain() {
    let session = tone();
    let mut d = Dialog::new(Kind::Amplify);
    d.params[0].edit.replace_text("-6");
    let next = edited(&d.values(), &session);
    let peak = |s: &Session| fm_studio_engine::peak_db(s, Span::between(0, s.frames()));
    assert!((peak(&next) - peak(&session) + 6.0).abs() < 0.05);
}

#[test]
fn capture_and_silence_have_no_batch_work() {
    assert!(work(&Values::of(Kind::CapturePrint), None).is_none());
    assert!(work(&Values::of(Kind::Silence), None).is_none());
    assert!(work(&Values::of(Kind::NoiseReduction), None).is_none());
}

fn dialog_keys(configure: Option<Configure>) -> Vec<String> {
    let mut s = crate::app::State::new();
    let mut dialog = Dialog::new(Kind::Amplify);
    dialog.configure = configure;
    s.dialog = Some(dialog);
    let mut rt = rune::Runtime::new(s, crate::view::view, (1280.0, 760.0), rune::Env::new(true, 1.0));
    rt.frame(0.0);
    rt.elements().into_iter().filter_map(|e| e.key).filter(|k| k.starts_with("dialog-")).collect()
}

#[test]
fn a_rack_slot_dialog_has_no_preview() {
    let slot = Configure::Slot { target: RackTarget::Master, id: 1 };
    let insert = Configure::Insert { target: RackTarget::Track(0), index: 0 };
    assert_eq!(dialog_keys(Some(slot)), vec!["dialog-cancel", "dialog-ok"]);
    assert_eq!(dialog_keys(Some(insert)), vec!["dialog-cancel", "dialog-ok"]);
    assert_eq!(dialog_keys(None), vec!["dialog-preview", "dialog-cancel", "dialog-apply"]);
}

#[test]
fn ok_and_cancel_on_a_rack_slot_dialog_close_it() {
    let mut s = crate::app::State::new();
    let slot = Configure::Slot { target: RackTarget::Master, id: 1 };
    s.dialog = Some(Dialog::configure(&Values::of(Kind::Amplify), slot));
    crate::sheet::confirm_configure(&mut s);
    assert!(s.dialog.is_none() && s.sheets.batch.steps.is_empty());
    s.dialog = Some(Dialog::configure(&Values::of(Kind::Amplify), slot));
    s.close_dialog();
    assert!(s.dialog.is_none());
}
