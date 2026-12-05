use super::*;

#[test]
fn input_listing_marks_at_most_one_default_device() {
    assert!(input_devices().iter().filter(|d| d.is_default).count() <= 1);
}

#[test]
fn record_errors_read_as_sentences() {
    assert_eq!(RecordError::NoConfig(96_000).to_string(), "the input device cannot record at 96000 Hz");
    assert_eq!(RecordError::NoDevice.to_string(), "no audio input device");
}
