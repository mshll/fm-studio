use super::*;

fn peaks_of(samples: Vec<f32>) -> Peaks {
    Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![samples])))
}

fn brute(samples: &[f32], a: usize, b: usize) -> Peak {
    let s = &samples[a..b];
    Peak {
        min: s.iter().copied().fold(f32::INFINITY, f32::min),
        max: s.iter().copied().fold(f32::NEG_INFINITY, f32::max),
    }
}

#[test]
fn zoomed_in_columns_read_raw_samples() {
    let samples: Vec<f32> = (0..1000).map(|i| ((i * 37) % 101) as f32 / 100.0 - 0.5).collect();
    let p = peaks_of(samples.clone());

    let cols = p.columns(0, 100.0, 10.0, 5);

    for (i, c) in cols.iter().enumerate() {
        assert_eq!(*c, brute(&samples, 100 + i * 10, 110 + i * 10));
    }
}

#[test]
fn zoomed_out_columns_cover_every_extreme() {
    let mut samples = vec![0.0; 1 << 16];
    samples[12_345] = 0.9;
    samples[40_000] = -0.8;
    let p = peaks_of(samples);

    let cols = p.columns(0, 0.0, 4096.0, 16);

    assert_eq!(cols[3].max, 0.9);
    assert_eq!(cols[9].min, -0.8);
    assert!(cols.iter().enumerate().all(|(i, c)| i == 3 || i == 9 || (c.min == 0.0 && c.max == 0.0)));
}

#[test]
fn columns_past_the_end_are_silent() {
    let p = peaks_of(vec![0.5; 100]);

    let cols = p.columns(0, 50.0, 100.0, 3);

    assert_eq!(cols[0], Peak { min: 0.5, max: 0.5 });
    assert_eq!(cols[1], Peak { min: 0.0, max: 0.0 });
}

#[test]
fn range_equals_brute_force_for_unaligned_and_multi_level_spans() {
    let samples: Vec<f32> = (0..20_000).map(|i| ((i * 7919) % 2003) as f32 / 1000.0 - 1.0).collect();
    let p = peaks_of(samples.clone());
    let spans = [(0, 1), (5, 63), (63, 65), (64, 128), (1, 20_000), (100, 9_000), (4_095, 12_289), (19_999, 20_000)];

    for (a, b) in spans {
        assert_eq!(p.range(0, a, b), Some(brute(&samples, a, b)), "{a}..{b}");
    }
}

#[test]
fn range_is_clamped_to_the_source_and_empty_ranges_are_none() {
    let p = peaks_of(vec![0.5, -0.25, 0.75]);

    assert_eq!(p.range(0, 1, 100), Some(Peak { min: -0.25, max: 0.75 }));
    assert_eq!(p.range(0, 2, 2), None);
    assert_eq!(p.range(0, 3, 9), None);
}

fn odd_stereo(frames: usize) -> (Vec<f32>, Vec<f32>) {
    let left: Vec<f32> = (0..frames).map(|i| ((i * 7919) % 2003) as f32 / 1000.0 - 1.0).collect();
    let right: Vec<f32> = (0..frames).map(|i| ((i * 104_729) % 997) as f32 / 500.0 - 1.0).collect();
    (left, right)
}

const CHUNKS: [usize; 5] = [1, 7, 63, 65, 1000];

#[test]
fn a_builder_fed_interleaved_chunks_matches_build() {
    let (left, right) = odd_stereo(5_000);
    let interleaved: Vec<f32> = left.iter().zip(&right).flat_map(|(l, r)| [*l, *r]).collect();
    let mut builder = PeakBuilder::new(2);
    let mut at = 0;
    for n in CHUNKS.iter().cycle() {
        if at == left.len() {
            break;
        }
        let end = (at + n).min(left.len());
        builder.push_interleaved(&interleaved[at * 2..end * 2]);
        at = end;
    }
    let data = Arc::new(AudioData::from_vecs(48_000, vec![left, right]));

    let built = Peaks::build(data.clone());

    assert_eq!(builder.base(), &built.levels[0][..]);
    assert_eq!(builder.finish(data).levels, built.levels);
}

#[test]
fn a_builder_fed_planar_chunks_matches_build() {
    let (left, right) = odd_stereo(4_099);
    let mut builder = PeakBuilder::new(2);
    let mut at = 0;
    for n in CHUNKS.iter().cycle() {
        if at == left.len() {
            break;
        }
        let end = (at + n).min(left.len());
        builder.push_planar(&[&left[at..end], &right[at..end]]);
        at = end;
    }
    let data = Arc::new(AudioData::from_vecs(48_000, vec![left, right]));

    assert_eq!(builder.finish(data.clone()).levels, Peaks::build(data).levels);
}
