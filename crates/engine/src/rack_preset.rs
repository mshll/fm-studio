use crate::Rack;
use crate::session_file::{SessionError, SlotJson, rack, rack_json};
use serde::{Deserialize, Serialize};
use std::io;

const FORMAT: &str = "fm-studio-rack-preset";
const VERSION: u32 = 1;
const OWNER: &str = "the preset";

#[derive(Serialize, Deserialize)]
struct PresetJson {
    format: String,
    version: u32,
    slots: Vec<SlotJson>,
    #[serde(default)]
    output_db: f32,
}

pub fn write_rack_preset(rack: &Rack) -> io::Result<Vec<u8>> {
    let preset = PresetJson { format: FORMAT.into(), version: VERSION, slots: rack_json(rack), output_db: rack.output_db };
    serde_json::to_vec_pretty(&preset).map_err(io::Error::other)
}

pub fn read_rack_preset(bytes: &[u8]) -> io::Result<Rack> {
    let damaged = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
    let preset: PresetJson = serde_json::from_slice(bytes).map_err(|e| damaged(format!("the rack preset is damaged: {e}")))?;
    if preset.format != FORMAT || preset.version != VERSION {
        return Err(damaged("the file is not an FM Studio rack preset".into()));
    }
    rack(preset.slots, preset.output_db, OWNER).map_err(|e| match e {
        SessionError::Parse(why) => damaged(why),
        other => damaged(other.to_string()),
    })
}

#[cfg(test)]
#[path = "rack_preset_tests.rs"]
mod tests;
