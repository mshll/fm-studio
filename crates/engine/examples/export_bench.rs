use fm_studio_engine::{
    AudioData, DEFAULT_CEILING_DBTP, ExportFormat, ExportSettings, LoudnessPreset, Mp3Mode, Peaks, Session, Span,
    WavFormat, export,
};
use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Instant;

const RATE: u32 = 48_000;
const SECONDS: usize = 60;

fn channel(detune: f64) -> Vec<f32> {
    let mut noise = 0x2545_F491_u32;
    (0..RATE as usize * SECONDS)
        .map(|i| {
            let t = i as f64 / f64::from(RATE);
            let envelope = 0.2 + 0.8 * (TAU * 0.37 * t).sin().abs();
            let tones = 0.5 * (TAU * 220.0 * detune * t).sin() + 0.3 * (TAU * 1_370.0 * t).sin();
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            (0.3 * envelope * tones + 0.02 * (f64::from(noise) / f64::from(u32::MAX) - 0.5)) as f32
        })
        .collect()
}

fn main() {
    let data = AudioData::from_vecs(RATE, vec![channel(1.0), channel(1.003)]);
    let session = Session::single(Arc::new(Peaks::build(Arc::new(data))), "bench");
    let span = Span::between(0, session.frames());
    let dir = std::env::temp_dir().join(format!("fm-studio-export-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp folder");
    let runs = [
        ("WAV 16-bit", ExportFormat::Wav(WavFormat::Int16), None),
        ("WAV 24-bit", ExportFormat::Wav(WavFormat::Int24), None),
        ("WAV 32-bit float", ExportFormat::Wav(WavFormat::Float32), None),
        ("MP3 CBR 192", ExportFormat::Mp3(Mp3Mode::Cbr(192)), None),
        ("MP3 CBR 320", ExportFormat::Mp3(Mp3Mode::Cbr(320)), None),
        ("MP3 VBR V2", ExportFormat::Mp3(Mp3Mode::Vbr(2)), None),
        ("FLAC 16-bit", ExportFormat::Flac { bits: 16 }, None),
        ("FLAC 24-bit", ExportFormat::Flac { bits: 24 }, None),
        ("Vorbis q6", ExportFormat::Vorbis { quality: 6.0 }, None),
        ("WAV 24-bit, -16 LUFS", ExportFormat::Wav(WavFormat::Int24), Some(LoudnessPreset::Podcast)),
        ("MP3 CBR 192, -16 LUFS", ExportFormat::Mp3(Mp3Mode::Cbr(192)), Some(LoudnessPreset::Podcast)),
    ];
    println!("{SECONDS} s stereo {RATE} Hz");
    for (name, format, preset) in runs {
        let path = dir.join(format!("out.{}", format.extension()));
        let settings = ExportSettings { format, loudness: preset.map(|p| p.target(DEFAULT_CEILING_DBTP)) };
        let t = Instant::now();
        export(&session, span, &settings, &path, &mut |_| true).expect("export");
        let elapsed = t.elapsed();
        let bytes = std::fs::metadata(&path).expect("output").len();
        println!("{name:>22}: {:>7.1} ms, {:>9} bytes", elapsed.as_secs_f64() * 1000.0, bytes);
    }
    std::fs::remove_dir_all(&dir).expect("remove temp folder");
}
