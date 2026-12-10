use super::*;
use fm_studio_engine::Band;

#[test]
fn every_menu_id_maps_back_to_its_effect() {
    for k in TOP.iter().chain(GROUPS.iter().flat_map(|(_, kinds)| kinds.iter())) {
        assert_eq!(Kind::from_id(k.id()), Some(*k));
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
    assert_eq!(d.params[0].edit.text, "0");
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
    assert_eq!(eq.bands[1].freq, 40.0);
    assert!(!eq.bands[2].enabled);
}

#[test]
fn noise_reduction_needs_a_print() {
    assert!(Values::of(Kind::NoiseReduction).effect(None).is_none());
}

#[test]
fn a_slider_position_snaps_to_the_step() {
    let mut d = Dialog::new(Kind::Amplify);
    d.params[0].slide(0.75, false);
    assert_eq!(d.params[0].value, 12.0);
    d.params[0].slide(0.6736, false);
    assert!((d.params[0].value - 1.0).abs() < 1e-4);
}

#[test]
fn stepping_moves_by_whole_steps_and_stops_at_the_ends() {
    let mut d = Dialog::new(Kind::Hum);
    d.params[0].set(5.0);
    d.params[0].step_by(2);
    assert_eq!(d.params[0].value, 7.0);
    d.params[0].step_by(50);
    assert_eq!(d.params[0].value, 8.0);
}

#[test]
fn normalizing_silence_asks_for_a_louder_range() {
    let silence = fm_studio_engine::AudioData::from_vecs(48_000, vec![vec![0.0; 48_000]]);
    let session = Session::single(Arc::new(fm_studio_engine::Peaks::build(Arc::new(silence))), "Silence");
    let work = Dialog::new(Kind::Normalize).apply_work(None, Band::FULL).expect("normalize has work");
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
    match work(values, None, Band::FULL).expect("work")(session, span).expect("runs") {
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
    let kinds = TOP.into_iter().chain(GROUPS.iter().flat_map(|(_, kinds)| kinds.iter().copied()));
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
    assert!(work(&Values::of(Kind::CapturePrint), None, Band::FULL).is_none());
    assert!(work(&Values::of(Kind::Silence), None, Band::FULL).is_none());
    assert!(work(&Values::of(Kind::NoiseReduction), None, Band::FULL).is_none());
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

#[test]
fn shift_nudges_add_up_to_one_step() {
    let mut d = Dialog::new(Kind::Amplify);
    let start = d.params[0].value;
    for _ in 0..5 {
        d.params[0].nudge(-1, true);
    }
    let fine = d.params[0].value;
    d.params[0].set(start);
    d.params[0].nudge(-1, false);
    assert_eq!(fine, d.params[0].value);
    assert_eq!(d.params[0].edit.text, shown_value(start - 0.5, 1, true));
}

#[test]
fn a_whole_number_value_nudges_by_one_with_or_without_shift() {
    let mut d = Dialog::new(Kind::Hum);
    d.params[0].set(5.0);
    d.params[0].nudge(1, true);
    d.params[0].nudge(1, false);
    assert_eq!(d.params[0].value, 7.0);
}

#[test]
fn a_nudge_stops_at_the_ends() {
    let mut d = Dialog::new(Kind::Limiter);
    d.params[0].nudge(1000, false);
    assert_eq!(d.params[0].value, 0.0);
    d.params[0].nudge(-1000, true);
    assert_eq!(d.params[0].value, -100.0);
}

#[test]
fn a_nudge_starts_from_the_typed_text() {
    let mut d = Dialog::new(Kind::Amplify);
    d.params[0].edit.replace_text("3.2");
    d.params[0].nudge(1, true);
    assert!((d.params[0].value - 3.3).abs() < 1e-4);
}

#[test]
fn reset_puts_back_the_default_of_one_control() {
    let mut d = Dialog::new(Kind::Compressor);
    let defaults = d.values();
    d.params[0].set(-40.0);
    d.params[1].set(8.0);
    d.reset(0);
    assert_eq!(d.params[0].value, defaults.values[0]);
    assert_eq!(d.params[1].value, 8.0);
}

#[test]
fn reset_in_a_configured_dialog_uses_the_effect_default_not_the_given_value() {
    let mut values = Values::of(Kind::Limiter);
    values.values[0] = -12.0;
    let mut d = Dialog::configure(&values, Configure::Step(0));
    d.reset(0);
    assert_eq!(d.params[0].value, Values::of(Kind::Limiter).values[0]);
}

#[test]
fn scrubbing_one_track_width_covers_the_range_and_shift_a_tenth() {
    let mut d = Dialog::new(Kind::Amplify);
    d.params[0].scrub(0.0, 100.0, 200.0, false);
    assert_eq!(d.params[0].value, 48.0);
    d.params[0].scrub(0.0, 100.0, 200.0, true);
    assert!((d.params[0].value - 7.2).abs() < 1e-4);
    d.params[0].scrub(0.0, -1000.0, 200.0, false);
    assert_eq!(d.params[0].value, -96.0);
}

#[test]
fn shift_on_the_slider_snaps_to_the_shown_resolution() {
    let mut d = Dialog::new(Kind::Amplify);
    d.params[0].slide(0.66806, false);
    assert_eq!(d.params[0].value, 0.0);
    d.params[0].slide(0.66806, true);
    assert!((d.params[0].value - 0.2).abs() < 1e-4);
}

#[test]
fn a_shown_value_uses_the_true_minus_and_never_shows_minus_zero() {
    assert_eq!(format_number(-0.1, 1), "\u{2212}0.1");
    assert_eq!(format_number(-0.0, 1), "0.0");
    assert_eq!(format_number(-0.01, 1), "0.0");
    assert_eq!(format_number(12.0, 0), "12");
}

#[test]
fn a_typed_value_with_a_true_minus_and_unit_parses_back() {
    let mut d = Dialog::new(Kind::Limiter);
    let shown = d.params[0].display() + " dB";
    d.params[0].edit.replace_text(shown);
    d.params[0].commit_text();
    assert_eq!(d.params[0].value, Values::of(Kind::Limiter).values[0]);
}

#[test]
fn ticks_land_on_round_numbers_inside_the_range() {
    let t = ticks(-30.0, 0.0, 5, 0.5);
    assert_eq!(t.major, vec![-30.0, -20.0, -10.0, 0.0]);
    assert_eq!(t.minor.len(), 12);
    assert_eq!(t.decimals, 0);
    let t = ticks(1.0, 1000.0, 5, 5.0);
    assert_eq!(t.major, vec![200.0, 400.0, 600.0, 800.0, 1000.0]);
    let t = ticks(1.0, 5000.0, 5, 10.0);
    assert_eq!(t.major, vec![1000.0, 2000.0, 3000.0, 4000.0, 5000.0]);
    assert!(t.minor.iter().all(|v| *v >= 1.0), "{:?}", t.minor);
    let t = ticks(1.0, 10.0, 5, 1.0);
    assert_eq!(t.major, vec![2.0, 4.0, 6.0, 8.0, 10.0]);
    assert!(t.minor.iter().all(|v| v.fract() == 0.0), "minor ticks never fall between whole steps: {:?}", t.minor);
}

#[test]
fn an_empty_range_has_no_ticks() {
    let t = ticks(5.0, 5.0, 5, 1.0);
    assert!(t.major.is_empty() && t.minor.is_empty());
}

#[test]
fn the_preset_name_follows_the_values() {
    let mut d = Dialog::new(Kind::Hum);
    assert_eq!(d.preset_name(), DEFAULT_PRESET);
    if let Some(c) = &mut d.choice {
        c.index = 1 - c.index;
    }
    assert_eq!(d.preset_name(), "(Custom)");
}

#[test]
fn a_hard_limiter_dialog_switches_between_peak_and_true_peak() {
    let mut values = Values::of(Kind::Limiter);
    values.choice = 1;

    let d = Dialog::configure(&values, Configure::Add);

    assert_eq!(d.choice.as_ref().map(|c| (c.options, c.index)), Some((&["Peak", "True Peak"][..], 1)));
    assert_eq!(d.values().choice, 1);
}

#[test]
fn a_log_param_puts_the_geometric_middle_of_its_range_in_the_middle() {
    let attack = Param::new("Attack", "ms", (0.1, 500.0, 1.0), 1, 10.0).log();
    assert!((attack.at_frac(0.5) - 50f32.sqrt()).abs() < 1e-3);
    for v in [0.1, 3.0, 120.0, 500.0] {
        assert!((attack.at_frac(attack.frac_of(v)) - v).abs() / v < 1e-4, "{v}");
    }
    let linear = Param::new("Gain", "dB", (-48.0, 48.0, 0.5), 1, 0.0);
    assert_eq!(linear.at_frac(0.5), 0.0);
}

#[test]
fn a_log_param_steps_by_a_ratio_and_always_moves_at_least_its_shown_resolution() {
    let mut release = Param::new("Release", "ms", (1.0, 5000.0, 10.0), 0, 1.0).log();
    release.nudge(1, false);
    assert_eq!(release.value, 2.0);
    release.set(1_000.0);
    release.nudge(1, false);
    assert!((release.value - 1_089.0).abs() < 1.5, "{}", release.value);
}

#[test]
fn a_log_param_scrubs_a_whole_range_across_the_track() {
    let mut attack = Param::new("Attack", "ms", (0.1, 500.0, 1.0), 1, 0.1).log();
    attack.scrub(0.1, 124.0, 248.0, false);
    assert!((attack.value - 7.1).abs() < 1e-4, "{}", attack.value);
}

#[test]
fn a_param_built_log_over_zero_stays_linear() {
    assert!(!Param::new("Look-ahead", "ms", (0.0, 20.0, 0.5), 1, 0.0).log().log);
}

#[test]
fn compressor_attack_and_release_are_linear_from_zero_as_in_audition() {
    let d = Dialog::new(Kind::Compressor);
    assert!(!d.params[2].log && !d.params[3].log);
    assert_eq!((d.params[2].min, d.params[3].min), (0.0, 0.0));
}

#[test]
fn a_field_holds_a_preset_value_finer_than_it_shows() {
    let mut d = Dialog::new(Kind::Compressor);
    d.params[3].set(1355.93);
    assert_eq!(d.params[3].display(), "1355.9");
    assert_eq!(d.values().values[3], 1355.93);
    d.params[3].commit_text();
    assert_eq!(d.params[3].value, 1355.93);
    d.params[3].edit.replace_text("1355.9");
    d.params[3].edit.replace_text("1200");
    assert_eq!(d.values().values[3], 1200.0);
}

#[test]
fn hard_limiter_decibels_keep_their_trailing_zero_as_in_audition() {
    let mut d = Dialog::new(Kind::Limiter);
    d.params[0].set(-1.0);
    d.params[1].set(30.0);
    d.params[2].set(7.0);
    assert_eq!([d.params[0].display(), d.params[1].display(), d.params[2].display()], ["\u{2212}1.0", "30.0", "7"]);
}

#[test]
fn committing_the_unchanged_shown_text_keeps_the_finer_stored_value() {
    let mut d = Dialog::new(Kind::Compressor);
    d.params[3].set(1355.93);
    d.params[3].edit.replace_text("1355.9");
    d.params[3].commit_text();
    assert_eq!(d.params[3].value, 1355.93);
}

#[test]
fn shown_values_drop_trailing_zeros_and_round_halves_away_from_zero() {
    assert_eq!(shown_value(0.0, 1, true), "0");
    assert_eq!(shown_value(-12.9, 1, true), "-12.9");
    assert_eq!(shown_value(4.25, 1, true), "4.3");
    assert_eq!(shown_value(-4.25, 1, true), "-4.3");
    assert_eq!(shown_value(120.0, 2, false), "120.00");
    let mut d = Dialog::new(Kind::Delay);
    d.params[0].set(120.0);
    assert_eq!(d.params[0].display(), "120.00");
}

#[test]
fn slider_labels_keep_a_readable_gap_on_round_steps() {
    let t = ticks_spaced(-60.0, 0.0, 60.0 * 32.0 / 248.0, 0.1);
    assert_eq!(t.major, vec![-60.0, -50.0, -40.0, -30.0, -20.0, -10.0, 0.0]);
    let t = ticks_spaced(40.0, 200.0, 160.0 * 32.0 / 248.0, 1.0);
    assert_eq!(t.major, vec![50.0, 100.0, 150.0, 200.0]);
}

#[test]
fn log_slider_labels_fill_each_decade_where_they_fit() {
    let t = log_ticks_spaced(200.0, 10_000.0, 248.0, 7.0);
    assert_eq!(t.major, vec![200.0, 400.0, 600.0, 1000.0, 2000.0, 4000.0, 10_000.0]);
    assert!(!t.minor.contains(&400.0) && t.minor.contains(&800.0));
}

#[test]
fn log_ticks_fall_on_each_decade_with_minors_between() {
    let t = log_ticks_spaced(0.1, 500.0, 0.0, 0.0);
    assert_eq!(t.major, vec![0.1, 1.0, 10.0, 100.0]);
    assert!(t.minor.contains(&0.2) && t.minor.contains(&500.0) && !t.minor.contains(&600.0));
    assert_eq!(log_ticks_spaced(1.0, 5000.0, 0.0, 0.0).major, vec![1.0, 10.0, 100.0, 1000.0]);
    assert_eq!((tick_decimals(0.1), tick_decimals(10.0)), (1, 0));
}

#[test]
fn a_loaded_reverb_keeps_values_finer_than_its_steps() {
    let mut values = Values::of(Kind::Reverb);
    values.values[2] = 60.25;
    values.values[6] = 6992.6;
    let mut d = Dialog::new(Kind::Reverb);

    d.load(&values);

    let got = d.values().values;
    assert!((got[2] - 60.25).abs() < 1e-3 && (got[6] - 6992.6).abs() < 1e-3, "{got:?}");
}

#[test]
fn the_mastering_dialog_lays_out_three_bands_then_the_five_amounts() {
    let d = Dialog::new(Kind::Mastering);
    let shape: Vec<_> = d.params.iter().map(|p| (p.label, p.unit, p.min, p.max, p.step, p.decimals)).collect();
    let band = [("Frequency", "Hz", 20.0, 20_000.0, 1.0, 1), ("Gain", "dB", -30.0, 15.0, 0.1, 1), ("Q", "Q", 0.2, 12.0, 0.1, 1)];
    let amount = |min| ("Amount", "%", min, 100.0, 1.0, 0);
    let mut want: Vec<_> = band.iter().cycle().take(9).copied().collect();
    want.extend([amount(0.0), amount(0.0), amount(-100.0), amount(0.0), ("Amount", "dB", -30.0, 15.0, 0.1, 1)]);

    assert_eq!(shape, want);
    assert!(d.params.iter().step_by(3).take(3).all(|p| p.log));
    assert_eq!(d.choice.as_ref().map(|c| (c.label, c.options, c.index)), Some(("Mode", &["Retro", "Tape", "Tube"][..], 2)));
    assert!(GROUPS.iter().any(|(title, kinds)| *title == "Special" && kinds.contains(&Kind::Mastering)));
}

#[test]
fn a_mastering_dialog_loads_and_gives_back_its_values_bands_and_mode() {
    let mut values = Values::of(Kind::Mastering);
    values.values = vec![30.0, 0.0, 12.0, 617.0, 2.8, 0.9, 8747.0, -1.1, 12.0, 25.0, 25.0, 60.0, 45.0, -0.5];
    values.choice = 1;
    values.bands_on[..3].copy_from_slice(&[true, false, true]);

    let d = Dialog::configure(&values, Configure::Add);

    assert_eq!(d.values(), values);
}

#[test]
fn a_loaded_dynamics_processing_keeps_values_finer_than_its_steps() {
    let mut values = Values::of(Kind::DynamicsProcessing);
    for (i, v) in [(0, 15.0776), (1, 83.893), (3, 90.026), (17, -25.0), (19, -0.37)] {
        values.values[i] = v;
    }
    let mut d = Dialog::new(Kind::DynamicsProcessing);

    d.load(&values);

    let got = d.values().values;
    assert!(got.iter().zip(&values.values).all(|(a, b)| (a - b).abs() < 1e-3), "{got:?}");
}

#[test]
fn a_new_dynamics_processing_dialog_holds_the_engine_defaults() {
    assert_eq!(Dialog::new(Kind::DynamicsProcessing).values(), Values::of(Kind::DynamicsProcessing));
}

#[test]
fn a_loaded_dereverb_keeps_an_amount_finer_than_its_step() {
    let mut values = Values::of(Kind::DeReverb);
    values.values[0] = 15.41;
    values.choice = 1;
    let mut d = Dialog::new(Kind::DeReverb);

    d.load(&values);

    let got = d.values();
    assert!((got.values[0] - 15.41).abs() < 1e-3, "{:?}", got.values);
    assert_eq!(got.choice, 1);
}

#[test]
fn a_new_dereverb_dialog_holds_the_engine_defaults() {
    assert_eq!(Dialog::new(Kind::DeReverb).values(), Values::of(Kind::DeReverb));
}

fn lost_in_the_dialog(kind: Kind, rate: u32) -> Vec<String> {
    let mut lost = Vec::new();
    for preset in fm_studio_engine::factory_presets(kind, rate) {
        let mut d = Dialog::new(kind);
        d.load(&preset.settings);
        d.hold_preset(Named::ReadOnly(preset.name.clone()));
        assert_eq!(d.preset_name(), preset.name);
        let shown = d.values();
        assert_eq!((shown.choice, shown.bands_on), (preset.settings.choice, preset.settings.bands_on), "{}", preset.name);
        for (i, (p, value)) in d.params.iter().zip(&preset.settings.values).enumerate() {
            let half_digit = 0.5 * 10f32.powi(-(p.decimals as i32)) + value.abs() * 1e-6;
            if *value < p.min || *value > p.max || (shown.values[i] - value).abs() > half_digit {
                lost.push(format!("{} {} at {rate} Hz: {} #{i} {value} shows as {}", kind.name(), preset.name, p.label, shown.values[i]));
            }
        }
    }
    lost
}

#[test]
fn every_factory_preset_loads_into_its_dialog_by_name_with_nothing_lost() {
    for rate in [44_100, 48_000, 96_000] {
        let lost: Vec<String> = Kind::ALL.into_iter().flat_map(|kind| lost_in_the_dialog(kind, rate)).collect();
        assert_eq!(lost, Vec::<String>::new());
    }
}

#[test]
fn delay_time_units_change_what_the_field_shows_and_never_the_stored_milliseconds() {
    let mut d = Dialog::new(Kind::Delay);
    d.set_rate(44_100);
    assert_eq!((d.params[0].display(), d.params[0].unit), ("120.00".to_string(), "ms"));

    d.choose(2);
    assert_eq!((d.params[0].display(), d.params[3].display(), d.params[0].unit), ("5292".to_string(), "7938".to_string(), "samples"));
    d.choose(1);
    assert_eq!((d.params[0].display(), d.params[0].unit), ("0.240".to_string(), "beats"));
    let values = d.values();
    assert_eq!((values.values[0], values.values[3], values.choice), (120.0, 180.0, 1));

    d.params[0].edit.replace_text("0.5");
    d.params[0].commit_text();
    assert_eq!(d.values().values[0], 250.0);
}

#[test]
fn a_loaded_delay_shows_its_saved_units() {
    let mut values = Values::of(Kind::Delay);
    values.choice = 2;
    let mut d = Dialog::new(Kind::Delay);
    d.set_rate(48_000);

    d.load(&values);

    assert_eq!((d.params[0].display(), d.params[0].unit), ("5760".to_string(), "samples"));
    assert_eq!(d.values(), values);
}
