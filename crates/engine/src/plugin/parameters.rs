use super::presets::wide;
use super::{ControlKind, PluginControl, Vst3Control};
use vst3::ComPtr;
use vst3::Steinberg::Vst::ParameterInfo_::ParameterFlags_::{kIsBypass, kIsHidden, kIsProgramChange, kIsReadOnly};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::{int32, kResultOk};

#[derive(Debug, Clone, PartialEq)]
pub struct PluginParameter {
    pub id: u32,
    pub name: String,
    pub unit: String,
    pub steps: u32,
    pub value: f64,
    pub text: String,
}

pub(super) fn unnamed(index: usize) -> String {
    format!("Parameter {}", index + 1)
}

pub(super) fn tidy(text: String) -> String {
    let plain = text.trim();
    let decimal =
        plain.contains('.') && plain.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+')) && plain.parse::<f64>().is_ok();
    if decimal { plain.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text }
}

fn text(controller: &ComPtr<IEditController>, id: ParamID, value: f64) -> String {
    let mut text: String128 = [0; 128];
    if unsafe { controller.getParamStringByValue(id, value, &mut text) } == kResultOk { tidy(wide(&text)) } else { format!("{value:.2}") }
}

impl Vst3Control {
    fn parameters(&self) -> Vec<PluginParameter> {
        let Some(controller) = &self.instance.controller else { return Vec::new() };
        let left_out = (kIsHidden | kIsReadOnly | kIsBypass | kIsProgramChange) as int32;
        (0..unsafe { controller.getParameterCount() })
            .filter_map(|i| {
                // SAFETY: ParameterInfo is a plain C struct of integers, floats and UTF-16 arrays.
                let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
                let listed = unsafe { controller.getParameterInfo(i, &mut info) } == kResultOk && info.flags & left_out == 0;
                listed.then_some(info)
            })
            .enumerate()
            .map(|(i, info)| {
                let value = unsafe { controller.getParamNormalized(info.id) };
                let name = [wide(&info.title), wide(&info.shortTitle)].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| unnamed(i));
                PluginParameter {
                    id: info.id,
                    name,
                    unit: wide(&info.units),
                    steps: u32::try_from(info.stepCount).unwrap_or(0),
                    value,
                    text: text(controller, info.id, value),
                }
            })
            .collect()
    }

    fn read_parameter(&self, parameter: &mut PluginParameter) {
        let Some(controller) = &self.instance.controller else { return };
        parameter.value = unsafe { controller.getParamNormalized(parameter.id) };
        parameter.text = text(controller, parameter.id, parameter.value);
    }
}

impl PluginControl {
    pub fn parameters(&self) -> Vec<PluginParameter> {
        match &*self.kind {
            ControlKind::Vst3(c) => c.parameters(),
            ControlKind::Vst2(c) => c.parameters(),
        }
    }

    pub fn read_parameter(&self, parameter: &mut PluginParameter) {
        match &*self.kind {
            ControlKind::Vst3(c) => c.read_parameter(parameter),
            ControlKind::Vst2(c) => c.read_parameter(parameter),
        }
    }

    pub fn mark_edited(&self) {
        match &*self.kind {
            ControlKind::Vst3(c) => c.instance.handler.mark_edited(),
            ControlKind::Vst2(c) => c.mark_edited(),
        }
    }
}
