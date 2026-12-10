use crate::effects::{band_only, dc_offset_cancellable, normalize_cancellable};
use crate::{
    Amplify, Band, BandKind, Compressor, CompressorSection, DcRemove, DeEssMode, DeEsser, DeReverb, DeReverbFocus, Delay, Dynamics,
    DynamicsProcessing, DynamicsProcessingParams, Effect, Eq, ExciterMode, ExpanderSection, FIRST_ORDER, FadeIn, FadeOut, FadeShape,
    GateSection, HumRemoval, Invert, Limiter, LimiterSection, Mains, Mastering, MasteringBand, Multiband, MultibandBand, MultibandLimiter,
    NoisePrint, NoiseReduction, NormalizeTarget, Reverb, ReverbParams, Session, Span, Tap, apply_cancellable, reverse_cancellable,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub const EQ_BANDS: usize = 9;
const EQ_GAIN: usize = EQ_BANDS * 3;
pub const FADE_SHAPES: [FadeShape; 3] = [FadeShape::Linear, FadeShape::Logarithmic, FadeShape::SCurve];
const UNMEASURABLE: &str = "select a longer or louder range";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EffectKind {
    Amplify,
    Normalize,
    FadeIn,
    FadeOut,
    Compressor,
    Limiter,
    Dynamics,
    DynamicsProcessing,
    Multiband,
    DeEsser,
    CapturePrint,
    NoiseReduction,
    DeReverb,
    Hum,
    Dc,
    Eq,
    Delay,
    Reverb,
    Mastering,
    Invert,
    Reverse,
    Silence,
    Plugin,
    Imported,
}

impl EffectKind {
    pub const ALL: [EffectKind; 24] = [
        EffectKind::Amplify,
        EffectKind::Normalize,
        EffectKind::FadeIn,
        EffectKind::FadeOut,
        EffectKind::Compressor,
        EffectKind::Limiter,
        EffectKind::Dynamics,
        EffectKind::DynamicsProcessing,
        EffectKind::Multiband,
        EffectKind::DeEsser,
        EffectKind::CapturePrint,
        EffectKind::NoiseReduction,
        EffectKind::DeReverb,
        EffectKind::Hum,
        EffectKind::Dc,
        EffectKind::Eq,
        EffectKind::Delay,
        EffectKind::Reverb,
        EffectKind::Mastering,
        EffectKind::Invert,
        EffectKind::Reverse,
        EffectKind::Silence,
        EffectKind::Plugin,
        EffectKind::Imported,
    ];

    pub fn id(self) -> &'static str {
        match self {
            EffectKind::Amplify => "amplify",
            EffectKind::Normalize => "normalize",
            EffectKind::FadeIn => "fade-in",
            EffectKind::FadeOut => "fade-out",
            EffectKind::Compressor => "compressor",
            EffectKind::Limiter => "limiter",
            EffectKind::Dynamics => "dynamics",
            EffectKind::DynamicsProcessing => "dynamics-processing",
            EffectKind::Multiband => "multiband",
            EffectKind::DeEsser => "deesser",
            EffectKind::CapturePrint => "capture-print",
            EffectKind::NoiseReduction => "noise-reduction",
            EffectKind::DeReverb => "dereverb",
            EffectKind::Hum => "hum",
            EffectKind::Dc => "dc",
            EffectKind::Eq => "eq",
            EffectKind::Delay => "delay",
            EffectKind::Reverb => "reverb",
            EffectKind::Mastering => "mastering",
            EffectKind::Invert => "invert",
            EffectKind::Reverse => "reverse",
            EffectKind::Silence => "silence",
            EffectKind::Plugin => "plugin",
            EffectKind::Imported => "imported",
        }
    }

    pub fn from_id(id: &str) -> Option<EffectKind> {
        EffectKind::ALL.into_iter().find(|k| k.id() == id)
    }

    pub fn name(self) -> &'static str {
        match self {
            EffectKind::Amplify => "Amplify",
            EffectKind::Normalize => "Normalize",
            EffectKind::FadeIn => "Fade In",
            EffectKind::FadeOut => "Fade Out",
            EffectKind::Compressor => "Single-band Compressor",
            EffectKind::Limiter => "Hard Limiter",
            EffectKind::Dynamics => "Dynamics",
            EffectKind::DynamicsProcessing => "Dynamics Processing",
            EffectKind::Multiband => "Multiband Compressor",
            EffectKind::DeEsser => "DeEsser",
            EffectKind::CapturePrint => "Capture Noise Print",
            EffectKind::NoiseReduction => "Noise Reduction",
            EffectKind::DeReverb => "DeReverb",
            EffectKind::Hum => "Hum Removal",
            EffectKind::Dc => "DC Offset",
            EffectKind::Eq => "Parametric Equalizer",
            EffectKind::Delay => "Delay",
            EffectKind::Reverb => "Studio Reverb",
            EffectKind::Mastering => "Mastering",
            EffectKind::Invert => "Invert",
            EffectKind::Reverse => "Reverse",
            EffectKind::Silence => "Silence",
            EffectKind::Plugin => "Plugin",
            EffectKind::Imported => "Imported effect",
        }
    }

    pub fn has_settings(self) -> bool {
        !matches!(
            self,
            EffectKind::CapturePrint
                | EffectKind::Dc
                | EffectKind::Invert
                | EffectKind::Reverse
                | EffectKind::Silence
                | EffectKind::Plugin
                | EffectKind::Imported
        )
    }

    pub fn is_live(self) -> bool {
        matches!(
            self,
            EffectKind::Amplify
                | EffectKind::Compressor
                | EffectKind::Limiter
                | EffectKind::Dynamics
                | EffectKind::DynamicsProcessing
                | EffectKind::Multiband
                | EffectKind::DeEsser
                | EffectKind::NoiseReduction
                | EffectKind::DeReverb
                | EffectKind::Hum
                | EffectKind::Eq
                | EffectKind::Delay
                | EffectKind::Reverb
                | EffectKind::Mastering
                | EffectKind::Invert
                | EffectKind::Plugin
        )
    }
}

impl Serialize for EffectKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for EffectKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<EffectKind, D::Error> {
        let id = String::deserialize(deserializer)?;
        EffectKind::from_id(&id).ok_or_else(|| serde::de::Error::custom(format!("unknown effect \"{id}\"")))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectSettings {
    pub kind: EffectKind,
    pub values: Vec<f32>,
    pub choice: usize,
    pub bands_on: [bool; EQ_BANDS],
}

impl EffectSettings {
    pub fn of(kind: EffectKind) -> EffectSettings {
        let (choice, values) = match kind {
            EffectKind::Amplify => (0, vec![0.0, 0.0, 1.0]),
            EffectKind::Normalize => (0, vec![-1.0, -23.0]),
            EffectKind::Compressor => {
                let c = Compressor::default();
                (0, vec![c.threshold_db, c.ratio, c.attack_ms, c.release_ms, c.makeup_db])
            }
            EffectKind::Limiter => {
                let l = Limiter::default();
                (0, vec![l.ceiling_db, l.input_gain_db, l.lookahead_ms, l.release_ms, f32::from(u8::from(l.link))])
            }
            EffectKind::Dynamics => {
                let Dynamics { gate: g, compressor: c, expander: e, limiter: l, .. } = Dynamics::default();
                let gate = [g.threshold_db, g.attack_ms, g.release_ms, g.hold_ms];
                let compressor = [c.threshold_db, c.ratio, c.attack_ms, c.release_ms, c.makeup_db];
                (0, [&gate[..], &compressor, &[e.threshold_db, e.ratio], &[l.threshold_db, l.release_ms]].concat())
            }
            EffectKind::Multiband => {
                let m = Multiband::default();
                let bands = m.bands.iter().flat_map(|b| [b.threshold_db, b.ratio, b.attack_ms, b.release_ms, b.gain_db]);
                let l = m.limiter;
                let limiter = [l.threshold_db, l.margin_db, l.attack_ms, l.release_ms, f32::from(u8::from(l.brickwall))];
                (0, [m.output_db].into_iter().chain(m.crossovers_hz).chain(bands).chain(limiter).collect())
            }
            EffectKind::DeEsser => {
                let d = DeEsser::default();
                let only = f32::from(u8::from(d.sibilance_only));
                (usize::from(d.mode == DeEssMode::Multiband), vec![d.threshold_db, d.center_hz, d.bandwidth_hz, only])
            }
            EffectKind::NoiseReduction => {
                let n = NoiseReduction::default();
                (0, vec![n.reduction_db, n.sensitivity * 100.0])
            }
            EffectKind::DeReverb => {
                let d = DeReverb::default();
                (d.focus as usize, vec![d.amount, d.gain_db, f32::from(u8::from(d.auto_gain))])
            }
            EffectKind::Hum => {
                let h = HumRemoval::default();
                (usize::from(h.mains == Mains::Hz60), vec![h.harmonics as f32, h.q])
            }
            EffectKind::Eq => {
                let eq = Eq::default();
                let bands = eq.bands.iter().flat_map(|b| match b.kind {
                    BandKind::HighPass | BandKind::LowPass => [b.freq, b.slope, b.q],
                    BandKind::LowShelf | BandKind::HighShelf => [b.freq, b.gain_db, FIRST_ORDER],
                    BandKind::Peak => [b.freq, b.gain_db, b.q],
                });
                (0, bands.chain([eq.gain_db]).collect())
            }
            EffectKind::Delay => {
                let d = Delay::default();
                let tap = |t: Tap| [t.time_ms, f32::from(u8::from(t.invert)), t.mix * 100.0];
                (0, tap(d.left).into_iter().chain(tap(d.right)).collect())
            }
            EffectKind::Reverb => (0, ReverbParams::default().values().to_vec()),
            EffectKind::Mastering => {
                let m = Mastering::default();
                let band = |b: MasteringBand| [b.freq, b.gain_db, b.q];
                let bands = [m.low_shelf, m.peak, m.high_shelf].into_iter().flat_map(band);
                let rest = [m.reverb, m.exciter, m.widener, m.maximizer, m.output_db];
                (m.exciter_mode as usize, bands.chain(rest).collect())
            }
            EffectKind::DynamicsProcessing => (0, DynamicsProcessingParams::default().values().to_vec()),
            _ => (0, Vec::new()),
        };
        let bands_on = match kind {
            EffectKind::Eq => Eq::default().bands.map(|b| b.enabled),
            EffectKind::Dynamics => {
                let d = Dynamics::default();
                let on = [d.gate.on, d.compressor.on, d.expander.on, d.limiter.on];
                std::array::from_fn(|i| on.get(i).copied().unwrap_or(true))
            }
            EffectKind::Multiband => {
                let m = Multiband::default();
                std::array::from_fn(|i| match i {
                    0..4 => m.bands[i].on,
                    4..8 => m.bands[i - 4].solo,
                    _ => m.limiter.on,
                })
            }
            EffectKind::Mastering => {
                let m = Mastering::default();
                let on = [m.low_shelf.on, m.peak.on, m.high_shelf.on];
                std::array::from_fn(|i| on.get(i).copied().unwrap_or(true))
            }
            _ => [true; EQ_BANDS],
        };
        EffectSettings { kind, values, choice, bands_on }
    }

    /// A value missing from a short list reads as the effect's default, as the effect window shows it.
    pub fn value(&self, i: usize) -> f32 {
        self.values.get(i).copied().unwrap_or_else(|| EffectSettings::of(self.kind).values.get(i).copied().unwrap_or(0.0))
    }

    pub fn eq(&self) -> Eq {
        let mut eq = Eq::default();
        for (b, band) in eq.bands.iter_mut().enumerate() {
            *band = band.with_audition(self.value(b * 3), self.value(b * 3 + 1), self.value(b * 3 + 2), self.bands_on[b]);
        }
        eq.gain_db = self.value(EQ_GAIN);
        eq
    }

    pub fn shape(&self) -> FadeShape {
        FADE_SHAPES.get(self.choice).copied().unwrap_or(FadeShape::Linear)
    }

    pub(crate) fn amplify(&self) -> Amplify {
        Amplify { gains_db: [self.value(0), self.value(1)] }
    }

    pub(crate) fn compressor(&self) -> Compressor {
        let mut c = Compressor::default();
        c.threshold_db = self.value(0);
        c.ratio = self.value(1);
        c.attack_ms = self.value(2);
        c.release_ms = self.value(3);
        c.makeup_db = self.value(4);
        c
    }

    pub(crate) fn limiter(&self) -> Limiter {
        let mut l = Limiter::default();
        l.ceiling_db = self.value(0);
        l.input_gain_db = self.value(1);
        l.lookahead_ms = self.value(2);
        l.release_ms = self.value(3);
        l.link = self.value(4) >= 0.5;
        l.true_peak = self.choice == 1;
        l
    }

    pub(crate) fn delay(&self) -> Delay {
        let tap = |base: usize| Tap { time_ms: self.value(base), invert: self.value(base + 1) >= 0.5, mix: self.value(base + 2) / 100.0 };
        let mut d = Delay::default();
        (d.left, d.right) = (tap(0), tap(3));
        d
    }

    pub fn mastering(&self) -> Mastering {
        let band = |b: usize| MasteringBand {
            on: self.bands_on[b],
            freq: self.value(b * 3),
            gain_db: self.value(b * 3 + 1),
            q: self.value(b * 3 + 2),
        };
        let mut m = Mastering::default();
        (m.low_shelf, m.peak, m.high_shelf) = (band(0), band(1), band(2));
        m.reverb = self.value(9);
        m.exciter = self.value(10);
        m.widener = self.value(11);
        m.maximizer = self.value(12);
        m.output_db = self.value(13);
        m.exciter_mode = ExciterMode::ALL.get(self.choice).copied().unwrap_or(ExciterMode::Tube);
        m
    }

    pub(crate) fn reverb(&self) -> Reverb {
        Reverb::new(ReverbParams::from_values(|i| self.value(i)))
    }

    pub(crate) fn dynamics_processing(&self) -> DynamicsProcessing {
        DynamicsProcessing::new(DynamicsProcessingParams::from_values(|i| self.value(i)))
    }

    pub(crate) fn dynamics(&self) -> Dynamics {
        let (v, on) = (|i| self.value(i), |i: usize| self.bands_on[i]);
        Dynamics::new(
            GateSection { on: on(0), threshold_db: v(0), attack_ms: v(1), release_ms: v(2), hold_ms: v(3) },
            CompressorSection { on: on(1), threshold_db: v(4), ratio: v(5), attack_ms: v(6), release_ms: v(7), makeup_db: v(8) },
            ExpanderSection { on: on(2), threshold_db: v(9), ratio: v(10) },
            LimiterSection { on: on(3), threshold_db: v(11), release_ms: v(12) },
        )
    }

    pub(crate) fn multiband(&self) -> Multiband {
        let (v, on) = (|i| self.value(i), |i: usize| self.bands_on[i]);
        let band = |b: usize| {
            let at = 4 + 5 * b;
            MultibandBand {
                on: on(b),
                solo: on(4 + b),
                threshold_db: v(at),
                ratio: v(at + 1),
                attack_ms: v(at + 2),
                release_ms: v(at + 3),
                gain_db: v(at + 4),
            }
        };
        let limiter = MultibandLimiter {
            on: on(8),
            threshold_db: v(24),
            margin_db: v(25),
            attack_ms: v(26),
            release_ms: v(27),
            brickwall: v(28) >= 0.5,
        };
        Multiband::new([v(1), v(2), v(3)], std::array::from_fn(band), v(0), limiter)
    }

    pub(crate) fn deesser(&self) -> DeEsser {
        let mut d = DeEsser::default();
        d.threshold_db = self.value(0);
        d.center_hz = self.value(1);
        d.bandwidth_hz = self.value(2);
        d.sibilance_only = self.value(3) >= 0.5;
        d.mode = if self.choice == 0 { DeEssMode::Broadband } else { DeEssMode::Multiband };
        d
    }

    pub(crate) fn noise(&self, print: Arc<NoisePrint>) -> NoiseReduction {
        NoiseReduction::new(print, self.value(0), self.value(1) / 100.0)
    }

    pub(crate) fn dereverb(&self) -> DeReverb {
        let mut d = DeReverb::default();
        d.amount = self.value(0);
        d.focus = DeReverbFocus::ALL.get(self.choice).copied().unwrap_or_default();
        d.gain_db = self.value(1);
        d.auto_gain = self.value(2) >= 0.5;
        d
    }

    pub(crate) fn hum(&self) -> HumRemoval {
        let mut h = HumRemoval::default();
        h.mains = if self.choice == 1 { Mains::Hz60 } else { Mains::Hz50 };
        h.harmonics = self.value(0).round() as usize;
        h.q = self.value(1);
        h
    }

    pub fn effect(&self, print: Option<Arc<NoisePrint>>) -> Option<Box<dyn Effect>> {
        Some(match self.kind {
            EffectKind::Amplify => Box::new(self.amplify()),
            EffectKind::FadeIn => Box::new(FadeIn::new(self.shape())),
            EffectKind::FadeOut => Box::new(FadeOut::new(self.shape())),
            EffectKind::Compressor => Box::new(self.compressor()),
            EffectKind::Limiter => Box::new(self.limiter()),
            EffectKind::Dynamics => Box::new(self.dynamics()),
            EffectKind::DynamicsProcessing => Box::new(self.dynamics_processing()),
            EffectKind::Multiband => Box::new(self.multiband()),
            EffectKind::DeEsser => Box::new(self.deesser()),
            EffectKind::NoiseReduction => Box::new(self.noise(print?)),
            EffectKind::DeReverb => Box::new(self.dereverb()),
            EffectKind::Hum => Box::new(self.hum()),
            EffectKind::Eq => Box::new(self.eq()),
            EffectKind::Delay => Box::new(self.delay()),
            EffectKind::Reverb => Box::new(self.reverb()),
            EffectKind::Mastering => Box::new(self.mastering()),
            EffectKind::Invert => Box::new(Invert),
            _ => return None,
        })
    }

    pub fn target(&self) -> Option<NormalizeTarget> {
        (self.kind == EffectKind::Normalize).then(|| match self.choice {
            1 => NormalizeTarget::Loudness(self.value(1)),
            _ => NormalizeTarget::Peak(self.value(0)),
        })
    }

    pub fn apply(&self, session: &Session, span: Span, print: Option<Arc<NoisePrint>>, cancel: &AtomicBool) -> io::Result<(Session, Span)> {
        self.apply_in(session, span, Band::FULL, print, cancel)
    }

    pub fn apply_in(
        &self,
        session: &Session,
        span: Span,
        band: Band,
        print: Option<Arc<NoisePrint>>,
        cancel: &AtomicBool,
    ) -> io::Result<(Session, Span)> {
        if let Some(target) = self.target() {
            let measured = band_only(session, span, band)?;
            let mut amp = normalize_cancellable(&measured, span, target, cancel)?.ok_or_else(|| io::Error::other(UNMEASURABLE))?;
            return apply_cancellable(session, span, &mut amp, cancel);
        }
        match self.kind {
            EffectKind::Dc => {
                let mut dc: DcRemove = dc_offset_cancellable(session, span, cancel)?;
                apply_cancellable(session, span, &mut dc, cancel)
            }
            EffectKind::Reverse => reverse_cancellable(session, span, cancel),
            EffectKind::NoiseReduction => {
                let print = print.ok_or_else(|| io::Error::other(format!("{} needs a noise print", self.kind.name())))?;
                if print.rate() != session.rate {
                    return Err(io::Error::other(format!("the noise print is {} Hz and this file is {} Hz", print.rate(), session.rate)));
                }
                let mut effect = self.effect(Some(print)).ok_or_else(|| io::Error::other("noise reduction failed"))?;
                apply_cancellable(session, span, effect.as_mut(), cancel)
            }
            _ => {
                let mut effect =
                    self.effect(None).ok_or_else(|| io::Error::other(format!("{} cannot run in an effect chain", self.kind.name())))?;
                apply_cancellable(session, span, effect.as_mut(), cancel)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Chain {
    pub steps: Vec<EffectSettings>,
}

impl Chain {
    pub fn apply(&self, session: Session, span: Span, print: Option<Arc<NoisePrint>>, cancel: &AtomicBool) -> io::Result<(Session, Span)> {
        self.apply_in(session, span, Band::FULL, print, cancel)
    }

    pub fn apply_in(
        &self,
        mut session: Session,
        mut span: Span,
        band: Band,
        print: Option<Arc<NoisePrint>>,
        cancel: &AtomicBool,
    ) -> io::Result<(Session, Span)> {
        for step in &self.steps {
            if cancel.load(Ordering::Relaxed) {
                return Err(cancelled());
            }
            (session, span) = step.apply_in(&session, span, band, print.clone(), cancel)?;
        }
        Ok((session, span))
    }
}

pub(crate) fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

#[cfg(test)]
#[path = "chain_tests.rs"]
mod tests;
