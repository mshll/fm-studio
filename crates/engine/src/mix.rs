use crate::rack::{Fitted, Racks, plugin_width};
use crate::{
    BusSend, Clip, EffectSettings, ExportError, PanLaw, Planar, Plugin, ProcessMode, RackEffect, Route, Session, Slot, Track,
    max_envelope_gain,
};
use std::f32::consts::SQRT_2;
use std::ops::Range;

const ENVELOPE_CHUNK: usize = 256;
const RENDER_BLOCK: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TrackGains {
    pub audible: bool,
    pub gain: f32,
    pub pan: [f32; 2],
    pub bus: Option<usize>,
}

impl TrackGains {
    fn channel(&self, c: usize) -> f32 {
        self.pan.get(c).copied().unwrap_or(1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SendGains {
    pub track: usize,
    pub bus: usize,
    pub gains: TrackGains,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Routing {
    pub tracks: Vec<TrackGains>,
    pub sends: Vec<SendGains>,
    pub buses: Vec<TrackGains>,
}

fn balance(pan: f32, stereo: bool) -> [f32; 2] {
    let pan = pan.clamp(-1.0, 1.0);
    if stereo { [(1.0 - pan).min(1.0), (1.0 + pan).min(1.0)] } else { [1.0, 1.0] }
}

impl PanLaw {
    fn track(self, pan: f32, stereo: bool) -> [f32; 2] {
        let [left, right] = balance(pan, stereo);
        match self {
            PanLaw::ConstantPower if stereo => {
                let power = left.hypot(right);
                [left / power, right / power]
            }
            _ => [left, right],
        }
    }

    fn bus(self, pan: f32, stereo: bool) -> [f32; 2] {
        let gains = self.track(pan, stereo);
        match self {
            PanLaw::ConstantPower if stereo => gains.map(|g| g * SQRT_2),
            _ => gains,
        }
    }

    fn send(self, send: &BusSend, track: &Track, audible: bool, stereo: bool) -> TrackGains {
        match self {
            PanLaw::Balance => {
                let (fader, pan) = if send.pre_fader { (1.0, [1.0; 2]) } else { (track.gain, balance(track.pan, stereo)) };
                let own = balance(send.pan, stereo);
                TrackGains { audible, gain: send.level * fader, pan: [own[0] * pan[0], own[1] * pan[1]], bus: None }
            }
            PanLaw::ConstantPower => {
                let fader = match (send.pre_fader, stereo) {
                    (true, true) => 2.0,
                    (true, false) => 1.0,
                    (false, _) => track.gain,
                };
                let audible = send.pre_fader || audible;
                TrackGains { audible, gain: send.level * fader, pan: self.track(send.pan, stereo), bus: None }
            }
        }
    }
}

pub(crate) fn routing(session: &Session) -> Routing {
    let stereo = session.channels >= 2;
    let law = session.pan_law;
    let count = session.buses.len();
    let tracks = session.tracks.iter().enumerate().map(|(i, t)| TrackGains {
        audible: session.audible(i),
        gain: t.gain,
        pan: law.track(t.pan, stereo),
        bus: match t.output {
            Route::Bus(b) if b < count => Some(b),
            _ => None,
        },
    });
    let sends = session.tracks.iter().enumerate().flat_map(|(i, t)| {
        t.sends
            .iter()
            .filter(|s| s.bus < count)
            .map(move |s| SendGains { track: i, bus: s.bus, gains: law.send(s, t, session.audible(i), stereo) })
    });
    let buses = session.buses.iter().map(|b| TrackGains { audible: !b.mute, gain: b.gain, pan: law.bus(b.pan, stereo), bus: None });
    Routing { tracks: tracks.collect(), sends: sends.collect(), buses: buses.collect() }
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
    for (track, gains) in session.tracks.iter().zip(routing(session).tracks).filter(|(_, g)| g.audible) {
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
        routing: &Routing,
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
        let mut owed = (self.racks.bus_latency + self.racks.master.latency()) as usize * self.channels;
        while owed > 0 {
            let n = owed.min(block);
            self.sum_tracks(tracks, pull, routing, &mut sum[..n]);
            self.racks.master.process(&mut sum[..n], self.channels);
            owed -= n;
        }
        self.sum = sum;
    }

    pub(crate) fn render(
        &mut self,
        tracks: usize,
        pull: &mut impl FnMut(usize, &mut [f32]) -> bool,
        routing: &Routing,
        master: f32,
        out: &mut [f32],
    ) -> bool {
        let full = self.sum_tracks(tracks, pull, routing, out);
        self.racks.master.process(out, self.channels);
        apply_master(out, self.channels, self.used, master);
        full
    }

    fn sum_tracks(
        &mut self,
        tracks: usize,
        pull: &mut impl FnMut(usize, &mut [f32]) -> bool,
        routing: &Routing,
        out: &mut [f32],
    ) -> bool {
        out.fill(0.0);
        let n = out.len();
        let (channels, used) = (self.channels, self.used);
        for bus in &mut self.racks.buses {
            bus.sum[..n].fill(0.0);
        }
        let layer = &mut self.layer[..n];
        let mut full = true;
        for i in 0..tracks {
            full &= pull(i, layer);
            if let Some(rack) = self.racks.tracks.get_mut(i) {
                rack.process(layer, channels);
            }
            for send in routing.sends.iter().filter(|s| s.track == i && s.gains.audible) {
                if let Some(bus) = self.racks.buses.get_mut(send.bus) {
                    add_layer(layer, &mut bus.sum[..n], channels, used, send.gains);
                }
            }
            let Some(gains) = routing.tracks.get(i).filter(|g| g.audible) else { continue };
            match gains.bus.and_then(|b| self.racks.buses.get_mut(b)) {
                Some(bus) => add_layer(layer, &mut bus.sum[..n], channels, used, *gains),
                None => add_layer(layer, out, channels, used, *gains),
            }
        }
        self.racks.direct.run(out);
        for (bus, gains) in self.racks.buses.iter_mut().zip(&routing.buses) {
            let sum = &mut bus.sum[..n];
            bus.rack.process(sum, channels);
            bus.lag.run(sum);
            if gains.audible {
                add_layer(sum, out, channels, used, *gains);
            }
        }
        full
    }
}

pub struct Renderer {
    session: Session,
    routing: Routing,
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
            routing: routing(session),
            positions: vec![start; session.tracks.len()],
            mixer: Mixer::new(racks, channels, channels, RENDER_BLOCK),
            channels,
        };
        let Renderer { session, routing, positions, mixer, .. } = &mut renderer;
        mixer.warm_up(session.tracks.len(), &mut puller(session, positions, channels), routing);
        Ok(renderer)
    }

    pub fn render(&mut self, out: &mut [f32]) {
        let Renderer { session, routing, positions, mixer, channels } = self;
        let mut pull = puller(session, positions, *channels);
        for chunk in out.chunks_mut(RENDER_BLOCK * *channels) {
            mixer.render(session.tracks.len(), &mut pull, routing, session.master, chunk);
        }
    }
}

fn offline_racks(session: &Session, channels: usize) -> Result<Racks, ExportError> {
    let width = plugin_width(session, channels);
    let mut failed = None;
    let racks = Racks::new(session, channels, channels, RENDER_BLOCK, &mut |slot| {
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
    let (processor, _control) = loaded.map_err(|error| ExportError::Plugin { name: info.name.clone(), error })?.split();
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
