use super::*;

const RATES: [u32; 3] = [44_100, 48_000, 96_000];
const COUNTS: [(EffectKind, usize); 12] = [
    (EffectKind::Reverb, 14),
    (EffectKind::Limiter, 9),
    (EffectKind::Amplify, 8),
    (EffectKind::Eq, 11),
    (EffectKind::DynamicsProcessing, 32),
    (EffectKind::Delay, 13),
    (EffectKind::Compressor, 16),
    (EffectKind::Dynamics, 10),
    (EffectKind::DeEsser, 7),
    (EffectKind::Multiband, 18),
    (EffectKind::Mastering, 10),
    (EffectKind::DeReverb, 2),
];

fn preset(kind: EffectKind, name: &str) -> EffectSettings {
    let found = factory_presets(kind, 48_000).into_iter().find(|p| p.name == name);
    found.unwrap_or_else(|| panic!("no {} preset named {name}", kind.name())).settings
}

fn assert_values(settings: &EffectSettings, want: &[f32], tolerance: f32) {
    assert_eq!(settings.values.len(), want.len(), "{:?}", settings.values);
    let close = settings.values.iter().zip(want).all(|(v, w)| (v - w).abs() <= tolerance);
    assert!(close, "{:?} is not {want:?}", settings.values);
}

#[test]
fn every_effect_with_an_audition_counterpart_gets_all_its_factory_presets() {
    for rate in RATES {
        for (kind, count) in COUNTS {
            let presets = factory_presets(kind, rate);
            assert_eq!(presets.len(), count, "{} at {rate} Hz", kind.name());
            assert!(presets.iter().all(|p| p.settings.kind == kind && !p.name.is_empty()));
        }
    }
}

#[test]
fn effects_without_an_audition_counterpart_get_none() {
    let without = EffectKind::ALL.into_iter().filter(|k| COUNTS.iter().all(|(c, _)| c != k));
    for kind in without {
        assert!(factory_presets(kind, 48_000).is_empty(), "{}", kind.name());
    }
}

#[test]
fn every_factory_preset_fits_our_ranges() {
    let mut clamped = Vec::new();
    for rate in RATES {
        for (kind, _) in COUNTS {
            for (preset, unmapped) in converted(kind, rate) {
                let notes = unmapped.into_iter().filter(|u| matches!(u, Unmapped::Clamped { .. }));
                clamped.extend(notes.map(|u| format!("{} {} at {rate} Hz: {u:?}", kind.name(), preset.name)));
            }
        }
    }
    assert!(clamped.is_empty(), "{clamped:#?}");
}

#[test]
fn great_hall_reads_as_audition_shows_it() {
    let want = [300.0, 4000.0, 70.0, 85.0, 70.0, 100.0, 6000.0, 20.0, 0.5, 60.0, 40.0];
    assert_values(&preset(EffectKind::Reverb, "Great Hall"), &want, 0.05);
}

#[test]
fn female_voice_deesser_is_multiband() {
    let settings = preset(EffectKind::DeEsser, "Female Voice DeEsser");
    assert_eq!(settings.choice, 1);
    assert_values(&settings, &[-20.0, 2300.0, 2000.0, 0.0], 0.01);
}

#[test]
fn compressor_and_amplify_presets_are_read_in_display_units() {
    assert_values(&preset(EffectKind::Compressor, "Brickwall Limiter"), &[-10.0, 20.0, 3.3, 24.0, 10.0], 1e-3);
    assert_values(&preset(EffectKind::Amplify, "+3dB Boost"), &[3.0, 3.0, 1.0], 0.0);
}

#[test]
fn eq_frequencies_stay_where_audition_puts_them_at_every_session_rate() {
    for rate in RATES {
        let found = factory_presets(EffectKind::Eq, rate).into_iter().find(|p| p.name == "Loudness Maximizer");
        let settings = found.expect("Loudness Maximizer").settings;
        let peaks: Vec<f32> = (2..7).map(|band| settings.values[band * 3]).collect();
        let close = peaks.iter().zip([50.0, 200.0, 800.0, 3200.0, 12_800.0]).all(|(hz, want)| (hz - want).abs() < 0.5);
        assert!(close, "{peaks:?} at {rate} Hz");
    }
}

#[test]
fn dynamics_processing_cutoffs_follow_the_session_rate_as_in_audition() {
    let cutoffs = |rate| {
        let found = factory_presets(EffectKind::DynamicsProcessing, rate).into_iter().find(|p| p.name == "DeEsser Hard");
        let values = found.expect("DeEsser Hard").settings.values;
        [values[7], values[8]]
    };
    let [low, high] = cutoffs(48_000);
    assert!((low - 4352.0).abs() < 1.0 && (high - 13_060.0).abs() < 1.0, "{low} {high}");
    let [low, high] = cutoffs(44_100);
    assert!((low - 4000.0).abs() < 1.0 && (high - 12_000.0).abs() < 1.0, "{low} {high}");
}

#[test]
fn presets_come_in_the_order_audition_lists_them() {
    for (kind, _) in COUNTS {
        let names: Vec<String> = factory_presets(kind, 48_000).into_iter().map(|p| p.name).collect();
        assert!(names.is_sorted(), "{}: {names:?}", kind.name());
    }
}

#[test]
fn only_the_true_peak_hard_limiter_detects_true_peaks() {
    let true_peak = |name| preset(EffectKind::Limiter, name).choice == 1;
    assert!(true_peak("True Peak"));
    assert!(!true_peak("Heavy"));
    assert_values(&preset(EffectKind::Limiter, "True Peak"), &[-1.0, 0.0, 12.0, 200.0, 1.0], 1e-3);
}

#[test]
fn every_hard_limiter_preset_links_its_channels_as_audition_shows() {
    for p in factory_presets(EffectKind::Limiter, 48_000) {
        assert!(p.settings.limiter().link, "{}", p.name);
    }
}

#[test]
fn multiband_presets_use_the_limiter_mode_audition_shows() {
    let brickwall = ["Broadcast", "Indie Lo-Fi", "Internet Delivery", "Pop Master", "Tighter Bass", "Toy"];
    let presets = converted(EffectKind::Multiband, 48_000);
    assert_eq!(presets.len(), 18);
    for (p, unmapped) in presets {
        assert_eq!(p.settings.multiband().limiter.brickwall, brickwall.contains(&p.name.as_str()), "{}", p.name);
        assert!(unmapped.is_empty(), "{}: {unmapped:?}", p.name);
    }
}

#[test]
fn dereverb_presets_turn_auto_gain_on_as_audition_shows_them() {
    assert_values(&preset(EffectKind::DeReverb, "Heavy Reverb Reduction"), &[80.0, 0.0, 1.0], 1e-4);
    assert_values(&preset(EffectKind::DeReverb, "Light Reverb Reduction"), &[20.0, 0.0, 1.0], 1e-4);
}

fn rack(name: &str, rate: u32) -> Vec<EffectSettings> {
    let found = factory_rack_presets(rate).into_iter().find(|p| p.name == name);
    found.unwrap_or_else(|| panic!("no rack preset named {name}")).rack.slots.into_iter().map(|s| s.settings).collect()
}

#[test]
fn rack_presets_whose_effects_we_have_ship_in_audition_order() {
    let names: Vec<String> = factory_rack_presets(48_000).into_iter().map(|p| p.name).collect();

    assert_eq!(names, ["(Default)", "Compressor-EQ (flat)", "EQ-Compressor (flat)", "Radio Announcer Voice", "Smashed Dynamics"]);
}

#[test]
fn rack_presets_hold_audition_slots_in_order_with_power_on() {
    let kinds = |name| rack(name, 48_000).into_iter().map(|s| s.kind).collect::<Vec<_>>();

    assert!(kinds("(Default)").is_empty());
    assert_eq!(kinds("Compressor-EQ (flat)"), [EffectKind::DynamicsProcessing, EffectKind::Eq]);
    assert_eq!(kinds("EQ-Compressor (flat)"), [EffectKind::Eq, EffectKind::DynamicsProcessing]);
    assert_eq!(kinds("Radio Announcer Voice"), [EffectKind::Multiband, EffectKind::Eq, EffectKind::Limiter]);
    let presets = factory_rack_presets(48_000);
    assert!(presets.iter().flat_map(|p| &p.rack.slots).all(|s| !s.bypass));
}

#[test]
fn rack_preset_eq_bands_sit_where_the_preset_was_saved_at_every_session_rate() {
    for rate in [44_100, 48_000, 96_000] {
        let flat = rack("Compressor-EQ (flat)", rate)[1].eq();
        let radio = rack("Radio Announcer Voice", rate)[1].eq();
        let freqs = |eq: crate::Eq| eq.bands.iter().skip(2).take(5).map(|b| b.freq.round()).collect::<Vec<_>>();

        assert_eq!(freqs(flat), [50.0, 200.0, 800.0, 3_200.0, 12_800.0], "{rate}");
        assert_eq!(freqs(radio), [50.0, 200.0, 800.0, 3_200.0, 12_800.0], "{rate}");
    }
}

#[test]
fn smashed_dynamics_ships_with_its_rack_output_gain_and_a_brickwall_multiband() {
    let presets = factory_rack_presets(48_000);
    let smashed = &presets.iter().find(|p| p.name == "Smashed Dynamics").expect("Smashed Dynamics").rack;
    let kinds: Vec<EffectKind> = smashed.slots.iter().map(|s| s.settings.kind).collect();
    let doc = Document::parse(RACKS).expect("parses");
    let node = doc.root_element().children().find(|r| r.attribute("name") == Some("Smashed Dynamics")).expect("rack");
    let unmapped: Vec<Unmapped> = node
        .children()
        .filter(|c| c.has_tag_name("component"))
        .flat_map(|c| match mapped_effect(c, 48_000) {
            Some(SlotImport::Mapped { unmapped, .. }) => unmapped,
            _ => panic!("an unmapped component"),
        })
        .collect();

    assert!((smashed.output_db + 3.0).abs() < 1e-4, "{}", smashed.output_db);
    assert_eq!(kinds, [EffectKind::DynamicsProcessing, EffectKind::Multiband]);
    assert_eq!(smashed.slots[1].settings.values[28], 1.0);
    assert!(unmapped.is_empty(), "{unmapped:?}");
    assert!(presets.iter().filter(|p| p.name != "Smashed Dynamics").all(|p| p.rack.output_db == 0.0));
}

#[test]
fn the_flat_racks_leave_a_signal_as_it_was() {
    let frames = 48_000;
    let mut seed = 1u32;
    let noise: Vec<f32> = (0..frames)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            0.1 * ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5)
        })
        .collect();
    let data = crate::AudioData::from_vecs(48_000, vec![noise.clone(), noise]);
    let input = crate::Session::single(std::sync::Arc::new(crate::Peaks::build(std::sync::Arc::new(data))), "noise");
    let rendered = |s: &crate::Session| {
        let mut out = vec![0.0; frames * 2];
        crate::render_all(s, 0, &mut out, 2);
        out
    };
    let before = rendered(&input);
    for name in ["Compressor-EQ (flat)", "EQ-Compressor (flat)"] {
        let mut session = input.clone();
        for settings in rack(name, 48_000) {
            let mut effect = settings.effect(None).expect("effect");
            session = crate::apply(&session, crate::Span::at(0), effect.as_mut()).expect("applied").0;
        }
        let after = rendered(&session);
        let worst = before.iter().zip(&after).skip(4_800).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        println!("{name}: worst sample difference {worst:e}");
        assert!(worst < 1e-3, "{name}: {worst}");
    }
}

fn eq_as_imported_before(component: Node) -> crate::Eq {
    let p = |i: usize| param(component, i).expect("parameter");
    let hz = |i| 20.0 + p(i).clamp(0.0, 1.0) * (EQ_TABLE_RATE as f32 / 2.0 - 20.0);
    let gain = |i| (p(i).clamp(0.0, 1.0) - 0.5) * 96.0;
    let on = |i| p(i) >= 0.5;
    let slope = |i| (p(i) * 60.0 / 6.0).round().clamp(1.0, 10.0) * 6.0;
    let steep = |g: f32| (g.abs() > 6.0).then(|| (10f32.powf(g.abs() / 40.0), 10f32.powf((g.abs() - 3.0) / 10.0)));
    let shelf = |freq: f32, g: f32, second: bool, low: bool| {
        let a = 10f32.powf(g.abs() / 40.0);
        let (q, shift) = if second {
            (
                std::f32::consts::FRAC_1_SQRT_2,
                steep(g).map_or(1.0, |(a, l2)| ((a.powi(4) - l2) / (a * a * (l2 - 1.0))).sqrt().sqrt().recip()),
            )
        } else {
            (a.sqrt() / (a + 1.0), steep(g).map_or(1.0, |(a, l2)| a * ((l2 - 1.0) / (a.powi(4) - l2)).sqrt()))
        };
        (if low { freq * shift } else { freq / shift }, q)
    };
    let peak_q = |q: f32, g: f32| steep(g).map_or(q, |(a, l2)| q * ((a * a - l2 / (a * a)) / (l2 - 1.0)).sqrt());
    let mut eq = crate::Eq::default();
    let b = &mut eq.bands;
    b[0] = crate::EqBand { freq: hz(38), slope: slope(39), enabled: on(37), ..b[0] };
    let (freq, q) = shelf(hz(0), gain(1), on(26), true);
    b[1] = crate::EqBand { freq, gain_db: gain(1), q, enabled: on(29), ..b[1] };
    for k in 0..5 {
        let base = 4 + k * 4;
        let audition_q = if on(25) { p(base + 1) * 10_000.0 } else { hz(base) / (p(32 + k) * 10_000.0) };
        let q = peak_q(audition_q, gain(base + 2)).clamp(0.1, 100.0);
        b[2 + k] = crate::EqBand { freq: hz(base), gain_db: gain(base + 2), q, enabled: on(base + 3), ..b[2 + k] };
    }
    let (freq, q) = shelf(hz(2), gain(3), on(27), false);
    b[7] = crate::EqBand { freq, gain_db: gain(3), q, enabled: on(30), ..b[7] };
    b[8] = crate::EqBand { freq: hz(41), slope: slope(42), enabled: on(40), ..b[8] };
    eq.gain_db = -96.0 + p(24).clamp(0.0, 1.0) * 144.0;
    eq
}

#[test]
fn eq_presets_build_the_filters_the_import_built_when_it_stored_rbj_values() {
    let doc = Document::parse(PRESETS).expect("factory_presets.xml parses");
    let components: Vec<Node> =
        doc.root_element().children().filter(|c| c.has_tag_name("component") && kind_of(*c) == Some(EffectKind::Eq)).collect();
    let presets = factory_presets(EffectKind::Eq, 48_000);
    assert_eq!(components.len(), presets.len());
    let freqs: Vec<f32> = (0..=120).map(|i| 20.0 * 1_000f32.powf(i as f32 / 120.0)).collect();
    for (component, preset) in components.into_iter().zip(presets) {
        let (want, got) = (eq_as_imported_before(component), preset.settings.eq());
        for (b, (w, g)) in want.bands.iter().zip(&got.bands).enumerate() {
            let close = |x: f32, y: f32| (x - y).abs() <= y.abs() * 1e-5;
            let same = close(g.freq, w.freq) && close(g.q, w.q) && g.gain_db == w.gain_db && g.slope == w.slope && g.enabled == w.enabled;
            assert!(same, "{} band {b}: built {g:?}, imported before {w:?}", preset.name);
        }
        for (f, (w, g)) in freqs.iter().zip(want.response_db(48_000, &freqs).into_iter().zip(got.response_db(48_000, &freqs))) {
            assert!((g - w).abs() < 0.01, "{} at {f:.0} Hz: {g} dB, before {w} dB", preset.name);
        }
    }
}
