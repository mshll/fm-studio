use rune::KeyEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Open,
    SelectAll,
    Cut,
    Copy,
    Paste,
    Undo,
    Redo,
    Save,
    SaveAs,
    NewFile,
    Split,
}

pub fn command(e: &KeyEvent) -> Option<Command> {
    let c = ['o', 'a', 'x', 'c', 'v', 'z', 's', 'n', 'k'].into_iter().find(|c| e.is_command(*c))?;
    match (c, e.mods.shift) {
        ('z', true) => Some(Command::Redo),
        ('s', true) => Some(Command::SaveAs),
        ('n', true) => Some(Command::NewFile),
        (_, true) | ('n', false) => None,
        ('o', false) => Some(Command::Open),
        ('a', false) => Some(Command::SelectAll),
        ('x', false) => Some(Command::Cut),
        ('c', false) => Some(Command::Copy),
        ('v', false) => Some(Command::Paste),
        ('z', false) => Some(Command::Undo),
        ('k', false) => Some(Command::Split),
        (_, false) => Some(Command::Save),
    }
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
