use super::*;
use rune::{Key, Mods};

fn chord(c: char, shift: bool) -> KeyEvent {
    KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ctrl: true, shift, ..Mods::default() } }
}

#[test]
fn plain_chords_map_to_their_commands() {
    assert_eq!(command(&chord('x', false)), Some(Command::Cut));
    assert_eq!(command(&chord('c', false)), Some(Command::Copy));
    assert_eq!(command(&chord('v', false)), Some(Command::Paste));
    assert_eq!(command(&chord('z', false)), Some(Command::Undo));
    assert_eq!(command(&chord('s', false)), Some(Command::Save));
    assert_eq!(command(&chord('o', false)), Some(Command::Open));
    assert_eq!(command(&chord('a', false)), Some(Command::SelectAll));
}

#[test]
fn shift_turns_undo_into_redo_and_save_into_save_as() {
    assert_eq!(command(&chord('z', true)), Some(Command::Redo));
    assert_eq!(command(&chord('s', true)), Some(Command::SaveAs));
}

#[test]
fn other_shifted_chords_do_nothing() {
    for c in ['x', 'c', 'v', 'o', 'a'] {
        assert_eq!(command(&chord(c, true)), None);
    }
}

#[test]
fn plain_keys_are_not_commands() {
    let delete = KeyEvent { key: Key::Delete, mods: Mods::default() };
    assert_eq!(command(&delete), None);
}
