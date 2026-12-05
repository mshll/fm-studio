use crate::fx::{self, Outcome, Work};
pub use fm_studio_engine::{EQ_BANDS, EffectKind as Kind, EffectSettings as Values};
use fm_studio_engine::{Amplify, NoisePrint, RackTarget, NormalizeTarget, Session, Span, normalize, preview};
use rune::{PopupItem, PopupMenu, TextEdit};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub const GROUPS: [(&str, &[Kind]); 4] = [
    ("Amplitude and Compression", &[Kind::Amplify, Kind::Normalize, Kind::FadeIn, Kind::FadeOut, Kind::Compressor, Kind::Limiter]),
    ("Noise Reduction / Restoration", &[Kind::CapturePrint, Kind::NoiseReduction, Kind::Hum, Kind::Dc]),
    ("Filter and EQ", &[Kind::Eq]),
    ("Special", &[Kind::Invert, Kind::Reverse, Kind::Silence]),
];

fn menu_title(kind: Kind) -> String {
    if kind.has_settings() { format!("{}…", kind.name()) } else { kind.name().to_string() }
}

pub fn instant_work(kind: Kind) -> Option<Work> {
    match kind {
        Kind::CapturePrint => Some(Box::new(|session: &Session, span: Span| {
            NoisePrint::capture(session, span)
                .map(Outcome::Print)
                .ok_or_else(|| std::io::Error::other("the range holds no audio to take a noise print from"))
        })),
        Kind::Dc | Kind::Invert | Kind::Reverse => work(&Values::of(kind), None),
        _ => None,
    }
}

pub fn work(values: &Values, print: Option<Arc<NoisePrint>>) -> Option<Work> {
    match values.kind {
        Kind::CapturePrint | Kind::Silence => return None,
        Kind::NoiseReduction if print.is_none() => return None,
        _ => {}
    }
    let values = values.clone();
    Some(fx::edit(move |session, span| values.apply(session, span, print, &AtomicBool::new(false))))
}

pub fn menu(has_print: bool) -> PopupMenu {
    GROUPS.iter().fold(PopupMenu::new(), |menu, (title, kinds)| {
        let items = kinds.iter().map(|k| {
            let item = PopupItem::new(k.id(), menu_title(*k)).enabled(*k != Kind::NoiseReduction || has_print);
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
    Insert { target: RackTarget, index: usize },
    Slot { target: RackTarget, id: u64 },
}

pub struct Dialog {
    pub kind: Kind,
    pub params: Vec<Param>,
    pub choice: Option<Choice>,
    pub bands_on: [bool; EQ_BANDS],
    pub note: Option<String>,
    pub configure: Option<Configure>,
}

const DB: (f32, f32, f32) = (-48.0, 48.0, 0.1);

impl Dialog {
    pub fn new(kind: Kind) -> Dialog {
        let mut d = Dialog { kind, params: Vec::new(), choice: None, bands_on: [true; EQ_BANDS], note: None, configure: None };
        match kind {
            Kind::Amplify => d.params.push(Param::new("Gain", "dB", DB, 1, 0.0)),
            Kind::Normalize => {
                d.choice = Some(Choice { label: "Normalize to", options: &["Peak", "Loudness"], index: 0 });
                d.params.push(Param::new("Peak", "dBFS", (-60.0, 0.0, 0.1), 1, 0.0));
                d.params.push(Param::new("Loudness", "LUFS", (-60.0, 0.0, 0.1), 1, 0.0));
            }
            Kind::FadeIn | Kind::FadeOut => {
                d.choice = Some(Choice { label: "Shape", options: &["Linear", "Logarithmic", "S-curve"], index: 0 });
            }
            Kind::Compressor => {
                d.params.push(Param::new("Threshold", "dB", (-60.0, 0.0, 0.5), 1, 0.0));
                d.params.push(Param::new("Ratio", ": 1", (1.0, 30.0, 0.5), 1, 0.0));
                d.params.push(Param::new("Attack", "ms", (0.1, 500.0, 1.0), 1, 0.0));
                d.params.push(Param::new("Release", "ms", (1.0, 5000.0, 10.0), 0, 0.0));
                d.params.push(Param::new("Output gain", "dB", (-24.0, 24.0, 0.5), 1, 0.0));
            }
            Kind::Limiter => {
                d.params.push(Param::new("Maximum amplitude", "dB", (-30.0, 0.0, 0.1), 1, 0.0));
                d.params.push(Param::new("Input boost", "dB", (0.0, 30.0, 0.5), 1, 0.0));
                d.params.push(Param::new("Look-ahead", "ms", (0.0, 20.0, 0.5), 1, 0.0));
                d.params.push(Param::new("Release", "ms", (1.0, 1000.0, 5.0), 0, 0.0));
            }
            Kind::NoiseReduction => {
                d.params.push(Param::new("Reduce by", "dB", (0.0, 60.0, 1.0), 0, 0.0));
                d.params.push(Param::new("Sensitivity", "%", (0.0, 100.0, 1.0), 0, 0.0));
            }
            Kind::Hum => {
                d.choice = Some(Choice { label: "Mains", options: &["50 Hz", "60 Hz"], index: 0 });
                d.params.push(Param::new("Harmonics", "", (1.0, 10.0, 1.0), 0, 0.0));
                d.params.push(Param::new("Q", "", (5.0, 200.0, 1.0), 0, 0.0));
            }
            Kind::Eq => {
                for _ in 0..EQ_BANDS {
                    d.params.push(Param::new("Frequency", "Hz", (20.0, 20_000.0, 1.0), 0, 0.0));
                    d.params.push(Param::new("Gain", "dB", (-30.0, 30.0, 0.5), 1, 0.0));
                    d.params.push(Param::new("Q", "", (0.1, 20.0, 0.1), 2, 0.0));
                }
            }
            _ => {}
        }
        d.load(&Values::of(kind));
        d
    }

    fn load(&mut self, values: &Values) {
        for (p, v) in self.params.iter_mut().zip(&values.values) {
            p.set(*v);
        }
        if let Some(c) = &mut self.choice {
            c.index = values.choice.min(c.options.len().saturating_sub(1));
        }
        self.bands_on = values.bands_on;
    }

    pub fn configure(values: &Values, configure: Configure) -> Dialog {
        let mut d = Dialog::new(values.kind);
        d.load(values);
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
        work(&self.values(), print)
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
