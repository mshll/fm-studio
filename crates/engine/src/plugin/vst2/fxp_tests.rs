use super::*;

const ID: i32 = i32::from_be_bytes(*b"FMsG");

fn parameters() -> Program {
    Program {
        id: ID,
        version: 0x0001_0203,
        parameters: 2,
        name: "Init".into(),
        content: Content::Parameters(vec![0.5, 0.25]),
    }
}

fn chunk() -> Program {
    Program { id: ID, version: 7, parameters: 3, name: "Warm".into(), content: Content::Chunk(vec![1, 2, 3, 4, 5]) }
}

#[test]
fn a_parameter_program_has_the_sdk_layout() {
    let mut fixture = b"CcnK".to_vec();
    fixture.extend(56i32.to_be_bytes());
    fixture.extend(b"FxCk");
    fixture.extend([0, 0, 0, 1]);
    fixture.extend(b"FMsG");
    fixture.extend([0, 1, 2, 3]);
    fixture.extend([0, 0, 0, 2]);
    fixture.extend(b"Init");
    fixture.extend([0; 24]);
    fixture.extend([0x3F, 0, 0, 0, 0x3E, 0x80, 0, 0]);

    assert_eq!(parameters().encode(), fixture);
    assert_eq!(Program::decode(&fixture, ID), Ok(parameters()));
}

#[test]
fn a_chunk_program_has_the_sdk_layout() {
    let encoded = chunk().encode();

    assert_eq!(&encoded[..12], b"CcnK\0\0\0\x39FPCh");
    assert_eq!(&encoded[24..28], &[0, 0, 0, 3]);
    assert_eq!(&encoded[56..], &[0, 0, 0, 5, 1, 2, 3, 4, 5]);
    assert_eq!(Program::decode(&encoded, ID), Ok(chunk()));
}

#[test]
fn a_long_name_is_cut_to_fit_with_its_terminator() {
    let program = Program { name: "A".repeat(40), ..parameters() };

    let decoded = Program::decode(&program.encode(), ID).expect("decodes");

    assert_eq!(decoded.name, "A".repeat(27));
}

#[test]
fn a_program_for_another_effect_is_refused() {
    assert_eq!(Program::decode(&chunk().encode(), ID + 1), Err(foreign()));
}

#[test]
fn a_truncated_or_unknown_file_is_refused() {
    let encoded = parameters().encode();
    let mut bank = chunk().encode();
    bank[8..12].copy_from_slice(b"FBCh");

    for cut in [0, 8, 30, 56, encoded.len() - 1] {
        assert_eq!(Program::decode(&encoded[..cut], ID), Err(damaged()), "cut at {cut}");
    }
    assert_eq!(Program::decode(&bank, ID), Err(damaged()));
}

#[test]
fn a_chunk_size_past_the_end_is_refused() {
    let mut encoded = chunk().encode();
    encoded[56..60].copy_from_slice(&i32::MAX.to_be_bytes());

    assert_eq!(Program::decode(&encoded, ID), Err(damaged()));
}
