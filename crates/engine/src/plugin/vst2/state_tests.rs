use super::*;

#[test]
fn a_chunk_round_trips() {
    let saved = Saved::Chunk(vec![1, 2, 3]);

    assert_eq!(decode(&encode(&saved)), Some(saved));
}

#[test]
fn parameters_and_the_program_round_trip() {
    let saved = Saved::Parameters { program: 3, values: vec![0.25, 1.0, 0.0] };

    assert_eq!(decode(&encode(&saved)), Some(saved));
}

#[test]
fn an_unknown_tag_or_wrong_length_is_refused() {
    let mut short = encode(&Saved::Parameters { program: 0, values: vec![0.5, 0.5] });
    short.pop();

    assert_eq!(decode(b"XXXX1234"), None);
    assert_eq!(decode(b"V2"), None);
    assert_eq!(decode(&short), None);
}
