use super::*;
use crate::{Biquad, Eq};
use roxmltree::Document;
use std::f32::consts::{FRAC_1_SQRT_2, TAU};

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
fn a_12_db_low_shelf_keeps_audition_values_and_lands_where_audition_renders_it() {
    let shelf = |order| {
        let entry = parsed(&eq_xml(&[(0, hz(300.0)), (1, gain(12.0)), (26, order)]));
        let settings = mapped(&entry).0;
        let band = settings.eq().bands[1];
        (settings.values[3..6].to_vec(), band.freq, band.q)
    };

    let (first, second) = (shelf(0.0), shelf(1.0));

    assert_close(&first.0, &[300.0, 12.0, 1.0]);
    assert_close(&second.0, &[300.0, 12.0, 2.0]);
    assert_close(&[first.1, first.2, second.1, second.2], &[561.0, 0.4716, 410.2, FRAC_1_SQRT_2]);
}

#[test]
fn a_steep_peak_keeps_audition_q_and_builds_the_narrower_rbj_q() {
    let entry = parsed(&eq_xml(&[(4, hz(1_000.0)), (5, 4.0 / Q_SCALE), (6, gain(-30.0))]));

    let settings = mapped(&entry).0;

    assert_close(&settings.values[6..9], &[1_000.0, -30.0, 4.0]);
    assert!(settings.eq().bands[2].q < 1.0, "{}", settings.eq().bands[2].q);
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

const GATE: [f32; 4] = [-45.0, 2.0, 120.0, 3.0];
const SQUEEZE: [f32; 5] = [-18.0, 4.0, 2.0, 80.0, 2.0];
const EXPAND: [f32; 2] = [-20.0, 1.0];
const CEILING: [f32; 2] = [-1.0, 50.0];

#[test]
fn every_dynamics_section_combination_maps_onto_our_dynamics() {
    for combination in 0..16u8 {
        let on = [0, 1, 2, 3].map(|bit| combination & (1 << bit) != 0);
        let entry = parsed(&sections_xml([(on[0], &GATE), (on[1], &SQUEEZE), (on[2], &EXPAND), (on[3], &CEILING)], &[]));

        let (settings, unmapped) = mapped(&entry);

        assert_eq!(settings.kind, EffectKind::Dynamics);
        assert_eq!(settings.values, [&GATE[..], &SQUEEZE, &EXPAND, &CEILING].concat());
        assert_eq!(settings.bands_on[..4], on, "combination {combination}");
        assert!(unmapped.is_empty());
    }
}

#[test]
fn a_dynamics_chunk_of_the_wrong_length_is_kept() {
    let entry = parsed(&dynamics_xml(true, false, &[0]));
    assert!(matches!(entry.effect, SlotImport::Kept { decoded: None, .. }));
}

pub(crate) fn delay_xml(values: [f32; 8]) -> String {
    let params: String =
        values.iter().enumerate().map(|(i, v)| format!(r#"<parameter index="{i}" name="p{i}" parameterValue="{v}"/>"#)).collect();
    format!(
        r#"<slot powered="true" slotIndex="3"><component componentID="{DELAY}" name="Delay" presetName="(Custom)">{params}</component></slot>"#
    )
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
fn delay_time_units_import_as_the_dialog_choice() {
    for (stored, choice) in [(0.0, 0), (0.5, 1), (1.0, 2)] {
        let entry = parsed(&delay_xml([0.62, 0.0, 0.75, 0.68, 0.0, 0.65, stored, 0.0625]));

        assert_eq!(mapped(&entry).0.choice, choice, "stored {stored}");
    }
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

pub(crate) const GREAT_HALL: [f32; 13] =
    [0.070_351_8, 0.199_199, 0.598_451_7, 0.85, 0.7, 1.0, 0.693_125_7, 0.2, 0.5, 0.6, 0.4, 0.251_256_3, 0.0625];

pub(crate) fn reverb_xml(values: &[f32]) -> String {
    let params: String =
        values.iter().enumerate().map(|(i, v)| format!(r#"<parameter index="{i}" name="p{i}" parameterValue="{v}"/>"#)).collect();
    format!(
        r#"<slot powered="true" slotIndex="0"><component componentID="{STUDIO_REVERB}" name="Studio Reverb" presetName="Great Hall">{params}</component></slot>"#
    )
}

#[test]
fn a_studio_reverb_becomes_ours_at_audition_scales() {
    let entry = parsed(&reverb_xml(&GREAT_HALL));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.kind, EffectKind::Reverb);
    let want = [300.0, 4000.0, 60.25, 85.0, 70.0, 100.0, 6992.6, 20.0, 0.5, 60.0, 40.0];
    assert_eq!(settings.values.len(), want.len());
    assert!(settings.values.iter().zip(want).all(|(v, w)| (v - w).abs() < 0.05), "{:?}", settings.values);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn a_reverb_value_past_audition_scales_is_clamped_and_reported() {
    let mut values = GREAT_HALL;
    values[6] = 1.1;
    let entry = parsed(&reverb_xml(&values));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.values[6], 10_000.0);
    let [Unmapped::Clamped { setting: "decay", unit: " ms", value, used: 10_000.0 }] = unmapped else { panic!("{unmapped:?}") };
    assert!((value - 10_980.0).abs() < 1e-2);
}

#[test]
fn a_reverb_missing_a_setting_is_kept() {
    let entry = parsed(&reverb_xml(&GREAT_HALL[..10]));

    assert!(matches!(entry.effect, SlotImport::Kept { .. }));
}

pub(crate) const MUSIC_UNDER_VOICE: [f32; 32] = [
    0.030_155_2,
    0.041_946_5,
    0.001,
    0.045_013,
    0.006,
    0.5,
    0.5,
    0.0,
    1.0,
    1.0,
    0.428_571,
    0.0,
    1.0,
    0.0,
    0.0,
    0.0,
    2.0,
    0.0,
    0.0,
    0.75,
    0.75,
    1.0,
    0.75,
    0.3,
    0.6,
    0.2,
    0.9,
    0.4,
    0.1,
    0.8,
    0.5,
    0.0,
];

pub(crate) fn dynamics_processing_xml(values: &[f32], powered: bool) -> String {
    let params: String =
        values.iter().enumerate().map(|(i, v)| format!(r#"<parameter index="{i}" name="p{i}" parameterValue="{v}"/>"#)).collect();
    format!(
        r#"<slot powered="{powered}" slotIndex="0"><component componentID="{DYNAMICS_PROCESSING}" name="Dynamics Processing" presetName="MUSIC UNDER VOICE">{params}</component></slot>"#
    )
}

pub(crate) const MUSIC_UNDER_VOICE_SETTINGS: [f32; 29] = [
    15.0776, 83.893, 0.5, 90.026, 3.0, 0.0, 0.0, 20.0, 24_000.0, 0.0, 1.0, 0.0, 0.0, 0.0, 3.0, -100.0, -100.0, -25.0, -25.0, 0.0, -25.0,
    0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
];

#[test]
fn a_dynamics_processing_becomes_ours_at_audition_scales() {
    let entry = parsed(&dynamics_processing_xml(&MUSIC_UNDER_VOICE, true));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.kind, EffectKind::DynamicsProcessing);
    assert_eq!(settings.values.len(), MUSIC_UNDER_VOICE_SETTINGS.len());
    assert!(settings.values.iter().zip(MUSIC_UNDER_VOICE_SETTINGS).all(|(v, w)| (v - w).abs() < 1e-2), "{:?}", settings.values);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn dynamics_processing_cutoffs_scale_to_the_session_rate() {
    let mut values = MUSIC_UNDER_VOICE;
    values[7] = 0.5;

    let entry = parsed_at(&dynamics_processing_xml(&values, true), 44_100);

    let (settings, unmapped) = mapped(&entry);
    assert_eq!((settings.values[7], settings.values[8]), (11_035.0, 22_050.0));
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn dynamics_processing_points_out_of_order_are_put_in_input_order() {
    let mut values = MUSIC_UNDER_VOICE;
    values[19..23].copy_from_slice(&[1.0, 0.75, 0.75, 0.75]);
    let entry = parsed(&dynamics_processing_xml(&values, true));

    let (settings, _) = mapped(&entry);

    assert_eq!(settings.values[15..21], MUSIC_UNDER_VOICE_SETTINGS[15..21]);
}

#[test]
fn a_dynamics_processing_missing_a_used_setting_is_kept() {
    let mut xml = dynamics_processing_xml(&MUSIC_UNDER_VOICE, true);
    xml = xml.replace(r#"<parameter index="21" name="p21" parameterValue="1"/>"#, "");

    assert!(matches!(parsed(&xml).effect, SlotImport::Kept { .. }));
}

#[test]
fn a_dynamics_processing_reports_envelope_only() {
    let mut values = MUSIC_UNDER_VOICE;
    values[13] = 1.0;

    let entry = parsed(&dynamics_processing_xml(&values, true));

    assert_eq!(mapped(&entry).1, [Unmapped::Feature("envelope only")]);
}

#[test]
fn an_effect_without_an_equivalent_is_kept_whole() {
    let component = r#"<component componentID="b1c2d3e4" name="Pitch Shifter" presetName="(Custom)"><presetChunkData><![CDATA[AiBu]]></presetChunkData></component>"#;
    let xml = format!(r#"<slot powered="false" slotIndex="0">{component}</slot>"#);

    let entry = parsed(&xml);

    let kept = ImportedEffect { name: "Pitch Shifter".into(), preset: "(Custom)".into(), component: component.into() };
    assert_eq!(entry, RackEntry { effect: SlotImport::Kept { effect: kept, decoded: None }, on: false, preset: None });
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

fn audition_13_hard_limiter_xml(values: [f32; 7]) -> String {
    let params: String =
        values.iter().enumerate().map(|(i, v)| format!(r#"<parameter index="{i}" name="p{i}" parameterValue="{v}"/>"#)).collect();
    format!(
        r#"<slot powered="true" slotIndex="0"><component componentID="e0b23f05-f1a7-4ef7-9b50-7ec3e3002058" name="Hard Limiter" presetName="(Default)">{params}</component></slot>"#
    )
}

#[test]
fn an_audition_13_hard_limiter_becomes_our_peak_limiter() {
    let entry = parsed(&audition_13_hard_limiter_xml([0.999, 2.0 / 3.0, 0.133_333, 0.375, 1.0, 1.0, 0.0]));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.kind, EffectKind::Limiter);
    assert_close(&settings.values, &[-0.1, 0.0, 7.0, 100.0, 1.0]);
    assert_eq!(settings.choice, 0);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn an_audition_13_true_peak_hard_limiter_becomes_our_true_peak_limiter() {
    let entry = parsed(&audition_13_hard_limiter_xml([0.99, 2.0 / 3.0, 0.466_667, 1.0, 1.0, 1.0, 1.0]));

    let (settings, unmapped) = mapped(&entry);

    assert_close(&settings.values, &[-1.0, 0.0, 12.0, 200.0, 1.0]);
    assert_eq!(settings.choice, 1);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn an_audition_13_hard_limiter_that_does_not_decay_to_its_ceiling_is_reported() {
    let entry = parsed(&audition_13_hard_limiter_xml([0.999, 2.0 / 3.0, 0.133_333, 0.375, 1.0, 0.0, 0.0]));

    assert_eq!(mapped(&entry).1, [Unmapped::Feature("decay to ceiling off")]);
}

#[test]
fn a_hard_limiter_becomes_our_limiter() {
    let entry = parsed(&hard_limiter_xml([0.999, 2.0 / 3.0, 0.133_333, 0.375, 1.0]));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.kind, EffectKind::Limiter);
    assert_close(&settings.values, &[-0.1, 0.0, 7.0, 100.0, 1.0]);
    assert!(unmapped.is_empty());
}

#[test]
fn hard_limiter_values_at_auditions_range_ends_and_unlinked_channels_import_whole() {
    let entry = parsed(&hard_limiter_xml([0.0, 0.0, 1.0, 0.0, 0.0]));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.values, [-100.0, -100.0, 20.0, 40.0, 0.0]);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn a_dynamics_value_past_our_range_is_reported_only_for_a_section_that_is_on() {
    let entry = parsed(&sections_xml(
        [(true, &[-90.0, 2.0, 120.0, 3.0]), (true, &[-18.0, 50.0, 2.0, 80.0, 2.0]), (false, &[-90.0, 20.0]), (false, &CEILING)],
        &[],
    ));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!((settings.values[0], settings.values[5], settings.values[9], settings.values[10]), (-60.0, 8.0, -60.0, 8.0));
    let gate = Unmapped::Clamped { setting: "AutoGate threshold", unit: " dB", value: -90.0, used: -60.0 };
    let ratio = Unmapped::Clamped { setting: "compressor ratio", unit: ":1", value: 50.0, used: 8.0 };
    assert_eq!(unmapped, [gate, ratio]);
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

    assert_close(&mapped(&entry).0.values, &[-10.0, 20.0, 12.5, 200.0, 1.0]);
}

#[test]
fn a_q_past_our_range_is_reported() {
    let entry = parsed(&eq_xml(&[(13, 0.05 / Q_SCALE), (14, gain(12.0))]));
    let (settings, unmapped) = mapped(&entry);
    assert_eq!(settings.values[4 * 3 + 2], 0.1);
    assert!(matches!(unmapped, [Unmapped::Clamped { setting: "band 3 Q", used, .. }] if *used == 0.1), "{unmapped:?}");
}

fn audition_multiband() -> Vec<f32> {
    let mut floats = vec![0.0; 104];
    floats[5..9].fill(2.0);
    floats[9..13].fill(10.0);
    floats[13..17].fill(100.0);
    floats[33..36].copy_from_slice(&[120.0, 2000.0, 10_000.0]);
    floats[50..52].copy_from_slice(&[4.0, 500.0]);
    floats
}

pub(crate) fn fhd_multiband() -> Vec<f32> {
    let mut floats = audition_multiband();
    floats[1..5].copy_from_slice(&[-22.0, -22.0, -22.0, -30.0]);
    floats[5..9].copy_from_slice(&[2.3, 2.6, 2.6, 3.0]);
    floats[9..13].copy_from_slice(&[2.0, 3.0, 2.5, 3.0]);
    floats[47..49].copy_from_slice(&[-6.0, -1.0]);
    floats[50] = 2.0;
    floats[57] = 1.0;
    floats
}

pub(crate) const FHD_SETTINGS: [f32; 29] = [
    0.0, 120.0, 2000.0, 10_000.0, -22.0, 2.3, 2.0, 100.0, 0.0, -22.0, 2.6, 3.0, 100.0, 0.0, -22.0, 2.6, 2.5, 100.0, 0.0, -30.0, 3.0, 3.0,
    100.0, 0.0, -6.0, -1.0, 2.0, 500.0, 1.0,
];

fn multiband_chunk_xml(bytes: &[u8]) -> String {
    format!(
        r#"<slot powered="true" slotIndex="2"><component componentID="{MULTIBAND}" name="Multiband Compressor" presetName="(Custom)"><presetChunkData><![CDATA[{}]]></presetChunkData></component></slot>"#,
        STANDARD.encode(bytes)
    )
}

fn multiband_bytes(count: u32, floats: &[f32]) -> Vec<u8> {
    let mut bytes = MULTIBAND_HEADER.to_vec();
    bytes.extend(count.to_le_bytes());
    floats.iter().for_each(|v| bytes.extend(v.to_le_bytes()));
    bytes
}

pub(crate) fn multiband_xml(floats: &[f32]) -> String {
    multiband_chunk_xml(&multiband_bytes(u32::try_from(floats.len()).unwrap(), floats))
}

#[test]
fn dads_fhd_multiband_maps_exactly_without_notes() {
    let entry = parsed(&multiband_xml(&fhd_multiband()));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.kind, EffectKind::Multiband);
    assert_eq!(settings.values, FHD_SETTINGS);
    assert_eq!(settings.bands_on, EffectSettings::of(EffectKind::Multiband).bands_on);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn every_multiband_field_lands_in_its_own_place() {
    let mut floats = fhd_multiband();
    floats[0] = 1.5;
    floats[1..21].copy_from_slice(&[
        -21.0, -22.0, -23.0, -24.0, 2.1, 2.2, 2.3, 2.4, 1.1, 1.2, 1.3, 1.4, 101.0, 102.0, 103.0, 104.0, 0.5, -0.5, 1.5, -1.5,
    ]);
    floats[33..36].copy_from_slice(&[110.0, 2100.0, 9900.0]);
    floats[47..52].copy_from_slice(&[-7.0, -2.0, 0.0, 3.0, 600.0]);

    let entry = parsed(&multiband_xml(&floats));

    assert_eq!(
        mapped(&entry).0.values,
        [
            1.5, 110.0, 2100.0, 9900.0, -21.0, 2.1, 1.1, 101.0, 0.5, -22.0, 2.2, 1.2, 102.0, -0.5, -23.0, 2.3, 1.3, 103.0, 1.5, -24.0, 2.4,
            1.4, 104.0, -1.5, -7.0, -2.0, 3.0, 600.0, 1.0,
        ]
    );
}

#[test]
fn audition_multiband_defaults_map_onto_ours() {
    let entry = parsed(&multiband_xml(&audition_multiband()));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(*settings, EffectSettings::of(EffectKind::Multiband));
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn the_multiband_brickwall_option_imports_as_its_limiter_mode() {
    for brickwall in [0.0, 1.0] {
        let mut floats = audition_multiband();
        floats[57] = brickwall;

        let entry = parsed(&multiband_xml(&floats));
        let (settings, _) = mapped(&entry);

        assert_eq!(settings.values[28], brickwall);
        assert_eq!(settings.multiband().limiter.brickwall, brickwall == 1.0);
    }
}

#[test]
fn multiband_bypass_solo_and_limiter_bypass_land_in_bands_on() {
    let mut floats = audition_multiband();
    floats[25] = 1.0;
    floats[30] = 1.0;
    floats[52] = 1.0;

    let entry = parsed(&multiband_xml(&floats));

    let (settings, unmapped) = mapped(&entry);
    assert_eq!(settings.bands_on, [true, false, true, true, false, false, true, false, false]);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn a_multiband_value_past_our_range_is_reported_only_for_a_part_that_is_on() {
    let mut floats = fhd_multiband();
    floats[0] = 30.0;
    floats[33] = 10.0;
    floats[1] = -90.0;
    floats[6] = 50.0;
    floats[25] = 1.0;
    floats[48] = 5.0;
    floats[50] = 50.0;

    let entry = parsed(&multiband_xml(&floats));

    let (settings, unmapped) = mapped(&entry);
    assert_eq!((settings.values[0], settings.values[1], settings.values[4], settings.values[10]), (18.0, 20.0, -60.0, 30.0));
    assert_eq!((settings.values[25], settings.values[26]), (0.0, 20.0));
    let clamped = |setting, unit, value, used| Unmapped::Clamped { setting, unit, value, used };
    assert_eq!(
        unmapped,
        [
            clamped("output gain", " dB", 30.0, 18.0),
            clamped("crossover low", " Hz", 10.0, 20.0),
            clamped("band 1 threshold", " dB", -90.0, -60.0),
            clamped("limiter margin", " dB", 5.0, 0.0),
            clamped("limiter attack", " ms", 50.0, 20.0),
        ]
    );
}

#[test]
fn a_bypassed_multiband_limiter_does_not_report_its_range() {
    let mut floats = audition_multiband();
    floats[50] = 50.0;
    floats[52] = 1.0;

    let entry = parsed(&multiband_xml(&floats));

    let (settings, unmapped) = mapped(&entry);
    assert_eq!(settings.values[26], 20.0);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn a_malformed_multiband_chunk_is_kept() {
    let floats = fhd_multiband();
    let mut extra = multiband_bytes(104, &floats);
    extra.push(0);
    let mut header = multiband_bytes(104, &floats);
    header[2] = b'N';
    let mut nan = floats.clone();
    nan[3] = f32::NAN;
    let mut infinite = floats.clone();
    infinite[90] = f32::INFINITY;
    let cases = [
        ("extra byte", extra),
        ("count disagrees with length", multiband_bytes(103, &floats)),
        ("short count", multiband_bytes(57, &floats[..57])),
        ("header", header),
        ("nan", multiband_bytes(104, &nan)),
        ("infinity", multiband_bytes(104, &infinite)),
        ("truncated header", MULTIBAND_HEADER.to_vec()),
    ];
    for (case, bytes) in cases {
        let entry = parsed(&multiband_chunk_xml(&bytes));
        assert!(matches!(entry.effect, SlotImport::Kept { decoded: None, .. }), "{case}");
    }
}

#[test]
fn the_shortest_multiband_chunk_we_read_maps() {
    let entry = parsed(&multiband_xml(&fhd_multiband()[..58]));

    assert_eq!(mapped(&entry).0.values, FHD_SETTINGS);
}

pub(crate) const DADS_DEESSER: [f32; 7] = [-26.288, 100.0, 100.0, 6_828.4, 6_744.42, 0.0, 1.0];

fn deesser_chunk(fields: &[f32], count: u32) -> Vec<u8> {
    let mut bytes = vec![0x04, 0x20];
    bytes.extend(b"nafetS");
    bytes.extend(count.to_le_bytes());
    fields.iter().for_each(|v| bytes.extend(v.to_le_bytes()));
    bytes
}

fn deesser_slot(bytes: &[u8]) -> String {
    format!(
        r#"<slot powered="true" slotIndex="4"><component componentID="{DEESSER}" name="DeEsser" presetName="(Custom)"><presetChunkData><![CDATA[{}]]></presetChunkData></component></slot>"#,
        STANDARD.encode(bytes)
    )
}

pub(crate) fn deesser_xml(fields: [f32; 7]) -> String {
    deesser_slot(&deesser_chunk(&fields, 7))
}

#[test]
fn dads_deesser_becomes_ours_with_no_notes() {
    let entry = parsed(&deesser_xml(DADS_DEESSER));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.kind, EffectKind::DeEsser);
    assert_eq!(settings.values, [-26.288, 6_828.4, 6_744.42, 0.0]);
    assert_eq!(settings.choice, 1);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn a_broadband_deesser_that_outputs_only_the_sibilance_carries_both_switches() {
    let entry = parsed(&deesser_xml([-30.0, 100.0, 100.0, 5_000.0, 3_000.0, 1.0, 0.0]));

    let settings = mapped(&entry).0;

    assert_eq!((settings.values[3], settings.choice), (1.0, 0));
    let d = settings.deesser();
    assert!(d.sibilance_only && d.mode == crate::DeEssMode::Broadband);
}

#[test]
fn deesser_values_past_audition_ranges_are_clamped_and_other_timing_reported() {
    let entry = parsed(&deesser_xml([-90.0, 1.0, 100.0, 15_000.0, 50.0, 0.0, 1.0]));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.values, [-80.0, 12_000.0, 100.0, 0.0]);
    let clamped = |setting, unit, value, used| Unmapped::Clamped { setting, unit, value, used };
    assert_eq!(
        unmapped,
        [
            Unmapped::Feature("DeEsser attack and release"),
            clamped("DeEsser threshold", " dB", -90.0, -80.0),
            clamped("DeEsser center frequency", " Hz", 15_000.0, 12_000.0),
            clamped("DeEsser bandwidth", " Hz", 50.0, 100.0),
        ]
    );
}

#[test]
fn a_deesser_chunk_that_is_not_seven_finite_floats_is_kept() {
    let mut long = deesser_chunk(&DADS_DEESSER, 7);
    long.push(0);
    let mut not_finite = DADS_DEESSER;
    not_finite[3] = f32::NAN;
    let mut foreign = deesser_chunk(&DADS_DEESSER, 7);
    foreign[2..8].copy_from_slice(b"other!");
    for bytes in [long, foreign, deesser_chunk(&DADS_DEESSER[..6], 6), deesser_chunk(&DADS_DEESSER[..6], 7), deesser_chunk(&not_finite, 7)]
    {
        let entry = parsed(&deesser_slot(&bytes));
        assert!(matches!(entry.effect, SlotImport::Kept { decoded: None, .. }), "{bytes:?}");
    }
}

pub(crate) struct MasteringChunk {
    pub bands: [([f32; 3], bool); 3],
    pub amounts: [f32; 5],
    pub mode: u8,
}

pub(crate) const FHD_MASTERING: MasteringChunk = MasteringChunk {
    bands: [([30.0, 0.0, 12.0], false), ([617.0, 2.8, 0.9], true), ([8747.0, -1.1, 12.0], true)],
    amounts: [25.0, 60.0, 25.0, 45.0, 0.0],
    mode: 1,
};

pub(crate) const FHD_MASTERING_SETTINGS: [f32; 14] = [30.0, 0.0, 12.0, 617.0, 2.8, 0.9, 8747.0, -1.1, 12.0, 25.0, 25.0, 60.0, 45.0, 0.0];

const AUDITION_MASTERING: MasteringChunk = MasteringChunk {
    bands: [([30.0, 0.0, 6.0], false), ([780.0, 0.0, 1.0], true), ([12_000.0, 0.0, 6.0], true)],
    amounts: [0.0; 5],
    mode: 2,
};

fn mastering_bytes(m: &MasteringChunk) -> Vec<u8> {
    let mut bytes = vec![0x07, 0x20];
    bytes.extend(b"nafetS");
    bytes.extend(18u32.to_le_bytes());
    bytes.extend([1, 0, 0, 0]);
    for (values, on) in m.bands {
        values.iter().for_each(|v| bytes.extend(v.to_le_bytes()));
        bytes.push(u8::from(on));
    }
    m.amounts.iter().for_each(|v| bytes.extend(v.to_le_bytes()));
    bytes.extend([m.mode, 0, 0, 0]);
    bytes
}

fn mastering_slot(bytes: &[u8]) -> String {
    format!(
        r#"<slot powered="true" slotIndex="2"><component componentID="{MASTERING}" name="Mastering" presetName="FHD 02"><presetChunkData><![CDATA[{}]]></presetChunkData></component></slot>"#,
        STANDARD.encode(bytes)
    )
}

pub(crate) fn mastering_xml(m: &MasteringChunk) -> String {
    mastering_slot(&mastering_bytes(m))
}

#[test]
fn dads_mastering_maps_exactly_without_notes() {
    let entry = parsed(&mastering_xml(&FHD_MASTERING));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.kind, EffectKind::Mastering);
    assert_eq!(settings.values, FHD_MASTERING_SETTINGS);
    assert_eq!(settings.bands_on[..3], [false, true, true]);
    assert_eq!(settings.choice, 1);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn audition_mastering_defaults_map_onto_ours() {
    let entry = parsed(&mastering_xml(&AUDITION_MASTERING));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(*settings, EffectSettings::of(EffectKind::Mastering));
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn every_exciter_mode_byte_maps_onto_its_choice() {
    for mode in 0..3u8 {
        let entry = parsed(&mastering_xml(&MasteringChunk { mode, ..FHD_MASTERING }));

        assert_eq!(mapped(&entry).0.choice, usize::from(mode));
    }
}

#[test]
fn mastering_values_past_audition_ranges_are_clamped_and_reported_only_for_bands_that_are_on() {
    let chunk = MasteringChunk {
        bands: [([10.0, 20.0, 0.1], false), ([30_000.0, -40.0, 20.0], true), ([8747.0, -1.1, 12.0], true)],
        amounts: [150.0, -120.0, -5.0, 101.0, 20.0],
        mode: 0,
    };
    let entry = parsed(&mastering_xml(&chunk));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.values, [20.0, 15.0, 0.2, 20_000.0, -30.0, 12.0, 8747.0, -1.1, 12.0, 100.0, 0.0, -100.0, 100.0, 15.0]);
    let clamped = |setting, unit, value, used| Unmapped::Clamped { setting, unit, value, used };
    assert_eq!(
        unmapped,
        [
            clamped("Mastering peak frequency", " Hz", 30_000.0, 20_000.0),
            clamped("Mastering peak gain", " dB", -40.0, -30.0),
            clamped("Mastering peak Q", "", 20.0, 12.0),
            clamped("Mastering reverb amount", "%", 150.0, 100.0),
            clamped("Mastering exciter amount", "%", -5.0, 0.0),
            clamped("Mastering widener", "%", -120.0, -100.0),
            clamped("Mastering loudness maximizer amount", "%", 101.0, 100.0),
            clamped("Mastering output gain", " dB", 20.0, 15.0),
        ]
    );
}

#[test]
fn a_malformed_mastering_chunk_is_kept() {
    let good = mastering_bytes(&FHD_MASTERING);
    let mut long = good.clone();
    long.push(0);
    let mut foreign = good.clone();
    foreign[2..8].copy_from_slice(b"other!");
    let mut count = good.clone();
    count[8] = 17;
    let mut nan = good.clone();
    nan[33..37].copy_from_slice(&f32::NAN.to_le_bytes());
    let invalid_mode = mastering_bytes(&MasteringChunk { mode: 3, ..FHD_MASTERING });
    let cases =
        [("long", long), ("short", good[..78].to_vec()), ("header", foreign), ("count", count), ("nan", nan), ("mode", invalid_mode)];
    for (case, bytes) in cases {
        let entry = parsed(&mastering_slot(&bytes));
        assert!(matches!(entry.effect, SlotImport::Kept { decoded: None, .. }), "{case}");
    }
}

pub(crate) const DADS_DEREVERB: [f32; 7] = [0.1541, 0.244, 0.0, 0.5, 0.0, 0.0, 4_998_095.0];
const DEREVERB_BLOB: usize = 300;

fn dereverb_chunk(fields: &[f32], count: u32, blob: usize) -> Vec<u8> {
    let mut bytes = vec![0x02, 0x20];
    bytes.extend(b"nafetS");
    bytes.extend(count.to_le_bytes());
    fields.iter().for_each(|v| bytes.extend(v.to_le_bytes()));
    bytes.extend((0..blob).map(|i| i as u8));
    bytes
}

fn dereverb_slot(bytes: &[u8]) -> String {
    format!(
        r#"<slot powered="true" slotIndex="0"><component componentID="{DEREVERB}" name="DeReverb" presetName="(Custom)"><presetChunkData><![CDATA[{}]]></presetChunkData></component></slot>"#,
        STANDARD.encode(bytes)
    )
}

pub(crate) fn dereverb_xml(fields: [f32; 7]) -> String {
    dereverb_slot(&dereverb_chunk(&fields, 7, DEREVERB_BLOB))
}

#[test]
fn dads_dereverb_becomes_ours_with_no_notes() {
    let entry = parsed(&dereverb_xml(DADS_DEREVERB));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.kind, EffectKind::DeReverb);
    assert!(settings.values.iter().zip([15.41, 0.0, 0.0]).all(|(v, w)| (v - w).abs() < 1e-4), "{:?}", settings.values);
    assert_eq!(settings.choice, 1);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn a_fresh_audition_dereverb_with_six_floats_and_auto_gain_imports() {
    let entry = parsed(&dereverb_slot(&dereverb_chunk(&[0.8, 0.0, 1.0, 0.0, 0.0, 0.0], 7, 0)));

    let (settings, unmapped) = mapped(&entry);

    assert_eq!(settings.kind, EffectKind::DeReverb);
    assert!(settings.values.iter().zip([80.0, 0.0, 1.0]).all(|(v, w)| (v - w).abs() < 1e-4), "{:?}", settings.values);
    assert_eq!(settings.choice, crate::DeReverbFocus::None as usize);
    assert!(unmapped.is_empty(), "{unmapped:?}");
}

#[test]
fn each_stored_dereverb_focus_maps_onto_the_focus_it_sounds_like() {
    use crate::DeReverbFocus::{High, InverseMid, Low, Mid, None};
    for (stored, focus) in [(0.0, None), (0.25, High), (0.5, Low), (0.75, InverseMid), (1.0, Mid)] {
        let mut fields = DADS_DEREVERB;
        fields[3] = stored;

        let entry = parsed(&dereverb_xml(fields));

        assert_eq!(mapped(&entry).0.choice, focus as usize, "{stored}");
    }
}

#[test]
fn dereverb_values_past_audition_ranges_are_clamped_and_reported() {
    let mut fields = DADS_DEREVERB;
    fields[0] = 1.25;
    fields[3] = 1.3;

    let entry = parsed(&dereverb_xml(fields));

    let (settings, unmapped) = mapped(&entry);
    assert_eq!((settings.values[0], settings.choice), (100.0, crate::DeReverbFocus::Mid as usize));
    let clamped = |setting, unit, value, used| Unmapped::Clamped { setting, unit, value, used };
    assert_eq!(unmapped, [clamped("DeReverb amount", "%", 125.0, 100.0), clamped("DeReverb processing focus", "", 1.3, 1.0)]);
}

#[test]
fn a_malformed_dereverb_chunk_is_kept() {
    let mut foreign = dereverb_chunk(&DADS_DEREVERB, 7, DEREVERB_BLOB);
    foreign[2..8].copy_from_slice(b"other!");
    let mut not_finite = DADS_DEREVERB;
    not_finite[3] = f32::INFINITY;
    let cases = [
        ("header", foreign),
        ("count", dereverb_chunk(&DADS_DEREVERB[..6], 6, DEREVERB_BLOB)),
        ("truncated", dereverb_chunk(&DADS_DEREVERB[..5], 7, 0)),
        ("not finite", dereverb_chunk(&not_finite, 7, DEREVERB_BLOB)),
    ];
    for (case, bytes) in cases {
        let entry = parsed(&dereverb_slot(&bytes));
        assert!(matches!(entry.effect, SlotImport::Kept { decoded: None, .. }), "{case}");
    }
}

#[test]
fn only_a_named_audition_preset_is_kept() {
    let names = ["", "(Default)", "(Custom)", "Great Hall"].map(named_preset);
    assert_eq!(names, [None, None, None, Some("Great Hall".to_string())]);
}

fn amplify_xml(link: f32, gains: [f32; 2]) -> String {
    let raw = |db: f32| (db + 96.0) / 144.0;
    let mut values = vec![0.0625, link];
    values.extend([raw(gains[0]), raw(gains[1])]);
    values.extend([raw(gains[0]); 30]);
    values.push(1.0);
    let params: String = values.iter().enumerate().map(|(i, v)| format!(r#"<parameter index="{i}" parameterValue="{v}"/>"#)).collect();
    format!(
        r#"<slot powered="true" slotIndex="0"><component componentID="f14fee7d-fe5f-4202-b790-f53209e56411" name="Amplify" presetName="(Custom)">{params}</component></slot>"#
    )
}

#[test]
fn an_audition_amplify_imports_its_left_and_right_gains_and_link() {
    for (link, gains) in [(1.0, [6.0, 6.0]), (0.0, [-10.0, 3.0]), (1.0, [-96.0, 48.0])] {
        let entry = parsed(&amplify_xml(link, gains));

        let (settings, unmapped) = mapped(&entry);

        assert_eq!(settings.kind, EffectKind::Amplify);
        assert_close(&settings.values, &[gains[0], gains[1], link]);
        assert!(unmapped.is_empty(), "{unmapped:?}");
    }
}
