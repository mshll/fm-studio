use crate::fx::{self, Outcome, Work};
use fm_studio_engine::{
    Amplify, Compressor, DcRemove, Effect, Eq, FadeIn, FadeOut, FadeShape, HumRemoval, Invert, Limiter, Mains,
    NoisePrint, NoiseReduction, NormalizeTarget, Session, Span, apply, dc_offset, normalize, preview, reverse,
};
use rune::{PopupItem, PopupMenu, TextEdit};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Amplify,
    Normalize,
    FadeIn,
    FadeOut,
    Compressor,
    Limiter,
    CapturePrint,
    NoiseReduction,
    Hum,
    Dc,
    Eq,
    Invert,
    Reverse,
    Silence,
}

pub const GROUPS: [(&str, &[Kind]); 4] = [
    ("Amplitude and Compression", &[Kind::Amplify, Kind::Normalize, Kind::FadeIn, Kind::FadeOut, Kind::Compressor, Kind::Limiter]),
    ("Noise Reduction / Restoration", &[Kind::CapturePrint, Kind::NoiseReduction, Kind::Hum, Kind::Dc]),
    ("Filter and EQ", &[Kind::Eq]),
    ("Special", &[Kind::Invert, Kind::Reverse, Kind::Silence]),
];

pub const SHAPES: [(&str, FadeShape); 3] =
    [("Linear", FadeShape::Linear), ("Logarithmic", FadeShape::Logarithmic), ("S-curve", FadeShape::SCurve)];
pub const EQ_BANDS: usize = 5;

impl Kind {
    pub fn id(self) -> &'static str {
        match self {
            Kind::Amplify => "amplify",
            Kind::Normalize => "normalize",
            Kind::FadeIn => "fade-in",
            Kind::FadeOut => "fade-out",
            Kind::Compressor => "compressor",
            Kind::Limiter => "limiter",
            Kind::CapturePrint => "capture-print",
            Kind::NoiseReduction => "noise-reduction",
            Kind::Hum => "hum",
            Kind::Dc => "dc",
            Kind::Eq => "eq",
            Kind::Invert => "invert",
            Kind::Reverse => "reverse",
            Kind::Silence => "silence",
        }
    }

    pub fn from_id(id: &str) -> Option<Kind> {
        GROUPS.iter().flat_map(|(_, kinds)| kinds.iter().copied()).find(|k| k.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Amplify => "Amplify",
            Kind::Normalize => "Normalize",
            Kind::FadeIn => "Fade In",
            Kind::FadeOut => "Fade Out",
            Kind::Compressor => "Single-band Compressor",
            Kind::Limiter => "Hard Limiter",
            Kind::CapturePrint => "Capture Noise Print",
            Kind::NoiseReduction => "Noise Reduction",
            Kind::Hum => "Hum Removal",
            Kind::Dc => "DC Offset",
            Kind::Eq => "Parametric Equalizer",
            Kind::Invert => "Invert",
            Kind::Reverse => "Reverse",
            Kind::Silence => "Silence",
        }
    }

    pub fn has_dialog(self) -> bool {
        !matches!(self, Kind::CapturePrint | Kind::Dc | Kind::Invert | Kind::Reverse | Kind::Silence)
    }

    fn title(self) -> String {
        if self.has_dialog() { format!("{}…", self.name()) } else { self.name().to_string() }
    }

    pub fn work(self) -> Option<Work> {
        Some(match self {
            Kind::CapturePrint => Box::new(|session: &Session, span: Span| {
                NoisePrint::capture(session, span)
                    .map(Outcome::Print)
                    .ok_or_else(|| std::io::Error::other("the range holds no audio to take a noise print from"))
            }),
            Kind::Dc => fx::edit(|session, span| {
                let mut dc: DcRemove = dc_offset(session, span);
                apply(session, span, &mut dc)
            }),
            Kind::Invert => fx::edit(|session, span| apply(session, span, &mut Invert)),
            Kind::Reverse => fx::edit(reverse),
            _ => return None,
        })
    }
}

pub fn menu(has_print: bool) -> PopupMenu {
    GROUPS.iter().fold(PopupMenu::new(), |menu, (title, kinds)| {
        let items = kinds.iter().map(|k| {
            let item = PopupItem::new(k.id(), k.title()).enabled(*k != Kind::NoiseReduction || has_print);
            match (k, "shift+p".parse()) {
                (Kind::CapturePrint, Ok(shortcut)) => item.key_equivalent(shortcut),
                _ => item,
            }
        });
        menu.submenu(*title, PopupMenu::new().items(items))
    })
}

pub struct Param {
    pub label: &'static str,
    pub unit: &'static str,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub decimals: usize,
    pub value: f32,
    pub edit: TextEdit,
}

impl Param {
    pub fn new(label: &'static str, unit: &'static str, (min, max, step): (f32, f32, f32), decimals: usize, value: f32) -> Param {
        Param { label, unit, min, max, step, decimals, value, edit: TextEdit::new(format_value(value, decimals)) }
    }

    pub fn set(&mut self, value: f32) {
        self.value = value.clamp(self.min, self.max);
        self.edit.replace_text(format_value(self.value, self.decimals));
    }

    pub fn commit_text(&mut self) {
        let value = parse_value(&self.edit.text, self.min, self.max).unwrap_or(self.value);
        self.set(value);
    }

    pub fn current(&self) -> f32 {
        parse_value(&self.edit.text, self.min, self.max).unwrap_or(self.value)
    }

    pub fn set_frac(&mut self, frac: f32) {
        let raw = self.min + frac.clamp(0.0, 1.0) * (self.max - self.min);
        self.set((raw / self.step).round() * self.step);
    }

    pub fn step_by(&mut self, steps: i32) {
        self.set(self.current() + steps as f32 * self.step);
    }

    pub fn frac(&self) -> f32 {
        if self.max > self.min { (self.value - self.min) / (self.max - self.min) } else { 0.0 }
    }
}

pub struct Choice {
    pub label: &'static str,
    pub options: &'static [&'static str],
    pub index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Configure {
    Add,
    Step(usize),
}

pub struct Dialog {
    pub kind: Kind,
    pub params: Vec<Param>,
    pub choice: Option<Choice>,
    pub bands_on: [bool; EQ_BANDS],
    pub note: Option<String>,
    pub configure: Option<Configure>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Values {
    pub kind: Kind,
    pub values: Vec<f32>,
    pub choice: usize,
    pub bands_on: [bool; EQ_BANDS],
}

const DB: (f32, f32, f32) = (-48.0, 48.0, 0.1);

impl Dialog {
    pub fn new(kind: Kind) -> Dialog {
        let mut d = Dialog { kind, params: Vec::new(), choice: None, bands_on: [true; EQ_BANDS], note: None, configure: None };
        match kind {
            Kind::Amplify => d.params.push(Param::new("Gain", "dB", DB, 1, 0.0)),
            Kind::Normalize => {
                d.choice = Some(Choice { label: "Normalize to", options: &["Peak", "Loudness"], index: 0 });
                d.params.push(Param::new("Peak", "dBFS", (-60.0, 0.0, 0.1), 1, -1.0));
                d.params.push(Param::new("Loudness", "LUFS", (-60.0, 0.0, 0.1), 1, -23.0));
            }
            Kind::FadeIn | Kind::FadeOut => {
                d.choice = Some(Choice { label: "Shape", options: &["Linear", "Logarithmic", "S-curve"], index: 0 });
            }
            Kind::Compressor => {
                let c = Compressor::default();
                d.params.push(Param::new("Threshold", "dB", (-60.0, 0.0, 0.5), 1, c.threshold_db));
                d.params.push(Param::new("Ratio", ": 1", (1.0, 30.0, 0.5), 1, c.ratio));
                d.params.push(Param::new("Attack", "ms", (0.1, 500.0, 1.0), 1, c.attack_ms));
                d.params.push(Param::new("Release", "ms", (1.0, 5000.0, 10.0), 0, c.release_ms));
                d.params.push(Param::new("Output gain", "dB", (-24.0, 24.0, 0.5), 1, c.makeup_db));
            }
            Kind::Limiter => {
                let l = Limiter::default();
                d.params.push(Param::new("Maximum amplitude", "dB", (-30.0, 0.0, 0.1), 1, l.ceiling_db));
                d.params.push(Param::new("Input boost", "dB", (0.0, 30.0, 0.5), 1, l.input_gain_db));
                d.params.push(Param::new("Look-ahead", "ms", (0.0, 20.0, 0.5), 1, l.lookahead_ms));
                d.params.push(Param::new("Release", "ms", (1.0, 1000.0, 5.0), 0, l.release_ms));
            }
            Kind::NoiseReduction => {
                let n = NoiseReduction::default();
                d.params.push(Param::new("Reduce by", "dB", (0.0, 60.0, 1.0), 0, n.reduction_db));
                d.params.push(Param::new("Sensitivity", "%", (0.0, 100.0, 1.0), 0, n.sensitivity * 100.0));
            }
            Kind::Hum => {
                let h = HumRemoval::default();
                d.choice = Some(Choice { label: "Mains", options: &["50 Hz", "60 Hz"], index: usize::from(h.mains == Mains::Hz60) });
                d.params.push(Param::new("Harmonics", "", (1.0, 10.0, 1.0), 0, h.harmonics as f32));
                d.params.push(Param::new("Q", "", (5.0, 200.0, 1.0), 0, h.q));
            }
            Kind::Eq => {
                for band in Eq::default().bands {
                    d.params.push(Param::new("Frequency", "Hz", (20.0, 20_000.0, 1.0), 0, band.freq));
                    d.params.push(Param::new("Gain", "dB", (-30.0, 30.0, 0.5), 1, band.gain_db));
                    d.params.push(Param::new("Q", "", (0.1, 20.0, 0.1), 2, band.q));
                }
            }
            _ => {}
        }
        d
    }

    pub fn configure(values: &Values, configure: Configure) -> Dialog {
        let mut d = Dialog::new(values.kind);
        for (p, v) in d.params.iter_mut().zip(&values.values) {
            p.set(*v);
        }
        if let Some(c) = &mut d.choice {
            c.index = values.choice.min(c.options.len().saturating_sub(1));
        }
        d.bands_on = values.bands_on;
        d.configure = Some(configure);
        d
    }

    pub fn shown(&self) -> Vec<usize> {
        match (self.kind, &self.choice) {
            (Kind::Normalize, Some(c)) => vec![c.index.min(1)],
            _ => (0..self.params.len()).collect(),
        }
    }

    pub fn values(&self) -> Values {
        Values {
            kind: self.kind,
            values: self.params.iter().map(Param::current).collect(),
            choice: self.choice.as_ref().map_or(0, |c| c.index),
            bands_on: self.bands_on,
        }
    }

    pub fn apply_work(&self, print: Option<Arc<NoisePrint>>) -> Option<Work> {
        self.values().work(print)
    }

    pub fn preview_work(&self, print: Option<Arc<NoisePrint>>, rate: u32) -> Option<Work> {
        let max = fx::PREVIEW_SECONDS * u64::from(rate);
        let values = self.values();
        let target = values.target();
        let mut effect = match target {
            Some(_) => None,
            None => Some(values.effect(print)?),
        };
        Some(Box::new(move |session, span| {
            let rendered = match (target, effect.as_mut()) {
                (Some(target), _) => preview(session, span, &mut measured(session, span, target)?, max)?,
                (None, Some(effect)) => preview(session, span, effect.as_mut(), max)?,
                (None, None) => return Err(std::io::Error::other("nothing to preview")),
            };
            Ok(Outcome::Preview(rendered))
        }))
    }
}

impl Values {
    pub fn of(kind: Kind) -> Values {
        Dialog::new(kind).values()
    }

    fn value(&self, i: usize) -> f32 {
        self.values.get(i).copied().unwrap_or(0.0)
    }

    pub fn eq(&self) -> Eq {
        let mut eq = Eq::default();
        for (b, band) in eq.bands.iter_mut().enumerate() {
            band.freq = self.value(b * 3);
            band.gain_db = self.value(b * 3 + 1);
            band.q = self.value(b * 3 + 2);
            band.enabled = self.bands_on[b];
        }
        eq
    }

    fn shape(&self) -> FadeShape {
        SHAPES.get(self.choice).map_or(FadeShape::Linear, |(_, s)| *s)
    }

    pub fn effect(&self, print: Option<Arc<NoisePrint>>) -> Option<Box<dyn Effect>> {
        Some(match self.kind {
            Kind::Amplify => Box::new(Amplify { gain_db: self.value(0) }),
            Kind::FadeIn => Box::new(FadeIn::new(self.shape())),
            Kind::FadeOut => Box::new(FadeOut::new(self.shape())),
            Kind::Compressor => {
                let mut c = Compressor::default();
                c.threshold_db = self.value(0);
                c.ratio = self.value(1);
                c.attack_ms = self.value(2);
                c.release_ms = self.value(3);
                c.makeup_db = self.value(4);
                Box::new(c)
            }
            Kind::Limiter => {
                let mut l = Limiter::default();
                l.ceiling_db = self.value(0);
                l.input_gain_db = self.value(1);
                l.lookahead_ms = self.value(2);
                l.release_ms = self.value(3);
                Box::new(l)
            }
            Kind::NoiseReduction => {
                let mut n = NoiseReduction::default();
                n.print = print?;
                n.reduction_db = self.value(0);
                n.sensitivity = self.value(1) / 100.0;
                Box::new(n)
            }
            Kind::Hum => {
                let mut h = HumRemoval::default();
                h.mains = if self.choice == 1 { Mains::Hz60 } else { Mains::Hz50 };
                h.harmonics = self.value(0).round() as usize;
                h.q = self.value(1);
                Box::new(h)
            }
            Kind::Eq => Box::new(self.eq()),
            _ => return None,
        })
    }

    pub fn target(&self) -> Option<NormalizeTarget> {
        (self.kind == Kind::Normalize).then(|| match self.choice {
            1 => NormalizeTarget::Loudness(self.value(1)),
            _ => NormalizeTarget::Peak(self.value(0)),
        })
    }

    pub fn work(&self, print: Option<Arc<NoisePrint>>) -> Option<Work> {
        if !self.kind.has_dialog() {
            return self.kind.work().filter(|_| self.kind != Kind::CapturePrint);
        }
        if let Some(target) = self.target() {
            return Some(fx::edit(move |session, span| {
                let mut amp = measured(session, span, target)?;
                apply(session, span, &mut amp)
            }));
        }
        let mut effect = self.effect(print)?;
        Some(fx::edit(move |session, span| apply(session, span, effect.as_mut())))
    }
}

const UNMEASURABLE: &str = "select a longer or louder range";

fn measured(session: &Session, span: Span, target: NormalizeTarget) -> std::io::Result<Amplify> {
    normalize(session, span, target).ok_or_else(|| std::io::Error::other(UNMEASURABLE))
}

pub fn parse_value(text: &str, min: f32, max: f32) -> Option<f32> {
    let text = text.trim().replace(['−', '–'], "-").replace(',', ".");
    let number: String = text.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.')).collect();
    let value: f32 = number.parse().ok()?;
    value.is_finite().then(|| value.clamp(min, max))
}

pub fn format_value(value: f32, decimals: usize) -> String {
    format!("{value:.decimals$}")
}

#[cfg(test)]
#[path = "dialog_tests.rs"]
mod tests;
