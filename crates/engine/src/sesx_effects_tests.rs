use super::*;
use crate::Eq;
use roxmltree::Document;

fn hz(freq: f32) -> f32 {
    (freq - 20.0) / MAX_HZ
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

fn parsed(xml: &str) -> RackEntry {
    let doc = Document::parse(xml).unwrap();
    let slot = doc.root_element();
    entry(slot, slot.first_element_child().unwrap())
}

fn mapped(entry: &RackEntry) -> (&EffectSettings, &[&'static str]) {
    match &entry.effect {
        SlotImport::Mapped { settings, unmapped } => (settings, unmapped),
        SlotImport::Kept(kept) => panic!("{} was kept", kept.name),
    }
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
    let entry = parsed(&eq_xml(&[(1, 0.6), (6, 0.552_631_6), (24, 0.625), (37, 1.0), (39, 0.4), (40, 1.0), (42, 0.6)]));

    let eq = mapped(&entry).0.eq();

    assert!((eq.bands[1].gain_db - 9.5).abs() < 1e-3);
    assert!((eq.bands[2].gain_db - 5.0).abs() < 1e-3);
    assert!((eq.gain_db + 6.0).abs() < 1e-3, "{}", eq.gain_db);
    assert_eq!((eq.bands[0].enabled, eq.bands[0].slope), (true, 24.0));
    assert_eq!((eq.bands[8].enabled, eq.bands[8].slope), (true, 36.0));
}

#[test]
fn eq_frequency_is_linear_up_to_22050_hz() {
    let entry = parsed(&eq_xml(&[(4, 0.25), (20, 0.5), (2, 0.1)]));

    let eq = mapped(&entry).0.eq();

    let freqs = [eq.bands[2].freq, eq.bands[6].freq, eq.bands[7].freq];
    assert_close(&freqs, &[5_527.5, 11_035.0, 2_223.0]);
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

#[test]
fn a_steeper_shelf_order_is_reported_as_unmapped() {
    let entry = parsed(&eq_xml(&[(26, 1.0)]));

    assert_eq!(mapped(&entry).1, ["shelf order"]);
}

pub(crate) fn dynamics_xml(gate: bool, compressor: bool, extra: &[u8]) -> String {
    let mut bytes = 18u32.to_le_bytes().to_vec();
    let sections: [(bool, &[f32]); 4] =
        [(gate, &[-45.0, 2.0, 120.0, 3.0]), (compressor, &[-18.0, 4.0, 2.0, 80.0, 2.0]), (false, &[-20.0, 1.0]), (false, &[-1.0, 50.0])];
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
        assert!(matches!(parsed(&xml).effect, SlotImport::Kept(_)));
    }
}

#[test]
fn an_effect_without_an_equivalent_is_kept_whole() {
    let component = r#"<component componentID="aeb0b5ea" name="DeReverb" presetName="(Custom)"><presetChunkData><![CDATA[AiBu]]></presetChunkData></component>"#;
    let xml = format!(r#"<slot powered="false" slotIndex="0">{component}</slot>"#);

    let entry = parsed(&xml);

    let kept = ImportedEffect { name: "DeReverb".into(), preset: "(Custom)".into(), component: component.into() };
    assert_eq!(entry, RackEntry { effect: SlotImport::Kept(kept), on: false });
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

    assert_eq!(settings.values, [-30.0, 0.0, 20.0, 1.0]);
    assert_eq!(unmapped, ["unlinked channels"]);
}

#[test]
fn eq_frequency_spans_up_to_the_nyquist_of_the_rate_it_was_saved_at() {
    let entry = parsed(&eq_xml(&[(31, 0.25), (20, 1.0)]));

    assert_close(&[mapped(&entry).0.eq().bands[6].freq], &[24_000.0]);
}

#[test]
fn an_entity_expanded_component_is_kept_as_its_expanded_text() {
    let xml = r#"<!DOCTYPE slot [<!ENTITY c "<component componentID='x' name='N'><parameter index='0' parameterValue='1'/></component>">]><slot powered="true">&c;</slot>"#;
    let doc = Document::parse_with_options(xml, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }).unwrap();
    let slot = doc.root_element();
    let entry = entry(slot, slot.first_element_child().unwrap());
    let SlotImport::Kept(kept) = entry.effect else { panic!("mapped") };
    assert_eq!(kept.component, "<component componentID='x' name='N'><parameter index='0' parameterValue='1'/></component>");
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
        SlotImport::Kept(_) => true,
    }
}
