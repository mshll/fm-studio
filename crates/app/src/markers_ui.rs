use crate::app::State;
use rune::{KeyEvent, TextEdit};

pub struct MarkerUi {
    pub renaming: Option<u64>,
    pub edit: TextEdit,
}

impl MarkerUi {
    pub fn new() -> MarkerUi {
        MarkerUi { renaming: None, edit: TextEdit::new("") }
    }
}

pub fn is_renaming(s: &State) -> bool {
    s.markers.renaming.is_some()
}

pub fn on_key(s: &mut State, e: &KeyEvent) -> bool {
    let _ = (s, e);
    false
}
