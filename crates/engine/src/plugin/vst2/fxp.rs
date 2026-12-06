use super::super::PluginError;
use super::super::presets::{damaged, foreign};

const ROOT: &[u8; 4] = b"CcnK";
const PARAMETERS: &[u8; 4] = b"FxCk";
const CHUNK: &[u8; 4] = b"FPCh";
const VERSION: i32 = 1;
const NAME: usize = 28;
const HEADER: usize = 28 + NAME;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Content {
    Parameters(Vec<f32>),
    Chunk(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Program {
    pub(super) id: i32,
    pub(super) version: i32,
    pub(super) parameters: i32,
    pub(super) name: String,
    pub(super) content: Content,
}

fn word(bytes: &[u8], at: usize) -> Option<[u8; 4]> {
    bytes.get(at..at.checked_add(4)?)?.try_into().ok()
}

fn count(value: usize) -> [u8; 4] {
    i32::try_from(value).unwrap_or(i32::MAX).to_be_bytes()
}

fn slice(bytes: &[u8], start: usize, len: usize) -> Result<&[u8], PluginError> {
    bytes.get(start..start.checked_add(len).ok_or_else(damaged)?).ok_or_else(damaged)
}

impl Program {
    pub(super) fn encode(&self) -> Vec<u8> {
        let (magic, parameters, body) = match &self.content {
            Content::Parameters(values) => {
                (PARAMETERS, count(values.len()), values.iter().flat_map(|v| v.to_be_bytes()).collect())
            }
            Content::Chunk(chunk) => (CHUNK, self.parameters.to_be_bytes(), [count(chunk.len()).as_slice(), chunk].concat()),
        };
        let mut name = [0u8; NAME];
        let text = self.name.as_bytes();
        let kept = text.len().min(NAME - 1);
        name[..kept].copy_from_slice(&text[..kept]);
        let mut bytes = ROOT.to_vec();
        bytes.extend(count(HEADER - 8 + body.len()));
        bytes.extend(magic);
        bytes.extend(VERSION.to_be_bytes());
        bytes.extend(self.id.to_be_bytes());
        bytes.extend(self.version.to_be_bytes());
        bytes.extend(parameters);
        bytes.extend(name);
        bytes.extend(body);
        bytes
    }

    pub(super) fn decode(bytes: &[u8], id: i32) -> Result<Program, PluginError> {
        let int = |at: usize| word(bytes, at).map(i32::from_be_bytes).ok_or_else(damaged);
        let magic = word(bytes, 8);
        if word(bytes, 0) != Some(*ROOT) || magic != Some(*PARAMETERS) && magic != Some(*CHUNK) {
            return Err(damaged());
        }
        if int(16)? != id {
            return Err(foreign());
        }
        let parameters = int(24)?;
        let name = slice(bytes, 28, NAME)?;
        let end = name.iter().position(|&b| b == 0).unwrap_or(NAME);
        let size = |n: i32, unit: usize| usize::try_from(n).ok().and_then(|n| n.checked_mul(unit)).ok_or_else(damaged);
        let content = if magic == Some(*PARAMETERS) {
            let body = slice(bytes, HEADER, size(parameters, 4)?)?;
            Content::Parameters(body.as_chunks::<4>().0.iter().copied().map(f32::from_be_bytes).collect())
        } else {
            Content::Chunk(slice(bytes, HEADER + 4, size(int(HEADER)?, 1)?)?.to_vec())
        };
        Ok(Program {
            id,
            version: int(20)?,
            parameters,
            name: String::from_utf8_lossy(&name[..end]).into_owned(),
            content,
        })
    }
}

#[cfg(test)]
#[path = "fxp_tests.rs"]
mod tests;
