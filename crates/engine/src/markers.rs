use crate::session_file::{MAX_FRAMES, MAX_ID, MAX_RATE, write_atomic};
use crate::{Marker, Session};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

const FORMAT: &str = "fm-studio-markers";
const VERSION: u32 = 1;

impl Session {
    pub fn add_marker(&mut self, at: u64, len: u64) -> u64 {
        let free = |id: &u64| self.markers.iter().all(|m| m.id != *id);
        let id = self.markers.iter().map(|m| m.id).max().map_or(Some(1), |m| m.checked_add(1)).filter(|&id| id <= MAX_ID);
        let id = id.or_else(|| (1..).find(free)).unwrap_or_default();
        let name = (1..)
            .map(|n| format!("Marker {n:02}"))
            .find(|name| self.markers.iter().all(|m| m.name != *name))
            .unwrap_or_default();
        self.markers.push(Marker { id, name, at, len });
        self.sort_markers();
        id
    }

    pub fn rename_marker(&mut self, id: u64, name: &str) {
        let name = name.trim();
        if let Some(m) = self.markers.iter_mut().find(|m| m.id == id)
            && !name.is_empty()
        {
            m.name = name.to_string();
        }
    }

    pub fn remove_marker(&mut self, id: u64) {
        self.markers.retain(|m| m.id != id);
    }

    pub fn move_marker(&mut self, id: u64, at: u64) {
        if let Some(m) = self.markers.iter_mut().find(|m| m.id == id) {
            m.at = at;
            self.sort_markers();
        }
    }

    pub fn marker(&self, id: u64) -> Option<&Marker> {
        self.markers.iter().find(|m| m.id == id)
    }

    pub fn next_marker(&self, after: u64) -> Option<&Marker> {
        self.markers.iter().find(|m| m.at > after)
    }

    pub fn prev_marker(&self, before: u64) -> Option<&Marker> {
        self.markers.iter().rev().find(|m| m.at < before)
    }

    pub(crate) fn sort_markers(&mut self) {
        self.markers.sort_by_key(|m| (m.at, m.id));
    }
}

#[derive(Serialize, Deserialize)]
struct MarkersFile {
    format: String,
    version: u32,
    rate: u32,
    markers: Vec<MarkerJson>,
}

#[derive(Serialize, Deserialize)]
struct MarkerJson {
    name: String,
    at: u64,
    len: u64,
}

pub fn markers_path(audio: &Path) -> PathBuf {
    let mut name = audio.file_name().unwrap_or_default().to_os_string();
    name.push(".fmmarkers");
    audio.with_file_name(name)
}

pub fn read_markers(audio: &Path, rate: u32) -> io::Result<Vec<Marker>> {
    let bytes = match std::fs::read(markers_path(audio)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        result => result?,
    };
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
    let file: MarkersFile = serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
    if file.format != FORMAT {
        return Err(invalid(format!("not a markers file (format \"{}\")", file.format)));
    }
    if file.version != VERSION {
        return Err(invalid(format!("version {} is not supported", file.version)));
    }
    if !(1..=MAX_RATE).contains(&file.rate) {
        return Err(invalid(format!("a rate of {} Hz (1 to {MAX_RATE} Hz are supported)", file.rate)));
    }
    let (to, from) = (u128::from(rate), u128::from(file.rate));
    let scale = |frames: u64| (u128::from(frames) * to + from / 2) / from;
    let mut markers = Vec::with_capacity(file.markers.len());
    for m in file.markers {
        let (at, end) = (scale(m.at), m.at.checked_add(m.len).map(scale));
        let Some(end) = end.filter(|&end| end <= u128::from(MAX_FRAMES)) else {
            return Err(invalid(format!("marker \"{}\" lies past the end of any file", m.name)));
        };
        markers.push(Marker { id: 0, name: m.name, at: at as u64, len: (end - at) as u64 });
    }
    markers.sort_by_key(|m| m.at);
    for (m, id) in markers.iter_mut().zip(1..) {
        m.id = id;
    }
    Ok(markers)
}

pub fn write_markers(audio: &Path, rate: u32, markers: &[Marker]) -> io::Result<()> {
    let path = markers_path(audio);
    if markers.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    }
    let file = MarkersFile {
        format: FORMAT.into(),
        version: VERSION,
        rate,
        markers: markers.iter().map(|m| MarkerJson { name: m.name.clone(), at: m.at, len: m.len }).collect(),
    };
    let json = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
    write_atomic(&path, &json)
}

#[cfg(test)]
#[path = "markers_tests.rs"]
mod tests;
