use super::*;

const CLASS_ID: &str = "464D53747564696F5465737446696C74";

fn state() -> PluginState {
    PluginState { component: vec![1, 2, 3], controller: vec![4, 5] }
}

#[test]
fn a_preset_has_the_sdk_layout() {
    let mut fixture = b"VST3".to_vec();
    fixture.extend([1, 0, 0, 0]);
    fixture.extend(CLASS_ID.as_bytes());
    fixture.extend(53i64.to_le_bytes());
    fixture.extend([1, 2, 3, 4, 5]);
    fixture.extend(b"List");
    fixture.extend(2i32.to_le_bytes());
    fixture.extend(b"Comp");
    fixture.extend(48i64.to_le_bytes());
    fixture.extend(3i64.to_le_bytes());
    fixture.extend(b"Cont");
    fixture.extend(51i64.to_le_bytes());
    fixture.extend(2i64.to_le_bytes());

    assert_eq!(encode(CLASS_ID, &state()), fixture);
    assert_eq!(decode(&fixture, CLASS_ID), Ok(state()));
}

#[test]
fn a_preset_without_controller_settings_has_only_the_component_chunk() {
    let only = PluginState { component: vec![9], controller: Vec::new() };

    let encoded = encode(CLASS_ID, &only);

    assert_eq!(&encoded[encoded.len() - 28..encoded.len() - 20], b"List\x01\0\0\0");
    assert_eq!(decode(&encoded, CLASS_ID), Ok(only));
}

#[test]
fn the_class_id_matches_without_regard_to_case() {
    assert_eq!(decode(&encode(CLASS_ID, &state()), &CLASS_ID.to_lowercase()), Ok(state()));
}

#[test]
fn a_preset_for_another_plugin_is_refused() {
    let other = "00000000000000000000000000000000";

    assert_eq!(decode(&encode(other, &state()), CLASS_ID), Err(foreign()));
}

#[test]
fn a_truncated_or_unknown_file_is_refused() {
    let encoded = encode(CLASS_ID, &state());
    let mut wrong = encoded.clone();
    wrong[..4].copy_from_slice(b"VST2");

    for cut in [0, 4, 40, 47, 52, 60, encoded.len() - 1] {
        assert_eq!(decode(&encoded[..cut], CLASS_ID), Err(damaged()), "cut at {cut}");
    }
    assert_eq!(decode(&wrong, CLASS_ID), Err(damaged()));
}

#[test]
fn a_chunk_reaching_past_the_end_is_refused() {
    let mut encoded = encode(CLASS_ID, &state());
    let size = encoded.len() - 8;
    encoded[size..].copy_from_slice(&i64::MAX.to_le_bytes());

    assert_eq!(decode(&encoded, CLASS_ID), Err(damaged()));
}

#[test]
fn a_preset_without_component_settings_is_refused() {
    let mut encoded = encode(CLASS_ID, &state());
    let first = encoded.len() - 40;
    encoded[first..first + 4].copy_from_slice(b"Info");

    assert_eq!(decode(&encoded, CLASS_ID), Err(damaged()));
}
