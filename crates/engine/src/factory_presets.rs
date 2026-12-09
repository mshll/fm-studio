use crate::sesx_effects::{SlotImport, Unmapped, component_kind, mapped_effect, param};
use crate::{EffectKind, EffectSettings};
use roxmltree::{Document, Node};

const PRESETS: &str = include_str!("factory_presets.xml");
const EQ_TABLE_RATE: u32 = 44_100;

#[derive(Debug, Clone, PartialEq)]
pub struct FactoryPreset {
    pub name: String,
    pub settings: EffectSettings,
}

pub fn factory_presets(kind: EffectKind, rate: u32) -> Vec<FactoryPreset> {
    converted(kind, rate).into_iter().map(|(preset, _)| preset).collect()
}

pub(crate) fn converted(kind: EffectKind, rate: u32) -> Vec<(FactoryPreset, Vec<Unmapped>)> {
    let doc = Document::parse(PRESETS).expect("factory_presets.xml parses");
    doc.root_element()
        .children()
        .filter(|c| c.has_tag_name("component") && kind_of(*c) == Some(kind))
        .filter_map(|c| {
            let (settings, unmapped) = settings(c, kind, rate)?;
            Some((FactoryPreset { name: c.attribute("presetName")?.to_string(), settings }, unmapped))
        })
        .collect()
}

fn kind_of(component: Node) -> Option<EffectKind> {
    match component.attribute("effect") {
        Some(id) => EffectKind::from_id(id),
        None => component_kind(component),
    }
}

fn settings(component: Node, kind: EffectKind, rate: u32) -> Option<(EffectSettings, Vec<Unmapped>)> {
    if component.attribute("effect").is_some() {
        let mut settings = EffectSettings::of(kind);
        for (i, value) in settings.values.iter_mut().enumerate() {
            *value = param(component, i)?;
        }
        return Some((settings, Vec::new()));
    }
    // Audition stores EQ factory frequencies normalized at 44.1 kHz and converts them to the session rate when a preset is
    // chosen. Dynamics Processing presets go in unconverted, so their cutoffs move with the rate as they do in Audition.
    let rate = if kind == EffectKind::Eq { EQ_TABLE_RATE } else { rate };
    match mapped_effect(component, rate)? {
        SlotImport::Mapped { settings, unmapped } => Some((settings, unmapped)),
        SlotImport::Kept { .. } => None,
    }
}

#[cfg(test)]
#[path = "factory_presets_tests.rs"]
mod tests;
