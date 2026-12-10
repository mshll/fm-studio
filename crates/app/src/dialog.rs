use crate::curve_graph::CurveEdit;
use crate::eq_graph::Graph;
use crate::fx::{self, Outcome, Work};
use crate::presets::Preset;
use fm_studio_engine::{
    Amplify, Band, BandKind, CURVE_MAX_DB, CURVE_MIN_DB, Eq, FIRST_ORDER, MAX_POINTS, MAX_SLOPE, MIN_POINTS, NoisePrint, NormalizeTarget,
    RackTarget, SECOND_ORDER, Session, Span, band_only, normalize, preview,
};
pub use fm_studio_engine::{EQ_BANDS, EffectKind as Kind, EffectSettings as Values};
use rune::{PopupItem, PopupMenu, TextEdit};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub const TOP: [Kind; 3] = [Kind::Invert, Kind::Reverse, Kind::Silence];

pub const GROUPS: [(&str, &[Kind]); 6] = [
    (
        "Amplitude and Compression",
        &[
            Kind::Amplify,
            Kind::DeEsser,
            Kind::Dynamics,
            Kind::DynamicsProcessing,
            Kind::FadeIn,
            Kind::FadeOut,
            Kind::Limiter,
            Kind::Multiband,
            Kind::Normalize,
            Kind::Compressor,
        ],
    ),
    ("Delay and Echo", &[Kind::Delay]),
    ("Filter and EQ", &[Kind::Eq]),
    ("Noise Reduction / Restoration", &[Kind::CapturePrint, Kind::NoiseReduction, Kind::Hum, Kind::DeReverb, Kind::Dc]),
    ("Reverb", &[Kind::Reverb]),
    ("Special", &[Kind::Mastering]),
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
        Kind::Dc | Kind::Invert | Kind::Reverse => work(&Values::of(kind), None, Band::FULL),
        _ => None,
    }
}

pub fn work(values: &Values, print: Option<Arc<NoisePrint>>, band: Band) -> Option<Work> {
    match values.kind {
        Kind::CapturePrint | Kind::Silence => return None,
        Kind::NoiseReduction if print.is_none() => return None,
        _ => {}
    }
    let values = values.clone();
    Some(fx::edit(move |session, span| values.apply_in(session, span, band, print, &AtomicBool::new(false))))
}

pub fn menu(heal: PopupItem, has_print: bool, can_apply: bool) -> PopupMenu {
    let item = |k: Kind| {
        let item = PopupItem::new(k.id(), menu_title(k)).enabled(can_apply && (k != Kind::NoiseReduction || has_print));
        match (k, "shift+p".parse()) {
            (Kind::CapturePrint, Ok(shortcut)) => item.key_equivalent(shortcut),
            _ => item,
        }
    };
    let menu = PopupMenu::new().items(TOP.map(item)).separator().item(heal).separator();
    GROUPS.iter().fold(menu, |menu, (title, kinds)| menu.submenu(*title, PopupMenu::new().items(kinds.iter().map(|k| item(*k)))))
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
    pub log: bool,
    pub trim: bool,
    pub scale: f64,
}

const LOG_STEP: f32 = 0.01;

impl Param {
    pub fn new(label: &'static str, unit: &'static str, (min, max, step): (f32, f32, f32), decimals: usize, value: f32) -> Param {
        Param {
            label,
            unit,
            min,
            max,
            step,
            decimals,
            value,
            edit: TextEdit::new(shown_value(value, decimals, true)),
            log: false,
            trim: true,
            scale: 1.0,
        }
    }

    pub fn log(self) -> Param {
        Param { log: self.min > 0.0, ..self }
    }

    pub fn keep_zeros(self) -> Param {
        let text = shown_value(self.value, self.decimals, false);
        Param { trim: false, edit: TextEdit::new(text), ..self }
    }

    pub fn shown_in(&mut self, unit: &'static str, scale: f64, decimals: usize) {
        (self.unit, self.scale, self.decimals) = (unit, scale, decimals);
        self.edit.replace_text(self.text_of(self.value));
    }

    fn text_of(&self, value: f32) -> String {
        shown_value((f64::from(value) * self.scale) as f32, self.decimals, self.trim)
    }

    pub fn frac_of(&self, value: f32) -> f32 {
        if self.max <= self.min {
            return 0.0;
        }
        let frac = match self.log {
            true => (value / self.min).ln() / (self.max / self.min).ln(),
            false => (value - self.min) / (self.max - self.min),
        };
        frac.clamp(0.0, 1.0)
    }

    pub fn at_frac(&self, frac: f32) -> f32 {
        let frac = frac.clamp(0.0, 1.0);
        match self.log {
            true => self.min * (self.max / self.min).powf(frac),
            false => self.min + frac * (self.max - self.min),
        }
    }

    pub fn set(&mut self, value: f32) {
        self.value = value.clamp(self.min, self.max);
        self.edit.replace_text(self.text_of(self.value));
    }

    pub fn commit_text(&mut self) {
        self.set(self.current());
    }

    pub fn current(&self) -> f32 {
        if self.edit.text == self.text_of(self.value) {
            return self.value;
        }
        let shown = |v: f32| (f64::from(v) * self.scale) as f32;
        let typed = parse_value(&self.edit.text, shown(self.min), shown(self.max));
        typed.map_or(self.value, |v| ((f64::from(v) / self.scale) as f32).clamp(self.min, self.max))
    }

    pub fn slide(&mut self, frac: f32, fine: bool) {
        self.set(self.snap(self.at_frac(frac), fine || self.log));
    }

    pub fn fine(&self) -> f32 {
        ((10f64.powi(-(self.decimals as i32)) / self.scale) as f32).min(self.step)
    }

    fn snap(&self, value: f32, fine: bool) -> f32 {
        let grid = if fine { self.fine() } else { self.step };
        (value / grid).round() * grid
    }

    pub fn nudge(&mut self, steps: i32, fine: bool) {
        let current = self.current();
        if !self.log {
            let by = if fine { self.fine() } else { self.step };
            self.set(self.snap(current + steps as f32 * by, true));
            return;
        }
        let by = if fine { LOG_STEP / 10.0 } else { LOG_STEP };
        let next = self.snap(self.at_frac(self.frac_of(current) + steps as f32 * by), true);
        self.set(if next == current { current + steps.signum() as f32 * self.fine() } else { next });
    }

    pub fn scrub(&mut self, from: f32, dx: f32, width: f32, fine: bool) {
        let per_point = 1.0 / width.max(1.0) / if fine { 10.0 } else { 1.0 };
        let raw = match self.log {
            true => self.at_frac(self.frac_of(from) + dx * per_point),
            false => from + dx * per_point * (self.max - self.min),
        };
        self.set(self.snap(raw, fine || self.log));
    }

    pub fn display(&self) -> String {
        true_minus(self.text_of(self.current()))
    }

    pub fn step_by(&mut self, steps: i32) {
        self.set(self.current() + steps as f32 * self.step);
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

#[derive(Debug, Clone, PartialEq)]
pub enum Named {
    User(Preset),
    ReadOnly(String),
}

impl Named {
    pub fn name(&self) -> &str {
        match self {
            Named::User(preset) => &preset.name,
            Named::ReadOnly(name) => name,
        }
    }
}

pub struct Dialog {
    pub kind: Kind,
    pub params: Vec<Param>,
    pub choice: Option<Choice>,
    pub bands_on: [bool; EQ_BANDS],
    pub note: Option<String>,
    pub taken_print: Option<Arc<NoisePrint>>,
    pub configure: Option<Configure>,
    pub on: bool,
    pub typing: Option<usize>,
    pub naming: Option<TextEdit>,
    pub preset: Option<(Named, Values)>,
    pub graph: Graph,
    pub curve: CurveEdit,
    pub tab: usize,
    rate: u32,
    defaults: Values,
    followed: Vec<f32>,
}

const MAX_HZ: f32 = 96_000.0;
const NO_FILE_RATE: u32 = 48_000;
const BEATS_PER_MS: f64 = 120.0 / 60_000.0;
const DELAY_TIMES: [usize; 2] = [0, 3];

pub const DEFAULT_PRESET: &str = "(Default)";
pub const CUSTOM_PRESET: &str = "(Custom)";

impl Dialog {
    pub fn new(kind: Kind) -> Dialog {
        let mut d = Dialog {
            kind,
            params: Vec::new(),
            choice: None,
            bands_on: [true; EQ_BANDS],
            note: None,
            taken_print: None,
            configure: None,
            on: true,
            typing: None,
            naming: None,
            preset: None,
            graph: Graph::default(),
            curve: CurveEdit::default(),
            tab: 0,
            rate: NO_FILE_RATE,
            defaults: Values::of(kind),
            followed: Vec::new(),
        };
        match kind {
            Kind::Amplify => {
                for label in ["Left", "Right"] {
                    d.params.push(Param::new(label, "dB", (-96.0, 48.0, 0.5), 1, 0.0));
                }
                d.params.push(Param::new("Link Sliders", "", (0.0, 1.0, 1.0), 0, 0.0));
            }
            Kind::Normalize => {
                d.choice = Some(Choice { label: "Normalize to", options: &["Peak", "Loudness"], index: 0 });
                d.params.push(Param::new("Peak", "dBFS", (-60.0, 0.0, 0.5), 1, 0.0));
                d.params.push(Param::new("Loudness", "LUFS", (-60.0, 0.0, 0.5), 1, 0.0));
            }
            Kind::FadeIn | Kind::FadeOut => {
                d.choice = Some(Choice { label: "Shape", options: &["Linear", "Logarithmic", "S-curve"], index: 0 });
            }
            Kind::Compressor => {
                d.params.push(Param::new("Threshold", "dB", (-60.0, 0.0, 0.1), 1, 0.0));
                d.params.push(Param::new("Ratio", "x:1", (1.0, 30.0, 1.0), 1, 0.0));
                d.params.push(Param::new("Attack", "ms", (0.0, 500.0, 1.0), 1, 0.0));
                d.params.push(Param::new("Release", "ms", (0.0, 5000.0, 1.0), 1, 0.0));
                d.params.push(Param::new("Output Gain", "dB", (-30.0, 30.0, 0.1), 1, 0.0));
            }
            Kind::Limiter => {
                d.params.push(Param::new("Maximum Amplitude", "dB", (-100.0, 0.0, 0.1), 1, 0.0).keep_zeros());
                d.params.push(Param::new("Input Boost", "dB", (-100.0, 50.0, 0.1), 1, 0.0).keep_zeros());
                d.params.push(Param::new("Look-Ahead Time", "ms", (5.0, 20.0, 0.1), 1, 0.0));
                d.params.push(Param::new("Release Time", "ms", (40.0, 200.0, 1.0), 0, 0.0));
                d.params.push(Param::new("Link Channels", "", (0.0, 1.0, 1.0), 0, 0.0));
                d.choice = Some(Choice { label: "Mode", options: &["Peak", "True Peak"], index: 0 });
            }
            Kind::Dynamics => {
                let threshold = || Param::new("Threshold", "dB", (-60.0, 0.0, 0.1), 1, 0.0);
                let ratio = || Param::new("Ratio", "", (1.0, 8.0, 0.1), 1, 0.0);
                let ms = |label, range: (f32, f32)| Param::new(label, "ms", (range.0, range.1, 0.1), 1, 0.0);
                d.params.extend([threshold(), ms("Attack", (0.1, 10.0)), ms("Release", (50.0, 500.0)), ms("Hold", (0.1, 100.0))]);
                d.params.extend([threshold(), ratio(), ms("Attack", (0.1, 10.0)), ms("Release", (10.0, 500.0))]);
                d.params.push(Param::new("MakeUp", "dB", (0.0, 24.0, 0.1), 1, 0.0));
                d.params.extend([threshold(), ratio(), threshold(), ms("Release", (10.0, 500.0))]);
            }
            Kind::Multiband => {
                let db = |label, range: (f32, f32)| Param::new(label, "dB", (range.0, range.1, 0.1), 1, 0.0);
                let ms = |label, max| Param::new(label, "ms", (0.0, max, 0.1), 1, 0.0);
                let crossover = |label| Param::new(label, "Hz", (20.0, 20_000.0, 1.0), 1, 0.0).log();
                d.params.extend([db("Output Gain", (-18.0, 18.0)), crossover("Low"), crossover("Mid"), crossover("High")]);
                for _ in 0..4 {
                    d.params.extend([db("Threshold", (-60.0, 0.0)), Param::new("Ratio", ":1", (1.0, 30.0, 0.1), 1, 0.0).log()]);
                    d.params.extend([ms("Attack", 500.0), ms("Release", 5000.0), db("Gain", (-18.0, 18.0))]);
                }
                d.params.extend([db("Threshold", (-60.0, 0.0)), db("Margin", (-60.0, 0.0)), ms("Attack", 20.0), ms("Release", 5000.0)]);
                d.params.push(Param::new("Brickwall Limiter", "", (0.0, 1.0, 1.0), 0, 0.0));
            }
            Kind::DeEsser => {
                d.choice = Some(Choice { label: "Mode", options: &["Broadband", "Multiband"], index: 0 });
                d.params.push(Param::new("Threshold", "dB", (-80.0, 0.0, 0.1), 1, 0.0));
                d.params.push(Param::new("Center Frequency", "Hz", (500.0, 12_000.0, 1.0), 0, 0.0).log());
                d.params.push(Param::new("Bandwidth", "Hz", (100.0, 7_500.0, 1.0), 0, 0.0).log());
                d.params.push(Param::new("Output Sibilance Only", "", (0.0, 1.0, 1.0), 0, 0.0));
            }
            Kind::NoiseReduction => {
                d.params.push(Param::new("Reduce by", "dB", (0.0, 60.0, 1.0), 0, 0.0));
                d.params.push(Param::new("Sensitivity", "%", (0.0, 100.0, 1.0), 0, 0.0));
            }
            Kind::DeReverb => {
                d.choice = Some(Choice { label: "Processing Focus", options: &["None", "Low", "Mid", "Inverse Mid", "High"], index: 0 });
                d.params.push(Param::new("Amount", "%", (0.0, 100.0, 1.0), 0, 0.0));
                d.params.push(Param::new("Gain", "dB", (0.0, 20.0, 1.0), 0, 0.0));
                d.params.push(Param::new("Auto Gain", "", (0.0, 1.0, 1.0), 0, 0.0));
            }
            Kind::Hum => {
                d.choice = Some(Choice { label: "Mains", options: &["50 Hz", "60 Hz"], index: 0 });
                d.params.push(Param::new("Number of Harmonics", "", (1.0, 8.0, 1.0), 0, 0.0));
                d.params.push(Param::new("Q", "", (5.0, 200.0, 1.0), 0, 0.0));
            }
            Kind::Eq => {
                for band in Eq::default().bands {
                    d.params.push(Param::new("Frequency", "Hz", (20.0, MAX_HZ, 1.0), 0, 0.0).log());
                    match band.kind {
                        BandKind::HighPass | BandKind::LowPass => {
                            d.params.push(Param::new("Slope", "dB/oct", (6.0, MAX_SLOPE, 6.0), 0, 0.0));
                            d.params.push(Param::new("Q", "", (0.1, 100.0, 0.1), 2, 0.0).log());
                        }
                        BandKind::LowShelf | BandKind::HighShelf => {
                            d.params.push(Param::new("Gain", "dB", (-48.0, 48.0, 0.1), 1, 0.0));
                            d.params.push(Param::new("Order", "", (FIRST_ORDER, SECOND_ORDER, 1.0), 0, 0.0));
                        }
                        BandKind::Peak => {
                            d.params.push(Param::new("Gain", "dB", (-48.0, 48.0, 0.1), 1, 0.0));
                            d.params.push(Param::new("Q", "", (0.1, 100.0, 0.01), 1, 0.0).log());
                        }
                    }
                }
                d.params.push(Param::new("Master Gain", "dB", (-96.0, 48.0, 0.1), 1, 0.0));
            }
            Kind::Delay => {
                d.choice = Some(Choice { label: "Delay Time Units", options: &["ms", "beats", "samples"], index: 0 });
                for _ in 0..2 {
                    d.params.push(Param::new("Delay Time", "ms", (-500.0, 500.0, 1.0), 2, 0.0).keep_zeros());
                    d.params.push(Param::new("Invert", "", (0.0, 1.0, 1.0), 0, 0.0));
                    d.params.push(Param::new("Mix", "%", (0.0, 100.0, 1.0), 0, 0.0));
                }
            }
            Kind::Reverb => {
                let percent = |label| Param::new(label, "%", (0.0, 100.0, 1.0), 1, 0.0);
                d.params.push(Param::new("Low Frequency Cut", "Hz", (20.0, 4000.0, 1.0), 0, 0.0).log());
                d.params.push(Param::new("High Frequency Cut", "Hz", (20.0, 20_000.0, 1.0), 0, 0.0).log());
                d.params.push(Param::new("Room Size", "", (1.0, 100.0, 1.0), 1, 0.0));
                d.params.push(Param::new("Width", "", (0.0, 100.0, 1.0), 1, 0.0));
                d.params.extend([percent("Diffusion"), percent("Damping")]);
                d.params.push(Param::new("Decay", "ms", (200.0, 10_000.0, 10.0), 1, 0.0).log());
                d.params.push(percent("Early Reflections"));
                d.params.push(Param::new("Early Reflections Delay", "", (0.0, 1.0, 0.01), 2, 0.0));
                d.params.extend([percent("Dry"), percent("Wet")]);
            }
            Kind::Mastering => {
                d.choice = Some(Choice { label: "Mode", options: &["Retro", "Tape", "Tube"], index: 0 });
                for _ in 0..3 {
                    d.params.push(Param::new("Frequency", "Hz", (20.0, 20_000.0, 1.0), 1, 0.0).log());
                    d.params.push(Param::new("Gain", "dB", (-30.0, 15.0, 0.1), 1, 0.0));
                    d.params.push(Param::new("Q", "Q", (0.2, 12.0, 0.1), 1, 0.0));
                }
                let amount = |min| Param::new("Amount", "%", (min, 100.0, 1.0), 0, 0.0);
                d.params.extend([amount(0.0), amount(0.0), amount(-100.0), amount(0.0)]);
                d.params.push(Param::new("Amount", "dB", (-30.0, 15.0, 0.1), 1, 0.0));
            }
            Kind::DynamicsProcessing => {
                let ms = |label, max| Param::new(label, "ms", (0.0, max, 1.0), 0, 0.0);
                let db = |label| Param::new(label, "dB", (-48.0, 48.0, 0.1), 1, 0.0);
                let hz = |label| Param::new(label, "Hz", (20.0, MAX_HZ, 1.0), 0, 0.0).log();
                let flag = |label| Param::new(label, "", (0.0, 1.0, 1.0), 0, 0.0);
                for _ in 0..2 {
                    d.params.extend([ms("Attack Time", 500.0), ms("Release Time", 2000.0)]);
                }
                d.params.push(ms("Look-Ahead Time", 500.0));
                d.params.extend([db("Input Gain"), db("Output Gain"), hz("Low Cutoff"), hz("High Cutoff")]);
                d.params.extend([
                    flag("Link Channels"),
                    flag("RMS"),
                    flag("Spline Curves"),
                    flag("Noise Gating (if expanding more than 50:1)"),
                ]);
                d.params.push(Param::new("Make-Up Gain", "dB", (0.0, 100.0, 0.1), 1, 0.0));
                d.params.push(Param::new("Points", "", (MIN_POINTS as f32, MAX_POINTS as f32, 1.0), 0, 0.0));
                for _ in 0..MAX_POINTS {
                    d.params.push(Param::new("Input", "dB", (CURVE_MIN_DB, CURVE_MAX_DB, 0.1), 3, 0.0));
                    d.params.push(Param::new("Output", "dB", (CURVE_MIN_DB, CURVE_MAX_DB, 0.1), 3, 0.0));
                }
            }
            _ => {}
        }
        d.load(&Values::of(kind));
        d.defaults = d.values();
        d
    }

    pub fn load(&mut self, values: &Values) {
        for (p, v) in self.params.iter_mut().zip(&values.values) {
            p.set(*v);
        }
        if let Some(c) = &mut self.choice {
            c.index = values.choice.min(c.options.len().saturating_sub(1));
        }
        self.bands_on = values.bands_on;
        self.show_units();
        self.followed = self.params.iter().map(Param::current).collect();
    }

    pub fn follow(&mut self, from: usize, to: usize, linked: bool) {
        let was = |i: usize| self.followed.get(i).copied().unwrap_or_default();
        let moved = self.params.get(from).map_or(0.0, |p| p.current() - was(from));
        let target = was(to) + moved;
        if linked && let Some(p) = self.params.get_mut(to) {
            p.set(target);
        }
        self.followed = self.params.iter().map(Param::current).collect();
    }

    pub fn choose(&mut self, index: usize) {
        if let Some(c) = &mut self.choice {
            c.index = index.min(c.options.len().saturating_sub(1));
        }
        self.show_units();
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn set_rate(&mut self, rate: u32) {
        self.rate = rate;
        self.show_units();
    }

    fn show_units(&mut self) {
        if self.kind != Kind::Delay {
            return;
        }
        let (unit, scale, decimals) = match self.choice.as_ref().map_or(0, |c| c.index) {
            1 => ("beats", BEATS_PER_MS, 3),
            2 => ("samples", f64::from(self.rate) / 1_000.0, 0),
            _ => ("ms", 1.0, 2),
        };
        for i in DELAY_TIMES {
            if let Some(p) = self.params.get_mut(i) {
                p.shown_in(unit, scale, decimals);
            }
        }
    }

    pub fn configure(values: &Values, configure: Configure) -> Dialog {
        let mut d = Dialog::new(values.kind);
        d.load(values);
        d.configure = Some(configure);
        d
    }

    pub fn reset(&mut self, i: usize) {
        let value = self.defaults.value(i);
        if let Some(p) = self.params.get_mut(i) {
            p.set(value);
        }
    }

    pub fn defaults(&self) -> &Values {
        &self.defaults
    }

    pub fn preset_name(&self) -> String {
        match self.named_preset() {
            Some(name) => name,
            None if self.values() == self.defaults => DEFAULT_PRESET.to_string(),
            None => CUSTOM_PRESET.to_string(),
        }
    }

    pub fn hold_preset(&mut self, named: Named) {
        self.preset = Some((named, self.values()));
    }

    fn held(&self) -> Option<&Named> {
        self.preset.as_ref().filter(|(_, saved)| *saved == self.values()).map(|(named, _)| named)
    }

    pub fn named_preset(&self) -> Option<String> {
        self.held().map(|named| named.name().to_string())
    }

    pub fn user_preset(&self) -> Option<&Preset> {
        match self.held()? {
            Named::User(preset) => Some(preset),
            Named::ReadOnly(_) => None,
        }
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

    pub fn apply_work(&self, print: Option<Arc<NoisePrint>>, band: Band) -> Option<Work> {
        work(&self.values(), print, band)
    }

    pub fn preview_work(&self, print: Option<Arc<NoisePrint>>, rate: u32, band: Band) -> Option<Work> {
        let max = fx::PREVIEW_SECONDS * u64::from(rate);
        let values = self.values();
        let target = values.target();
        let mut effect = match target {
            Some(_) => None,
            None => Some(values.effect(print)?),
        };
        Some(Box::new(move |session, span| {
            let rendered = match (target, effect.as_mut()) {
                (Some(target), _) => preview(session, span, &mut measured(session, span, band, target)?, max)?,
                (None, Some(effect)) => preview(session, span, effect.as_mut(), max)?,
                (None, None) => return Err(std::io::Error::other("nothing to preview")),
            };
            Ok(Outcome::Preview(rendered))
        }))
    }
}

const UNMEASURABLE: &str = "select a longer or louder range";

fn measured(session: &Session, span: Span, band: Band, target: NormalizeTarget) -> std::io::Result<Amplify> {
    normalize(&*band_only(session, span, band)?, span, target).ok_or_else(|| std::io::Error::other(UNMEASURABLE))
}

pub fn parse_value(text: &str, min: f32, max: f32) -> Option<f32> {
    let text = text.trim().replace(['−', '–'], "-").replace(',', ".");
    let number: String = text.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.')).collect();
    let value: f32 = number.parse().ok()?;
    value.is_finite().then(|| value.clamp(min, max))
}

pub fn format_value(value: f32, decimals: usize) -> String {
    let scale = 10f64.powi(decimals as i32);
    let rounded = (f64::from(value) * scale).round() / scale;
    format!("{:.decimals$}", rounded + 0.0)
}

pub fn shown_value(value: f32, decimals: usize, trim: bool) -> String {
    let text = format_value(value, decimals);
    match trim && text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => text,
    }
}

fn true_minus(text: String) -> String {
    text.replace('-', "\u{2212}")
}

pub fn format_number(value: f32, decimals: usize) -> String {
    true_minus(format_value(value, decimals))
}

pub struct Ticks {
    pub major: Vec<f32>,
    pub minor: Vec<f32>,
    pub decimals: usize,
}

const TICK_LABEL_PAD: f32 = 4.0;

pub fn log_ticks_spaced(min: f32, max: f32, width: f32, char_w: f32) -> Ticks {
    if !(min > 0.0 && max > min) {
        return Ticks { major: Vec::new(), minor: Vec::new(), decimals: 0 };
    }
    let slack = 1.0 + 1e-4;
    let decades = min.log10().floor() as i32..=max.log10().ceil() as i32;
    let along = |m: f32| decades.clone().map(move |e| m * 10f32.powi(e)).filter(|v| *v * slack >= min && *v <= max * slack);
    let at = |v: f32| (v / min).ln() / (max / min).ln() * width;
    let chars = |v: f32| format_number(v, tick_decimals(v)).chars().count() as f32;
    let clears = |u: f32, v: f32| (at(u) - at(v)).abs() >= (chars(u) + chars(v)) / 2.0 * char_w + TICK_LABEL_PAD;
    let mut major: Vec<f32> = along(1.0).collect();
    for m in [2.0, 4.0, 6.0, 8.0, 3.0, 5.0] {
        for v in along(m) {
            if width > 0.0 && major.iter().all(|u| clears(*u, v)) {
                major.push(v);
            }
        }
    }
    major.sort_by(f32::total_cmp);
    let minor = (2..10).flat_map(|m| along(m as f32)).filter(|v| !major.contains(v)).collect();
    let decimals = major.first().map_or(0, |v| tick_decimals(*v));
    Ticks { major, minor, decimals }
}

pub fn tick_decimals(value: f32) -> usize {
    (-value.log10().floor()).max(0.0) as usize
}

pub fn ticks(min: f32, max: f32, count: usize, step: f32) -> Ticks {
    ticks_spaced(min, max, (max - min) / count.max(1) as f32, step)
}

pub fn ticks_spaced(min: f32, max: f32, spacing: f32, step: f32) -> Ticks {
    let span = max - min;
    if span.is_nan() || span <= 0.0 || spacing.is_nan() || spacing <= 0.0 {
        return Ticks { major: Vec::new(), minor: Vec::new(), decimals: 0 };
    }
    let magnitude = 10f32.powf(spacing.log10().floor());
    let m = [1.0, 2.0, 5.0, 10.0].into_iter().find(|m| m * magnitude >= spacing * 0.999).unwrap_or(10.0);
    let major = m * magnitude;
    let minor = (major / if m == 2.0 { 4.0 } else { 5.0 }).max(step);
    let slack = span * 1e-4;
    let along = |every: f32| {
        let first = (min / every).floor() as i64;
        let last = (max / every).ceil() as i64;
        (first..=last).map(move |k| k as f32 * every).filter(move |v| *v >= min - slack && *v <= max + slack)
    };
    let majors: Vec<f32> = along(major).collect();
    let minors = along(minor).filter(|v| majors.iter().all(|m| (m - v).abs() > minor * 0.01)).collect();
    let decimals = (-major.log10().floor()).max(0.0) as usize;
    Ticks { major: majors, minor: minors, decimals }
}

#[cfg(test)]
#[path = "dialog_tests.rs"]
mod tests;
