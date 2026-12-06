use super::presets::{damaged, foreign};
use super::{PluginError, PluginState};

const HEADER: &[u8; 4] = b"VST3";
const LIST: &[u8; 4] = b"List";
const COMPONENT: &[u8; 4] = b"Comp";
const CONTROLLER: &[u8; 4] = b"Cont";
const VERSION: i32 = 1;
const CLASS: usize = 32;
const HEADER_SIZE: usize = 8 + CLASS + 8;
const ENTRY: usize = 4 + 8 + 8;

fn int64(value: usize) -> [u8; 8] {
    i64::try_from(value).unwrap_or(i64::MAX).to_le_bytes()
}

fn slice(bytes: &[u8], start: usize, len: usize) -> Result<&[u8], PluginError> {
    bytes.get(start..start.checked_add(len).ok_or_else(damaged)?).ok_or_else(damaged)
}

fn offset(bytes: &[u8], at: usize) -> Result<usize, PluginError> {
    let value = i64::from_le_bytes(slice(bytes, at, 8)?.try_into().map_err(|_| damaged())?);
    usize::try_from(value).map_err(|_| damaged())
}

pub(super) fn encode(class_id: &str, state: &PluginState) -> Vec<u8> {
    let chunks: Vec<(&[u8; 4], &[u8])> = [(COMPONENT, &state.component), (CONTROLLER, &state.controller)]
        .into_iter()
        .filter(|(id, data)| *id == COMPONENT || !data.is_empty())
        .map(|(id, data)| (id, data.as_slice()))
        .collect();
    let mut class = [0u8; CLASS];
    let id = class_id.as_bytes();
    class[..id.len().min(CLASS)].copy_from_slice(&id[..id.len().min(CLASS)]);
    let mut bytes = HEADER.to_vec();
    bytes.extend(VERSION.to_le_bytes());
    bytes.extend(class);
    bytes.extend(int64(HEADER_SIZE + chunks.iter().map(|(_, data)| data.len()).sum::<usize>()));
    let mut entries = Vec::new();
    for (id, data) in &chunks {
        entries.extend(id.as_slice());
        entries.extend(int64(bytes.len()));
        entries.extend(int64(data.len()));
        bytes.extend(*data);
    }
    bytes.extend(LIST);
    bytes.extend(i32::try_from(chunks.len()).unwrap_or(i32::MAX).to_le_bytes());
    bytes.extend(entries);
    bytes
}

pub(super) fn decode(bytes: &[u8], class_id: &str) -> Result<PluginState, PluginError> {
    if slice(bytes, 0, 4)? != HEADER {
        return Err(damaged());
    }
    if !slice(bytes, 8, CLASS)?.eq_ignore_ascii_case(class_id.as_bytes()) {
        return Err(foreign());
    }
    let list = offset(bytes, 8 + CLASS)?;
    if slice(bytes, list, 4)? != LIST {
        return Err(damaged());
    }
    let count = usize::try_from(i32::from_le_bytes(slice(bytes, list + 4, 4)?.try_into().map_err(|_| damaged())?))
        .map_err(|_| damaged())?;
    let entries = slice(bytes, list + 8, count.checked_mul(ENTRY).ok_or_else(damaged)?)?;
    let mut state = PluginState::default();
    let mut component = false;
    for entry in entries.as_chunks::<ENTRY>().0 {
        let data = slice(bytes, offset(entry, 4)?, offset(entry, 12)?)?.to_vec();
        match &entry[..4] {
            id if id == COMPONENT => (component, state.component) = (true, data),
            id if id == CONTROLLER => state.controller = data,
            _ => {}
        }
    }
    if component { Ok(state) } else { Err(damaged()) }
}

#[cfg(test)]
#[path = "vstpreset_tests.rs"]
mod tests;
