use rune::{MessageDialog, MessageResult};

// WARNING: rune cannot tell plain unit tests are headless, so a direct try_show() there opens a real modal and hangs CI.
pub fn show(dialog: &MessageDialog) -> MessageResult {
    if cfg!(test) { MessageResult::Unsupported } else { dialog.try_show() }
}

#[cfg(test)]
#[path = "message_tests.rs"]
mod tests;
