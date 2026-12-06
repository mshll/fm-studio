use crate::rack::{Fitted, Racks, plugin_width};
use crate::{
    Clip, EffectSettings, ExportError, Planar, Plugin, ProcessMode, RackEffect, Session, Slot, Track, max_envelope_gain,
};
use std::ops::Range;

const ENVELOPE_CHUNK: usize = 256;
const RENDER_BLOCK: usize = 8192;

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
    layer_panned(track, start, out, channels, used, used >= 2);
}

pub(crate) fn layer_panned(track: &Track, start: u64, out: &mut [f32], channels: usize, used: usize, stereo: bool) {
    out.fill(0.0);
    let end = start + (out.len() / channels) as u64;
    // WARNING: assumes the track's clips are sorted by `at` and do not overlap; others are skipped silently.
    let first = track.clips.partition_point(|c| c.end() <= start);
    for clip in track.clips[first..].iter().take_while(|c| c.at < end) {
        if clip.source.is_none() {
            continue;
        }
        let from = clip.at.max(start);
        let to = clip.end().min(end);
        if clip.volume.is_empty() && (clip.pan.is_empty() || !stereo) {
            add_clip(clip, start, from..to, out, channels, used, Envelopes::default());
            continue;
        }
        let mut volume = [1.0; ENVELOPE_CHUNK];
        let mut pan = [0.0; ENVELOPE_CHUNK];
        let panned = stereo && !clip.pan.is_empty();
        let mut t = from;
        while t < to {
            let n = (to - t).min(ENVELOPE_CHUNK as u64) as usize;
            let pos = clip.offset + t - clip.at;
            let volume = (!clip.volume.is_empty()).then(|| {
                clip.volume.fill(pos, &mut volume[..n], 1.0);
                &volume[..n]
            });
            let pan = panned.then(|| {
                clip.pan.fill(pos, &mut pan[..n], 0.0);
                &pan[..n]
            });
            add_clip(clip, start, t..t + n as u64, out, channels, used, Envelopes { volume, pan });
            t += n as u64;
        }
    }
}

#[derive(Default)]
struct Envelopes<'a> {
    volume: Option<&'a [f32]>,
    pan: Option<&'a [f32]>,
}

fn add_clip(
    clip: &Clip,
    start: u64,
    frames: Range<u64>,
    out: &mut [f32],
    channels: usize,
    used: usize,
    Envelopes { volume, pan }: Envelopes,
) {
    let Some(source) = &clip.source else { return };
    let data = source.data();
    let src_channels = data.channels.len();
    let faded = clip.is_faded();
    let max = max_envelope_gain();
    for (k, t) in frames.enumerate() {
        let i = t - clip.at;
        let src = (clip.offset + i) as usize;
        let dst = (t - start) as usize * channels;
        let mut gain = if faded { clip.fade_gain(i) * clip.gain } else { clip.gain };
        if let Some(volume) = volume {
            gain *= volume[k].clamp(0.0, max);
        }
        for c in 0..used {
            let balance = match (pan, c) {
                (Some(pan), 0) => (1.0 - pan[k].clamp(-1.0, 1.0)).min(1.0),
                (Some(pan), 1) => (1.0 + pan[k].clamp(-1.0, 1.0)).min(1.0),
                _ => 1.0,
            };
            out[dst + c] += data.channels[c % src_channels][src] * gain * balance;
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
    let stereo = session.channels >= 2;
    for (track, gains) in session.tracks.iter().zip(track_gains(session)).filter(|(_, g)| g.audible) {
        layer_panned(track, start, &mut buf, channels, used, stereo);
        add_layer(&buf, out, channels, used, gains);
    }
    apply_master(out, channels, used, session.master);
}

pub(crate) struct Mixer {
    pub(crate) racks: Racks,
    layer: Vec<f32>,
    sum: Vec<f32>,
    channels: usize,
    used: usize,
}

impl Mixer {
    pub(crate) fn new(racks: Racks, channels: usize, used: usize, max_block: usize) -> Mixer {
        let samples = max_block * channels;
        Mixer { racks, layer: vec![0.0; samples], sum: vec![0.0; samples], channels, used }
    }

    pub(crate) fn warm_up(
        &mut self,
        tracks: usize,
        pull: &mut impl FnMut(usize, &mut [f32]) -> bool,
        gains: &[TrackGains],
    ) {
        self.racks.reset();
        let block = self.layer.len();
        for (i, rack) in self.racks.tracks.iter_mut().enumerate().take(tracks) {
            let mut owed = rack.latency() as usize * self.channels;
            while owed > 0 {
                let layer = &mut self.layer[..owed.min(block)];
                pull(i, layer);
                rack.process(layer, self.channels);
                owed -= layer.len();
            }
        }
        let mut sum = std::mem::take(&mut self.sum);
        let mut owed = self.racks.master.latency() as usize * self.channels;
        while owed > 0 {
            let n = owed.min(block);
            self.sum_tracks(tracks, pull, gains, &mut sum[..n]);
            self.racks.master.process(&mut sum[..n], self.channels);
            owed -= n;
        }
        self.sum = sum;
    }

    pub(crate) fn render(
        &mut self,
        tracks: usize,
        pull: &mut impl FnMut(usize, &mut [f32]) -> bool,
        gains: &[TrackGains],
        master: f32,
        out: &mut [f32],
    ) -> bool {
        let full = self.sum_tracks(tracks, pull, gains, out);
        self.racks.master.process(out, self.channels);
        apply_master(out, self.channels, self.used, master);
        full
    }

    fn sum_tracks(
        &mut self,
        tracks: usize,
        pull: &mut impl FnMut(usize, &mut [f32]) -> bool,
        gains: &[TrackGains],
        out: &mut [f32],
    ) -> bool {
        out.fill(0.0);
        let layer = &mut self.layer[..out.len()];
        let mut full = true;
        for i in 0..tracks {
            full &= pull(i, layer);
            if let Some(rack) = self.racks.tracks.get_mut(i) {
                rack.process(layer, self.channels);
            }
            if let Some(gains) = gains.get(i).filter(|g| g.audible) {
                add_layer(layer, out, self.channels, self.used, *gains);
            }
        }
        full
    }
}

pub struct Renderer {
    session: Session,
    gains: Vec<TrackGains>,
    positions: Vec<u64>,
    mixer: Mixer,
    channels: usize,
}

impl Renderer {
    pub fn new(session: &Session, start: u64, channels: usize) -> Result<Renderer, ExportError> {
        let channels = channels.max(1);
        let racks = offline_racks(session, channels)?;
        let mut renderer = Renderer {
            session: session.clone(),
            gains: track_gains(session).collect(),
            positions: vec![start; session.tracks.len()],
            mixer: Mixer::new(racks, channels, channels, RENDER_BLOCK),
            channels,
        };
        let Renderer { session, gains, positions, mixer, .. } = &mut renderer;
        mixer.warm_up(session.tracks.len(), &mut puller(session, positions, channels), gains);
        Ok(renderer)
    }

    pub fn render(&mut self, out: &mut [f32]) {
        let Renderer { session, gains, positions, mixer, channels } = self;
        let mut pull = puller(session, positions, *channels);
        for chunk in out.chunks_mut(RENDER_BLOCK * *channels) {
            mixer.render(session.tracks.len(), &mut pull, gains, session.master, chunk);
        }
    }
}

fn offline_racks(session: &Session, channels: usize) -> Result<Racks, ExportError> {
    let width = plugin_width(session, channels);
    let mut failed = None;
    let racks = Racks::new(session, channels, RENDER_BLOCK, &mut |slot| {
        if failed.is_some() {
            return None;
        }
        let effect = offline_plugin(slot, session.rate, width);
        effect.unwrap_or_else(|e| {
            failed = Some(e);
            None
        })
    });
    failed.map_or(Ok(racks), Err)
}

struct Unloaded(u64);

impl RackEffect for Unloaded {
    fn prepare(&mut self, _rate: u32, _channels: usize, _max_block: usize) {}

    fn latency(&self) -> u64 {
        self.0
    }

    fn set(&mut self, _settings: &EffectSettings) {}

    fn reset(&mut self) {}

    fn process(&mut self, _block: &mut Planar) {}
}

fn offline_plugin(slot: &Slot, rate: u32, width: usize) -> Result<Option<Box<dyn RackEffect>>, ExportError> {
    let Some(plugin) = slot.plugin.as_ref() else { return Ok(None) };
    if slot.bypass {
        return Ok(Some(Box::new(Unloaded(plugin.latency))));
    }
    let info = &plugin.info;
    let loaded = Plugin::load(&info.path, &info.class_id, ProcessMode::Offline, rate, width, RENDER_BLOCK)
        .and_then(|mut p| p.set_state(&plugin.state).map(|()| p));
    let (processor, mut control) = loaded.map_err(|error| ExportError::Plugin { name: info.name.clone(), error })?.split();
    control.set_bypass(false);
    Ok(Some(Box::new(Fitted::new(processor, width, RENDER_BLOCK))))
}

fn puller<'a>(
    session: &'a Session,
    positions: &'a mut [u64],
    channels: usize,
) -> impl FnMut(usize, &mut [f32]) -> bool + 'a {
    let stereo = session.channels >= 2;
    move |t, out| {
        layer_panned(&session.tracks[t], positions[t], out, channels, channels, stereo);
        positions[t] += (out.len() / channels) as u64;
        true
    }
}

#[cfg(test)]
#[path = "mix_tests.rs"]
mod tests;
