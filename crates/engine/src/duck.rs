use crate::{Clip, Envelope, Point, Session, Span, db_to_gain, max_envelope_gain};

const WINDOW_MS: f32 = 10.0;
const BLOCK: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Duck {
    pub threshold_db: f32,
    pub amount_db: f32,
    pub fade_down_ms: f32,
    pub fade_up_ms: f32,
    pub hold_ms: f32,
}

impl Default for Duck {
    fn default() -> Duck {
        Duck { threshold_db: -30.0, amount_db: -12.0, fade_down_ms: 500.0, fade_up_ms: 500.0, hold_ms: 1000.0 }
    }
}

fn frames(rate: u32, ms: f32) -> u64 {
    (f64::from(ms.max(0.0)) * f64::from(rate) / 1000.0).round() as u64
}

pub fn duck_regions(session: &Session, voice: usize, duck: &Duck) -> Vec<Span> {
    let Some(track) = session.tracks.get(voice) else { return Vec::new() };
    let window = frames(session.rate, WINDOW_MS).max(1);
    let end = track.clips.iter().map(Clip::end).max().unwrap_or(0);
    let channels = session.channels.max(1);
    let mut energy = vec![0.0f64; end.div_ceil(window) as usize];
    for clip in &track.clips {
        add_energy(clip, channels, window, &mut energy);
    }
    let limit = f64::from(db_to_gain(duck.threshold_db)).powi(2);
    let hold = frames(session.rate, duck.hold_ms).max(1);
    let mut regions: Vec<Span> = Vec::new();
    for (k, sum) in energy.iter().enumerate() {
        let start = k as u64 * window;
        let stop = (start + window).min(end);
        if sum / ((stop - start) as f64 * channels as f64) <= limit {
            continue;
        }
        match regions.last_mut() {
            Some(last) if start - last.end < hold => last.end = stop,
            _ => regions.push(Span { start, end: stop }),
        }
    }
    regions
}

fn add_energy(clip: &Clip, channels: usize, window: u64, energy: &mut [f64]) {
    let Some(source) = &clip.source else { return };
    let data = source.data();
    let src_channels = data.channels.len();
    let stereo = channels >= 2;
    let faded = clip.is_faded();
    let max = max_envelope_gain();
    let mut volume = [0.0; BLOCK];
    let mut pan = [0.0; BLOCK];
    let mut i = 0;
    while i < clip.len {
        let n = (clip.len - i).min(BLOCK as u64) as usize;
        clip.volume.fill(clip.offset + i, &mut volume[..n], 1.0);
        clip.pan.fill(clip.offset + i, &mut pan[..n], 0.0);
        for k in 0..n {
            let j = i + k as u64;
            let src = (clip.offset + j) as usize;
            let fade = if faded { clip.fade_gain(j) } else { 1.0 };
            let gain = clip.gain * fade * volume[k].clamp(0.0, max);
            let p = pan[k].clamp(-1.0, 1.0);
            let mut sum = 0.0;
            for c in 0..channels {
                let balance = match c {
                    0 if stereo => (1.0 - p).min(1.0),
                    1 if stereo => (1.0 + p).min(1.0),
                    _ => 1.0,
                };
                let v = data.channels[c % src_channels][src] * gain * balance;
                sum += v * v;
            }
            energy[((clip.at + j) / window) as usize] += f64::from(sum);
        }
        i += n as u64;
    }
}

pub fn auto_duck(session: &Session, music: usize, voice: usize, duck: &Duck) -> Session {
    let mut out = session.clone();
    if music == voice || voice >= session.tracks.len() {
        return out;
    }
    let curve = curve(&duck_regions(session, voice, duck), session.rate, duck);
    if let Some(track) = out.tracks.get_mut(music) {
        for clip in &mut track.clips {
            clip.volume = clip_envelope(&curve, clip);
        }
    }
    out
}

fn curve(regions: &[Span], rate: u32, duck: &Duck) -> Vec<(i64, f32)> {
    let low = db_to_gain(duck.amount_db).min(max_envelope_gain());
    let down = frames(rate, duck.fade_down_ms).max(1) as i64;
    let up = frames(rate, duck.fade_up_ms).max(1) as i64;
    let ramp = |frames: i64, len: i64| low + (1.0 - low) * (frames as f32 / len as f32).min(1.0);
    let mut points = Vec::with_capacity(regions.len() * 4);
    let mut prev: Option<i64> = None;
    for region in regions {
        let (start, end) = (region.start as i64, region.end as i64);
        match prev {
            Some(last) if start - down <= last + up => {
                if start - last >= 2 {
                    let meet = ((last * down + start * up) as f64 / (up + down) as f64).round() as i64;
                    let meet = meet.clamp(last + 1, start - 1);
                    points.push((meet, ramp(meet - last, up).min(ramp(start - meet, down))));
                }
            }
            _ => {
                if let Some(last) = prev {
                    points.push((last + up, 1.0));
                }
                points.push((start - down, 1.0));
            }
        }
        points.push((start, low));
        points.push((end, low));
        prev = Some(end);
    }
    if let Some(last) = prev {
        points.push((last + up, 1.0));
    }
    points
}

fn value(curve: &[(i64, f32)], t: i64) -> f32 {
    let i = curve.partition_point(|p| p.0 <= t);
    match (i.checked_sub(1).map(|j| curve[j]), curve.get(i)) {
        (None, None) => 1.0,
        (None, Some(b)) => b.1,
        (Some(a), None) => a.1,
        (Some(a), Some(b)) => {
            let x = (t - a.0) as f64 / (b.0 - a.0) as f64;
            (f64::from(a.1) + (f64::from(b.1) - f64::from(a.1)) * x) as f32
        }
    }
}

fn clip_envelope(curve: &[(i64, f32)], clip: &Clip) -> Envelope {
    let (first, last) = (clip.at as i64, clip.end() as i64 - 1);
    let mut points = vec![(first, value(curve, first))];
    points.extend(curve.iter().filter(|p| first < p.0 && p.0 < last));
    if last > first {
        points.push((last, value(curve, last)));
    }
    if points.iter().all(|p| p.1 == 1.0) {
        return Envelope::default();
    }
    let n = points.len();
    if n > 1 && points[n - 1].1 == points[n - 2].1 {
        points.pop();
    }
    if points.len() > 1 && points[0].1 == points[1].1 {
        points.remove(0);
    }
    let pos = |t: i64| clip.offset + (t - first) as u64;
    Envelope { points: points.into_iter().map(|(t, value)| Point { pos: pos(t), value }).collect() }
}

#[cfg(test)]
#[path = "duck_tests.rs"]
mod tests;
