use crate::{Fade, Session};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

impl Session {
    pub fn add_track(&mut self, _name: impl Into<String>) -> usize {
        todo!()
    }

    pub fn remove_track(&mut self, _track: usize) {
        todo!()
    }

    pub fn clip_at(&self, _track: usize, _frame: u64) -> Option<usize> {
        todo!()
    }

    pub fn move_clip(&mut self, _track: usize, _clip: usize, _to_track: usize, _at: u64) -> usize {
        todo!()
    }

    pub fn trim_clip(&mut self, _track: usize, _clip: usize, _edge: Edge, _frame: u64) {
        todo!()
    }

    pub fn split_at(&mut self, _frame: u64, _only: Option<(usize, usize)>) {
        todo!()
    }

    pub fn set_fade(&mut self, _track: usize, _clip: usize, _edge: Edge, _fade: Fade) {
        todo!()
    }
}
