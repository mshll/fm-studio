use super::*;
use crate::{Biquad, Eq};
use roxmltree::Document;
use std::f32::consts::TAU;

const RATE: u32 = 48_000;

fn hz(freq: f32) -> f32 {
    (freq - 20.0) / (RATE as f32 / 2.0 - 20.0)
}

fn gain(db: f32) -> f32 {
    0.5 + db / BAND_GAIN_DB
}

pub(crate) fn eq_xml(values: &[(usize, f32)]) -> String {
    let mut params: Vec<f32> = vec![0.0; 45];
    let defaults = [
        (0, hz(40.0)),
        (1, 0.5),
        (2, hz(18_000.0)),
        (3, 0.5),
        (24, 2.0 / 3.0),
        (25, 1.0),
        (26, 1.0),
        (27, 1.0),
        (29, 1.0),
        (30, 1.0),
        (38, hz(40.0)),
        (39, 0.4),
        (41, hz(18_000.0)),
        (42, 0.4),
    ];
    for (k, freq) in [50.0, 200.0, 800.0, 3_200.0, 12_800.0].into_iter().enumerate() {
        let base = 4 + k * 4;
        params[base] = hz(freq);
        params[base + 1] = 0.0002;
        params[base + 2] = 0.5;
        params[base + 3] = 1.0;
        params[32 + k] = freq / 2.0 / Q_SCALE;
    }
    for &(i, v) in defaults.iter().chain(values) {
        params[i] = v;
    }
    let params: String =
        params.iter().enumerate().map(|(i, v)| format!(r#"<parameter index="{i}" name="p{i}" parameterValue="{v}"/>"#)).collect();
    format!(
        r#"<slot powered="true" slotIndex="0"><component componentID="{PARAMETRIC_EQ}" editorHeight="545" name="Parametric Equalizer" presetName="(Default)">{params}</component></slot>"#
    )
}

fn parsed_at(xml: &str, rate: u32) -> RackEntry {
    let doc = Document::parse(xml).unwrap();
    let slot = doc.root_element();
    entry(slot, slot.first_element_child().unwrap(), rate)
}

fn parsed(xml: &str) -> RackEntry {
    parsed_at(xml, RATE)
}

fn mapped(entry: &RackEntry) -> (&EffectSettings, &[Unmapped]) {
    match &entry.effect {
        SlotImport::Mapped { settings, unmapped } => (settings, unmapped),
        SlotImport::Kept { effect, .. } => panic!("{} was kept", effect.name),
    }
}

fn decoded(entry: &RackEntry) -> Option<&str> {
    match &entry.effect {
        SlotImport::Kept { decoded, .. } => decoded.as_deref(),
        SlotImport::Mapped { settings, .. } => panic!("{} was mapped", settings.kind.name()),
    }
}

fn level_db(mut filter: Biquad, freq: f32) -> f32 {
    let n = RATE as usize;
    let step = TAU * freq / RATE as f32;
    let peak = (0..n).map(|i| filter.process((step * i as f32).sin())).skip(n / 2).fold(0.0, |m: f32, y| m.max(y.abs()));
    20.0 * peak.log10()
}

fn band_edges(freq: f32, q: f32) -> [f32; 2] {
    let half = 1.0 / (2.0 * q);
    let centre = (1.0 + half * half).sqrt();
    [freq * (centre - half), freq * (centre + half)]
}

fn assert_close(got: &[f32], want: &[f32]) {
    assert_eq!(got.len(), want.len());
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() <= w.abs() * 1e-4 + 1e-3, "value {i}: got {g}, want {w}");
    }
}

#[test]
fn audition_eq_defaults_map_onto_our_eq_defaults() {
    let entry = parsed(&eq_xml(&[]));

    let (settings, unmapped) = mapped(&entry);

    assert!(entry.on && unmapped.is_empty());
    let ours = EffectSettings::of(EffectKind::Eq);
    assert_close(&settings.values, &ours.values);
    assert_eq!(settings.bands_on, Eq::default().bands.map(|b| b.enabled));
}

#[test]
fn eq_gains_slopes_and_master_gain_use_audition_scales() {
    let entry = parsed(&eq_xml(&[(1, 0.6), (6, gain(5.0)), (24, 0.625), (37, 1.0), (39, 0.4), (40, 1.0), (42, 0.6)]));

    let eq = mapped(&entry).0.eq();

    assert!((eq.bands[1].gain_db - 9.6).abs() < 1e-3);
    assert!((eq.bands[2].gain_db - 5.0).abs() < 1e-3);
    assert!((eq.gain_db + 6.0).abs() < 1e-3, "{}", eq.gain_db);
    assert_eq!((eq.bands[0].enabled, eq.bands[0].slope), (true, 24.0));
    assert_eq!((eq.bands[8].enabled, eq.bands[8].slope), (true, 36.0));
}

#[test]
fn eq_frequency_is_linear_up_to_the_session_nyquist() {
    let entry = parsed(&eq_xml(&[(4, 0.25), (20, 0.5)]));

    let eq = mapped(&entry).0.eq();

    assert_close(&[eq.bands[2].freq, eq.bands[6].freq], &[6_015.0, 12_010.0]);
}

#[test]
fn eq_frequency_follows_the_session_rate_not_the_rate_the_preset_was_saved_at() {
    let xml = eq_xml(&[(31, 0.25), (20, 1.0)]);

    let at = |rate| mapped(&parsed_at(&xml, rate)).0.eq().bands[6].freq;

    assert_close(&[at(44_100), at(96_000)], &[22_050.0, 48_000.0]);
}

#[test]
fn a_peak_reaches_its_band_edges_where_audition_puts_them() {
    for (db, edge) in [(12.0, 9.0), (-20.0, -17.0), (4.0, 2.0), (-48.0, -45.0)] {
        let entry = parsed(&eq_xml(&[(4, hz(1_000.0)), (5, 0.0002), (6, gain(db))]));
        let band = mapped(&entry).0.eq().bands[2];

        for f in band_edges(band.freq, 2.0) {
            let got = level_db(Biquad::peaking(RATE, band.freq, band.q, band.gain_db), f);
            assert!((got - edge).abs() < 0.1, "{db} dB band at {f:.1} Hz: got {got:.2} dB, want {edge} dB");
        }
    }
}

#[test]
fn a_shelf_sits_at_its_edge_level_at_the_audition_frequency_for_either_order() {
    for order in [0.0, 1.0] {
        for (db, edge) in [(12.0, 9.0), (-30.0, -27.0), (4.0, 2.0)] {
            let entry = parsed(&eq_xml(&[(0, hz(300.0)), (1, gain(db)), (26, order), (2, hz(1_000.0)), (3, gain(db)), (27, order)]));
            let eq = mapped(&entry).0.eq();
            let (low, high) = (eq.bands[1], eq.bands[7]);

            let got = [
                level_db(Biquad::low_shelf(RATE, low.freq, low.q, low.gain_db), 300.0),
                level_db(Biquad::high_shelf(RATE, high.freq, high.q, high.gain_db), 1_000.0),
            ];
            assert!(got.iter().all(|g| (g - edge).abs() < 0.1), "order {order}, {db} dB: got {got:?} dB, want {edge} dB");
        }
    }
}

#[test]
fn a_12_db_low_shelf_lands_where_audition_renders_it() {
    let shelf = |order| {
        let entry = parsed(&eq_xml(&[(0, hz(300.0)), (1, gain(12.0)), (26, order)]));
        let band = mapped(&entry).0.eq().bands[1];
        (band.freq, band.q)
    };

    let (first, second) = (shelf(0.0), shelf(1.0));

    assert_close(&[first.0, first.1, second.0, second.1], &[561.0, 0.4716, 410.2, FRAC_1_SQRT_2]);
}

#[test]
fn constant_width_takes_q_from_the_bandwidth() {
    let entry = parsed(&eq_xml(&[(25, 0.0), (33, 0.004)]));

    let eq = mapped(&entry).0.eq();

    assert!((eq.bands[3].q - 5.0).abs() < 1e-3, "{}", eq.bands[3].q);
}

#[test]
fn disabled_bands_and_the_bypass_parameter_carry_over() {
    let entry = parsed(&eq_xml(&[(11, 0.0), (29, 0.0), (43, 1.0)]));

    let settings = mapped(&entry).0;

    assert!(!entry.on);
    assert!(!settings.bands_on[3] && !settings.bands_on[1]);
}

pub(crate) fn dynamics_xml(gate: bool, compressor: bool, extra: &[u8]) -> String {
    sections_xml(
        [(gate, &[-45.0, 2.0, 120.0, 3.0]), (compressor, &[-18.0, 4.0, 2.0, 80.0, 2.0]), (false, &[-20.0, 1.0]), (false, &[-1.0, 50.0])],
        extra,
    )
}

fn sections_xml(sections: [(bool, &[f32]); 4], extra: &[u8]) -> String {
    let mut bytes = 18u32.to_le_bytes().to_vec();
    for (on, values) in sections {
        bytes.push(u8::from(on));
        values.iter().for_each(|v| bytes.extend(v.to_le_bytes()));
    }
    bytes.extend(extra);
    format!(
        r#"<slot powered="true" slotIndex="1"><component componentID="{DYNAMICS}" name="Dynamics" presetName="(Custom)"><presetChunkData><![CDATA[{}]]></presetChunkData></component></slot>"#,
        STANDARD.encode(bytes)
    )
}

#[test]
fn dynamics_with_only_the_compressor_on_becomes_our_compressor() {
    let entry = parsed(&dynamics_xml(false, true, &[]));

    let settings = mapped(&entry).0;

    assert_eq!(settings.kind, EffectKind::Compressor);
    assert_eq!(settings.values, [-18.0, 4.0, 2.0, 80.0, 2.0]);
}

#[test]
fn dynamics_using_a_section_we_lack_is_kept() {
    for xml in [dynamics_xml(true, false, &[]), dynamics_xml(false, true, &[0])] {
        assert!(matches!(parsed(&xml).effect, SlotImport::Kept { .. }));
    }
}

#[test]
fn kept_dynamics_carry_their_decoded_sections() {
    let both = parsed(&dynamics_xml(true, true, &[]));
    let none = parsed(&dynamics_xml(false, false, &[]));

    assert_eq!(
        decoded(&both),
        Some("AutoGate threshold -45.0 dB; Compressor threshold -18.0 dB, ratio 4.0:1, attack 2.0 ms, release 80.0, make-up +2.0 dB")
    );
    assert_eq!(decoded(&none), Some("every section off"));
}

pub(crate) fn delay_xml(values: [f32; 8]) -> String {
    let params: String =
        values.iter().enumerate().map(|(i, v)| format!(r#"<parameter index="{i}" name="p{i}" parameterValue="{v}"/>"#)).collect();
    format!(r#"<slot powered="true" slotIndex="3"><component componentID="{DELAY}" name="Delay" presetName="(Custom)">{params}</component></slot>"#)
}

#[test]
fn a_delay_becomes_ours_with_its_times_mixes_and_polarity() {
    let entry = parsed(&delay_xml([0.75, 0.0, 0.5, 0.25, 1.0, 0.2, 0.5, 0.0625]));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.kind, EffectKind::Delay);
    assert_close(&settings.values, &[250.0, 0.0, 50.0, -250.0, 1.0, 20.0]);
    assert!(unmapped.is_empty());
}

#[test]
fn delay_values_past_audition_scales_are_clamped_and_reported() {
    let entry = parsed(&delay_xml([1.2, 0.0, -0.1, 0.0, 0.0, 1.0, 0.0, 0.0]));

    let (settings, unmapped) = mapped(&entry);

    assert_close(&settings.values, &[500.0, 0.0, 0.0, -500.0, 0.0, 100.0]);
    assert_eq!(unmapped.len(), 2, "{unmapped:?}");
    let Unmapped::Clamped { setting: "left delay time", unit: " ms", value, used: 500.0 } = unmapped[0] else { panic!("{unmapped:?}") };
    assert!((value - 700.0).abs() < 1e-3);
    let Unmapped::Clamped { setting: "left mix", unit: "%", value, used: 0.0 } = unmapped[1] else { panic!("{unmapped:?}") };
    assert!((value + 10.0).abs() < 1e-3);
}

#[test]
fn an_effect_without_an_equivalent_is_kept_whole() {
    let component = r#"<component componentID="aeb0b5ea" name="DeReverb" presetName="(Custom)"><presetChunkData><![CDATA[AiBu]]></presetChunkData></component>"#;
    let xml = format!(r#"<slot powered="false" slotIndex="0">{component}</slot>"#);

    let entry = parsed(&xml);

    let kept = ImportedEffect { name: "DeReverb".into(), preset: "(Custom)".into(), component: component.into() };
    assert_eq!(entry, RackEntry { effect: SlotImport::Kept { effect: kept, decoded: None }, on: false });
}

#[test]
fn a_zero_bandwidth_is_held_to_the_widest_q_we_allow() {
    let entry = parsed(&eq_xml(&[(25, 0.0), (33, 0.0)]));

    assert_eq!(mapped(&entry).0.eq().bands[3].q, 100.0);
}

pub(crate) fn hard_limiter_xml(values: [f32; 5]) -> String {
    let params: String =
        values.iter().enumerate().map(|(i, v)| format!(r#"<parameter index="{i}" name="p{i}" parameterValue="{v}"/>"#)).collect();
    format!(
        r#"<slot powered="true" slotIndex="6"><component componentID="{HARD_LIMITER}" name="Hard Limiter" presetName="(Custom)">{params}</component></slot>"#
    )
}

#[test]
fn a_hard_limiter_becomes_our_limiter() {
    let entry = parsed(&hard_limiter_xml([0.999, 2.0 / 3.0, 0.133_333, 0.375, 1.0]));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.kind, EffectKind::Limiter);
    assert_close(&settings.values, &[-0.1, 0.0, 7.0, 100.0]);
    assert!(unmapped.is_empty());
}

#[test]
fn hard_limiter_values_past_our_ranges_are_clamped_and_unlinked_channels_reported() {
    let entry = parsed(&hard_limiter_xml([0.0, 0.0, 1.0, 0.0, 0.0]));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.values, [-30.0, -100.0, 20.0, 40.0]);
    let ceiling = Unmapped::Clamped { setting: "maximum amplitude", unit: " dB", value: -100.0, used: -30.0 };
    assert_eq!(unmapped, [Unmapped::Feature("unlinked channels"), ceiling]);
}

#[test]
fn dynamics_with_only_the_limiter_on_becomes_our_limiter_at_its_threshold() {
    let entry = parsed(&sections_xml([(false, &[-45.0, 2.0, 120.0, 3.0]), (false, &[-18.0, 4.0, 2.0, 80.0, 2.0]), (false, &[-20.0, 1.0]), (true, &[-6.0, 50.0])], &[]));

    let (settings, unmapped) = mapped(&entry);

    let ours = EffectSettings::of(EffectKind::Limiter).values;
    assert_eq!((settings.kind, settings.values.clone()), (EffectKind::Limiter, vec![-6.0, 0.0, ours[2], ours[3]]));
    assert_eq!(unmapped, [Unmapped::Feature("release from Dynamics")]);
}

#[test]
fn a_compressor_value_past_our_range_is_reported() {
    let entry = parsed(&sections_xml([(false, &[-45.0, 2.0, 120.0, 3.0]), (true, &[-18.0, 50.0, 2.0, 80.0, 2.0]), (false, &[-20.0, 1.0]), (false, &[-1.0, 50.0])], &[]));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.values[1], 30.0);
    assert_eq!(unmapped, [Unmapped::Clamped { setting: "ratio", unit: ":1", value: 50.0, used: 30.0 }]);
}

#[test]
fn an_entity_expanded_component_is_kept_as_its_expanded_text() {
    let xml = r#"<!DOCTYPE slot [<!ENTITY c "<component componentID='x' name='N'><parameter index='0' parameterValue='1'/></component>">]><slot powered="true">&c;</slot>"#;
    let doc = Document::parse_with_options(xml, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }).unwrap();
    let slot = doc.root_element();
    let entry = entry(slot, slot.first_element_child().unwrap(), RATE);
    let SlotImport::Kept { effect, .. } = entry.effect else { panic!("mapped") };
    assert_eq!(effect.component, "<component componentID='x' name='N'><parameter index='0' parameterValue='1'/></component>");
}

#[test]
fn hostile_eq_and_dynamics_values_stay_finite() {
    for (i, v) in [(25, 0.0), (32, 0.0), (33, -1.0), (31, 1e-30), (24, 1e30), (39, -5.0), (5, 1e30)] {
        assert!(finite_or_kept(&parsed(&eq_xml(&[(i, v)]))), "param {i}={v}");
    }
}

#[test]
fn combined_hostile_eq_params_stay_finite() {
    assert!(finite_or_kept(&parsed(&eq_xml(&[(31, 1e-30), (25, 0.0), (4, 1.0), (32, 0.0)]))));
}

fn finite_or_kept(entry: &RackEntry) -> bool {
    match &entry.effect {
        SlotImport::Mapped { settings, .. } => settings.values.iter().all(|v| v.is_finite()),
        SlotImport::Kept { .. } => true,
    }
}

#[test]
fn hard_limiter_controls_follow_audition_scales() {
    let entry = parsed(&hard_limiter_xml([0.9, 0.8, 0.5, 1.0, 1.0]));

    assert_close(&mapped(&entry).0.values, &[-10.0, 20.0, 12.5, 200.0]);
}

#[test]
fn a_wide_boost_q_past_our_range_is_reported() {
    let entry = parsed(&eq_xml(&[(13, 0.1 / Q_SCALE), (14, gain(12.0))]));
    let (settings, unmapped) = mapped(&entry);
    assert_eq!(settings.eq().bands[4].q, 0.1);
    assert!(matches!(unmapped, [Unmapped::Clamped { setting: "band 3 Q", used, .. }] if *used == 0.1), "{unmapped:?}");
}
