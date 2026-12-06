const CHUNK: &[u8; 4] = b"V2CK";
const PARAMETERS: &[u8; 4] = b"V2PM";

#[derive(Debug, PartialEq)]
pub(super) enum Saved {
    Chunk(Vec<u8>),
    Parameters { program: i32, values: Vec<f32> },
}

pub(super) fn encode(saved: &Saved) -> Vec<u8> {
    match saved {
        Saved::Chunk(chunk) => [CHUNK.as_slice(), chunk].concat(),
        Saved::Parameters { program, values } => {
            let count = u32::try_from(values.len()).unwrap_or(u32::MAX);
            let mut bytes = [PARAMETERS.as_slice(), &program.to_le_bytes(), &count.to_le_bytes()].concat();
            bytes.extend(values.iter().flat_map(|v| v.to_le_bytes()));
            bytes
        }
    }
}

fn word(bytes: &[u8], at: usize) -> Option<[u8; 4]> {
    bytes.get(at..at + 4)?.try_into().ok()
}

pub(super) fn decode(bytes: &[u8]) -> Option<Saved> {
    let (tag, body) = bytes.split_at_checked(4)?;
    if tag == CHUNK {
        return Some(Saved::Chunk(body.to_vec()));
    }
    if tag != PARAMETERS {
        return None;
    }
    let program = i32::from_le_bytes(word(body, 0)?);
    let count = usize::try_from(u32::from_le_bytes(word(body, 4)?)).ok()?;
    let (values, rest) = body.get(8..)?.as_chunks::<4>();
    if !rest.is_empty() || values.len() != count {
        return None;
    }
    Some(Saved::Parameters { program, values: values.iter().copied().map(f32::from_le_bytes).collect() })
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
