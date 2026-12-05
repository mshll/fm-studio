use crate::{Planar, RackEffect};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginInfo {
    pub path: PathBuf,
    pub class_id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginState {
    pub component: Vec<u8>,
    pub controller: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginError {
    Missing(PathBuf),
    Load(String),
    NoClass(String),
    Setup(String),
    State(String),
    Editor(String),
}

impl fmt::Display for PluginError {
    fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        todo!()
    }
}

impl std::error::Error for PluginError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessMode {
    Realtime,
    Offline,
}

pub fn plugin_dirs() -> Vec<PathBuf> {
    todo!()
}

pub fn find_bundles(_roots: &[PathBuf]) -> Vec<PathBuf> {
    todo!()
}

pub fn scan_bundle(_bundle: &Path) -> Result<Vec<PluginInfo>, PluginError> {
    todo!()
}

pub struct Plugin {}

impl Plugin {
    pub fn load(
        _bundle: &Path,
        _class_id: &str,
        _mode: ProcessMode,
        _rate: u32,
        _channels: usize,
        _max_block: usize,
    ) -> Result<Plugin, PluginError> {
        todo!()
    }

    pub fn info(&self) -> &PluginInfo {
        todo!()
    }

    pub fn latency(&self) -> u64 {
        todo!()
    }

    pub fn state(&mut self) -> Result<PluginState, PluginError> {
        todo!()
    }

    pub fn set_state(&mut self, _state: &PluginState) -> Result<(), PluginError> {
        todo!()
    }

    pub fn split(self) -> (PluginProcessor, PluginControl) {
        todo!()
    }
}

pub struct PluginProcessor {}

impl RackEffect for PluginProcessor {
    fn prepare(&mut self, _rate: u32, _channels: usize, _max_block: usize) {}

    fn latency(&self) -> u64 {
        todo!()
    }

    fn set(&mut self, _settings: &crate::EffectSettings) {}

    fn reset(&mut self) {
        todo!()
    }

    fn process(&mut self, _block: &mut Planar) {
        todo!()
    }
}

pub struct PluginControl {}

impl PluginControl {
    pub fn info(&self) -> &PluginInfo {
        todo!()
    }

    pub fn latency(&self) -> u64 {
        todo!()
    }

    pub fn state(&mut self) -> Result<PluginState, PluginError> {
        todo!()
    }

    pub fn set_state(&mut self, _state: &PluginState) -> Result<(), PluginError> {
        todo!()
    }

    pub fn set_parameter(&mut self, _id: u32, _normalized: f64) {
        todo!()
    }

    pub fn take_edited(&self) -> bool {
        todo!()
    }

    pub fn set_edit_waker(&mut self, _wake: Arc<dyn Fn() + Send + Sync>) {
        todo!()
    }

    pub fn has_editor(&self) -> bool {
        todo!()
    }

    pub fn open_editor(&mut self, _title: &str) -> Result<(), PluginError> {
        todo!()
    }

    pub fn close_editor(&mut self) {
        todo!()
    }

    pub fn editor_open(&self) -> bool {
        todo!()
    }
}
