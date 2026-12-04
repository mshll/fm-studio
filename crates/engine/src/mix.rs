use crate::Session;

pub fn render(session: &Session, start: u64, out: &mut [f32], channels: usize) {
    out.fill(0.0);
    let frames = (out.len() / channels) as u64;
    let end = start + frames;
    for track in session.tracks.iter().filter(|t| !t.mute) {
        for clip in &track.clips {
            let from = clip.at.max(start);
            let to = clip.end().min(end);
            if from >= to {
                continue;
            }
            let data = clip.source.data();
            let src_channels = data.channels.len();
            for t in from..to {
                let src = (clip.offset + t - clip.at) as usize;
                let dst = (t - start) as usize * channels;
                for c in 0..channels.min(2) {
                    out[dst + c] += data.channels[c % src_channels][src] * track.gain;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "mix_tests.rs"]
mod tests;
