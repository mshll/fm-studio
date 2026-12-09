use fm_studio_engine::{Effect, Planar, Reverb, ReverbParams};
use serde_json::Value;
use std::collections::HashMap;

const BLOCK: usize = 512;
const PAN: f32 = std::f32::consts::FRAC_1_SQRT_2;

fn read(path: &str) -> Vec<Vec<f32>> {
    let mut reader = hound::WavReader::open(path).expect("signal wav");
    let channels = reader.spec().channels as usize;
    let samples: Vec<f32> = reader.samples::<f32>().map(|s| s.expect("sample")).collect();
    (0..2).map(|c| samples.chunks_exact(channels).map(|f| f[c.min(channels - 1)]).collect()).collect()
}

fn render(rate: u32, display: Option<&Vec<Value>>, input: &[Vec<f32>], len: usize) -> Vec<Vec<f32>> {
    let mut out: Vec<Vec<f32>> = input.iter().map(|c| c.iter().copied().chain(std::iter::repeat(0.0)).take(len).collect()).collect();
    if let Some(display) = display {
        let values: Vec<f32> = display.iter().map(|v| v.as_f64().expect("display value") as f32).collect();
        let mut effect = Reverb::new(ReverbParams::from_values(|i| values[i]));
        effect.prepare(rate, 2, len as u64, BLOCK);
        let mut block = Planar::new(2, BLOCK);
        let mut at = 0;
        while at < len {
            let n = (len - at).min(BLOCK);
            block.set_frames(n);
            for (c, samples) in out.iter().enumerate() {
                block.channel_mut(c).copy_from_slice(&samples[at..at + n]);
            }
            effect.process(at as u64, &mut block);
            for (c, samples) in out.iter_mut().enumerate() {
                samples[at..at + n].copy_from_slice(block.channel(c));
            }
            at += n;
        }
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let spec: Value = serde_json::from_str(&std::fs::read_to_string(&args[1]).expect("conds json")).expect("json");
    let rate = spec["rate"].as_u64().expect("rate") as u32;
    let signals: HashMap<String, Vec<Vec<f32>>> = spec["files"]
        .as_object()
        .expect("files")
        .iter()
        .map(|(k, v)| (k.clone(), read(v.as_str().expect("path"))))
        .collect();
    let conds = spec["conds"].as_array().expect("conds");
    let total = conds.iter().map(|c| (c["start"].as_u64().unwrap() + c["len"].as_u64().unwrap()) as usize).max().unwrap_or(0) + rate as usize;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let rendered: Vec<(usize, Vec<Vec<f32>>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                let signals = &signals;
                scope.spawn(move || {
                    conds
                        .iter()
                        .skip(t)
                        .step_by(threads)
                        .map(|c| {
                            let input = &signals[c["signal"].as_str().expect("signal")];
                            let len = c["len"].as_u64().unwrap() as usize;
                            (c["start"].as_u64().unwrap() as usize, render(rate, c["display"].as_array(), input, len))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("render thread")).collect()
    });
    let mut mix = vec![[0.0f32; 2]; total];
    for (start, out) in rendered {
        for (i, frame) in mix[start..start + out[0].len()].iter_mut().enumerate() {
            frame[0] += PAN * out[0][i];
            frame[1] += PAN * out[1][i];
        }
    }
    let wav = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut writer = hound::WavWriter::create(&args[2], wav).expect("output wav");
    for frame in mix {
        writer.write_sample(frame[0]).expect("write");
        writer.write_sample(frame[1]).expect("write");
    }
    writer.finalize().expect("finalize");
}
