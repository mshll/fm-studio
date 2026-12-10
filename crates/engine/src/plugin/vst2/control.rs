use super::super::parameters::{tidy, unnamed};
use super::super::presets::missing;
use super::super::window::{Guest, Window, window_error};
use super::super::{EditorParent, PluginError, PluginInfo, PluginParameter, PluginState, Waker, state_error};
use super::abi::{flag, op};
use super::callback::restoring;
use super::fxp::{Content, Program};
use super::processor::Instance;
use super::state::{Saved, decode, encode};
use std::ptr;
use std::sync::Arc;

const EDITOR_SIZE: (i32, i32) = (400, 300);
const SCALE_REQUEST: (i32, isize) = (i32::from_be_bytes(*b"PreS"), i32::from_be_bytes(*b"AeCs") as isize);

struct View {
    instance: Arc<Instance>,
}

impl Guest for View {
    fn resized(&self, _width: i32, _height: i32) {}

    fn tick(&self) {
        self.instance.effect.call(op::EDITOR_IDLE);
    }

    fn closing(&self) {
        self.instance.effect.call(op::EDITOR_CLOSE);
        self.instance.effect.shared().set_window(ptr::null_mut());
    }
}

pub(in super::super) struct Control {
    // WARNING: `editor` must drop before `instance` so the plugin closes its window while the effect is open.
    editor: Option<Window>,
    instance: Arc<Instance>,
}

impl Control {
    pub(super) fn new(instance: Arc<Instance>) -> Control {
        Control { editor: None, instance }
    }

    pub(in super::super) fn info(&self) -> &PluginInfo {
        &self.instance.info
    }

    pub(in super::super) fn latency(&self) -> u64 {
        self.instance.effect.shared().latency()
    }

    pub(in super::super) fn state(&mut self) -> Result<PluginState, PluginError> {
        let effect = &self.instance.effect;
        let saved = if effect.has(flag::CHUNKS) {
            Saved::Chunk(effect.chunk(false).ok_or_else(|| state_error("read"))?)
        } else {
            Saved::Parameters { program: effect.program(), values: (0..effect.parameters()).map(|i| effect.parameter(i)).collect() }
        };
        Ok(PluginState { component: encode(&saved), controller: Vec::new() })
    }

    pub(in super::super) fn set_state(&mut self, state: &PluginState) -> Result<(), PluginError> {
        if state.component.is_empty() {
            return Ok(());
        }
        let saved = decode(&state.component).ok_or_else(|| state_error("restored (they are damaged)"))?;
        let effect = &self.instance.effect;
        if matches!(saved, Saved::Chunk(_)) && !effect.has(flag::CHUNKS) {
            return Err(state_error("restored (they belong to another version of the plugin)"));
        }
        let _claim = self.instance.wait();
        restoring(|| match saved {
            Saved::Chunk(chunk) => effect.set_chunk(&chunk, false),
            Saved::Parameters { program, values } => {
                if (0..effect.programs()).contains(&program) {
                    effect.set_program(program);
                }
                for (index, value) in (0..effect.parameters()).zip(values) {
                    effect.set_parameter(index, value);
                }
            }
        });
        effect.shared().refresh_latency(effect.raw());
        Ok(())
    }

    pub(in super::super) fn set_parameter(&mut self, id: u32, normalized: f64) {
        let effect = &self.instance.effect;
        if let Ok(index) = i32::try_from(id)
            && index < effect.parameters()
        {
            effect.set_parameter(index, normalized as f32);
        }
    }

    pub(in super::super) fn parameters(&self) -> Vec<PluginParameter> {
        let effect = &self.instance.effect;
        (0..effect.parameters())
            .map(|index| {
                let value = f64::from(effect.parameter(index));
                let name = Some(effect.text_at(op::GET_PARAM_NAME, index)).filter(|n| !n.is_empty());
                PluginParameter {
                    id: index as u32,
                    name: name.unwrap_or_else(|| unnamed(index as usize)),
                    unit: effect.text_at(op::GET_PARAM_LABEL, index),
                    steps: 0,
                    value,
                    text: tidy(effect.text_at(op::GET_PARAM_DISPLAY, index)),
                }
            })
            .collect()
    }

    pub(in super::super) fn read_parameter(&self, parameter: &mut PluginParameter) {
        let effect = &self.instance.effect;
        let Some(index) = i32::try_from(parameter.id).ok().filter(|&i| i < effect.parameters()) else { return };
        parameter.value = f64::from(effect.parameter(index));
        parameter.text = tidy(effect.text_at(op::GET_PARAM_DISPLAY, index));
    }

    pub(in super::super) fn mark_edited(&self) {
        self.instance.effect.shared().mark_edited();
    }

    pub(in super::super) fn take_edited(&self) -> bool {
        self.instance.effect.shared().take_edited()
    }

    pub(in super::super) fn set_edit_waker(&mut self, wake: Waker) {
        self.instance.effect.shared().set_waker(wake);
    }

    pub(in super::super) fn has_editor(&self) -> bool {
        self.instance.effect.has(flag::EDITOR)
    }

    pub(in super::super) fn open_editor(&mut self, parent: EditorParent) -> Result<(i32, i32), PluginError> {
        if let Some(size) = self.editor_size() {
            return Ok(size);
        }
        if !self.has_editor() {
            return Err(PluginError::NoEditor);
        }
        let effect = &self.instance.effect;
        let size = effect.editor_size().unwrap_or(EDITOR_SIZE);
        let view = View { instance: self.instance.clone() };
        let waker = self.instance.clone();
        let wake = Box::new(move || waker.effect.shared().wake());
        let window = Window::create(parent, size.0, size.1, Box::new(view), wake)?;
        effect.shared().set_window(window.hwnd());
        effect.dispatch(op::VENDOR_SPECIFIC, SCALE_REQUEST.0, SCALE_REQUEST.1, ptr::null_mut(), window.scale() as f32);
        effect.dispatch(op::EDITOR_OPEN, 0, 0, window.hwnd(), 0.0);
        if let Some((width, height)) = effect.editor_size().filter(|&opened| opened != size)
            && !window.resize(width, height)
        {
            log::warn!("{}: the plugin window could not take the size the plugin asked for", self.instance.info.name);
        }
        window.show();
        window.take_requested();
        let opened = window.size().ok_or_else(|| window_error("the plugin closed it while opening"))?;
        self.editor = Some(window);
        Ok(opened)
    }

    pub(in super::super) fn editor_size(&self) -> Option<(i32, i32)> {
        self.editor.as_ref()?.size()
    }

    pub(in super::super) fn take_editor_resized(&self) -> Option<(i32, i32)> {
        self.editor.as_ref()?.take_requested()
    }

    pub(in super::super) fn close_editor(&mut self) {
        self.editor = None;
        self.instance.effect.shared().end_edits();
    }

    pub(in super::super) fn clear_tail(&self) {
        let effect = &self.instance.effect;
        {
            let _claim = self.instance.wait();
            restoring(|| {
                effect.suspend();
                effect.resume();
            });
        }
        effect.shared().refresh_latency(effect.raw());
    }

    pub(in super::super) fn editor_open(&self) -> bool {
        self.editor.as_ref().is_some_and(Window::is_open)
    }

    pub(in super::super) fn factory_presets(&self) -> Vec<String> {
        let effect = &self.instance.effect;
        if effect.programs() < 2 {
            return Vec::new();
        }
        (0..effect.programs()).map(|i| effect.program_name_at(i).unwrap_or_else(|| format!("Program {}", i + 1))).collect()
    }

    fn loaded(&self, apply: impl FnOnce()) {
        let effect = &self.instance.effect;
        {
            let _claim = self.instance.wait();
            restoring(apply);
        }
        effect.shared().refresh_latency(effect.raw());
        effect.shared().mark_edited();
    }

    pub(in super::super) fn load_factory_preset(&mut self, index: usize) -> Result<(), PluginError> {
        let effect = &self.instance.effect;
        let program = i32::try_from(index).ok().filter(|&p| p < effect.programs()).ok_or_else(missing)?;
        self.loaded(|| effect.set_program(program));
        Ok(())
    }

    pub(in super::super) fn save_preset(&mut self) -> Result<Vec<u8>, PluginError> {
        let effect = &self.instance.effect;
        let content = if effect.has(flag::CHUNKS) {
            Content::Chunk(effect.chunk(true).ok_or_else(|| state_error("read"))?)
        } else {
            Content::Parameters((0..effect.parameters()).map(|i| effect.parameter(i)).collect())
        };
        let program = Program {
            id: effect.unique_id(),
            version: effect.version(),
            parameters: effect.parameters(),
            name: effect.program_name(),
            content,
        };
        Ok(program.encode())
    }

    pub(in super::super) fn load_preset(&mut self, bytes: &[u8]) -> Result<(), PluginError> {
        let effect = &self.instance.effect;
        let program = Program::decode(bytes, effect.unique_id())?;
        if matches!(program.content, Content::Chunk(_)) && !effect.has(flag::CHUNKS) {
            return Err(state_error("restored (they belong to another version of the plugin)"));
        }
        self.loaded(|| match program.content {
            Content::Chunk(chunk) => effect.set_chunk(&chunk, true),
            Content::Parameters(values) => {
                for (index, value) in (0..effect.parameters()).zip(values) {
                    effect.set_parameter(index, value);
                }
            }
        });
        Ok(())
    }
}
