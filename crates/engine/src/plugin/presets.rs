use super::{ControlKind, PluginControl, PluginError, PluginFormat, Vst3Control, logged, preset_folders, vstpreset};
use vst3::ComPtr;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::{int32, kResultOk};

impl PluginFormat {
    pub fn preset_extension(self) -> &'static str {
        match self {
            PluginFormat::Vst3 => "vstpreset",
            PluginFormat::Vst2 => "fxp",
        }
    }
}

pub(super) fn damaged() -> PluginError {
    PluginError::State("the preset file is damaged".into())
}

pub(super) fn foreign() -> PluginError {
    PluginError::State("the preset belongs to another plugin".into())
}

pub(super) fn missing() -> PluginError {
    PluginError::State("the plugin has no such preset".into())
}

pub(super) struct Programs {
    parameter: ParamID,
    steps: int32,
    names: Vec<String>,
}

pub(super) struct Special {
    pub(super) bypass: Option<ParamID>,
    pub(super) programs: Option<Programs>,
}

fn wide(text: &[TChar]) -> String {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

fn program_names(controller: &ComPtr<IEditController>, unit_id: UnitID) -> Vec<String> {
    let Some(units) = controller.cast::<IUnitInfo>() else { return Vec::new() };
    let list = (0..unsafe { units.getUnitCount() }).find_map(|i| {
        // SAFETY: UnitInfo is a plain C struct of integers and a UTF-16 array.
        let mut unit: UnitInfo = unsafe { std::mem::zeroed() };
        let found = unsafe { units.getUnitInfo(i, &mut unit) } == kResultOk && unit.id == unit_id;
        found.then_some(unit.programListId)
    });
    let Some(list) = list.filter(|&id| id != kNoProgramListId) else { return Vec::new() };
    let count = (0..unsafe { units.getProgramListCount() }).find_map(|i| {
        // SAFETY: ProgramListInfo is a plain C struct of integers and a UTF-16 array.
        let mut info: ProgramListInfo = unsafe { std::mem::zeroed() };
        let found = unsafe { units.getProgramListInfo(i, &mut info) } == kResultOk && info.id == list;
        found.then_some(info.programCount)
    });
    (0..count.unwrap_or(0))
        .map(|i| {
            let mut name: String128 = [0; 128];
            let named = unsafe { units.getProgramName(list, i, &mut name) } == kResultOk;
            Some(wide(&name)).filter(|name| named && !name.is_empty()).unwrap_or_else(|| format!("Program {}", i + 1))
        })
        .collect()
}

impl Special {
    pub(super) fn scan(controller: Option<&ComPtr<IEditController>>) -> Special {
        let mut special = Special { bypass: None, programs: None };
        let Some(controller) = controller else { return special };
        let flags = |info: &ParameterInfo, flag: ParameterInfo_::ParameterFlags| info.flags & flag as int32 != 0;
        for i in 0..unsafe { controller.getParameterCount() } {
            // SAFETY: ParameterInfo is a plain C struct of integers, floats and UTF-16 arrays.
            let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
            if unsafe { controller.getParameterInfo(i, &mut info) } != kResultOk {
                continue;
            }
            if special.bypass.is_none() && flags(&info, ParameterInfo_::ParameterFlags_::kIsBypass) {
                special.bypass = Some(info.id);
            }
            if special.programs.is_none() && flags(&info, ParameterInfo_::ParameterFlags_::kIsProgramChange) {
                let names = program_names(controller, info.unitId);
                special.programs =
                    (names.len() >= 2).then_some(Programs { parameter: info.id, steps: info.stepCount, names });
            }
        }
        special
    }
}

impl Vst3Control {
    fn set_bypass(&mut self, bypassed: bool) {
        self.bypassed = Some(bypassed);
        if let (Some(id), Some(c)) = (self.special.bypass, &self.instance.controller) {
            logged("setParamNormalized", unsafe { c.setParamNormalized(id, if bypassed { 1.0 } else { 0.0 }) });
        }
    }

    fn programs(&self) -> &[String] {
        self.special.programs.as_ref().map_or(&[], |p| p.names.as_slice())
    }

    fn factory_presets(&mut self) -> Vec<String> {
        self.shelved = preset_folders::find(&preset_folders::folders(&self.instance.info));
        self.programs().iter().cloned().chain(self.shelved.iter().map(|p| p.name.clone())).collect()
    }

    fn load_factory_preset(&mut self, index: usize) -> Result<(), PluginError> {
        if let Some(shelved) = index.checked_sub(self.programs().len()) {
            let path = self.shelved.get(shelved).ok_or_else(missing)?.path.clone();
            let bytes = std::fs::read(&path).map_err(|e| PluginError::State(format!("the preset could not be read ({e})")))?;
            return self.load_preset(&bytes);
        }
        let programs = self.special.programs.as_ref().filter(|p| index < p.names.len()).ok_or_else(missing)?;
        let steps = if programs.steps > 0 { f64::from(programs.steps) } else { (programs.names.len() - 1) as f64 };
        let (id, value) = (programs.parameter, (index as f64 / steps).min(1.0));
        self.set_parameter(id, value);
        self.instance.handler.mark_edited();
        Ok(())
    }

    fn save_preset(&mut self) -> Result<Vec<u8>, PluginError> {
        let state = self.state()?;
        Ok(vstpreset::encode(&self.instance.info.class_id, &state))
    }

    fn load_preset(&mut self, bytes: &[u8]) -> Result<(), PluginError> {
        let state = vstpreset::decode(bytes, &self.instance.info.class_id)?;
        let applied = self.instance.apply(&state);
        if let Ok(()) | Err((_, true)) = applied {
            if let Some(bypassed) = self.bypassed {
                self.set_bypass(bypassed);
            }
            self.instance.handler.mark_edited();
        }
        applied.map_err(|(error, _)| error)
    }
}

impl PluginControl {
    pub fn has_bypass(&self) -> bool {
        match &*self.kind {
            ControlKind::Vst3(c) => c.special.bypass.is_some(),
            ControlKind::Vst2(_) => false,
        }
    }

    pub fn set_bypass(&mut self, bypassed: bool) {
        if let ControlKind::Vst3(c) = &mut *self.kind {
            c.set_bypass(bypassed);
        }
    }

    pub fn factory_presets(&mut self) -> Vec<String> {
        match &mut *self.kind {
            ControlKind::Vst3(c) => c.factory_presets(),
            ControlKind::Vst2(c) => c.factory_presets(),
        }
    }

    pub fn load_factory_preset(&mut self, index: usize) -> Result<(), PluginError> {
        match &mut *self.kind {
            ControlKind::Vst3(c) => c.load_factory_preset(index),
            ControlKind::Vst2(c) => c.load_factory_preset(index),
        }
    }

    pub fn save_preset(&mut self) -> Result<Vec<u8>, PluginError> {
        match &mut *self.kind {
            ControlKind::Vst3(c) => c.save_preset(),
            ControlKind::Vst2(c) => c.save_preset(),
        }
    }

    pub fn load_preset(&mut self, bytes: &[u8]) -> Result<(), PluginError> {
        match &mut *self.kind {
            ControlKind::Vst3(c) => c.load_preset(bytes),
            ControlKind::Vst2(c) => c.load_preset(bytes),
        }
    }
}
