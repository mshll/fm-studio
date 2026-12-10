use super::*;
use rune::MessageButton;

#[test]
fn unit_tests_never_open_a_message_dialog() {
    let dialog =
        MessageDialog::warning("Replace it?").button(MessageButton::destructive("Replace")).button(MessageButton::cancel("Cancel"));
    assert_eq!(show(&dialog), MessageResult::Unsupported);
}
