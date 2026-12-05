use super::*;
use crate::{AudioData, Peaks};

const RATE: u32 = 48_000;

fn session_of(channels: Vec<Vec<f32>>) -> Arc<Session> {
    Arc::new(Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(RATE, channels)))), "test"))
}

fn sine(hz: f64, amp: f32, len: usize) -> Vec<f32> {
    (0..len).map(|i| amp * (std::f64::consts::TAU * hz * i as f64 / f64::from(RATE)).sin() as f32).collect()
}

fn column(cols: &Columns, c: usize, i: usize) -> &[u8] {
    &cols.data[(c * cols.n + i) * SPECTRUM_ROWS..][..SPECTRUM_ROWS]
}

fn loudest_row(col: &[u8]) -> usize {
    col.iter().enumerate().max_by_key(|(r, v)| (**v, std::cmp::Reverse(*r))).map_or(0, |(r, _)| r)
}

#[test]
fn rows_span_min_hz_to_nyquist_and_invert() {
    assert!(row_of_hz(MIN_HZ, RATE).abs() < 1e-9);
    assert!((row_of_hz(24_000.0, RATE) - (SPECTRUM_ROWS - 1) as f64).abs() < 1e-9);
    for row in [0.0, 1.5, 100.0, 255.25, 511.0] {
        assert!((row_of_hz(hz_of_row(row, RATE), RATE) - row).abs() < 1e-9);
    }
    assert!((hz_of_row(row_of_hz(1000.0, 44_100), 44_100) - 1000.0).abs() < 1e-9);
}

#[test]
fn full_scale_sine_on_a_bin_reads_zero_db_at_that_bin() {
    let k = 300;
    let frame = sine(k as f64 * f64::from(RATE) / FFT_SIZE as f64, 1.0, FFT_SIZE);
    let mut analyzer = Analyzer::new();

    let db = analyzer.bins_db(&frame);

    assert_eq!(db.len(), FFT_SIZE / 2 + 1);
    let peak = db.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(i, _)| i);
    assert_eq!(peak, k);
    assert!(db[k].abs() < 0.5, "{}", db[k]);
}

#[test]
fn half_scale_sine_reads_minus_six_db() {
    let k = 57;
    let frame = sine(k as f64 * f64::from(RATE) / FFT_SIZE as f64, 0.5, FFT_SIZE);

    let db = Analyzer::new().bins_db(&frame)[k];

    assert!((db + 6.02).abs() < 0.5, "{db}");
}

#[test]
fn sine_peaks_at_its_row_in_every_column_and_channel() {
    let len = RATE as usize * 2;
    let session = session_of(vec![sine(1000.0, 0.8, len), sine(1000.0, 0.4, len)]);
    let n = 64;

    let cols = Spectrogram::new(64 << 20).columns(&session, 0.0, len as f64 / n as f64, n);

    assert_eq!((cols.channels, cols.n, cols.data.len()), (2, n, 2 * n * SPECTRUM_ROWS));
    let want = row_of_hz(1000.0, RATE).round() as usize;
    for c in 0..2 {
        for i in 0..n {
            let row = loudest_row(column(&cols, c, i));
            assert!(row.abs_diff(want) <= 2, "channel {c} column {i}: row {row}, want {want}");
        }
    }
}

#[test]
fn columns_past_the_end_are_zero() {
    let len = RATE as usize;
    let session = session_of(vec![sine(1000.0, 0.8, len)]);
    let mut spectrogram = Spectrogram::new(64 << 20);

    let cols = spectrogram.columns(&session, len as f64 - 1000.0, 500.0, 8);

    assert!(column(&cols, 0, 0).iter().any(|v| *v > 0));
    assert!(column(&cols, 0, 1).iter().any(|v| *v > 0));
    for i in 2..8 {
        assert!(column(&cols, 0, i).iter().all(|v| *v == 0), "column {i}");
    }
}

#[test]
fn a_new_session_clears_the_cache() {
    let len = RATE as usize;
    let silent = session_of(vec![vec![0.0; len]]);
    let tone = session_of(vec![sine(1000.0, 0.8, len)]);
    let mut spectrogram = Spectrogram::new(64 << 20);

    let before = spectrogram.columns(&silent, 0.0, 1024.0, 16);
    let after = spectrogram.columns(&tone, 0.0, 1024.0, 16);

    assert!(before.data.iter().all(|v| *v == 0));
    assert!(after.data.iter().any(|v| *v > level_byte(-20.0)));
}

#[test]
fn coarse_columns_keep_clicks_anywhere_in_their_span() {
    let hop = 1usize << 16;
    let mut samples = vec![0.0; hop * 4];
    for click in [hop + hop / 4 + 1024, 3 * hop - 1500] {
        for (i, v) in samples[click..click + 480].iter_mut().enumerate() {
            *v = if i % 2 == 0 { 0.9 } else { -0.9 };
        }
    }
    let session = session_of(vec![samples]);

    let cols = Spectrogram::new(64 << 20).columns(&session, 0.0, hop as f64, 4);

    let loudest = |i| column(&cols, 0, i).iter().copied().max().unwrap_or(0);
    assert!(loudest(1) > level_byte(-40.0), "{}", loudest(1));
    assert!(loudest(2) > level_byte(-40.0), "{}", loudest(2));
    assert_eq!(loudest(0), 0);
    assert_eq!(loudest(3), 0);
}
