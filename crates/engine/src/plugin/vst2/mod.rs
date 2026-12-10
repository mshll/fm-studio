#[cfg(target_os = "windows")]
mod abi;
#[cfg(target_os = "windows")]
mod api;
#[cfg(target_os = "windows")]
mod callback;
#[cfg(target_os = "windows")]
mod control;
#[cfg(target_os = "windows")]
mod effect;
#[cfg(target_os = "windows")]
mod fxp;
#[cfg(target_os = "windows")]
mod pe;
#[cfg(target_os = "windows")]
mod processor;
#[cfg(target_os = "windows")]
mod state;

#[cfg(target_os = "windows")]
pub(super) use api::{load, scan};
#[cfg(target_os = "windows")]
pub(super) use control::Control;
#[cfg(target_os = "windows")]
pub(super) use pe::precheck;
#[cfg(target_os = "windows")]
pub(super) use processor::Processor;

#[cfg(not(target_os = "windows"))]
pub(super) use unsupported::{Control, Processor, load, precheck, scan};

#[cfg(all(test, target_os = "windows"))]
pub(crate) mod test_effect;

#[cfg(all(test, target_os = "windows"))]
#[path = "vst2_tests.rs"]
mod tests;

#[cfg(not(target_os = "windows"))]
mod unsupported {
    use super::super::{EditorParent, PluginError, PluginInfo, PluginParameter, PluginState, Precheck, ProcessMode, Waker};
    use crate::Planar;
    use std::path::Path;

    fn unavailable() -> PluginError {
        PluginError::Unsupported("VST2 plugins work only on Windows".into())
    }

    pub(in super::super) fn precheck(_path: &Path) -> Precheck {
        Precheck::Skip
    }

    pub(in super::super) fn scan(_path: &Path) -> Result<Vec<PluginInfo>, PluginError> {
        Err(unavailable())
    }

    pub(in super::super) fn load(
        _path: &Path,
        _class_id: &str,
        _mode: ProcessMode,
        _rate: u32,
        _channels: usize,
        _max_block: usize,
    ) -> Result<(Processor, Control), PluginError> {
        Err(unavailable())
    }

    pub(in super::super) enum Processor {}

    impl Processor {
        pub(in super::super) fn latency(&self) -> u64 {
            match *self {}
        }

        pub(in super::super) fn reset(&mut self) {
            match *self {}
        }

        pub(in super::super) fn process(&mut self, _block: &mut Planar) {
            match *self {}
        }
    }

    pub(in super::super) enum Control {}

    impl Control {
        pub(in super::super) fn info(&self) -> &PluginInfo {
            match *self {}
        }

        pub(in super::super) fn latency(&self) -> u64 {
            match *self {}
        }

        pub(in super::super) fn state(&mut self) -> Result<PluginState, PluginError> {
            match *self {}
        }

        pub(in super::super) fn set_state(&mut self, _state: &PluginState) -> Result<(), PluginError> {
            match *self {}
        }

        pub(in super::super) fn set_parameter(&mut self, _id: u32, _normalized: f64) {
            match *self {}
        }

        pub(in super::super) fn parameters(&self) -> Vec<PluginParameter> {
            match *self {}
        }

        pub(in super::super) fn read_parameter(&self, _parameter: &mut PluginParameter) {
            match *self {}
        }

        pub(in super::super) fn mark_edited(&self) {
            match *self {}
        }

        pub(in super::super) fn take_edited(&self) -> bool {
            match *self {}
        }

        pub(in super::super) fn set_edit_waker(&mut self, _wake: Waker) {
            match *self {}
        }

        pub(in super::super) fn has_editor(&self) -> bool {
            match *self {}
        }

        pub(in super::super) fn open_editor(&mut self, _parent: EditorParent) -> Result<(i32, i32), PluginError> {
            match *self {}
        }

        pub(in super::super) fn editor_size(&self) -> Option<(i32, i32)> {
            match *self {}
        }

        pub(in super::super) fn take_editor_resized(&self) -> Option<(i32, i32)> {
            match *self {}
        }

        pub(in super::super) fn close_editor(&mut self) {
            match *self {}
        }

        pub(in super::super) fn clear_tail(&self) {
            match *self {}
        }

        pub(in super::super) fn editor_open(&self) -> bool {
            match *self {}
        }

        pub(in super::super) fn factory_presets(&self) -> Vec<String> {
            match *self {}
        }

        pub(in super::super) fn load_factory_preset(&mut self, _index: usize) -> Result<(), PluginError> {
            match *self {}
        }

        pub(in super::super) fn save_preset(&mut self) -> Result<Vec<u8>, PluginError> {
            match *self {}
        }

        pub(in super::super) fn load_preset(&mut self, _bytes: &[u8]) -> Result<(), PluginError> {
            match *self {}
        }
    }
}
