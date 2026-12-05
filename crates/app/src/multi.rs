use crate::app::{State, file_name};
use crate::editor::{Selection, Viewport};
use crate::keys::Command;
use fm_studio_engine::{Document, Session};
use rune::{KeyEvent, Tx};
use std::path::PathBuf;
use std::sync::Arc;

pub struct Multi {
    pub viewport: Viewport,
    pub selection: Option<Selection>,
    pub cursor: u64,
    document: Option<Document>,
    path: Option<PathBuf>,
}

impl Multi {
    pub fn new() -> Multi {
        Multi { viewport: Viewport::new(), selection: None, cursor: 0, document: None, path: None }
    }

    pub fn session(&self) -> Option<&Arc<Session>> {
        self.document.as_ref().map(Document::session)
    }

    pub fn is_dirty(&self) -> bool {
        self.document.as_ref().is_some_and(Document::is_dirty)
    }

    pub fn name(&self) -> Option<String> {
        self.document.as_ref().map(|_| self.path.as_deref().map_or_else(|| "Untitled Session".to_string(), file_name))
    }
}

pub fn new_session(_s: &mut State) {}

pub fn open_session(_s: &mut State, _path: PathBuf) {}

pub fn add_files(_s: &mut State, _paths: Vec<PathBuf>) {}

pub fn poll(_s: &mut State) -> bool {
    false
}

pub fn on_command(_s: &mut State, _c: Command, _tx: &mut Tx) -> bool {
    false
}

pub fn on_key(_s: &mut State, _e: &KeyEvent) -> bool {
    false
}
