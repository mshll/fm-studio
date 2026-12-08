use crate::{EQ_BANDS, EffectKind, EffectSettings, ImportedEffect, MAX_DELAY_MS, MAX_SLOPE};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use roxmltree::Node;
use std::f32::consts::FRAC_1_SQRT_2;

const PARAMETRIC_EQ: &str = "8edcd326-33de-4a4d-985b-f1bf48ed1427";
const DYNAMICS: &str = "1eee85a7-3087-439e-906d-dc6204330e25";
const HARD_LIMITER: &str = "57c2006b-d675-40bc-a1aa-f7764ef79959";
const DELAY: &str = "5e85f068-b39d-4c63-9912-2030f6f0041e";
const BAND_GAIN_DB: f32 = 96.0;
const MASTER_GAIN_DB: (f32, f32) = (-96.0, 48.0);
const Q_SCALE: f32 = 10_000.0;
const GENTLE_DB: f32 = 6.0;
const DYNAMICS_SECTIONS: [usize; 4] = [4, 5, 2, 2];
const LIMITER_SCALES: [(f32, f32); 4] = [(-100.0, 0.0), (-100.0, 50.0), (5.0, 20.0), (40.0, 200.0)];
const LIMITER_CONTROLS: [Control; 4] = [
    Control { name: "maximum amplitude", unit: " dB", min: -30.0, max: 0.0 },
    Control { name: "input boost", unit: " dB", min: -100.0, max: 50.0 },
    Control { name: "look-ahead", unit: " ms", min: 0.0, max: 20.0 },
    Control { name: "release", unit: " ms", min: 1.0, max: 1000.0 },
];
const COMPRESSOR_CONTROLS: [Control; 5] = [
    Control { name: "threshold", unit: " dB", min: -60.0, max: 0.0 },
    Control { name: "ratio", unit: ":1", min: 1.0, max: 30.0 },
    Control { name: "attack", unit: " ms", min: 0.1, max: 500.0 },
    Control { name: "release", unit: " ms", min: 1.0, max: 5000.0 },
    Control { name: "output gain", unit: " dB", min: -24.0, max: 24.0 },
];
const Q_RANGE: (f32, f32) = (0.1, 100.0);
const PEAK_Q_SETTINGS: [&str; 5] = ["band 1 Q", "band 2 Q", "band 3 Q", "band 4 Q", "band 5 Q"];
const DELAY_MS: f32 = 2.0 * MAX_DELAY_MS;
const DELAY_CONTROLS: [Control; 6] = [
    Control { name: "left delay time", unit: " ms", min: -MAX_DELAY_MS, max: MAX_DELAY_MS },
    Control { name: "left invert", unit: "", min: 0.0, max: 1.0 },
    Control { name: "left mix", unit: "%", min: 0.0, max: 100.0 },
    Control { name: "right delay time", unit: " ms", min: -MAX_DELAY_MS, max: MAX_DELAY_MS },
    Control { name: "right invert", unit: "", min: 0.0, max: 1.0 },
    Control { name: "right mix", unit: "%", min: 0.0, max: 100.0 },
];

struct Control {
    name: &'static str,
    unit: &'static str,
    min: f32,
    max: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Unmapped {
    Feature(&'static str),
    Clamped { setting: &'static str, unit: &'static str, value: f32, used: f32 },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SlotImport {
    Mapped { settings: EffectSettings, unmapped: Vec<Unmapped> },
    Kept { effect: ImportedEffect, decoded: Option<String> },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RackEntry {
    pub effect: SlotImport,
    pub on: bool,
}

pub(crate) fn entry(slot: Node, component: Node, rate: u32) -> RackEntry {
    let mut on = slot.attribute("powered") != Some("false");
    let id = component.attribute("componentID").unwrap_or_default();
    let mapped = match id {
        PARAMETRIC_EQ => {
            on &= param(component, 43) != Some(1.0);
            parametric_eq(component, rate as f32)
        }
        DYNAMICS => dynamics(component),
        HARD_LIMITER => hard_limiter(component),
        DELAY => delay(component),
        _ => None,
    };
    let effect = mapped.unwrap_or_else(|| SlotImport::Kept {
        effect: ImportedEffect {
            name: component.attribute("name").unwrap_or("Effect").to_string(),
            preset: component.attribute("presetName").unwrap_or_default().to_string(),
            component: component.document().input_text()[component.range()].to_string(),
        },
        decoded: match id {
            DYNAMICS => dynamics_sections(component).map(|s| described(&s)),
            _ => None,
        },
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

fn parametric_eq(component: Node, rate: f32) -> Option<SlotImport> {
    let p = |i: usize| param(component, i);
    let span = rate / 2.0 - 20.0;
    let hz = |i| p(i).map(|v| 20.0 + v.clamp(0.0, 1.0) * span);
    let gain = |i| p(i).map(|v| (v.clamp(0.0, 1.0) - 0.5) * BAND_GAIN_DB);
    let flag = |i| p(i).map(|v| v >= 0.5);
    let slope = |i| p(i).map(|v| (v * 60.0 / 6.0).round().clamp(1.0, MAX_SLOPE / 6.0) * 6.0);
    let constant_q = flag(25)?;
    let mut settings = EffectSettings::of(EffectKind::Eq);
    let mut unmapped = Vec::new();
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
    let (freq, q) = shelf(hz(0)?, gain(1)?, flag(26)?, Side::Low);
    set(1, [Some(freq), gain(1), Some(q)], flag(29))?;
    for (k, setting) in PEAK_Q_SETTINGS.into_iter().enumerate() {
        let base = 4 + k * 4;
        let freq = hz(base)?;
        let band_gain = gain(base + 2)?;
        let q = if constant_q { p(base + 1)? * Q_SCALE } else { freq / (p(32 + k)? * Q_SCALE) };
        let value = peak_q(q, band_gain);
        let q = value.clamp(Q_RANGE.0, Q_RANGE.1);
        if q != value {
            unmapped.push(Unmapped::Clamped { setting, unit: "", value, used: q });
        }
        set(2 + k, [Some(freq), Some(band_gain), Some(q)], flag(base + 3))?;
    }
    let (freq, q) = shelf(hz(2)?, gain(3)?, flag(27)?, Side::High);
    set(7, [Some(freq), gain(3), Some(q)], flag(30))?;
    set(8, [Some(hz(41)?), Some(slope(42)?), None], flag(40))?;
    let (low, high) = MASTER_GAIN_DB;
    settings.values[EQ_BANDS * 3] = low + p(24)?.clamp(0.0, 1.0) * (high - low);
    settings.values.iter().all(|v| v.is_finite()).then_some(SlotImport::Mapped { settings, unmapped })
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Low,
    High,
}

fn steep_edges(gain_db: f32) -> Option<(f32, f32)> {
    let g = gain_db.abs();
    (g > GENTLE_DB).then(|| (10f32.powf(g / 40.0), 10f32.powf((g - 3.0) / 10.0)))
}

fn peak_q(q: f32, gain_db: f32) -> f32 {
    steep_edges(gain_db).map_or(q, |(a, l2)| {
        let g = a * a;
        q * ((g - l2 / g) / (l2 - 1.0)).sqrt()
    })
}

fn shelf(freq: f32, gain_db: f32, second_order: bool, side: Side) -> (f32, f32) {
    let a = 10f32.powf(gain_db.abs() / 40.0);
    let (q, shift) = if second_order {
        (FRAC_1_SQRT_2, steep_edges(gain_db).map_or(1.0, |(a, l2)| ((a.powi(4) - l2) / (a * a * (l2 - 1.0))).sqrt().sqrt().recip()))
    } else {
        (a.sqrt() / (a + 1.0), steep_edges(gain_db).map_or(1.0, |(a, l2)| a * ((l2 - 1.0) / (a.powi(4) - l2)).sqrt()))
    };
    let freq = if side == Side::Low { freq * shift } else { freq / shift };
    (freq, q)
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
    match (gate.on, compressor.on, expander.on, limiter.on) {
        (false, true, false, false) => Some(fitted(EffectKind::Compressor, &compressor.values, &COMPRESSOR_CONTROLS, Vec::new())),
        (false, false, false, true) => {
            let ours = EffectSettings::of(EffectKind::Limiter).values;
            let values = [*limiter.values.first()?, 0.0, ours[2], ours[3]];
            Some(fitted(EffectKind::Limiter, &values, &LIMITER_CONTROLS, vec![Unmapped::Feature("release from Dynamics")]))
        }
        _ => None,
    }
}

fn described(sections: &[Section]) -> String {
    let parts: Vec<String> = sections
        .iter()
        .zip(["AutoGate", "Compressor", "Expander", "Limiter"])
        .filter(|(s, _)| s.on)
        .map(|(s, name)| match (name, &s.values[..]) {
            ("Compressor", [threshold, ratio, attack, release, makeup]) => format!(
                "{name} threshold {threshold:.1} dB, ratio {ratio:.1}:1, attack {attack:.1} ms, release {release:.1}, make-up {makeup:+.1} dB"
            ),
            ("Expander", [threshold, ratio]) => format!("{name} threshold {threshold:.1} dB, ratio {ratio:.1}:1"),
            (_, [threshold, ..]) => format!("{name} threshold {threshold:.1} dB"),
            _ => name.to_string(),
        })
        .collect();
    if parts.is_empty() { "every section off".into() } else { parts.join("; ") }
}

fn delay(component: Node) -> Option<SlotImport> {
    let side = |base: usize| -> Option<[f32; 3]> {
        let ms = (param(component, base)? - 0.5) * DELAY_MS;
        let invert = f32::from(u8::from(param(component, base + 1)? >= 0.5));
        Some([ms, invert, param(component, base + 2)? * 100.0])
    };
    let values: Vec<f32> = side(0)?.into_iter().chain(side(3)?).collect();
    Some(fitted(EffectKind::Delay, &values, &DELAY_CONTROLS, Vec::new()))
}

fn hard_limiter(component: Node) -> Option<SlotImport> {
    let raw = (0..LIMITER_SCALES.len()).map(|i| param(component, i)).collect::<Option<Vec<f32>>>()?;
    let scaled: Vec<f32> = raw.iter().zip(LIMITER_SCALES).map(|(v, (low, high))| low + v.clamp(0.0, 1.0) * (high - low)).collect();
    let unmapped = if param(component, 4)? < 0.5 { vec![Unmapped::Feature("unlinked channels")] } else { Vec::new() };
    Some(fitted(EffectKind::Limiter, &scaled, &LIMITER_CONTROLS, unmapped))
}

fn fitted(kind: EffectKind, values: &[f32], controls: &[Control], mut unmapped: Vec<Unmapped>) -> SlotImport {
    let mut settings = EffectSettings::of(kind);
    settings.values = values
        .iter()
        .zip(controls)
        .map(|(&value, c)| {
            let used = value.clamp(c.min, c.max);
            if used != value {
                unmapped.push(Unmapped::Clamped { setting: c.name, unit: c.unit, value, used });
            }
            used
        })
        .collect();
    SlotImport::Mapped { settings, unmapped }
}

fn child_text<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.children().find(|n| n.has_tag_name(name))?.text()
}

#[cfg(test)]
#[path = "sesx_effects_tests.rs"]
pub(crate) mod tests;
