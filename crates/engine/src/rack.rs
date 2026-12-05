use crate::effects::{Live, MAX_LOOKAHEAD_MS, NOISE_LATENCY, lookahead_frames};
use crate::session_file::MAX_ID;
use crate::{EffectKind, EffectSettings, Invert, NoisePrint, Planar, Session};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RackTarget {
    Track(usize),
    Master,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub id: u64,
    pub settings: EffectSettings,
    pub bypass: bool,
    pub print: Option<Arc<NoisePrint>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rack {
    pub slots: Vec<Slot>,
}

pub trait RackEffect: Send {
    fn prepare(&mut self, rate: u32, channels: usize, max_block: usize);
    fn latency(&self) -> u64;
    fn set(&mut self, settings: &EffectSettings);
    fn reset(&mut self);
    fn process(&mut self, block: &mut Planar);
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

pub fn build(slot: &Slot, rate: u32, channels: usize, max_block: usize) -> Option<Box<dyn RackEffect>> {
    let s = &slot.settings;
    let mut effect = match s.kind {
        EffectKind::Amplify => adapt(s.amplify(), rate),
        EffectKind::Compressor => adapt(s.compressor(), rate),
        EffectKind::Limiter => adapt(s.limiter(), rate),
        EffectKind::NoiseReduction => adapt(s.noise(slot.print.clone().filter(|p| live_print(p, rate))?), rate),
        EffectKind::Hum => adapt(s.hum(), rate),
        EffectKind::Eq => adapt(s.eq(), rate),
        EffectKind::Invert => adapt(Invert, rate),
        _ => return None,
    };
    effect.prepare(rate, channels, max_block);
    Some(effect)
}

fn live_print(print: &NoisePrint, rate: u32) -> bool {
    print.rate() == rate && !print.power().is_empty()
}

fn latency(slot: &Slot, rate: u32) -> u64 {
    if slot.bypass {
        return 0;
    }
    match slot.settings.kind {
        EffectKind::Limiter => lookahead_frames(slot.settings.limiter().lookahead_ms.min(MAX_LOOKAHEAD_MS), rate) as u64,
        EffectKind::NoiseReduction if slot.print.as_ref().is_some_and(|p| live_print(p, rate)) => NOISE_LATENCY,
        _ => 0,
    }
}

impl Rack {
    fn latency(&self, rate: u32) -> u64 {
        self.slots.iter().map(|s| latency(s, rate)).sum()
    }

    fn same_structure(&self, other: &Rack, rate: u32) -> bool {
        self.slots.len() == other.slots.len()
            && self.slots.iter().zip(&other.slots).all(|(a, b)| {
                let print = match (&a.print, &b.print) {
                    (Some(x), Some(y)) => Arc::ptr_eq(x, y),
                    (None, None) => true,
                    _ => false,
                };
                print && a.id == b.id && a.settings.kind == b.settings.kind && latency(a, rate) == latency(b, rate)
            })
    }
}

pub(crate) fn same_structure(a: &Session, b: &Session) -> bool {
    a.rate == b.rate
        && a.tracks.len() == b.tracks.len()
        && a.racks().zip(b.racks()).all(|(x, y)| x.same_structure(y, a.rate))
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SlotState {
    pub id: u64,
    pub settings: EffectSettings,
    pub bypass: bool,
    pub version: u64,
}

struct Instance {
    id: u64,
    effect: Box<dyn RackEffect>,
    bypass: bool,
    version: u64,
}

pub(crate) struct LiveRack {
    slots: Vec<Instance>,
    planar: Planar,
    max_block: usize,
}

impl LiveRack {
    fn new(rack: &Rack, rate: u32, channels: usize, max_block: usize) -> LiveRack {
        let slots: Vec<Instance> = rack
            .slots
            .iter()
            .filter_map(|s| {
                let effect = build(s, rate, channels, max_block)?;
                Some(Instance { id: s.id, effect, bypass: s.bypass, version: 0 })
            })
            .collect();
        let frames = if slots.is_empty() { 0 } else { max_block };
        LiveRack { slots, planar: Planar::new(channels, frames), max_block }
    }

    pub(crate) fn latency(&self) -> u64 {
        self.slots.iter().filter(|s| !s.bypass).map(|s| s.effect.latency()).sum()
    }

    fn reset(&mut self) {
        self.slots.iter_mut().for_each(|s| s.effect.reset());
    }

    fn update(&mut self, states: &[SlotState]) {
        for slot in &mut self.slots {
            let Some(state) = states.iter().find(|s| s.id == slot.id) else { continue };
            if state.version != slot.version {
                slot.effect.set(&state.settings);
                slot.version = state.version;
            }
            if slot.bypass && !state.bypass {
                slot.effect.reset();
            }
            slot.bypass = state.bypass;
        }
    }

    pub(crate) fn process(&mut self, interleaved: &mut [f32], stride: usize) {
        if self.slots.iter().all(|s| s.bypass) {
            return;
        }
        for chunk in interleaved.chunks_mut(self.max_block * stride) {
            self.planar.load(chunk, stride);
            for slot in self.slots.iter_mut().filter(|s| !s.bypass) {
                slot.effect.process(&mut self.planar);
            }
            self.planar.store(chunk, stride);
        }
    }
}

pub(crate) struct Racks {
    pub(crate) tracks: Vec<LiveRack>,
    pub(crate) master: LiveRack,
}

impl Racks {
    pub(crate) fn new(session: &Session, channels: usize, max_block: usize) -> Racks {
        let rate = session.rate;
        Racks {
            tracks: session.tracks.iter().map(|t| LiveRack::new(&t.rack, rate, channels, max_block)).collect(),
            master: LiveRack::new(&session.master_rack, rate, channels, max_block),
        }
    }

    pub(crate) fn reset(&mut self) {
        self.tracks.iter_mut().chain(std::iter::once(&mut self.master)).for_each(LiveRack::reset);
    }

    pub(crate) fn update(&mut self, states: &[SlotState]) {
        self.tracks.iter_mut().chain(std::iter::once(&mut self.master)).for_each(|r| r.update(states));
    }
}

impl Session {
    pub fn rack(&self, target: RackTarget) -> Option<&Rack> {
        match target {
            RackTarget::Track(t) => self.tracks.get(t).map(|t| &t.rack),
            RackTarget::Master => Some(&self.master_rack),
        }
    }

    pub fn rack_mut(&mut self, target: RackTarget) -> Option<&mut Rack> {
        match target {
            RackTarget::Track(t) => self.tracks.get_mut(t).map(|t| &mut t.rack),
            RackTarget::Master => Some(&mut self.master_rack),
        }
    }

    fn racks(&self) -> impl Iterator<Item = &Rack> {
        self.tracks.iter().map(|t| &t.rack).chain(std::iter::once(&self.master_rack))
    }

    pub(crate) fn warm_up_frames(&self) -> u64 {
        self.tracks.iter().map(|t| t.rack.latency(self.rate)).max().unwrap_or(0) + self.master_rack.latency(self.rate)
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
        let last = self.racks().flat_map(|r| r.slots.iter().map(|s| s.id)).fold(self.last_slot_id, u64::max);
        let id = last.checked_add(1).filter(|&id| id <= MAX_ID)?;
        let rack = self.rack_mut(target)?;
        let index = index.min(rack.slots.len());
        rack.slots.insert(index, Slot { id, settings, bypass: false, print });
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
