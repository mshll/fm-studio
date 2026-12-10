use super::*;
use fm_studio_engine::{AudioData, Peaks};

#[test]
fn sizes_read_in_binary_units_with_two_decimals_as_in_audition() {
    assert_eq!(size_text(2 * 48_000 * 2 * 4), "750.00 KB");
    assert_eq!(size_text(1_323_000 * 2 * 2), "5.05 MB");
    assert_eq!(size_text(6 * 48_000 * 2 * 4), "2.20 MB");
    assert_eq!(size_text(268_984_123_392), "250.51 GB");
    assert_eq!(size_text(0), "0.00 KB");
}

#[test]
fn the_size_counts_every_channel_at_the_files_sample_type() {
    let data = AudioData::from_vecs(48_000, vec![vec![0.0; 96_000]; 2]);
    let session = Session::single(Arc::new(Peaks::build(Arc::new(data))), "A");
    assert_eq!(size(&session, bits(Some(WavFormat::Float32))), 768_000);
    assert_eq!(size(&session, bits(Some(WavFormat::Int24))), 576_000);
    assert_eq!(size(&session, bits(Some(WavFormat::Int16))), 384_000);
    assert_eq!(size(&session, bits(None)), 768_000);
}

#[test]
fn a_16_bit_session_of_30_seconds_at_44_1_khz_reads_as_auditions_5_05_mb() {
    let data = AudioData::from_vecs(44_100, vec![vec![0.0; 1_323_000]; 2]);
    let session = Session { bit_depth: 16, ..Session::single(Arc::new(Peaks::build(Arc::new(data))), "A") };
    assert_eq!(size_text(size(&session, session.bit_depth)), "5.05 MB");
}
