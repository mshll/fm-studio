use super::*;
use crate::{AudioData, Peaks, load, loudness, render_all, true_peak_db};
use std::f64::consts::TAU;
use std::sync::Arc;

fn dir(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-export-{name}-")).tempdir().expect("temp dir")
}

fn session(rate: u32, channels: Vec<Vec<f32>>) -> Session {
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(rate, channels)))), "a")
}

fn tone(rate: u32, frames: usize, channels: usize) -> Session {
    let channel = |c: usize| -> Vec<f32> {
        (0..frames)
            .map(|i| {
                let t = i as f64 / f64::from(rate);
                (0.4 * (TAU * (330.0 + 110.0 * c as f64) * t).sin() + 0.1 * (TAU * 2_500.0 * t).sin()) as f32
            })
            .collect()
    };
    session(rate, (0..channels).map(channel).collect())
}

fn speech(rate: u32, seconds: f64) -> Session {
    let frames = (f64::from(rate) * seconds) as usize;
    let channel = |spread: f64| -> Vec<f32> {
        let mut noise = 0x2545_F491_u32;
        (0..frames)
            .map(|i| {
                let t = i as f64 / f64::from(rate);
                let syllable = t % 0.35;
                let envelope = if syllable < 0.25 { (TAU * syllable / 0.5).sin().powi(2) } else { 0.0 };
                let f0 = 120.0 + 30.0 * (TAU * 0.7 * t).sin();
                let voice: f64 = (1..=8).map(|h| (TAU * f0 * h as f64 * t).sin() / h as f64).sum();
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let hiss = f64::from(noise) / f64::from(u32::MAX) - 0.5;
                let since = t % 1.3;
                let burst = (1.0 - since / 0.004) * 0.9 * (TAU * 900.0 * spread * since).cos();
                let plosive = if since < 0.004 { burst } else { 0.0 };
                (0.12 * envelope * voice + 0.01 * hiss + plosive) as f32
            })
            .collect()
    };
    session(rate, vec![channel(1.0), channel(1.1)])
}

fn whole(session: &Session) -> Span {
    Span::between(0, session.frames())
}

fn settings(format: ExportFormat) -> ExportSettings {
    ExportSettings { format, loudness: None }
}

fn exported(session: &Session, format: ExportFormat, dir: &Path) -> Peaks {
    let path = dir.join(format!("out.{}", format.extension()));
    export(session, whole(session), &settings(format), &path, &mut |_| true).unwrap();
    load(&path).unwrap()
}

fn files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
}

fn decoded_session(peaks: Peaks) -> Session {
    Session::single(Arc::new(peaks), "decoded")
}

const LENGTHS: [usize; 6] = [45_000, 1_000, 1, 4_096, 4_097, 8_192];

#[test]
fn every_format_decodes_at_the_input_rate_and_exact_length() {
    let formats = [
        ExportFormat::Wav(WavFormat::Int16),
        ExportFormat::Wav(WavFormat::Float32),
        ExportFormat::Mp3(Mp3Mode::Vbr(0)),
        ExportFormat::Mp3(Mp3Mode::Cbr(320)),
        ExportFormat::Mp3(Mp3Mode::Vbr(2)),
        ExportFormat::Flac { bits: 16 },
        ExportFormat::Flac { bits: 24 },
        ExportFormat::Vorbis { quality: 6.0 },
    ];
    let dir = dir("formats");
    for channels in [1, 2] {
        for frames in LENGTHS {
            let input = tone(44_100, frames, channels);
            for format in formats {
                let peaks = exported(&input, format, dir.path());

                let got = (peaks.data().rate, peaks.data().channels.len(), peaks.data().frames());
                assert_eq!(got, (44_100, channels, frames), "{format:?}, {channels} channels, {frames} frames");
            }
        }
    }
}

#[test]
fn lossy_formats_keep_the_loudness_of_the_input() {
    let input = tone(48_000, 96_000, 2);
    let want = loudness(&input, Span::at(0));
    let dir = dir("lossy");
    for format in [
        ExportFormat::Mp3(Mp3Mode::Vbr(6)),
        ExportFormat::Mp3(Mp3Mode::Cbr(320)),
        ExportFormat::Mp3(Mp3Mode::Vbr(4)),
        ExportFormat::Vorbis { quality: 3.0 },
    ] {
        let got = loudness(&decoded_session(exported(&input, format, dir.path())), Span::at(0));

        assert!((got - want).abs() < 0.2, "{format:?}: {got} vs {want}");
    }
}

#[test]
fn flac_decodes_to_the_quantised_input() {
    let input = tone(48_000, 10_007, 2);
    let mut want = vec![0.0; 10_007 * 2];
    render_all(&input, 0, &mut want, 2);
    let dir = dir("flac");
    for (bits, lsb) in [(16, 1.5 / 32_768.0), (24, 1.0 / 8_388_608.0)] {
        let peaks = exported(&input, ExportFormat::Flac { bits }, dir.path());

        let data = peaks.data();
        let worst = (0..data.frames())
            .flat_map(|i| (0..2).map(move |c| (i, c)))
            .map(|(i, c)| (data.channels[c][i] - want[i * 2 + c]).abs())
            .fold(0.0, f32::max);
        assert!(worst <= lsb, "{bits}-bit off by {worst}");
    }
}

#[test]
fn flac_patches_the_total_and_md5_into_streaminfo() {
    let input = tone(48_000, 10_007, 2);
    let dir = dir("streaminfo");
    let path = dir.path().join("out.flac");

    export(&input, whole(&input), &settings(ExportFormat::Flac { bits: 16 }), &path, &mut |_| true).unwrap();

    let bytes = std::fs::read(&path).unwrap();
    let info = &bytes[8..42];
    let (min_block, max_block) = (u16::from_be_bytes([info[0], info[1]]), u16::from_be_bytes([info[2], info[3]]));
    let total = u64::from_be_bytes([0, 0, 0, info[13] & 0x0F, info[14], info[15], info[16], info[17]]);
    assert_eq!((min_block, max_block, total), (4_096, 4_096, 10_007));
    assert!(info[18..34].iter().any(|&b| b != 0));
}

#[test]
fn flac_holds_96_khz_and_refuses_higher_rates_before_writing() {
    let dir = dir("flac-rates");
    let flac = ExportFormat::Flac { bits: 24 };

    let peaks = exported(&tone(96_000, 20_000, 2), flac, dir.path());
    std::fs::remove_file(dir.path().join("out.flac")).unwrap();
    let high = tone(192_000, 20_000, 2);
    let err = export(&high, whole(&high), &settings(flac), &dir.path().join("high.flac"), &mut |_| true);

    assert_eq!((peaks.data().rate, peaks.data().frames()), (96_000, 20_000));
    assert!(matches!(err, Err(ExportError::Unsupported(_))), "{err:?}");
    assert!(files(dir.path()).is_empty());
}

#[test]
fn mp3_at_low_mpeg_rates_decodes_to_the_exact_length() {
    let dir = dir("mp3-low");
    for rate in [8_000, 16_000, 22_050, 24_000] {
        for frames in [1, 577, 20_001] {
            let peaks = exported(&tone(rate, frames, 1), ExportFormat::Mp3(Mp3Mode::Cbr(64)), dir.path());

            assert_eq!((peaks.data().rate, peaks.data().frames()), (rate, frames), "{rate} Hz");
        }
    }
}

#[test]
fn mp3_above_48_khz_decodes_resampled_to_48_khz() {
    let dir = dir("mp3-96k");
    for (rate, to) in [(96_000, 48_000), (88_200, 44_100)] {
        let input = tone(rate, 50_001, 2);

        let peaks = exported(&input, ExportFormat::Mp3(Mp3Mode::Cbr(320)), dir.path());

        let frames = Resampler::output_frames(rate, to, 50_001) as usize;
        assert_eq!((peaks.data().rate, peaks.data().frames()), (to, frames), "{rate}");
    }
}

#[test]
fn mp3_refuses_more_than_two_channels_before_writing() {
    let dir = dir("mp3-surround");
    let path = dir.path().join("out.mp3");
    let mp3 = settings(ExportFormat::Mp3(Mp3Mode::Cbr(320)));

    let err = export(&tone(48_000, 1_000, 3), Span::between(0, 1_000), &mp3, &path, &mut |_| true);

    assert!(matches!(err, Err(ExportError::Unsupported(_))), "{err:?}");
    assert!(files(dir.path()).is_empty());
}

#[test]
fn mp3_constant_bitrates_that_buffer_the_whole_stream_are_refused_before_writing() {
    let dir = dir("mp3-buffered");
    let input = tone(44_100, 1_000, 2);
    for kbps in [64, 128, 192, 256] {
        let mp3 = settings(ExportFormat::Mp3(Mp3Mode::Cbr(kbps)));

        let err = export(&input, whole(&input), &mp3, &dir.path().join("out.mp3"), &mut |_| true);

        assert!(matches!(err, Err(ExportError::Unsupported(_))), "{kbps}: {err:?}");
    }
    assert!(files(dir.path()).is_empty());
}

#[test]
fn every_format_streams_to_disk_while_encoding() {
    let input = tone(44_100, 441_000, 2);
    let dir = dir("streaming");
    for format in [
        ExportFormat::Wav(WavFormat::Int16),
        ExportFormat::Mp3(Mp3Mode::Cbr(320)),
        ExportFormat::Mp3(Mp3Mode::Vbr(4)),
        ExportFormat::Flac { bits: 16 },
        ExportFormat::Vorbis { quality: 6.0 },
    ] {
        let path = dir.path().join(format!("out.{}", format.extension()));
        let tmp = temp_path(&path);
        let mut halfway = None;

        export(&input, whole(&input), &settings(format), &path, &mut |f| {
            if f >= 0.5 && halfway.is_none() {
                halfway = Some(std::fs::metadata(&tmp).unwrap().len());
            }
            true
        })
        .unwrap();

        let total = std::fs::metadata(&path).unwrap().len();
        let halfway = halfway.unwrap_or_default();
        assert!(halfway * 4 > total, "{format:?}: {halfway} of {total} bytes on disk halfway");
    }
}

#[test]
fn an_empty_span_is_refused_before_writing() {
    let dir = dir("empty");
    let input = tone(48_000, 1_000, 2);
    for format in [
        ExportFormat::Wav(WavFormat::Int16),
        ExportFormat::Mp3(Mp3Mode::Cbr(320)),
        ExportFormat::Flac { bits: 16 },
        ExportFormat::Vorbis { quality: 6.0 },
    ] {
        let path = dir.path().join(format!("out.{}", format.extension()));

        let err = export(&input, Span::at(500), &settings(format), &path, &mut |_| true);

        assert!(matches!(err, Err(ExportError::Unsupported(_))), "{format:?}: {err:?}");
    }
    assert!(files(dir.path()).is_empty());
}

#[test]
fn a_span_exports_only_that_range() {
    let input = tone(48_000, 20_000, 2);
    let dir = dir("span");
    let path = dir.path().join("part.flac");
    let flac = settings(ExportFormat::Flac { bits: 24 });

    export(&input, Span::between(5_000, 12_000), &flac, &path, &mut |_| true).unwrap();

    assert_eq!(load(&path).unwrap().data().frames(), 7_000);
}

fn leveled(input: &Session, target: LoudnessTarget, format: WavFormat, dir: &Path) -> (f64, f32) {
    let path = dir.join(format!("{}-{format:?}.wav", target.lufs));
    let settings = ExportSettings { format: ExportFormat::Wav(format), loudness: Some(target) };

    export(input, whole(input), &settings, &path, &mut |_| true).unwrap();

    let out = decoded_session(load(&path).unwrap());
    (loudness(&out, Span::at(0)), true_peak_db(&out, Span::at(0)))
}

#[test]
fn every_loudness_preset_lands_on_target_under_the_ceiling() {
    let input = speech(48_000, 8.0);
    let source = loudness(&input, Span::at(0));
    let source_peak = true_peak_db(&input, Span::at(0));
    let dir = dir("presets");
    println!("source {source:.2} LUFS, {source_peak:.2} dBTP");
    assert!(source_peak - (source as f32) > 18.0, "not high-crest: {source} LUFS, {source_peak} dBTP");
    let formats = [WavFormat::Float32, WavFormat::Int24, WavFormat::Float32];
    for (preset, format) in LoudnessPreset::ALL.into_iter().zip(formats) {
        let target = preset.target(DEFAULT_CEILING_DBTP);

        let (lufs, peak) = leveled(&input, target, format, dir.path());

        println!("{}: {lufs:.3} LUFS, {peak:.3} dBTP, gain {:.1} dB", preset.label(), f64::from(target.lufs) - source);
        assert!((lufs - f64::from(target.lufs)).abs() <= 0.5, "{preset:?}: {lufs}");
        assert!(peak <= target.ceiling_dbtp, "{preset:?}: {peak}");
    }
    let music = LoudnessPreset::Music.target(DEFAULT_CEILING_DBTP);
    assert!(source_peak + (music.lufs - source as f32) > music.ceiling_dbtp + 6.0);
}

fn clicks(rate: u32, seconds: f64) -> Session {
    let mut noise = 0x1234_5678_u32;
    let channel: Vec<f32> = (0..(f64::from(rate) * seconds) as usize)
        .map(|i| {
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let hiss = f64::from(noise) / f64::from(u32::MAX) - 0.5;
            if i % 4_800 < 3 { 0.99 } else { (0.02 * hiss) as f32 }
        })
        .collect();
    session(rate, vec![channel.clone(), channel])
}

fn kicks(rate: u32, seconds: f64) -> Session {
    let channel: Vec<f32> = (0..(f64::from(rate) * seconds) as usize)
        .map(|i| {
            let t = (i % (rate as usize / 2)) as f64 / f64::from(rate);
            let kick = (-t * 30.0).exp() * (TAU * 60.0 * t).sin();
            (0.9 * kick + 0.03 * (TAU * 220.0 * i as f64 / f64::from(rate)).sin()) as f32
        })
        .collect();
    session(rate, vec![channel.clone(), channel])
}

#[test]
fn presets_converge_where_limiting_flattens_the_loudness_response() {
    let dir = dir("presets-hard");
    for (name, input) in [("clicks", clicks(48_000, 10.0)), ("kicks", kicks(48_000, 10.0))] {
        for preset in LoudnessPreset::ALL {
            let target = preset.target(DEFAULT_CEILING_DBTP);

            let (lufs, peak) = leveled(&input, target, WavFormat::Float32, dir.path());

            println!("{name} {}: {lufs:.3} LUFS, {peak:.3} dBTP", preset.label());
            assert!((lufs - f64::from(target.lufs)).abs() <= 0.5, "{name} {preset:?}: {lufs}");
            assert!(peak <= target.ceiling_dbtp, "{name} {preset:?}: {peak}");
        }
    }
}

#[test]
fn a_target_the_ceiling_cannot_allow_keeps_the_ceiling() {
    let input = speech(48_000, 4.0);
    let target = LoudnessTarget { lufs: -3.0, ceiling_dbtp: -6.0 };
    let dir = dir("ceiling");

    let (lufs, peak) = leveled(&input, target, WavFormat::Float32, dir.path());

    println!("{lufs:.2} LUFS, {peak:.3} dBTP");
    assert!(peak <= -6.0, "{peak}");
}

#[test]
fn silence_and_short_spans_are_unmeasurable_and_write_nothing() {
    let dir = dir("unmeasurable");
    let path = dir.path().join("out.wav");
    let settings = ExportSettings {
        format: ExportFormat::Wav(WavFormat::Float32),
        loudness: Some(LoudnessPreset::Podcast.target(DEFAULT_CEILING_DBTP)),
    };
    let silent = session(48_000, vec![vec![0.0; 96_000]]);
    let short = tone(48_000, 18_000, 2);

    for input in [silent, short] {
        let err = export(&input, whole(&input), &settings, &path, &mut |_| true);

        assert!(matches!(err, Err(ExportError::Unmeasurable)), "{err:?}");
    }
    assert!(files(dir.path()).is_empty());
}

#[test]
fn cancelling_leaves_no_file_in_any_format_or_pass() {
    let input = speech(48_000, 2.0);
    let (scratch, dir) = (dir("cancel-scratch"), dir("cancel"));
    let leveled = Some(LoudnessPreset::Broadcast.target(DEFAULT_CEILING_DBTP));
    for (format, loudness) in [
        (ExportFormat::Wav(WavFormat::Int24), None),
        (ExportFormat::Mp3(Mp3Mode::Cbr(320)), None),
        (ExportFormat::Flac { bits: 16 }, None),
        (ExportFormat::Vorbis { quality: 6.0 }, None),
        (ExportFormat::Flac { bits: 24 }, leveled),
    ] {
        let settings = ExportSettings { format, loudness };
        let name = format!("out.{}", format.extension());
        let mut blocks = 0;
        export(&input, whole(&input), &settings, &scratch.path().join(&name), &mut |_| {
            blocks += 1;
            true
        })
        .unwrap();
        for last in [1, blocks / 2, blocks] {
            let mut calls = 0;

            let err = export(&input, whole(&input), &settings, &dir.path().join(&name), &mut |_| {
                calls += 1;
                calls < last
            });

            assert!(matches!(err, Err(ExportError::Cancelled)), "{format:?} at {last} of {blocks}: {err:?}");
            assert!(files(dir.path()).is_empty(), "{format:?} at {last} of {blocks}: {:?}", files(dir.path()));
        }
    }
}

#[test]
fn progress_rises_to_one_across_every_pass() {
    let input = speech(48_000, 2.0);
    let dir = dir("progress");
    let path = dir.path().join("out.wav");
    let settings = ExportSettings {
        format: ExportFormat::Wav(WavFormat::Float32),
        loudness: Some(LoudnessPreset::Music.target(DEFAULT_CEILING_DBTP)),
    };
    let mut seen = Vec::new();

    export(&input, whole(&input), &settings, &path, &mut |f| {
        seen.push(f);
        true
    })
    .unwrap();

    assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
    assert!(seen.iter().all(|f| (0.0..=1.0).contains(f)));
    assert_eq!(seen.last(), Some(&1.0));
}

#[test]
fn labels_and_extensions_name_each_format() {
    let names: Vec<_> = [
        ExportFormat::Wav(WavFormat::Int24),
        ExportFormat::Mp3(Mp3Mode::Vbr(0)),
        ExportFormat::Flac { bits: 16 },
        ExportFormat::Vorbis { quality: 6.0 },
    ]
    .iter()
    .map(|f| (f.label(), f.extension()))
    .collect();

    assert_eq!(names, [("WAV", "wav"), ("MP3", "mp3"), ("FLAC", "flac"), ("OGG Vorbis", "ogg")]);
    assert_eq!(LoudnessPreset::ALL.map(LoudnessPreset::lufs), [-16.0, -23.0, -14.0]);
}

#[test]
fn mp3_rates_snap_to_the_nearest_legal_rate() {
    let got = [8_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 64_000, 37_800].map(mp3_rate);

    assert_eq!(got, [8_000, 44_100, 48_000, 44_100, 48_000, 44_100, 48_000, 48_000, 32_000]);
}

fn with_missing_plugin(bypass: bool, dir: &Path) -> Session {
    let mut session = tone(48_000, 4_800, 2);
    let info = crate::PluginInfo {
        path: dir.join("Gone.vst3"),
        class_id: crate::plugin::test_plugin::CLASS_ID.into(),
        name: "Gone Filter".into(),
        vendor: String::new(),
        version: String::new(),
    };
    let plugin = crate::PluginSlot { info, state: crate::PluginState::default(), latency: 0 };
    let id = session.insert_plugin(crate::RackTarget::Master, 0, plugin).expect("slot");
    session.slot_mut(crate::RackTarget::Master, id).expect("slot").bypass = bypass;
    session
}

#[test]
fn a_plugin_that_cannot_load_fails_the_export_unless_bypassed() {
    let dir = dir("plugin");
    let path = dir.path().join("out.wav");
    let format = settings(ExportFormat::Wav(WavFormat::Float32));
    let missing = with_missing_plugin(false, dir.path());

    let failed = export(&missing, whole(&missing), &format, &path, &mut |_| true).expect_err("fails");

    assert!(matches!(&failed, ExportError::Plugin { error: crate::PluginError::Missing(_), .. }));
    assert_eq!(failed.to_string(), "Gone Filter could not load: the plugin file is missing");
    assert!(files(dir.path()).is_empty());
    let bypassed = with_missing_plugin(true, dir.path());
    export(&bypassed, whole(&bypassed), &format, &path, &mut |_| true).expect("exports");
    assert_eq!(files(dir.path()), vec!["out.wav".to_string()]);
}
