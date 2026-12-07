use crate::{EQ_BANDS, EffectKind, EffectSettings, ImportedEffect, MAX_SLOPE};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use roxmltree::Node;

const PARAMETRIC_EQ: &str = "8edcd326-33de-4a4d-985b-f1bf48ed1427";
const DYNAMICS: &str = "1eee85a7-3087-439e-906d-dc6204330e25";
const MAX_HZ: f32 = 22_030.0;
const RATE_SCALE: f32 = 192_000.0;
const MIN_RATE: f32 = 8_000.0;
const MAX_RATE: f32 = 768_000.0;
const BAND_GAIN_DB: f32 = 95.0;
const MASTER_GAIN_DB: (f32, f32) = (-96.0, 48.0);
const Q_SCALE: f32 = 10_000.0;
const DYNAMICS_SECTIONS: [usize; 4] = [4, 5, 2, 2];
const HARD_LIMITER: &str = "57c2006b-d675-40bc-a1aa-f7764ef79959";
const LIMITER_SCALES: [(f32, f32); 4] = [(-100.0, 0.0), (-20.0, 10.0), (0.0, 52.5), (0.0, 800.0 / 3.0)];
const LIMITER_RANGES: [(f32, f32); 4] = [(-30.0, 0.0), (0.0, 30.0), (0.0, 20.0), (1.0, 1000.0)];
const COMPRESSOR_RANGES: [(f32, f32); 5] = [(-60.0, 0.0), (1.0, 30.0), (0.1, 500.0), (1.0, 5000.0), (-24.0, 24.0)];
const Q_RANGE: (f32, f32) = (0.1, 100.0);

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SlotImport {
    Mapped { settings: EffectSettings, unmapped: Vec<&'static str> },
    Kept(ImportedEffect),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RackEntry {
    pub effect: SlotImport,
    pub on: bool,
}

pub(crate) fn entry(slot: Node, component: Node) -> RackEntry {
    let mut on = slot.attribute("powered") != Some("false");
    let mapped = match component.attribute("componentID").unwrap_or_default() {
        PARAMETRIC_EQ => {
            on &= param(component, 43) != Some(1.0);
            parametric_eq(component)
        }
        DYNAMICS => dynamics(component),
        HARD_LIMITER => hard_limiter(component),
        _ => None,
    };
    let effect = mapped.unwrap_or_else(|| {
        SlotImport::Kept(ImportedEffect {
            name: component.attribute("name").unwrap_or("Effect").to_string(),
            preset: component.attribute("presetName").unwrap_or_default().to_string(),
            component: component.document().input_text()[component.range()].to_string(),
        })
    });
    RackEntry { effect, on }
}

pub(crate) fn param(component: Node, index: usize) -> Option<f32> {
    let index = index.to_string();
    component
        .children()
        .find(|p| p.has_tag_name("parameter") && p.attribute("index") == Some(index.as_str()))?
        .attribute("parameterValue")?
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

fn parametric_eq(component: Node) -> Option<SlotImport> {
    let p = |i: usize| param(component, i);
    let span = p(31).map(|r| r * RATE_SCALE).filter(|r| (MIN_RATE..=MAX_RATE).contains(r)).map_or(MAX_HZ, |r| r / 2.0 - 20.0);
    let hz = |i| p(i).map(|v| 20.0 + v.clamp(0.0, 1.0) * span);
    let gain = |i| p(i).map(|v| (v.clamp(0.0, 1.0) - 0.5) * BAND_GAIN_DB);
    let flag = |i| p(i).map(|v| v >= 0.5);
    let slope = |i| p(i).map(|v| (v * 60.0 / 6.0).round().clamp(1.0, MAX_SLOPE / 6.0) * 6.0);
    let constant_q = flag(25)?;
    let mut settings = EffectSettings::of(EffectKind::Eq);
    let mut set = |band: usize, values: [Option<f32>; 3], on: Option<bool>| -> Option<()> {
        for (k, v) in values.into_iter().enumerate() {
            if let Some(v) = v {
                settings.values[band * 3 + k] = v;
            }
        }
        settings.bands_on[band] = on?;
        Some(())
    };
    set(0, [Some(hz(38)?), Some(slope(39)?), None], flag(37))?;
    set(1, [Some(hz(0)?), Some(gain(1)?), None], flag(29))?;
    for k in 0..5 {
        let base = 4 + k * 4;
        let freq = hz(base)?;
        let q = if constant_q { p(base + 1)? * Q_SCALE } else { freq / (p(32 + k)? * Q_SCALE) };
        let q = q.clamp(Q_RANGE.0, Q_RANGE.1);
        set(2 + k, [Some(freq), Some(gain(base + 2)?), Some(q)], flag(base + 3))?;
    }
    set(7, [Some(hz(2)?), Some(gain(3)?), None], flag(30))?;
    set(8, [Some(hz(41)?), Some(slope(42)?), None], flag(40))?;
    let (low, high) = MASTER_GAIN_DB;
    settings.values[EQ_BANDS * 3] = low + p(24)?.clamp(0.0, 1.0) * (high - low);
    let unmapped = if flag(26)? || flag(27)? { vec!["shelf order"] } else { Vec::new() };
    settings.values.iter().all(|v| v.is_finite()).then_some(SlotImport::Mapped { settings, unmapped })
}

struct Chunk<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Chunk<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let bytes = self.bytes.get(self.at..self.at + N)?.try_into().ok()?;
        self.at += N;
        Some(bytes)
    }

    fn float(&mut self) -> Option<f32> {
        self.take().map(f32::from_le_bytes).filter(|v| v.is_finite())
    }
}

pub(crate) struct Section {
    pub on: bool,
    pub values: Vec<f32>,
}

pub(crate) fn dynamics_sections(component: Node) -> Option<Vec<Section>> {
    let data = child_text(component, "presetChunkData")?;
    let bytes = STANDARD.decode(data.trim()).ok()?;
    let mut chunk = Chunk { bytes: &bytes, at: 0 };
    chunk.take::<4>()?;
    let sections = DYNAMICS_SECTIONS
        .iter()
        .map(|&n| {
            let on = chunk.take::<1>()?[0] != 0;
            let values = (0..n).map(|_| chunk.float()).collect::<Option<Vec<f32>>>()?;
            Some(Section { on, values })
        })
        .collect::<Option<Vec<Section>>>()?;
    (chunk.at == bytes.len()).then_some(sections)
}

fn dynamics(component: Node) -> Option<SlotImport> {
    let sections = dynamics_sections(component)?;
    let [gate, compressor, expander, limiter] = &sections[..] else { return None };
    if gate.on || expander.on || limiter.on || !compressor.on {
        return None;
    }
    let mut settings = EffectSettings::of(EffectKind::Compressor);
    settings.values = clamped(&compressor.values, &COMPRESSOR_RANGES);
    Some(SlotImport::Mapped { settings, unmapped: Vec::new() })
}

fn hard_limiter(component: Node) -> Option<SlotImport> {
    let raw = (0..LIMITER_SCALES.len()).map(|i| param(component, i)).collect::<Option<Vec<f32>>>()?;
    let scaled: Vec<f32> = raw.iter().zip(LIMITER_SCALES).map(|(v, (low, high))| low + v.clamp(0.0, 1.0) * (high - low)).collect();
    let mut settings = EffectSettings::of(EffectKind::Limiter);
    settings.values = clamped(&scaled, &LIMITER_RANGES);
    let unmapped = if param(component, 4)? < 0.5 { vec!["unlinked channels"] } else { Vec::new() };
    Some(SlotImport::Mapped { settings, unmapped })
}

fn clamped(values: &[f32], ranges: &[(f32, f32)]) -> Vec<f32> {
    values.iter().zip(ranges).map(|(v, (min, max))| v.clamp(*min, *max)).collect()
}

fn child_text<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.children().find(|n| n.has_tag_name(name))?.text()
}

#[cfg(test)]
#[path = "sesx_effects_tests.rs"]
pub(crate) mod tests;
