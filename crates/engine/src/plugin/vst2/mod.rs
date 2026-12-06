use super::{PluginError, PluginInfo, PluginState, Precheck, ProcessMode, Waker};
use crate::Planar;
use std::path::Path;

fn unavailable() -> PluginError {
    PluginError::Unsupported("VST2 plugins are not supported yet".into())
}

pub(super) fn precheck(_path: &Path) -> Precheck {
    Precheck::Skip
}

pub(super) fn scan(_path: &Path) -> Result<Vec<PluginInfo>, PluginError> {
    Err(unavailable())
}

pub(super) fn load(
    _path: &Path,
    _class_id: &str,
    _mode: ProcessMode,
    _rate: u32,
    _channels: usize,
    _max_block: usize,
) -> Result<(Processor, Control), PluginError> {
    Err(unavailable())
}

pub(super) enum Processor {}

impl Processor {
    pub(super) fn latency(&self) -> u64 {
        match *self {}
    }

    pub(super) fn reset(&mut self) {
        match *self {}
    }

    pub(super) fn process(&mut self, _block: &mut Planar) {
        match *self {}
    }
}

pub(super) enum Control {}

impl Control {
    pub(super) fn info(&self) -> &PluginInfo {
        match *self {}
    }

    pub(super) fn latency(&self) -> u64 {
        match *self {}
    }

    pub(super) fn state(&mut self) -> Result<PluginState, PluginError> {
        match *self {}
    }

    pub(super) fn set_state(&mut self, _state: &PluginState) -> Result<(), PluginError> {
        match *self {}
    }

    pub(super) fn set_parameter(&mut self, _id: u32, _normalized: f64) {
        match *self {}
    }

    pub(super) fn take_edited(&self) -> bool {
        match *self {}
    }

    pub(super) fn set_edit_waker(&mut self, _wake: Waker) {
        match *self {}
    }

    pub(super) fn has_editor(&self) -> bool {
        match *self {}
    }

    pub(super) fn open_editor(&mut self, _title: &str) -> Result<(), PluginError> {
        match *self {}
    }

    pub(super) fn close_editor(&mut self) {
        match *self {}
    }

    pub(super) fn editor_open(&self) -> bool {
        match *self {}
    }
}
