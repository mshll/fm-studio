use crate::{Session, Track};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TrackGains {
    pub audible: bool,
    pub gain: f32,
    pub pan: [f32; 2],
}

impl TrackGains {
    fn channel(&self, c: usize) -> f32 {
        self.pan.get(c).copied().unwrap_or(1.0)
    }
}

pub(crate) fn track_gains(session: &Session) -> impl Iterator<Item = TrackGains> + '_ {
    let stereo = session.channels >= 2;
    session.tracks.iter().enumerate().map(move |(i, t)| {
        let pan = t.pan.clamp(-1.0, 1.0);
        TrackGains {
            audible: session.audible(i),
            gain: t.gain,
            pan: if stereo { [(1.0 - pan).min(1.0), (1.0 + pan).min(1.0)] } else { [1.0, 1.0] },
        }
    })
}

pub(crate) fn layer(track: &Track, start: u64, out: &mut [f32], channels: usize, used: usize) {
    out.fill(0.0);
    let end = start + (out.len() / channels) as u64;
    // WARNING: assumes the track's clips are sorted by `at` and do not overlap; others are skipped silently.
    let first = track.clips.partition_point(|c| c.end() <= start);
    for clip in track.clips[first..].iter().take_while(|c| c.at < end) {
        let Some(source) = &clip.source else { continue };
        let from = clip.at.max(start);
        let to = clip.end().min(end);
        let data = source.data();
        let src_channels = data.channels.len();
        let faded = clip.is_faded();
        for t in from..to {
            let i = t - clip.at;
            let src = (clip.offset + i) as usize;
            let dst = (t - start) as usize * channels;
            let gain = if faded { clip.fade_gain(i) * clip.gain } else { clip.gain };
            for c in 0..used {
                out[dst + c] += data.channels[c % src_channels][src] * gain;
            }
        }
    }
}

pub(crate) fn add_layer(layer: &[f32], out: &mut [f32], channels: usize, used: usize, gains: TrackGains) {
    for (o, l) in out.chunks_exact_mut(channels).zip(layer.chunks_exact(channels)) {
        for c in 0..used {
            o[c] += l[c] * gains.gain * gains.channel(c);
        }
    }
}

pub(crate) fn apply_master(out: &mut [f32], channels: usize, used: usize, master: f32) {
    for frame in out.chunks_exact_mut(channels) {
        for v in &mut frame[..used] {
            *v *= master;
        }
    }
}

pub fn render(session: &Session, start: u64, out: &mut [f32], channels: usize) {
    mix(session, start, out, channels, channels.min(2));
}

pub fn render_all(session: &Session, start: u64, out: &mut [f32], channels: usize) {
    mix(session, start, out, channels, channels);
}

fn mix(session: &Session, start: u64, out: &mut [f32], channels: usize, used: usize) {
    out.fill(0.0);
    let mut buf = vec![0.0; out.len()];
    for (track, gains) in session.tracks.iter().zip(track_gains(session)).filter(|(_, g)| g.audible) {
        layer(track, start, &mut buf, channels, used);
        add_layer(&buf, out, channels, used, gains);
    }
    apply_master(out, channels, used, session.master);
}

#[cfg(test)]
#[path = "mix_tests.rs"]
mod tests;
