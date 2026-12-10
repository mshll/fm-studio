use crate::effects::{
    INTER_SAMPLE_DELAY, Live, MAX_LOOKAHEAD_MS, MAX_PREROLL_SECONDS, NOISE_LATENCY, compressor_latency, dereverb_latency, dereverb_preroll,
    dynamics_latency, dynamics_processing_latency, lookahead_frames, mastering_latency, multiband_latency,
};
use crate::session_file::MAX_ID;
use crate::{EffectKind, EffectSettings, Invert, NoisePrint, Planar, PluginInfo, PluginProcessor, PluginState, Session, db_to_gain};
use serde::{Deserialize, Serialize};
use std::cell::UnsafeCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RackTarget {
    Track(usize),
    Bus(usize),
    Master,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub id: u64,
    pub settings: EffectSettings,
    pub bypass: bool,
    pub print: Option<Arc<NoisePrint>>,
    pub plugin: Option<Arc<PluginSlot>>,
    pub imported: Option<Arc<ImportedEffect>>,
    pub preset: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedEffect {
    pub name: String,
    pub preset: String,
    pub component: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSlot {
    pub info: PluginInfo,
    pub state: PluginState,
    pub latency: u64,
}

pub const RACK_OUTPUT_MIN_DB: f32 = -60.0;
pub const RACK_OUTPUT_MAX_DB: f32 = 15.0;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rack {
    pub slots: Vec<Slot>,
    pub output_db: f32,
}

pub trait RackEffect: Send {
    fn prepare(&mut self, rate: u32, channels: usize, max_block: usize);
    fn latency(&self) -> u64;
    fn set(&mut self, settings: &EffectSettings);
    fn reset(&mut self);
    fn process(&mut self, block: &mut Planar);
    fn has_bypass(&self) -> bool {
        false
    }
    fn set_bypass(&mut self, _bypassed: bool) {}
}

struct Adapter<E> {
    effect: E,
    rate: u32,
}

impl<E: Live> RackEffect for Adapter<E> {
    fn prepare(&mut self, rate: u32, channels: usize, max_block: usize) {
        self.rate = rate;
        self.effect.prepare_live(rate, channels, max_block);
    }

    fn latency(&self) -> u64 {
        self.effect.latency()
    }

    fn set(&mut self, settings: &EffectSettings) {
        self.effect.retune(settings, self.rate);
    }

    fn reset(&mut self) {
        self.effect.clear();
    }

    fn process(&mut self, block: &mut Planar) {
        self.effect.process(0, block);
    }
}

fn adapt<E: Live + 'static>(effect: E, rate: u32) -> Box<dyn RackEffect> {
    Box::new(Adapter { effect, rate })
}

pub fn build(slot: &Slot, rate: u32, channels: usize, width: usize, max_block: usize) -> Option<Box<dyn RackEffect>> {
    let s = &slot.settings;
    let mut effect = match s.kind {
        EffectKind::Amplify => adapt(s.amplify(), rate),
        EffectKind::Compressor => adapt(s.compressor(), rate),
        EffectKind::Limiter => adapt(s.limiter(), rate),
        EffectKind::Dynamics => adapt(s.dynamics(), rate),
        EffectKind::DynamicsProcessing => adapt(s.dynamics_processing(), rate),
        EffectKind::Multiband => adapt(s.multiband(), rate),
        EffectKind::DeEsser => adapt(s.deesser(), rate),
        EffectKind::NoiseReduction => adapt(s.noise(slot.print.clone().filter(|p| live_print(p, rate))?), rate),
        EffectKind::DeReverb => adapt(s.dereverb(), rate),
        EffectKind::Hum => adapt(s.hum(), rate),
        EffectKind::Eq => adapt(s.eq(), rate),
        EffectKind::Delay => adapt(s.delay().narrowed(width), rate),
        EffectKind::Reverb => adapt(s.reverb().narrowed(width), rate),
        EffectKind::Mastering => adapt(s.mastering(), rate),
        EffectKind::Invert => adapt(Invert, rate),
        _ => return None,
    };
    effect.prepare(rate, channels, max_block);
    Some(effect)
}

pub(crate) struct Fitted {
    processor: PluginProcessor,
    narrow: Planar,
    max_block: usize,
}

impl Fitted {
    pub(crate) fn new(processor: PluginProcessor, width: usize, max_block: usize) -> Fitted {
        Fitted { processor, narrow: Planar::new(width, max_block), max_block }
    }
}

impl RackEffect for Fitted {
    fn prepare(&mut self, _rate: u32, _channels: usize, _max_block: usize) {}

    fn latency(&self) -> u64 {
        self.processor.latency()
    }

    fn set(&mut self, _settings: &EffectSettings) {}

    fn reset(&mut self) {
        self.processor.reset();
    }

    fn process(&mut self, block: &mut Planar) {
        let width = self.narrow.channels();
        if block.channels() <= width {
            self.processor.process(block);
            return;
        }
        let frames = block.frames();
        let mut start = 0;
        while start < frames {
            let n = (frames - start).min(self.max_block);
            self.narrow.set_frames(n);
            for c in 0..width {
                self.narrow.channel_mut(c).copy_from_slice(&block.channel(c)[start..start + n]);
            }
            self.processor.process(&mut self.narrow);
            for c in 0..block.channels() {
                let from = if width == 1 {
                    0
                } else if c < width {
                    c
                } else {
                    continue;
                };
                block.channel_mut(c)[start..start + n].copy_from_slice(self.narrow.channel(from));
            }
            start += n;
        }
    }

    fn has_bypass(&self) -> bool {
        self.processor.has_bypass()
    }

    fn set_bypass(&mut self, bypassed: bool) {
        self.processor.set_bypass(bypassed);
    }
}

pub(crate) struct SharedPlugin {
    effect: UnsafeCell<Fitted>,
    busy: AtomicBool,
    latency: AtomicU64,
    has_bypass: bool,
}

// SAFETY: `effect` is only reached through `with`, which holds the `busy` claim for the whole access.
unsafe impl Sync for SharedPlugin {}

impl SharedPlugin {
    pub(crate) fn new(effect: Fitted) -> Arc<SharedPlugin> {
        let (latency, has_bypass) = (AtomicU64::new(effect.latency()), effect.has_bypass());
        Arc::new(SharedPlugin { effect: UnsafeCell::new(effect), busy: AtomicBool::new(false), latency, has_bypass })
    }

    pub(crate) fn latency(&self) -> u64 {
        self.latency.load(Ordering::Relaxed)
    }

    pub(crate) fn set_latency(&self, latency: u64) {
        self.latency.store(latency, Ordering::Relaxed);
    }

    pub(crate) fn claim(self: &Arc<SharedPlugin>) -> Box<dyn RackEffect> {
        Box::new(Claim(self.clone()))
    }

    fn with(&self, f: impl FnOnce(&mut Fitted)) {
        // WARNING: old and new Racks share this processor; a failed claim must leave the audio untouched.
        if self.busy.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok() {
            // SAFETY: the successful claim gives this thread sole access until it is released below.
            f(unsafe { &mut *self.effect.get() });
            self.busy.store(false, Ordering::Release);
        }
    }
}

struct Claim(Arc<SharedPlugin>);

impl RackEffect for Claim {
    fn prepare(&mut self, _rate: u32, _channels: usize, _max_block: usize) {}

    fn latency(&self) -> u64 {
        self.0.latency()
    }

    fn set(&mut self, _settings: &EffectSettings) {}

    fn reset(&mut self) {
        self.0.with(Fitted::reset);
    }

    fn process(&mut self, block: &mut Planar) {
        self.0.with(|effect| effect.process(block));
    }

    fn has_bypass(&self) -> bool {
        self.0.has_bypass
    }

    fn set_bypass(&mut self, bypassed: bool) {
        self.0.with(|effect| effect.set_bypass(bypassed));
    }
}

pub(crate) fn plugin_width(session: &Session, rack_channels: usize) -> usize {
    session.channels.min(rack_channels).clamp(1, 2)
}

fn live_print(print: &NoisePrint, rate: u32) -> bool {
    print.rate() == rate && !print.power().is_empty()
}

fn latency(slot: &Slot, rate: u32) -> u64 {
    match slot.settings.kind {
        EffectKind::Limiter => {
            let limiter = slot.settings.limiter();
            let inter = if limiter.true_peak { INTER_SAMPLE_DELAY } else { 0 };
            (lookahead_frames(limiter.lookahead_ms.min(MAX_LOOKAHEAD_MS), rate) + inter) as u64
        }
        EffectKind::Compressor => compressor_latency(rate),
        EffectKind::Dynamics => dynamics_latency(rate),
        EffectKind::DynamicsProcessing => dynamics_processing_latency(&slot.settings, rate),
        EffectKind::Multiband => multiband_latency(rate),
        EffectKind::NoiseReduction if slot.print.as_ref().is_some_and(|p| live_print(p, rate)) => NOISE_LATENCY,
        EffectKind::DeReverb => dereverb_latency(rate),
        EffectKind::Delay => slot.settings.delay().latency_at(rate),
        EffectKind::Mastering => mastering_latency(rate),
        EffectKind::Plugin => slot.plugin.as_ref().map_or(0, |p| p.latency),
        _ => 0,
    }
}

fn preroll(slot: &Slot, rate: u32) -> u64 {
    match slot.settings.kind {
        EffectKind::DeReverb => dereverb_preroll(rate),
        _ => 0,
    }
}

impl Rack {
    pub fn output_gain(&self) -> f32 {
        db_to_gain(self.output_db)
    }

    fn latency(&self, rate: u32) -> u64 {
        self.slots.iter().map(|s| latency(s, rate)).sum()
    }

    fn preroll(&self, rate: u32) -> u64 {
        self.slots.iter().map(|s| preroll(s, rate)).sum()
    }

    fn same_structure(&self, other: &Rack, rate: u32) -> bool {
        self.slots.len() == other.slots.len()
            && self.slots.iter().zip(&other.slots).all(|(a, b)| {
                let print = match (&a.print, &b.print) {
                    (Some(x), Some(y)) => Arc::ptr_eq(x, y),
                    (None, None) => true,
                    _ => false,
                };
                print
                    && a.id == b.id
                    && a.settings.kind == b.settings.kind
                    && a.plugin.as_ref().map(|p| &p.info) == b.plugin.as_ref().map(|p| &p.info)
                    && latency(a, rate) == latency(b, rate)
            })
    }
}

pub(crate) fn same_structure(a: &Session, b: &Session) -> bool {
    a.rate == b.rate
        && a.channels == b.channels
        && a.tracks.len() == b.tracks.len()
        && a.buses.len() == b.buses.len()
        && a.racks().zip(b.racks()).all(|(x, y)| x.same_structure(y, a.rate))
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SlotState {
    pub id: u64,
    pub settings: EffectSettings,
    pub bypass: bool,
    pub version: u64,
}

struct Delay {
    lines: Vec<Vec<f32>>,
    at: usize,
}

impl Delay {
    fn new(channels: usize, frames: usize) -> Delay {
        Delay { lines: vec![vec![0.0; frames]; channels], at: 0 }
    }

    fn clear(&mut self) {
        self.lines.iter_mut().for_each(|l| l.fill(0.0));
        self.at = 0;
    }

    fn run(&mut self, input: &Planar, out: &mut Planar) {
        out.set_frames(input.frames());
        for (c, line) in self.lines.iter_mut().enumerate() {
            let (from, to) = (input.channel(c), out.channel_mut(c));
            if line.is_empty() {
                to.copy_from_slice(from);
                continue;
            }
            let mut at = self.at;
            for (o, &x) in to.iter_mut().zip(from) {
                *o = std::mem::replace(&mut line[at], x);
                at = if at + 1 == line.len() { 0 } else { at + 1 };
            }
        }
        if let Some(len) = self.lines.first().map(Vec::len).filter(|&l| l > 0) {
            self.at = (self.at + input.frames()) % len;
        }
    }
}

struct Instance {
    id: u64,
    effect: Box<dyn RackEffect>,
    bypass: bool,
    version: u64,
    delay: Delay,
    wet: usize,
    hold: usize,
    plugin_bypassed: bool,
}

impl Instance {
    fn target(&self, fade: usize) -> usize {
        if self.bypass { 0 } else { fade }
    }

    fn settle(&mut self, fade: usize) {
        self.wet = self.target(fade);
        self.hold = 0;
        self.plugin_bypassed = self.bypass;
    }

    fn switch_plugin(&mut self, hold: usize) {
        if self.bypass {
            self.hold = 0;
            self.plugin_bypassed |= self.wet == 0;
        } else if self.plugin_bypassed {
            self.plugin_bypassed = false;
            self.hold = if self.effect.has_bypass() { hold } else { 0 };
        }
        self.effect.set_bypass(self.plugin_bypassed);
    }

    fn blend(&mut self, block: &mut Planar, dry: &Planar, fade: usize) {
        let target = self.target(fade);
        if self.wet == target && !self.bypass {
            return;
        }
        let (mut wet, mut hold) = (self.wet, self.hold);
        for c in 0..block.channels() {
            (wet, hold) = (self.wet, self.hold);
            for (w, &d) in block.channel_mut(c).iter_mut().zip(dry.channel(c)) {
                if hold > 0 {
                    hold -= 1;
                } else {
                    wet = match wet.cmp(&target) {
                        std::cmp::Ordering::Less => wet + 1,
                        std::cmp::Ordering::Greater => wet - 1,
                        std::cmp::Ordering::Equal => wet,
                    };
                }
                if wet == 0 {
                    *w = d;
                } else if wet < fade {
                    *w = d + (*w - d) * (wet as f32 / fade as f32);
                }
            }
        }
        self.wet = wet;
        self.hold = hold;
    }
}

pub(crate) struct LiveRack {
    slots: Vec<Instance>,
    planar: Planar,
    dry: Planar,
    max_block: usize,
    fade: usize,
    hold: usize,
    output: Output,
}

/// The rack's output gain, ramped linearly over one fade when it changes live.
struct Output {
    target: f32,
    gain: f32,
    step: f32,
}

impl Output {
    fn new(gain: f32) -> Output {
        Output { target: gain, gain, step: 0.0 }
    }

    fn unity(&self) -> bool {
        self.target == 1.0 && self.gain == 1.0
    }

    fn settle(&mut self) {
        self.gain = self.target;
    }

    fn aim(&mut self, target: f32, fade: usize) {
        if target != self.target {
            self.target = target;
            self.step = (target - self.gain) / fade as f32;
        }
    }

    fn apply(&mut self, interleaved: &mut [f32], stride: usize, channels: usize) {
        if self.unity() {
            return;
        }
        for frame in interleaved.chunks_mut(stride) {
            if self.gain != self.target {
                let next = self.gain + self.step;
                self.gain = if (self.step > 0.0 && next >= self.target) || (self.step < 0.0 && next <= self.target) || self.step == 0.0 {
                    self.target
                } else {
                    next
                };
            }
            for x in frame.iter_mut().take(channels) {
                *x *= self.gain;
            }
        }
    }
}

impl LiveRack {
    fn new(rack: &Rack, rate: u32, channels: usize, width: usize, max_block: usize, plugins: Plugins<'_>) -> LiveRack {
        let (fade, hold) = ((rate / 100).max(1) as usize, (rate / 50) as usize);
        let slots: Vec<Instance> = rack
            .slots
            .iter()
            .filter_map(|s| {
                let effect = if s.settings.kind == EffectKind::Plugin { plugins(s)? } else { build(s, rate, channels, width, max_block)? };
                let delay = Delay::new(channels, effect.latency() as usize);
                let mut slot = Instance { id: s.id, effect, bypass: s.bypass, version: 0, delay, wet: 0, hold: 0, plugin_bypassed: false };
                slot.settle(fade);
                Some(slot)
            })
            .collect();
        let frames = if slots.is_empty() { 0 } else { max_block };
        let output = Output::new(rack.output_gain());
        LiveRack { slots, planar: Planar::new(channels, frames), dry: Planar::new(channels, frames), max_block, fade, hold, output }
    }

    pub(crate) fn latency(&self) -> u64 {
        self.slots.iter().map(|s| s.effect.latency()).sum()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.slots.is_empty() && self.output.unity()
    }

    #[cfg(test)]
    pub(crate) fn slot_ids(&self) -> Vec<u64> {
        self.slots.iter().map(|s| s.id).collect()
    }

    fn reset(&mut self) {
        for slot in &mut self.slots {
            slot.effect.reset();
            slot.delay.clear();
            slot.settle(self.fade);
        }
        self.output.settle();
    }

    fn update(&mut self, states: &[SlotState], output: f32) {
        self.output.aim(output, self.fade);
        for slot in &mut self.slots {
            let Some(state) = states.iter().find(|s| s.id == slot.id) else { continue };
            if state.version != slot.version {
                slot.effect.set(&state.settings);
                slot.version = state.version;
            }
            slot.bypass = state.bypass;
        }
    }

    pub(crate) fn process(&mut self, interleaved: &mut [f32], stride: usize) {
        if !self.slots.is_empty() {
            self.process_slots(interleaved, stride);
        }
        self.output.apply(interleaved, stride, self.planar.channels());
    }

    fn process_slots(&mut self, interleaved: &mut [f32], stride: usize) {
        for chunk in interleaved.chunks_mut(self.max_block * stride) {
            self.planar.load(chunk, stride);
            for slot in &mut self.slots {
                slot.switch_plugin(self.hold);
                slot.delay.run(&self.planar, &mut self.dry);
                slot.effect.process(&mut self.planar);
                slot.blend(&mut self.planar, &self.dry, self.fade);
            }
            self.planar.store(chunk, stride);
        }
    }
}

pub(crate) type Plugins<'p> = &'p mut dyn FnMut(&Slot) -> Option<Box<dyn RackEffect>>;

pub(crate) struct Lag {
    samples: Vec<f32>,
    at: usize,
}

impl Lag {
    fn new(samples: usize) -> Lag {
        Lag { samples: vec![0.0; samples], at: 0 }
    }

    fn clear(&mut self) {
        self.samples.fill(0.0);
        self.at = 0;
    }

    pub(crate) fn run(&mut self, data: &mut [f32]) {
        let len = self.samples.len();
        if len == 0 {
            return;
        }
        for x in data {
            std::mem::swap(x, &mut self.samples[self.at]);
            self.at = (self.at + 1) % len;
        }
    }
}

pub(crate) struct BusLane {
    pub(crate) rack: LiveRack,
    pub(crate) sum: Vec<f32>,
    pub(crate) lag: Lag,
}

pub(crate) struct Racks {
    pub(crate) tracks: Vec<LiveRack>,
    pub(crate) buses: Vec<BusLane>,
    pub(crate) direct: Lag,
    pub(crate) bus_latency: u64,
    pub(crate) master: LiveRack,
}

impl Racks {
    pub(crate) fn new(session: &Session, channels: usize, stride: usize, max_block: usize, plugins: Plugins<'_>) -> Racks {
        let (rate, width) = (session.rate, plugin_width(session, channels));
        let mut live = |rack: &Rack| LiveRack::new(rack, rate, channels, width, max_block, plugins);
        let tracks = session.tracks.iter().map(|t| live(&t.rack)).collect();
        let bus_racks: Vec<LiveRack> = session.buses.iter().map(|b| live(&b.rack)).collect();
        let master = live(&session.master_rack);
        let bus_latency = bus_racks.iter().map(LiveRack::latency).max().unwrap_or(0);
        let lag = |latency: u64| Lag::new((bus_latency - latency) as usize * stride);
        let buses =
            bus_racks.into_iter().map(|rack| BusLane { lag: lag(rack.latency()), rack, sum: vec![0.0; max_block * stride] }).collect();
        Racks { tracks, buses, direct: lag(0), bus_latency, master }
    }

    fn all(&mut self) -> impl Iterator<Item = &mut LiveRack> {
        let buses = self.buses.iter_mut().map(|b| &mut b.rack);
        self.tracks.iter_mut().chain(buses).chain(std::iter::once(&mut self.master))
    }

    pub(crate) fn reset(&mut self) {
        self.all().for_each(LiveRack::reset);
        self.direct.clear();
        self.buses.iter_mut().for_each(|b| b.lag.clear());
    }

    pub(crate) fn update(&mut self, states: &[SlotState], outputs: &[f32]) {
        for (k, rack) in self.all().enumerate() {
            rack.update(states, outputs.get(k).copied().unwrap_or(1.0));
        }
    }

    pub(crate) fn active(&self) -> usize {
        let buses = self.buses.iter().map(|b| &b.rack);
        self.tracks.iter().chain(buses).chain(std::iter::once(&self.master)).filter(|r| !r.is_empty()).count()
    }

    pub(crate) fn warm_up_frames(&self) -> u64 {
        let track = self.tracks.iter().map(LiveRack::latency).max().unwrap_or(0);
        track + self.bus_latency + self.master.latency()
    }
}

impl Session {
    pub fn rack(&self, target: RackTarget) -> Option<&Rack> {
        match target {
            RackTarget::Track(t) => self.tracks.get(t).map(|t| &t.rack),
            RackTarget::Bus(b) => self.buses.get(b).map(|b| &b.rack),
            RackTarget::Master => Some(&self.master_rack),
        }
    }

    pub fn rack_mut(&mut self, target: RackTarget) -> Option<&mut Rack> {
        match target {
            RackTarget::Track(t) => self.tracks.get_mut(t).map(|t| &mut t.rack),
            RackTarget::Bus(b) => self.buses.get_mut(b).map(|b| &mut b.rack),
            RackTarget::Master => Some(&mut self.master_rack),
        }
    }

    fn racks(&self) -> impl Iterator<Item = &Rack> {
        let buses = self.buses.iter().map(|b| &b.rack);
        self.tracks.iter().map(|t| &t.rack).chain(buses).chain(std::iter::once(&self.master_rack))
    }

    pub fn slots(&self) -> impl Iterator<Item = (RackTarget, &Slot)> {
        let tracks = self.tracks.iter().enumerate();
        let tracks = tracks.flat_map(|(i, t)| t.rack.slots.iter().map(move |s| (RackTarget::Track(i), s)));
        let buses = self.buses.iter().enumerate();
        let buses = buses.flat_map(|(i, b)| b.rack.slots.iter().map(move |s| (RackTarget::Bus(i), s)));
        tracks.chain(buses).chain(self.master_rack.slots.iter().map(|s| (RackTarget::Master, s)))
    }

    pub(crate) fn warm_up_frames(&self) -> u64 {
        let track = self.tracks.iter().map(|t| t.rack.latency(self.rate)).max().unwrap_or(0);
        let bus = self.buses.iter().map(|b| b.rack.latency(self.rate)).max().unwrap_or(0);
        track + bus + self.master_rack.latency(self.rate)
    }

    pub(crate) fn preroll_frames(&self) -> u64 {
        let track = self.tracks.iter().map(|t| t.rack.preroll(self.rate)).max().unwrap_or(0);
        let bus = self.buses.iter().map(|b| b.rack.preroll(self.rate)).max().unwrap_or(0);
        (track + bus + self.master_rack.preroll(self.rate)).min(MAX_PREROLL_SECONDS * u64::from(self.rate))
    }

    pub(crate) fn rack_outputs(&self) -> Vec<f32> {
        self.racks().map(Rack::output_gain).collect()
    }

    pub(crate) fn rack_latencies(&self) -> Vec<u64> {
        self.racks().map(|r| r.latency(self.rate)).collect()
    }

    pub(crate) fn slot_states(&self, previous: &[SlotState], version: &mut u64) -> Vec<SlotState> {
        self.racks()
            .flat_map(|r| &r.slots)
            .map(|s| {
                let kept = previous.iter().find(|p| p.id == s.id && p.settings == s.settings).map(|p| p.version);
                let version = kept.unwrap_or_else(|| {
                    *version += 1;
                    *version
                });
                SlotState { id: s.id, settings: s.settings.clone(), bypass: s.bypass, version }
            })
            .collect()
    }

    pub fn insert_slot(
        &mut self,
        target: RackTarget,
        index: usize,
        settings: EffectSettings,
        print: Option<Arc<NoisePrint>>,
    ) -> Option<u64> {
        if settings.kind == EffectKind::Plugin {
            return None;
        }
        self.insert(target, index, Slot { id: 0, settings, bypass: false, print, plugin: None, imported: None, preset: None })
    }

    pub fn insert_plugin(&mut self, target: RackTarget, index: usize, plugin: PluginSlot) -> Option<u64> {
        let settings = EffectSettings::of(EffectKind::Plugin);
        self.insert(
            target,
            index,
            Slot { id: 0, settings, bypass: false, print: None, plugin: Some(Arc::new(plugin)), imported: None, preset: None },
        )
    }

    pub fn insert_imported(&mut self, target: RackTarget, index: usize, effect: ImportedEffect) -> Option<u64> {
        let settings = EffectSettings::of(EffectKind::Imported);
        self.insert(
            target,
            index,
            Slot { id: 0, settings, bypass: false, print: None, plugin: None, imported: Some(Arc::new(effect)), preset: None },
        )
    }

    pub fn replace_rack(&mut self, target: RackTarget, rack: Rack) -> bool {
        let last = self.racks().flat_map(|r| r.slots.iter().map(|s| s.id)).fold(self.last_slot_id, u64::max);
        let room = last.checked_add(rack.slots.len() as u64).is_some_and(|end| end <= MAX_ID);
        let Some(old) = self.rack_mut(target).filter(|_| room) else { return false };
        old.slots.clear();
        old.output_db = rack.output_db;
        self.last_slot_id = last;
        rack.slots.into_iter().all(|slot| self.insert(target, usize::MAX, slot).is_some())
    }

    fn insert(&mut self, target: RackTarget, index: usize, slot: Slot) -> Option<u64> {
        let last = self.racks().flat_map(|r| r.slots.iter().map(|s| s.id)).fold(self.last_slot_id, u64::max);
        let id = last.checked_add(1).filter(|&id| id <= MAX_ID)?;
        let rack = self.rack_mut(target)?;
        let index = index.min(rack.slots.len());
        rack.slots.insert(index, Slot { id, ..slot });
        self.last_slot_id = id;
        Some(id)
    }

    pub fn slot_mut(&mut self, target: RackTarget, id: u64) -> Option<&mut Slot> {
        self.rack_mut(target)?.slots.iter_mut().find(|s| s.id == id)
    }

    pub fn remove_slot(&mut self, target: RackTarget, id: u64) {
        if let Some(rack) = self.rack_mut(target) {
            rack.slots.retain(|s| s.id != id);
        }
    }

    pub fn move_slot(&mut self, target: RackTarget, id: u64, index: usize) {
        let Some(rack) = self.rack_mut(target) else { return };
        let Some(from) = rack.slots.iter().position(|s| s.id == id) else { return };
        let slot = rack.slots.remove(from);
        let index = index.min(rack.slots.len());
        rack.slots.insert(index, slot);
    }
}

#[cfg(test)]
#[path = "rack_tests.rs"]
mod tests;
