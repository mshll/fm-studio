use crate::app::State;
use rune::{El, KeyEvent, Tx};

#[derive(Default)]
pub struct Sheets {
    open: bool,
}

pub fn poll(_s: &mut State) -> bool {
    false
}

pub fn is_open(s: &State) -> bool {
    s.sheets.open
}

pub fn on_key(_s: &mut State, _e: &KeyEvent, _tx: &mut Tx) -> bool {
    false
}

pub fn view(_s: &State) -> Option<El> {
    None
}
