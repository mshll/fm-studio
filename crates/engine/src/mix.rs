use crate::Session;

pub fn render(session: &Session, start: u64, out: &mut [f32], channels: usize) {
    mix(session, start, out, channels, channels.min(2));
}

pub fn render_all(session: &Session, start: u64, out: &mut [f32], channels: usize) {
    mix(session, start, out, channels, channels);
}

fn mix(session: &Session, start: u64, out: &mut [f32], channels: usize, used: usize) {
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
            let Some(source) = &clip.source else { continue };
            let data = source.data();
            let src_channels = data.channels.len();
            for t in from..to {
                let src = (clip.offset + t - clip.at) as usize;
                let dst = (t - start) as usize * channels;
                for c in 0..used {
                    out[dst + c] += data.channels[c % src_channels][src] * track.gain;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "mix_tests.rs"]
mod tests;
