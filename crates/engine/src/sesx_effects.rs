use crate::{
    CURVE_MAX_DB, CURVE_MIN_DB, DEREVERB_AMOUNT, DeReverbFocus, EQ_BANDS, EffectKind, EffectSettings, ExciterMode, FIRST_ORDER,
    ImportedEffect, MAX_DELAY_MS, MAX_POINTS, MAX_SLOPE, MIN_POINTS, SECOND_ORDER,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use roxmltree::Node;

const PARAMETRIC_EQ: &str = "8edcd326-33de-4a4d-985b-f1bf48ed1427";
const DYNAMICS: &str = "1eee85a7-3087-439e-906d-dc6204330e25";
const HARD_LIMITER: &str = "57c2006b-d675-40bc-a1aa-f7764ef79959";
const HARD_LIMITER_13: &str = "e0b23f05-f1a7-4ef7-9b50-7ec3e3002058";
const DELAY: &str = "5e85f068-b39d-4c63-9912-2030f6f0041e";
const MULTIBAND: &str = "3981e750-c8ae-40a2-889f-41a01c7efa03";
const DEESSER: &str = "ffbe710f-cd69-4139-ad26-65603616d9d4";
const STUDIO_REVERB: &str = "7ea99d31-ca8f-454f-acd7-81a258efb336";
const MASTERING: &str = "094e8ed0-1fcc-4bec-ac4a-b358c4ce1f27";
const DYNAMICS_PROCESSING: &str = "f76dad9c-77da-477a-9939-eefefc5c23bd";
const DEREVERB: &str = "aeb0b5ea-5024-4f02-8097-81f8fd7aba92";
const AMPLIFY: &str = "f14fee7d-fe5f-4202-b790-f53209e56411";
const AMPLIFY_LINK: usize = 1;
const AMPLIFY_GAINS: [usize; 2] = [2, 3];
const AMPLIFY_DB: (f32, f32) = (-96.0, 48.0);
const AMPLIFY_CONTROLS: [Control; 2] = [
    Control { name: "left gain", unit: " dB", min: AMPLIFY_DB.0, max: AMPLIFY_DB.1 },
    Control { name: "right gain", unit: " dB", min: AMPLIFY_DB.0, max: AMPLIFY_DB.1 },
];
const BAND_GAIN_DB: f32 = 96.0;
const MASTER_GAIN_DB: (f32, f32) = (-96.0, 48.0);
const Q_SCALE: f32 = 10_000.0;
const DYNAMICS_SECTIONS: [usize; 4] = [4, 5, 2, 2];
const LIMITER_SCALES: [(f32, f32); 4] = [(-100.0, 0.0), (-100.0, 50.0), (5.0, 20.0), (40.0, 200.0)];
const LIMITER_CONTROLS: [Control; 4] = [
    Control { name: "maximum amplitude", unit: " dB", min: -100.0, max: 0.0 },
    Control { name: "input boost", unit: " dB", min: -100.0, max: 50.0 },
    Control { name: "look-ahead", unit: " ms", min: 5.0, max: 20.0 },
    Control { name: "release", unit: " ms", min: 40.0, max: 200.0 },
];
const DYNAMICS_CONTROLS: [Control; 13] = [
    Control { name: "AutoGate threshold", unit: " dB", min: -60.0, max: 0.0 },
    Control { name: "AutoGate attack", unit: " ms", min: 0.1, max: 10.0 },
    Control { name: "AutoGate release", unit: " ms", min: 50.0, max: 500.0 },
    Control { name: "AutoGate hold", unit: " ms", min: 0.1, max: 100.0 },
    Control { name: "compressor threshold", unit: " dB", min: -60.0, max: 0.0 },
    Control { name: "compressor ratio", unit: ":1", min: 1.0, max: 8.0 },
    Control { name: "compressor attack", unit: " ms", min: 0.1, max: 10.0 },
    Control { name: "compressor release", unit: " ms", min: 10.0, max: 500.0 },
    Control { name: "make-up", unit: " dB", min: 0.0, max: 24.0 },
    Control { name: "expander threshold", unit: " dB", min: -60.0, max: 0.0 },
    Control { name: "expander ratio", unit: ":1", min: 1.0, max: 8.0 },
    Control { name: "limiter threshold", unit: " dB", min: -60.0, max: 0.0 },
    Control { name: "limiter release", unit: " ms", min: 10.0, max: 500.0 },
];
const Q_RANGE: (f32, f32) = (0.1, 100.0);
const PEAK_Q_SETTINGS: [&str; 5] = ["band 1 Q", "band 2 Q", "band 3 Q", "band 4 Q", "band 5 Q"];
const DELAY_MS: f32 = 1000.0;
const DELAY_UNITS: usize = 6;
const DELAY_CONTROLS: [Control; 6] = [
    Control { name: "left delay time", unit: " ms", min: -MAX_DELAY_MS, max: MAX_DELAY_MS },
    Control { name: "left invert", unit: "", min: 0.0, max: 1.0 },
    Control { name: "left mix", unit: "%", min: 0.0, max: 100.0 },
    Control { name: "right delay time", unit: " ms", min: -MAX_DELAY_MS, max: MAX_DELAY_MS },
    Control { name: "right invert", unit: "", min: 0.0, max: 1.0 },
    Control { name: "right mix", unit: "%", min: 0.0, max: 100.0 },
];
const REVERB_CONTROLS: [Control; 11] = [
    Control { name: "low frequency cut", unit: " Hz", min: 20.0, max: 4000.0 },
    Control { name: "high frequency cut", unit: " Hz", min: 20.0, max: 20_000.0 },
    Control { name: "room size", unit: "", min: 1.0, max: 100.0 },
    Control { name: "width", unit: "", min: 0.0, max: 100.0 },
    Control { name: "diffusion", unit: "%", min: 0.0, max: 100.0 },
    Control { name: "damping", unit: "%", min: 0.0, max: 100.0 },
    Control { name: "decay", unit: " ms", min: 200.0, max: 10_000.0 },
    Control { name: "early reflections", unit: "%", min: 0.0, max: 100.0 },
    Control { name: "early reflections delay", unit: "", min: 0.0, max: 1.0 },
    Control { name: "dry", unit: "%", min: 0.0, max: 100.0 },
    Control { name: "wet", unit: "%", min: 0.0, max: 100.0 },
];

const MULTIBAND_HEADER: [u8; 8] = [0x02, 0x20, b'n', b'a', b'f', b'e', b't', b'S'];
const MULTIBAND_FLOATS: usize = 58;
const MULTIBAND_SOURCES: [usize; 28] =
    [0, 33, 34, 35, 1, 5, 9, 13, 17, 2, 6, 10, 14, 18, 3, 7, 11, 15, 19, 4, 8, 12, 16, 20, 47, 48, 50, 51];
const MULTIBAND_SECTIONS: [usize; 6] = [4, 5, 5, 5, 5, 4];
const MULTIBAND_BYPASS: usize = 24;
const MULTIBAND_SOLO: usize = 28;
const MULTIBAND_LIMITER_BYPASS: usize = 52;
const MULTIBAND_BRICKWALL: usize = 57;
const MULTIBAND_CONTROLS: [Control; 28] = [
    Control { name: "output gain", unit: " dB", min: -18.0, max: 18.0 },
    Control { name: "crossover low", unit: " Hz", min: 20.0, max: 20_000.0 },
    Control { name: "crossover mid", unit: " Hz", min: 20.0, max: 20_000.0 },
    Control { name: "crossover high", unit: " Hz", min: 20.0, max: 20_000.0 },
    Control { name: "band 1 threshold", unit: " dB", min: -60.0, max: 0.0 },
    Control { name: "band 1 ratio", unit: ":1", min: 1.0, max: 30.0 },
    Control { name: "band 1 attack", unit: " ms", min: 0.0, max: 500.0 },
    Control { name: "band 1 release", unit: " ms", min: 0.0, max: 5000.0 },
    Control { name: "band 1 gain", unit: " dB", min: -18.0, max: 18.0 },
    Control { name: "band 2 threshold", unit: " dB", min: -60.0, max: 0.0 },
    Control { name: "band 2 ratio", unit: ":1", min: 1.0, max: 30.0 },
    Control { name: "band 2 attack", unit: " ms", min: 0.0, max: 500.0 },
    Control { name: "band 2 release", unit: " ms", min: 0.0, max: 5000.0 },
    Control { name: "band 2 gain", unit: " dB", min: -18.0, max: 18.0 },
    Control { name: "band 3 threshold", unit: " dB", min: -60.0, max: 0.0 },
    Control { name: "band 3 ratio", unit: ":1", min: 1.0, max: 30.0 },
    Control { name: "band 3 attack", unit: " ms", min: 0.0, max: 500.0 },
    Control { name: "band 3 release", unit: " ms", min: 0.0, max: 5000.0 },
    Control { name: "band 3 gain", unit: " dB", min: -18.0, max: 18.0 },
    Control { name: "band 4 threshold", unit: " dB", min: -60.0, max: 0.0 },
    Control { name: "band 4 ratio", unit: ":1", min: 1.0, max: 30.0 },
    Control { name: "band 4 attack", unit: " ms", min: 0.0, max: 500.0 },
    Control { name: "band 4 release", unit: " ms", min: 0.0, max: 5000.0 },
    Control { name: "band 4 gain", unit: " dB", min: -18.0, max: 18.0 },
    Control { name: "limiter threshold", unit: " dB", min: -60.0, max: 0.0 },
    Control { name: "limiter margin", unit: " dB", min: -60.0, max: 0.0 },
    Control { name: "limiter attack", unit: " ms", min: 0.0, max: 20.0 },
    Control { name: "limiter release", unit: " ms", min: 0.0, max: 5000.0 },
];
const DYNAMICS_PROCESSING_SCALES: [f32; 5] = [500.0, 2000.0, 500.0, 2000.0, 500.0];
const DYNAMICS_PROCESSING_GAIN_DB: f32 = 48.0;
const DYNAMICS_PROCESSING_CONTROLS: [Control; 7] = [
    Control { name: "level detector attack", unit: " ms", min: 0.0, max: 500.0 },
    Control { name: "level detector release", unit: " ms", min: 0.0, max: 2000.0 },
    Control { name: "gain processor attack", unit: " ms", min: 0.0, max: 500.0 },
    Control { name: "gain processor release", unit: " ms", min: 0.0, max: 2000.0 },
    Control { name: "look-ahead", unit: " ms", min: 0.0, max: 500.0 },
    Control { name: "input gain", unit: " dB", min: -DYNAMICS_PROCESSING_GAIN_DB, max: DYNAMICS_PROCESSING_GAIN_DB },
    Control { name: "output gain", unit: " dB", min: -DYNAMICS_PROCESSING_GAIN_DB, max: DYNAMICS_PROCESSING_GAIN_DB },
];
const MAKE_UP_CONTROL: Control = Control { name: "make-up", unit: " dB", min: 0.0, max: 100.0 };
const CURVE_POINT_CONTROLS: [Control; 2] = [
    Control { name: "curve point input", unit: " dB", min: CURVE_MIN_DB, max: CURVE_MAX_DB },
    Control { name: "curve point output", unit: " dB", min: CURVE_MIN_DB, max: CURVE_MAX_DB },
];

const DEESSER_FIELDS: usize = 7;
const DEESSER_TIMING_MS: f32 = 100.0;
const DEESSER_CONTROLS: [Control; 3] = [
    Control { name: "DeEsser threshold", unit: " dB", min: -80.0, max: 0.0 },
    Control { name: "DeEsser center frequency", unit: " Hz", min: 500.0, max: 12_000.0 },
    Control { name: "DeEsser bandwidth", unit: " Hz", min: 100.0, max: 7_500.0 },
];

const DEREVERB_FIELDS: u32 = 7;
const DEREVERB_FLOATS: usize = 6;
const DEREVERB_FOCUS: [DeReverbFocus; 5] =
    [DeReverbFocus::None, DeReverbFocus::High, DeReverbFocus::Low, DeReverbFocus::InverseMid, DeReverbFocus::Mid];
const DEREVERB_CONTROLS: [Control; 2] = [
    Control { name: "DeReverb amount", unit: "%", min: DEREVERB_AMOUNT.0, max: DEREVERB_AMOUNT.1 },
    Control { name: "DeReverb processing focus", unit: "", min: 0.0, max: 1.0 },
];

const MASTERING_FIELDS: u32 = 18;
const MASTERING_LEN: usize = 79;
const MASTERING_CONTROLS: [Control; 14] = [
    Control { name: "Mastering low shelf frequency", unit: " Hz", min: 20.0, max: 20_000.0 },
    Control { name: "Mastering low shelf gain", unit: " dB", min: -30.0, max: 15.0 },
    Control { name: "Mastering low shelf Q", unit: "", min: 0.2, max: 12.0 },
    Control { name: "Mastering peak frequency", unit: " Hz", min: 20.0, max: 20_000.0 },
    Control { name: "Mastering peak gain", unit: " dB", min: -30.0, max: 15.0 },
    Control { name: "Mastering peak Q", unit: "", min: 0.2, max: 12.0 },
    Control { name: "Mastering high shelf frequency", unit: " Hz", min: 20.0, max: 20_000.0 },
    Control { name: "Mastering high shelf gain", unit: " dB", min: -30.0, max: 15.0 },
    Control { name: "Mastering high shelf Q", unit: "", min: 0.2, max: 12.0 },
    Control { name: "Mastering reverb amount", unit: "%", min: 0.0, max: 100.0 },
    Control { name: "Mastering exciter amount", unit: "%", min: 0.0, max: 100.0 },
    Control { name: "Mastering widener", unit: "%", min: -100.0, max: 100.0 },
    Control { name: "Mastering loudness maximizer amount", unit: "%", min: 0.0, max: 100.0 },
    Control { name: "Mastering output gain", unit: " dB", min: -30.0, max: 15.0 },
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
    pub preset: Option<String>,
}

pub(crate) fn entry(slot: Node, component: Node, rate: u32) -> RackEntry {
    let eq_bypassed = component.attribute("componentID") == Some(PARAMETRIC_EQ) && param(component, 43) == Some(1.0);
    let on = slot.attribute("powered") != Some("false") && !eq_bypassed;
    let effect = mapped_effect(component, rate).unwrap_or_else(|| SlotImport::Kept {
        effect: ImportedEffect {
            name: component.attribute("name").unwrap_or("Effect").to_string(),
            preset: component.attribute("presetName").unwrap_or_default().to_string(),
            component: component.document().input_text()[component.range()].to_string(),
        },
        decoded: None,
    });
    let preset = match &effect {
        SlotImport::Mapped { .. } => named_preset(component.attribute("presetName").unwrap_or_default()),
        SlotImport::Kept { .. } => None,
    };
    RackEntry { effect, on, preset }
}

pub(crate) fn named_preset(name: &str) -> Option<String> {
    (!matches!(name, "" | "(Default)" | "(Custom)")).then(|| name.to_string())
}

pub(crate) fn component_kind(component: Node) -> Option<EffectKind> {
    Some(match component.attribute("componentID")? {
        PARAMETRIC_EQ => EffectKind::Eq,
        DYNAMICS => EffectKind::Dynamics,
        HARD_LIMITER | HARD_LIMITER_13 => EffectKind::Limiter,
        DELAY => EffectKind::Delay,
        MULTIBAND => EffectKind::Multiband,
        DEESSER => EffectKind::DeEsser,
        STUDIO_REVERB => EffectKind::Reverb,
        MASTERING => EffectKind::Mastering,
        DYNAMICS_PROCESSING => EffectKind::DynamicsProcessing,
        DEREVERB => EffectKind::DeReverb,
        AMPLIFY => EffectKind::Amplify,
        _ => return None,
    })
}

pub(crate) fn mapped_effect(component: Node, rate: u32) -> Option<SlotImport> {
    match component_kind(component)? {
        EffectKind::Eq => parametric_eq(component, rate as f32),
        EffectKind::Dynamics => dynamics(component),
        EffectKind::Limiter => hard_limiter(component),
        EffectKind::Delay => delay(component),
        EffectKind::Multiband => multiband(component),
        EffectKind::DeEsser => deesser(component),
        EffectKind::Reverb => reverb(component),
        EffectKind::Mastering => mastering(component),
        EffectKind::DynamicsProcessing => dynamics_processing(component, rate),
        EffectKind::DeReverb => dereverb(component),
        EffectKind::Amplify => amplify(component),
        _ => None,
    }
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
    let order = |i| flag(i).map(|second| if second { SECOND_ORDER } else { FIRST_ORDER });
    set(0, [Some(hz(38)?), Some(slope(39)?), None], flag(37))?;
    set(1, [Some(hz(0)?), Some(gain(1)?), Some(order(26)?)], flag(29))?;
    for (k, setting) in PEAK_Q_SETTINGS.into_iter().enumerate() {
        let base = 4 + k * 4;
        let freq = hz(base)?;
        let value = if constant_q { p(base + 1)? * Q_SCALE } else { freq / (p(32 + k)? * Q_SCALE) };
        let q = value.clamp(Q_RANGE.0, Q_RANGE.1);
        if q != value {
            unmapped.push(Unmapped::Clamped { setting, unit: "", value, used: q });
        }
        set(2 + k, [Some(freq), Some(gain(base + 2)?), Some(q)], flag(base + 3))?;
    }
    set(7, [Some(hz(2)?), Some(gain(3)?), Some(order(27)?)], flag(30))?;
    set(8, [Some(hz(41)?), Some(slope(42)?), None], flag(40))?;
    let (low, high) = MASTER_GAIN_DB;
    settings.values[EQ_BANDS * 3] = low + p(24)?.clamp(0.0, 1.0) * (high - low);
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

struct Section {
    on: bool,
    values: Vec<f32>,
}

fn dynamics_sections(component: Node) -> Option<Vec<Section>> {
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
    let mut settings = EffectSettings::of(EffectKind::Dynamics);
    let (mut unmapped, mut controls) = (Vec::new(), &DYNAMICS_CONTROLS[..]);
    settings.values.clear();
    for (k, section) in sections.iter().enumerate() {
        let (these, rest) = controls.split_at(section.values.len());
        let mut notes = Vec::new();
        settings.values.extend(within(&section.values, these, &mut notes));
        if section.on {
            unmapped.append(&mut notes);
        }
        settings.bands_on[k] = section.on;
        controls = rest;
    }
    Some(SlotImport::Mapped { settings, unmapped })
}

fn multiband_floats(component: Node) -> Option<Vec<f32>> {
    let bytes = STANDARD.decode(child_text(component, "presetChunkData")?.trim()).ok()?;
    let mut chunk = Chunk { bytes: &bytes, at: 0 };
    (chunk.take::<8>()? == MULTIBAND_HEADER).then_some(())?;
    let count = usize::try_from(u32::from_le_bytes(chunk.take()?)).ok()?;
    (count >= MULTIBAND_FLOATS && count.checked_mul(4) == Some(bytes.len() - chunk.at)).then_some(())?;
    (0..count).map(|_| chunk.float()).collect()
}

fn multiband(component: Node) -> Option<SlotImport> {
    let raw = multiband_floats(component)?;
    let flag = |i: usize| raw[i] >= 0.5;
    let mut settings = EffectSettings::of(EffectKind::Multiband);
    for b in 0..4 {
        settings.bands_on[b] = !flag(MULTIBAND_BYPASS + b);
        settings.bands_on[4 + b] = flag(MULTIBAND_SOLO + b);
    }
    let limiter_on = !flag(MULTIBAND_LIMITER_BYPASS);
    settings.bands_on[8] = limiter_on;
    let mut unmapped = Vec::new();
    let sources = MULTIBAND_SOURCES.map(|i| raw[i]);
    let on = [true, settings.bands_on[0], settings.bands_on[1], settings.bands_on[2], settings.bands_on[3], limiter_on];
    settings.values.clear();
    let mut at = 0;
    for (n, on) in MULTIBAND_SECTIONS.into_iter().zip(on) {
        let mut notes = Vec::new();
        settings.values.extend(within(&sources[at..at + n], &MULTIBAND_CONTROLS[at..at + n], &mut notes));
        if on {
            unmapped.append(&mut notes);
        }
        at += n;
    }
    settings.values.push(f32::from(u8::from(flag(MULTIBAND_BRICKWALL))));
    Some(SlotImport::Mapped { settings, unmapped })
}

fn delay(component: Node) -> Option<SlotImport> {
    let side = |base: usize| -> Option<[f32; 3]> {
        let ms = (param(component, base)? - 0.5) * DELAY_MS;
        let invert = f32::from(u8::from(param(component, base + 1)? >= 0.5));
        Some([ms, invert, param(component, base + 2)? * 100.0])
    };
    let values: Vec<f32> = side(0)?.into_iter().chain(side(3)?).collect();
    let mut unmapped = Vec::new();
    let mut settings = EffectSettings::of(EffectKind::Delay);
    settings.values = within(&values, &DELAY_CONTROLS, &mut unmapped);
    settings.choice = (param(component, DELAY_UNITS)?.clamp(0.0, 1.0) * 2.0).round() as usize;
    Some(SlotImport::Mapped { settings, unmapped })
}

fn deesser(component: Node) -> Option<SlotImport> {
    let bytes = STANDARD.decode(child_text(component, "presetChunkData")?.trim()).ok()?;
    let mut chunk = Chunk { bytes: &bytes, at: 0 };
    (chunk.take::<8>()?[2..] == *b"nafetS").then_some(())?;
    (chunk.take().map(u32::from_le_bytes)? == DEESSER_FIELDS as u32).then_some(())?;
    let fields = (0..DEESSER_FIELDS).map(|_| chunk.float()).collect::<Option<Vec<f32>>>()?;
    (chunk.at == bytes.len()).then_some(())?;
    let [threshold, attack, release, center, bandwidth, only, mode] = fields[..] else { return None };
    let timed = attack != DEESSER_TIMING_MS || release != DEESSER_TIMING_MS;
    let mut unmapped = if timed { vec![Unmapped::Feature("DeEsser attack and release")] } else { Vec::new() };
    let mut settings = EffectSettings::of(EffectKind::DeEsser);
    settings.values = within(&[threshold, center, bandwidth], &DEESSER_CONTROLS, &mut unmapped);
    settings.values.push(f32::from(u8::from(only >= 0.5)));
    settings.choice = usize::from(mode >= 0.5);
    Some(SlotImport::Mapped { settings, unmapped })
}

fn dereverb(component: Node) -> Option<SlotImport> {
    let bytes = STANDARD.decode(child_text(component, "presetChunkData")?.trim()).ok()?;
    let mut chunk = Chunk { bytes: &bytes, at: 0 };
    (chunk.take::<8>()?[2..] == *b"nafetS").then_some(())?;
    (chunk.take().map(u32::from_le_bytes)? == DEREVERB_FIELDS).then_some(())?;
    let fields = (0..DEREVERB_FLOATS).map(|_| chunk.float()).collect::<Option<Vec<f32>>>()?;
    let mut unmapped = Vec::new();
    let [amount, focus] = within(&[fields[0] * 100.0, fields[3]], &DEREVERB_CONTROLS, &mut unmapped)[..] else { return None };
    let mut settings = EffectSettings::of(EffectKind::DeReverb);
    settings.values[0] = amount;
    settings.values[2] = f32::from(u8::from(fields[2] >= 0.5));
    settings.choice = DEREVERB_FOCUS[(focus * 4.0).round() as usize] as usize;
    Some(SlotImport::Mapped { settings, unmapped })
}

fn mastering(component: Node) -> Option<SlotImport> {
    let bytes = STANDARD.decode(child_text(component, "presetChunkData")?.trim()).ok()?;
    (bytes.len() == MASTERING_LEN).then_some(())?;
    let mut chunk = Chunk { bytes: &bytes, at: 0 };
    (chunk.take::<8>()?[2..] == *b"nafetS").then_some(())?;
    (chunk.take().map(u32::from_le_bytes)? == MASTERING_FIELDS).then_some(())?;
    chunk.take::<4>()?;
    let mut settings = EffectSettings::of(EffectKind::Mastering);
    let mut unmapped = Vec::new();
    settings.values.clear();
    for (band, controls) in MASTERING_CONTROLS[..9].chunks(3).enumerate() {
        let values = [chunk.float()?, chunk.float()?, chunk.float()?];
        let on = chunk.take::<1>()?[0] != 0;
        let mut notes = Vec::new();
        settings.values.extend(within(&values, controls, &mut notes));
        if on {
            unmapped.append(&mut notes);
        }
        settings.bands_on[band] = on;
    }
    let [reverb, widener, exciter, maximizer, output] = [chunk.float()?, chunk.float()?, chunk.float()?, chunk.float()?, chunk.float()?];
    settings.values.extend(within(&[reverb, exciter, widener, maximizer, output], &MASTERING_CONTROLS[9..], &mut unmapped));
    settings.choice = usize::from(chunk.take::<1>()?[0]);
    (settings.choice < ExciterMode::ALL.len()).then_some(SlotImport::Mapped { settings, unmapped })
}

fn reverb(component: Node) -> Option<SlotImport> {
    let values = REVERB_CONTROLS
        .iter()
        .enumerate()
        .map(|(i, c)| Some(c.min + param(component, i)? * (c.max - c.min)))
        .collect::<Option<Vec<f32>>>()?;
    Some(fitted(EffectKind::Reverb, &values, &REVERB_CONTROLS, Vec::new()))
}

fn dynamics_processing(component: Node, rate: u32) -> Option<SlotImport> {
    let p = |i: usize| param(component, i);
    let flag = |i: usize| p(i).map(|v| f32::from(u8::from(v >= 0.5)));
    let mut unmapped = if p(13).is_some_and(|v| v >= 0.5) { vec![Unmapped::Feature("envelope only")] } else { Vec::new() };
    let times = DYNAMICS_PROCESSING_SCALES.iter().enumerate().map(|(i, scale)| Some(p(i)? * scale));
    let gains = [5, 6].map(|i| Some(-DYNAMICS_PROCESSING_GAIN_DB + p(i)? * 2.0 * DYNAMICS_PROCESSING_GAIN_DB));
    let raw = times.chain(gains).collect::<Option<Vec<f32>>>()?;
    let mut values = within(&raw, &DYNAMICS_PROCESSING_CONTROLS, &mut unmapped);
    let nyquist = rate as f32 / 2.0;
    let edges = ["low cutoff", "high cutoff"].map(|name| Control { name, unit: " Hz", min: 20.0, max: nyquist });
    let cutoffs = [7, 8].map(|i| p(i).map(|v| 20.0 + v * (nyquist - 20.0)));
    values.extend(within(&[cutoffs[0]?, cutoffs[1]?], &edges, &mut unmapped));
    values.extend([flag(11)?, flag(12)?, flag(14)?, flag(15)?]);
    values.extend(within(&[p(31)? * 100.0], &[MAKE_UP_CONTROL], &mut unmapped));
    let count = (p(10)? * MAX_POINTS as f32).round().clamp(MIN_POINTS as f32, MAX_POINTS as f32);
    values.push(count);
    let mut points = Vec::with_capacity(MAX_POINTS);
    for k in 0..count as usize {
        let point = [17 + 2 * k, 18 + 2 * k].map(|i| p(i).map(|v| (v - 1.0) * 100.0));
        points.push(within(&[point[0]?, point[1]?], &CURVE_POINT_CONTROLS, &mut unmapped));
    }
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    points.resize(MAX_POINTS, vec![0.0; 2]);
    values.extend(points.concat());
    let mut settings = EffectSettings::of(EffectKind::DynamicsProcessing);
    settings.values = values;
    Some(SlotImport::Mapped { settings, unmapped })
}

fn hard_limiter(component: Node) -> Option<SlotImport> {
    let raw = (0..LIMITER_SCALES.len()).map(|i| param(component, i)).collect::<Option<Vec<f32>>>()?;
    let scaled: Vec<f32> = raw.iter().zip(LIMITER_SCALES).map(|(v, (low, high))| low + v.clamp(0.0, 1.0) * (high - low)).collect();
    let mut unmapped = Vec::new();
    if param(component, 5).is_some_and(|v| v < 0.5) {
        unmapped.push(Unmapped::Feature("decay to ceiling off"));
    }
    let mut settings = EffectSettings::of(EffectKind::Limiter);
    settings.values = within(&scaled, &LIMITER_CONTROLS, &mut unmapped);
    settings.values.push(f32::from(u8::from(param(component, 4)? >= 0.5)));
    settings.choice = usize::from(param(component, 6).is_some_and(|v| v >= 0.5));
    Some(SlotImport::Mapped { settings, unmapped })
}

fn amplify(component: Node) -> Option<SlotImport> {
    let (low, high) = AMPLIFY_DB;
    let gains = AMPLIFY_GAINS.map(|i| param(component, i).map(|v| low + v * (high - low)));
    let mut unmapped = Vec::new();
    let mut settings = EffectSettings::of(EffectKind::Amplify);
    settings.values = within(&[gains[0]?, gains[1]?], &AMPLIFY_CONTROLS, &mut unmapped);
    settings.values.push(f32::from(u8::from(param(component, AMPLIFY_LINK)? >= 0.5)));
    Some(SlotImport::Mapped { settings, unmapped })
}

fn fitted(kind: EffectKind, values: &[f32], controls: &[Control], mut unmapped: Vec<Unmapped>) -> SlotImport {
    let mut settings = EffectSettings::of(kind);
    settings.values = within(values, controls, &mut unmapped);
    SlotImport::Mapped { settings, unmapped }
}

fn within(values: &[f32], controls: &[Control], unmapped: &mut Vec<Unmapped>) -> Vec<f32> {
    values
        .iter()
        .zip(controls)
        .map(|(&value, c)| {
            let used = value.clamp(c.min, c.max);
            if used != value {
                unmapped.push(Unmapped::Clamped { setting: c.name, unit: c.unit, value, used });
            }
            used
        })
        .collect()
}

fn child_text<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.children().find(|n| n.has_tag_name(name))?.text()
}

#[cfg(test)]
#[path = "sesx_effects_tests.rs"]
pub(crate) mod tests;
