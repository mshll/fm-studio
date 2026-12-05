use super::PluginError;
use vst3::ComPtr;
use vst3::Steinberg::Vst::IEditController;

pub(super) const SUPPORTED: bool = false;

pub(super) struct Editor;

impl Editor {
    pub(super) fn open(_controller: &ComPtr<IEditController>, _title: &str) -> Result<Editor, PluginError> {
        Err(PluginError::Editor("plugin windows are not supported on this system".into()))
    }

    pub(super) fn is_open(&self) -> bool {
        false
    }
}
