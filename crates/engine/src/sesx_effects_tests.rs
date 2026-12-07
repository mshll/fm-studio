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
    let entry = parsed(&eq_xml(&[(1, 0.6), (6, 0.552_631_6), (24, 0.661_556_7), (37, 1.0), (39, 0.4), (40, 1.0), (42, 0.6)]));

    let eq = mapped(&entry).0.eq();

    assert!((eq.bands[1].gain_db - 9.5).abs() < 1e-3);
    assert!((eq.bands[2].gain_db - 5.0).abs() < 1e-3);
    assert!((eq.gain_db + 0.736).abs() < 1e-3, "{}", eq.gain_db);
    assert_eq!((eq.bands[0].enabled, eq.bands[0].slope), (true, 24.0));
    assert_eq!((eq.bands[8].enabled, eq.bands[8].slope), (true, 36.0));
}

#[test]
fn eq_frequency_is_linear_up_to_22050_hz() {
    let entry = parsed(&eq_xml(&[(4, 0.001_291_606_5), (20, 0.527_347_3), (2, 0.189_563_97)]));

    let eq = mapped(&entry).0.eq();

    let freqs = [eq.bands[2].freq, eq.bands[6].freq, eq.bands[7].freq];
    assert_close(&freqs, &[48.45, 11_637.5, 4_196.0]);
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
        [(gate, &[-50.0, 1.0, 100.0, 1.0]), (compressor, &[-14.0, 5.0, 1.0, 50.0, 3.0]), (false, &[-20.0, 1.0]), (false, &[-1.0, 50.0])];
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
    assert_eq!(settings.values, [-14.0, 5.0, 1.0, 50.0, 3.0]);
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
