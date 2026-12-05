use crate::{EffectSettings, NoisePrint, Planar, Session};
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

pub fn build(slot: &Slot, rate: u32, channels: usize, max_block: usize) -> Option<Box<dyn RackEffect>> {
    let _ = (slot, rate, channels, max_block);
    todo!("rack effect adapters")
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

    pub fn insert_slot(
        &mut self,
        target: RackTarget,
        index: usize,
        settings: EffectSettings,
        print: Option<Arc<NoisePrint>>,
    ) -> Option<u64> {
        let id = self.racks().flat_map(|r| r.slots.iter().map(|s| s.id)).max().map_or(1, |m| m + 1);
        let rack = self.rack_mut(target)?;
        let index = index.min(rack.slots.len());
        rack.slots.insert(index, Slot { id, settings, bypass: false, print });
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
