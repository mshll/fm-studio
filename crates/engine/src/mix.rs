use crate::overlap::{Heard, Layout};
use crate::rack::{BusLane, Fitted, Lag, LiveRack, Racks, plugin_width};
use crate::session::fade_gain;
use crate::{
    BusSend, Clip, EffectSettings, ExportError, Fade, PanLaw, Planar, Plugin, ProcessMode, RackEffect, Route, Session, Slot, Track,
    max_envelope_gain,
};
use std::f32::consts::SQRT_2;
use std::ops::Range;
use std::sync::mpsc::{self, Receiver, SyncSender};

const ENVELOPE_CHUNK: usize = 256;
const RENDER_BLOCK: usize = 8192;
const WARM_BLOCKS: usize = 4;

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
}

fn send_gains(send: &BusSend, track: &Track, audible: bool, stereo: bool) -> TrackGains {
    let fader = match (send.pre_fader, stereo) {
        (true, true) => 2.0,
        (true, false) => 1.0,
        (false, _) => track.gain,
    };
    let audible = send.pre_fader || audible;
    TrackGains { audible, gain: send.level * fader, pan: PanLaw::ConstantPower.track(send.pan, stereo), bus: None }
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
        t.sends.iter().filter(|s| s.bus < count).map(move |s| SendGains {
            track: i,
            bus: s.bus,
            gains: send_gains(s, t, session.audible(i), stereo),
        })
    });
    let buses = session.buses.iter().map(|b| TrackGains { audible: !b.mute, gain: b.gain, pan: law.bus(b.pan, stereo), bus: None });
    Routing { tracks: tracks.collect(), sends: sends.collect(), buses: buses.collect() }
}

pub(crate) fn layer(track: &Track, layout: &Layout, start: u64, out: &mut [f32], channels: usize, used: usize) {
    layer_panned(track, layout, start, out, channels, used, used >= 2);
}

pub(crate) fn layer_panned(track: &Track, layout: &Layout, start: u64, out: &mut [f32], channels: usize, used: usize, stereo: bool) {
    out.fill(0.0);
    let end = start + (out.len() / channels) as u64;
    for heard in layout.heard(&track.clips, start, end) {
        let clip = &track.clips[heard.clip];
        if clip.source.is_some() {
            layer_clip(clip, &heard, start, out, (channels, used), stereo);
        }
    }
}

fn layer_clip(clip: &Clip, heard: &Heard, start: u64, out: &mut [f32], (channels, used): (usize, usize), stereo: bool) {
    let fades = (heard.fade_in, heard.fade_out);
    let (from, to) = (heard.from, heard.to);
    if clip.volume.is_empty() && (clip.pan.is_empty() || !stereo) {
        add_clip(clip, fades, start, from..to, out, (channels, used), Envelopes { weight: &heard.weight, ..Envelopes::default() });
        return;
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
        let weight = heard.weight.get((t - from) as usize..).unwrap_or_default();
        add_clip(clip, fades, start, t..t + n as u64, out, (channels, used), Envelopes { volume, pan, weight });
        t += n as u64;
    }
}

#[derive(Default)]
struct Envelopes<'a> {
    volume: Option<&'a [f32]>,
    pan: Option<&'a [f32]>,
    weight: &'a [f32],
}

fn add_clip(
    clip: &Clip,
    (fade_in, fade_out): (Fade, Fade),
    start: u64,
    frames: Range<u64>,
    out: &mut [f32],
    (channels, used): (usize, usize),
    Envelopes { volume, pan, weight }: Envelopes,
) {
    let Some(source) = &clip.source else { return };
    let data = source.data();
    let src_channels = data.channels.len();
    let faded = fade_in.len > 0 || fade_out.len > 0;
    let max = max_envelope_gain();
    for (k, t) in frames.enumerate() {
        let i = t - clip.at;
        let src = (clip.offset + i) as usize;
        let dst = (t - start) as usize * channels;
        let mut gain = if faded { fade_gain(fade_in, fade_out, clip.len, i) * clip.gain } else { clip.gain };
        if let Some(w) = weight.get(k) {
            gain *= w;
        }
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
    Mixdown::new(session).render(start, out, channels);
}

pub fn render_all(session: &Session, start: u64, out: &mut [f32], channels: usize) {
    Mixdown::new(session).render_all(start, out, channels);
}

pub(crate) fn layouts(session: &Session) -> Vec<Layout> {
    session.tracks.iter().map(|t| Layout::of(&t.clips)).collect()
}

pub struct Mixdown<'a> {
    session: &'a Session,
    layouts: Vec<Layout>,
}

impl<'a> Mixdown<'a> {
    pub fn new(session: &'a Session) -> Mixdown<'a> {
        Mixdown { session, layouts: layouts(session) }
    }

    pub(crate) fn channels(&self) -> usize {
        self.session.channels
    }

    pub fn render(&self, start: u64, out: &mut [f32], channels: usize) {
        self.mix(start, out, channels, channels.min(2));
    }

    pub fn render_all(&self, start: u64, out: &mut [f32], channels: usize) {
        self.mix(start, out, channels, channels);
    }

    fn mix(&self, start: u64, out: &mut [f32], channels: usize, used: usize) {
        let session = self.session;
        out.fill(0.0);
        let mut buf = vec![0.0; out.len()];
        let stereo = session.channels >= 2;
        for ((track, layout), gains) in session.tracks.iter().zip(&self.layouts).zip(routing(session).tracks).filter(|(_, g)| g.audible) {
            layer_panned(track, layout, start, &mut buf, channels, used, stereo);
            add_layer(&buf, out, channels, used, gains);
        }
        apply_master(out, channels, used, session.master);
    }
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

    pub(crate) fn warm_up<P: FnMut(&mut [f32]) -> bool + Send>(&mut self, pulls: &mut [P], routing: &Routing, preroll: usize) {
        self.racks.reset();
        let mut owed = (preroll + (self.racks.bus_latency + self.racks.master.latency()) as usize) * self.channels;
        if preroll > 0 && self.racks.active() > 1 {
            self.warm_up_parallel(pulls, routing, owed);
            return;
        }
        let block = self.layer.len();
        for (rack, pull) in self.racks.tracks.iter_mut().zip(pulls.iter_mut()) {
            let mut owed = rack.latency() as usize * self.channels;
            while owed > 0 {
                let layer = &mut self.layer[..owed.min(block)];
                pull(layer);
                rack.process(layer, self.channels);
                owed -= layer.len();
            }
        }
        let mut sum = std::mem::take(&mut self.sum);
        while owed > 0 {
            let n = owed.min(block);
            self.sum_tracks(pulls.len(), &mut |i, layer| pulls[i](layer), routing, &mut sum[..n]);
            self.racks.master.process(&mut sum[..n], self.channels);
            owed -= n;
        }
        self.sum = sum;
    }

    fn warm_up_parallel<P: FnMut(&mut [f32]) -> bool + Send>(&mut self, pulls: &mut [P], routing: &Routing, mut owed: usize) {
        let Mixer { racks, layer, sum, channels, used } = self;
        let (block, channels, used) = (layer.len(), *channels, *used);
        let Racks { tracks, buses, direct, master, .. } = racks;
        std::thread::scope(|scope| {
            let mut lanes: Vec<_> = tracks
                .iter_mut()
                .zip(pulls.iter_mut())
                .map(|(rack, pull)| {
                    if rack.is_empty() {
                        return Lane::Inline(pull);
                    }
                    let (full, filled) = mpsc::sync_channel::<Vec<f32>>(WARM_BLOCKS);
                    scope.spawn(move || warm_track(rack, pull, &full, (block, channels), owed));
                    Lane::Worker(filled)
                })
                .collect();
            while owed > 0 {
                let out = &mut sum[..owed.min(block)];
                clear_sums(buses, out);
                for (i, lane) in lanes.iter_mut().enumerate() {
                    match lane {
                        Lane::Worker(filled) => {
                            let Ok(layer) = filled.recv() else { return };
                            route_track(buses, routing, i, &layer, out, (channels, used));
                        }
                        Lane::Inline(pull) => {
                            let layer = &mut layer[..out.len()];
                            pull(layer);
                            route_track(buses, routing, i, layer, out, (channels, used));
                        }
                    }
                }
                mix_buses(buses, direct, routing, out, (channels, used));
                master.process(out, channels);
                owed -= out.len();
            }
        });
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

    fn sum_tracks(&mut self, tracks: usize, pull: &mut impl FnMut(usize, &mut [f32]) -> bool, routing: &Routing, out: &mut [f32]) -> bool {
        let (channels, used) = (self.channels, self.used);
        let Racks { tracks: racks, buses, direct, .. } = &mut self.racks;
        clear_sums(buses, out);
        let layer = &mut self.layer[..out.len()];
        let mut full = true;
        for i in 0..tracks {
            full &= pull(i, layer);
            if let Some(rack) = racks.get_mut(i) {
                rack.process(layer, channels);
            }
            route_track(buses, routing, i, layer, out, (channels, used));
        }
        mix_buses(buses, direct, routing, out, (channels, used));
        full
    }
}

enum Lane<'a, P> {
    Worker(Receiver<Vec<f32>>),
    Inline(&'a mut P),
}

fn warm_track(
    rack: &mut LiveRack,
    pull: &mut impl FnMut(&mut [f32]) -> bool,
    full: &SyncSender<Vec<f32>>,
    (block, channels): (usize, usize),
    mut owed: usize,
) {
    let mut flush = vec![0.0; block];
    let mut latency = rack.latency() as usize * channels;
    while latency > 0 {
        let flushed = &mut flush[..latency.min(block)];
        pull(flushed);
        rack.process(flushed, channels);
        latency -= flushed.len();
    }
    while owed > 0 {
        let mut layer = vec![0.0; owed.min(block)];
        pull(&mut layer);
        rack.process(&mut layer, channels);
        owed -= layer.len();
        if full.send(layer).is_err() {
            return;
        }
    }
}

fn clear_sums(buses: &mut [BusLane], out: &mut [f32]) {
    out.fill(0.0);
    for bus in buses {
        bus.sum[..out.len()].fill(0.0);
    }
}

fn route_track(buses: &mut [BusLane], routing: &Routing, track: usize, layer: &[f32], out: &mut [f32], (channels, used): (usize, usize)) {
    let n = out.len();
    for send in routing.sends.iter().filter(|s| s.track == track && s.gains.audible) {
        if let Some(bus) = buses.get_mut(send.bus) {
            add_layer(layer, &mut bus.sum[..n], channels, used, send.gains);
        }
    }
    let Some(gains) = routing.tracks.get(track).filter(|g| g.audible) else { return };
    match gains.bus.and_then(|b| buses.get_mut(b)) {
        Some(bus) => add_layer(layer, &mut bus.sum[..n], channels, used, *gains),
        None => add_layer(layer, out, channels, used, *gains),
    }
}

fn mix_buses(buses: &mut [BusLane], direct: &mut Lag, routing: &Routing, out: &mut [f32], (channels, used): (usize, usize)) {
    direct.run(out);
    for (bus, gains) in buses.iter_mut().zip(&routing.buses) {
        let sum = &mut bus.sum[..out.len()];
        bus.rack.process(sum, channels);
        bus.lag.run(sum);
        if gains.audible {
            add_layer(sum, out, channels, used, *gains);
        }
    }
}

pub struct Renderer {
    session: Session,
    layouts: Vec<Layout>,
    routing: Routing,
    positions: Vec<u64>,
    mixer: Mixer,
    channels: usize,
}

impl Renderer {
    pub fn new(session: &Session, start: u64, channels: usize) -> Result<Renderer, ExportError> {
        let channels = channels.max(1);
        let racks = offline_racks(session, channels)?;
        let preroll = session.preroll_frames().min(start);
        let mut renderer = Renderer {
            session: session.clone(),
            layouts: layouts(session),
            routing: routing(session),
            positions: vec![start - preroll; session.tracks.len()],
            mixer: Mixer::new(racks, channels, channels, RENDER_BLOCK),
            channels,
        };
        let Renderer { session, layouts, routing, positions, mixer, .. } = &mut renderer;
        let stereo = session.channels >= 2;
        let mut pulls: Vec<_> = session
            .tracks
            .iter()
            .zip(layouts.iter())
            .zip(positions.iter_mut())
            .map(|((track, layout), position)| move |out: &mut [f32]| pull(track, layout, position, out, channels, stereo))
            .collect();
        mixer.warm_up(&mut pulls, routing, usize::try_from(preroll).unwrap_or(usize::MAX));
        Ok(renderer)
    }

    pub fn render(&mut self, out: &mut [f32]) {
        let Renderer { session, layouts, routing, positions, mixer, channels } = self;
        let mut pull = puller(session, layouts, positions, *channels);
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
    layouts: &'a [Layout],
    positions: &'a mut [u64],
    channels: usize,
) -> impl FnMut(usize, &mut [f32]) -> bool + 'a {
    let stereo = session.channels >= 2;
    move |t, out| pull(&session.tracks[t], &layouts[t], &mut positions[t], out, channels, stereo)
}

fn pull(track: &Track, layout: &Layout, position: &mut u64, out: &mut [f32], channels: usize, stereo: bool) -> bool {
    layer_panned(track, layout, *position, out, channels, channels, stereo);
    *position += (out.len() / channels) as u64;
    true
}

#[cfg(test)]
#[path = "mix_tests.rs"]
mod tests;
