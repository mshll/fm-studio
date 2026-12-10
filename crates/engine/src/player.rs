use crate::mix::{self, Mixer, Routing};
use crate::rack::{self, Fitted, Racks, SharedPlugin, SlotState};
use crate::record::Latency;
use crate::{
    AudioHost, Clip, EffectKind, Plugin, PluginControl, PluginError, PluginInfo, PluginSlot, ProcessMode, RackEffect, Session, Slot, Span,
    Track,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const MAX_BLOCK: usize = 8192;
const BLOCK: usize = 1024;
const RING_BLOCKS: usize = 16;
const PRIME_FRAMES: usize = 8192;
const RING_SLOTS: usize = 256;
const IDLE: Duration = Duration::from_millis(5);
const NULL_CHANNELS: usize = 2;
const BLOCKED: &str = "it closed FM Studio the last time it loaded";

pub enum Output {
    Device(AudioHost),
    Null,
}

#[derive(Debug)]
pub enum PlayerError {
    NoDevice,
    NoConfig(u32),
    Device(cpal::Error),
}

impl fmt::Display for PlayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlayerError::NoDevice => write!(f, "no audio output device"),
            PlayerError::NoConfig(rate) => write!(f, "the output device cannot play at {rate} Hz"),
            PlayerError::Device(e) => write!(f, "audio device error: {e}"),
        }
    }
}

impl std::error::Error for PlayerError {}

impl From<cpal::Error> for PlayerError {
    fn from(e: cpal::Error) -> Self {
        PlayerError::Device(e)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginEvent {
    Loaded { slot: u64, latency: u64 },
    Failed { slot: u64, name: String, error: PluginError },
}

struct LivePlugin {
    slot: u64,
    info: PluginInfo,
    rate: u32,
    width: usize,
    control: PluginControl,
    shared: Arc<SharedPlugin>,
    bypass: bool,
}

impl LivePlugin {
    fn serves(&self, slot: &Slot, plugin: &PluginSlot, rate: u32, width: usize) -> bool {
        let last = self.control.last_state();
        let emptied = |want: &[u8], had: Option<&[u8]>| want.is_empty() && had.is_some_and(|h| !h.is_empty());
        self.slot == slot.id
            && self.info == plugin.info
            && self.rate == rate
            && self.width == width
            && !emptied(&plugin.state.component, last.map(|l| l.component.as_slice()))
            && !emptied(&plugin.state.controller, last.map(|l| l.controller.as_slice()))
    }
}

fn marked<T>(marker: Option<&Path>, bundle: &Path, load: impl FnOnce() -> T) -> T {
    let written = marker.filter(|m| match fs::write(m, format!("{}\n", bundle.to_string_lossy())) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("could not write the plugin load marker {}: {e}", m.display());
            false
        }
    });
    let loaded = load();
    if let Some(m) = written
        && let Err(e) = fs::remove_file(m)
    {
        log::warn!("could not remove the plugin load marker {}: {e}", m.display());
    }
    loaded
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CallbackStats {
    pub callbacks: u64,
    pub mean: Duration,
    pub max: Duration,
    pub over_budget: u64,
}

struct Params {
    generation: u64,
    routing: Routing,
    master: f32,
    frames: u64,
    slots: Vec<SlotState>,
    outputs: Vec<f32>,
    racks: Option<Racks>,
}

impl Params {
    fn of(session: &Session, generation: u64) -> Params {
        Params {
            generation,
            routing: mix::routing(session),
            master: session.master,
            frames: session.frames(),
            slots: Vec::new(),
            outputs: session.rack_outputs(),
            racks: None,
        }
    }
}

#[derive(Clone, Copy)]
struct Bounds {
    span: Span,
    looping: bool,
    past_end: bool,
}

impl Bounds {
    const WHOLE: Bounds = Bounds { span: Span { start: 0, end: u64::MAX }, looping: false, past_end: false };

    fn of(span: Span, looping: bool, past_end: bool) -> Bounds {
        Bounds { span, looping: looping && span.start < span.end, past_end }
    }

    fn within(self, frames: u64) -> Bounds {
        if self.past_end {
            return self;
        }
        Bounds::of(Span { start: self.span.start, end: self.span.end.min(frames) }, self.looping, false)
    }

    fn goes_on(self, position: u64, frames: u64) -> bool {
        position < self.span.end && (self.past_end || position < frames)
    }

    fn run(self, at: u64, frames: usize) -> usize {
        usize::try_from(self.span.end.saturating_sub(at)).map_or(frames, |left| left.min(frames))
    }

    fn after(self, at: u64, frames: u64) -> u64 {
        let end = at.saturating_add(frames);
        if self.looping && end >= self.span.end {
            self.span.start + (end - self.span.end) % self.span.len()
        } else {
            end.min(self.span.end)
        }
    }
}

struct Feed {
    generation: u64,
    rings: Vec<rtrb::Consumer<f32>>,
    owed: Vec<usize>,
    bounds: Bounds,
    racks: Option<Racks>,
}

struct Job {
    generation: u64,
    session: Arc<Session>,
    from: u64,
    bounds: Bounds,
    latency: u64,
    preroll: u64,
    plugins: Vec<(u64, Box<dyn RackEffect>)>,
    slots: Vec<SlotState>,
}

#[derive(Default)]
struct Shared {
    state: AtomicU64,
    rendering: AtomicBool,
    primed: AtomicU64,
    demand: AtomicU64,
    underruns: AtomicU64,
    stream_errors: AtomicU64,
    meter: [AtomicU32; 2],
    latency: Latency,
    timing: Timing,
}

#[derive(Default)]
struct Timing {
    callbacks: AtomicU64,
    total_ns: AtomicU64,
    max_ns: AtomicU64,
    over_budget: AtomicU64,
}

impl Timing {
    fn record(&self, elapsed: Duration, frames: usize, rate: u32) {
        let ns = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        let budget = frames as u64 * 1_000_000_000 / u64::from(rate.max(1));
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        self.total_ns.fetch_add(ns, Ordering::Relaxed);
        self.max_ns.fetch_max(ns, Ordering::Relaxed);
        if ns > budget {
            self.over_budget.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn read(&self, take: bool) -> CallbackStats {
        let get = |a: &AtomicU64| if take { a.swap(0, Ordering::Relaxed) } else { a.load(Ordering::Relaxed) };
        let callbacks = get(&self.callbacks);
        let total = get(&self.total_ns);
        CallbackStats {
            callbacks,
            mean: Duration::from_nanos(total.checked_div(callbacks).unwrap_or(0)),
            max: Duration::from_nanos(get(&self.max_ns)),
            over_budget: get(&self.over_budget),
        }
    }
}

const GENERATION_BITS: u32 = 20;
const GENERATION_MASK: u64 = (1 << GENERATION_BITS) - 1;
const POSITION_SHIFT: u32 = GENERATION_BITS + 1;

fn state(position: u64, generation: u64, playing: bool) -> u64 {
    position.min(u64::MAX >> POSITION_SHIFT) << POSITION_SHIFT | tag(generation) << 1 | u64::from(playing)
}

fn tag(generation: u64) -> u64 {
    generation & GENERATION_MASK
}

fn generation_of(state: u64) -> u64 {
    state >> 1 & GENERATION_MASK
}

fn position_of(state: u64) -> u64 {
    state >> POSITION_SHIFT
}

fn playing(state: u64) -> bool {
    state & 1 == 1
}

fn stream_failed(shared: &Shared) {
    shared.stream_errors.fetch_add(1, Ordering::Relaxed);
}

struct Callback {
    params_rx: rtrb::Consumer<Box<Params>>,
    feeds: rtrb::Consumer<Box<Feed>>,
    used_params: rtrb::Producer<Box<Params>>,
    used_feeds: rtrb::Producer<Box<Feed>>,
    params: Option<Box<Params>>,
    pending: Option<Box<Params>>,
    feed: Option<Box<Feed>>,
    shared: Arc<Shared>,
    mixer: Mixer,
    mix: Vec<f32>,
    channels: usize,
    rate: u32,
}

impl Callback {
    fn new(
        (rate, channels): (u32, usize),
        shared: Arc<Shared>,
        params_rx: rtrb::Consumer<Box<Params>>,
        feeds: rtrb::Consumer<Box<Feed>>,
        (used_params, used_feeds): (rtrb::Producer<Box<Params>>, rtrb::Producer<Box<Feed>>),
    ) -> Callback {
        Callback {
            params_rx,
            feeds,
            used_params,
            used_feeds,
            params: None,
            pending: None,
            feed: None,
            shared,
            mixer: Mixer::new(
                Racks::new(&Session::empty(rate, channels), channels.min(2), channels, 0, &mut |_| None),
                channels,
                channels.min(2),
                MAX_BLOCK,
            ),
            mix: vec![0.0; MAX_BLOCK * channels],
            channels,
            rate,
        }
    }

    fn adopt(&mut self, mut params: Box<Params>) {
        let current = self.feed.as_ref().map_or(0, |f| f.generation);
        if params.generation >= current
            && let Some(racks) = &mut params.racks
        {
            std::mem::swap(&mut self.mixer.racks, racks);
        }
        self.mixer.racks.update(&params.slots, &params.outputs);
        if let Some(mut old) = self.params.replace(params) {
            if let Some(new) = &mut self.params {
                std::mem::swap(&mut old.racks, &mut new.racks);
            }
            // WARNING: callers check for a free used slot first, so nothing is freed on the audio thread.
            let _ = self.used_params.push(old);
        }
    }

    fn defer(&mut self, params: Box<Params>) {
        if let Some(old) = self.pending.replace(params) {
            // WARNING: callers check for a free used slot first, so nothing is freed on the audio thread.
            let _ = self.used_params.push(old);
        }
    }

    fn drain(&mut self) {
        let mut swapped = false;
        while self.used_feeds.slots() > 0 {
            let Ok(mut feed) = self.feeds.pop() else { break };
            if let Some(racks) = &mut feed.racks {
                std::mem::swap(&mut self.mixer.racks, racks);
                swapped = true;
            }
            if let Some(old) = &mut self.feed {
                std::mem::swap(&mut old.racks, &mut feed.racks);
            }
            if let Some(old) = self.feed.replace(feed) {
                // WARNING: the slot check above keeps this push from failing, so nothing is freed on the audio thread.
                let _ = self.used_feeds.push(old);
            }
        }
        let current = self.feed.as_ref().map_or(0, |f| f.generation);
        // WARNING: a due pending entry must move up before newer params are popped, or it would overwrite them.
        if self.used_params.slots() > 0
            && let Some(due) = self.pending.take_if(|p| p.generation <= current)
        {
            self.adopt(due);
        }
        while self.used_params.slots() > 0 {
            let Ok(params) = self.params_rx.pop() else { break };
            if params.generation <= current {
                self.adopt(params);
            } else {
                self.defer(params);
            }
        }
        if swapped && let Some(params) = &self.params {
            self.mixer.racks.update(&params.slots, &params.outputs);
        }
    }

    fn fill<T: SizedSample + FromSample<f32>>(&mut self, out: &mut [T]) {
        let started = Instant::now();
        let shared = self.shared.clone();
        let _rendering = Rendering::begin(&shared.rendering);
        let frames = out.len() / self.channels;
        self.shared.demand.fetch_max(frames as u64, Ordering::Relaxed);
        self.drain();
        for chunk in out.chunks_mut(MAX_BLOCK * self.channels) {
            let n = chunk.len();
            self.render(n);
            for (o, s) in chunk.iter_mut().zip(&self.mix[..n]) {
                *o = T::from_sample(*s);
            }
        }
        self.shared.timing.record(started.elapsed(), frames, self.rate);
    }

    fn render(&mut self, n: usize) {
        let state = self.shared.state.load(Ordering::SeqCst);
        self.render_at(state, n);
    }

    fn render_at(&mut self, state: u64, n: usize) {
        let mix = &mut self.mix[..n];
        mix.fill(0.0);
        let (Some(feed), Some(params)) = (&mut self.feed, &self.params) else { return };
        if !playing(state) || tag(feed.generation) != generation_of(state) {
            return;
        }
        let tracks = feed.rings.len();
        let Feed { rings, owed, .. } = &mut **feed;
        let mut pull = |i: usize, layer: &mut [f32]| pop(&mut rings[i], &mut owed[i], layer);
        if !self.mixer.render(tracks, &mut pull, &params.routing, params.master, mix) {
            self.shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
        if !feed.bounds.looping {
            let past = feed.bounds.run(position_of(state), n / self.channels) * self.channels;
            mix[past..].fill(0.0);
        }
        let mut peak = [0.0f32; 2];
        for frame in mix.chunks_exact(self.channels) {
            peak[0] = peak[0].max(frame[0].abs());
            peak[1] = peak[1].max(frame[1.min(self.channels - 1)].abs());
        }
        for (m, p) in self.shared.meter.iter().zip(peak) {
            m.fetch_max(p.to_bits(), Ordering::Relaxed);
        }
        let position = feed.bounds.after(position_of(state), (n / self.channels) as u64);
        let next = self::state(position, feed.generation, feed.bounds.goes_on(position, params.frames));
        let _ = self.shared.state.compare_exchange(state, next, Ordering::AcqRel, Ordering::Relaxed);
    }
}

struct Rendering<'a>(&'a AtomicBool);

impl<'a> Rendering<'a> {
    fn begin(flag: &'a AtomicBool) -> Rendering<'a> {
        flag.store(true, Ordering::SeqCst);
        Rendering(flag)
    }
}

impl Drop for Rendering<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn pop(ring: &mut rtrb::Consumer<f32>, owed: &mut usize, layer: &mut [f32]) -> bool {
    let skip = (*owed).min(ring.slots());
    if let Ok(chunk) = ring.read_chunk(skip) {
        chunk.commit_all();
        *owed -= skip;
    }
    let take = if *owed > 0 { 0 } else { ring.slots().min(layer.len()) };
    layer.fill(0.0);
    if let Ok(chunk) = ring.read_chunk(take) {
        let (a, b) = chunk.as_slices();
        layer[..a.len()].copy_from_slice(a);
        layer[a.len()..a.len() + b.len()].copy_from_slice(b);
        chunk.commit_all();
    }
    *owed += layer.len() - take;
    take == layer.len()
}

struct Source {
    session: Arc<Session>,
    next: u64,
    rings: Vec<rtrb::Producer<f32>>,
    bounds: Bounds,
}

impl Source {
    fn render_block(&mut self, buf: &mut [f32], channels: usize) {
        for (track, ring) in self.session.tracks.iter().zip(&mut self.rings) {
            layer_within(track, self.next, buf, channels, self.bounds, self.session.channels >= 2);
            if let Ok(chunk) = ring.write_chunk_uninit(buf.len()) {
                chunk.fill_from_iter(buf.iter().copied());
            }
        }
        let frames = (buf.len() / channels) as u64;
        self.next = if self.bounds.looping { self.bounds.after(self.next, frames) } else { self.next + frames };
    }

    fn has_room(&self, slots: usize) -> bool {
        !self.rings.is_empty() && self.rings.iter().all(|r| r.slots() >= slots)
    }
}

fn layer_within(track: &Track, mut at: u64, buf: &mut [f32], channels: usize, bounds: Bounds, pan: bool) {
    let mut rest = buf;
    while !rest.is_empty() {
        if !bounds.looping {
            mix::layer_panned(track, at, rest, channels, channels.min(2), pan);
            return;
        }
        let (head, tail) = rest.split_at_mut(bounds.run(at, rest.len() / channels) * channels);
        mix::layer_panned(track, at, head, channels, channels.min(2), pan);
        rest = tail;
        at = bounds.span.start;
    }
}

struct Streamer {
    jobs: mpsc::Receiver<Job>,
    feeds: rtrb::Producer<Box<Feed>>,
    used_params: rtrb::Consumer<Box<Params>>,
    used_feeds: rtrb::Consumer<Box<Feed>>,
    shared: Arc<Shared>,
    channels: usize,
}

impl Streamer {
    fn run(mut self) {
        let mut buf = vec![0.0; BLOCK * self.channels];
        let mut source: Option<Source> = None;
        let mut errors = 0;
        loop {
            let mut job = match self.jobs.recv_timeout(IDLE) {
                Ok(job) => Some(job),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            while let Ok(next) = self.jobs.try_recv() {
                job = Some(next);
            }
            while self.used_params.pop().is_ok() {}
            while self.used_feeds.pop().is_ok() {}
            if let Some(job) = job {
                source = Some(self.start(job, &mut buf));
            }
            if !playing(self.shared.state.load(Ordering::Acquire)) {
                source = None;
            }
            let reported = self.shared.stream_errors.load(Ordering::Relaxed);
            if reported > errors {
                log::error!("audio output stream reported {} errors", reported - errors);
                errors = reported;
            }
            if let Some(source) = &mut source {
                while source.has_room(buf.len()) {
                    source.render_block(&mut buf, self.channels);
                }
            }
        }
    }

    fn start(&mut self, job: Job, buf: &mut [f32]) -> Source {
        let Job { generation, session, from, bounds, latency, preroll, mut plugins, slots } = job;
        let preroll = preroll.min(from);
        let (channels, used) = (self.channels, self.channels.min(2));
        let mut claim = |slot: &Slot| {
            let at = plugins.iter().position(|(id, _)| *id == slot.id)?;
            Some(plugins.swap_remove(at).1)
        };
        let mut racks = Racks::new(&session, used, channels, MAX_BLOCK, &mut claim);
        racks.update(&slots, &session.rack_outputs());
        let routing = mix::routing(&session);
        let demand = usize::try_from(self.shared.demand.load(Ordering::Relaxed)).unwrap_or(usize::MAX);
        let latency = usize::try_from(latency.max(racks.warm_up_frames())).unwrap_or(usize::MAX);
        let prime = PRIME_FRAMES.max(demand).saturating_add(latency).div_ceil(BLOCK);
        let capacity = (2 * prime).max(RING_BLOCKS) * BLOCK * channels;
        let (rings, mut consumers): (Vec<_>, Vec<_>) = session.tracks.iter().map(|_| rtrb::RingBuffer::new(capacity)).unzip();
        let mut source = Source { session, next: from, rings, bounds };
        for _ in 0..prime {
            source.render_block(buf, channels);
        }
        let mut owed = vec![0; consumers.len()];
        let pan = source.session.channels >= 2;
        let mut pulls: Vec<_> = source
            .session
            .tracks
            .iter()
            .zip(consumers.iter_mut().zip(owed.iter_mut()))
            .map(|(track, (ring, owed))| {
                let mut lead = preroll;
                move |layer: &mut [f32]| {
                    let ahead = layer.len().min(usize::try_from(lead).unwrap_or(usize::MAX).saturating_mul(channels));
                    let (head, tail) = layer.split_at_mut(ahead);
                    layer_within(track, from - lead, head, channels, Bounds::WHOLE, pan);
                    lead -= (ahead / channels) as u64;
                    tail.is_empty() || pop(ring, owed, tail)
                }
            })
            .collect();
        let mut mixer = Mixer::new(racks, channels, used, MAX_BLOCK);
        // WARNING: SeqCst pairs this wait with `Callback::fill`; warming shared plugins during an old render skips them.
        while self.shared.rendering.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        mixer.warm_up(&mut pulls, &routing, usize::try_from(preroll).unwrap_or(usize::MAX));
        let feed = Box::new(Feed { generation, rings: consumers, owed, bounds, racks: Some(mixer.racks) });
        if self.feeds.push(feed).is_ok() {
            self.shared.primed.store(generation, Ordering::Release);
        }
        source
    }
}

pub struct Player {
    _stream: Option<cpal::Stream>,
    pacer: Option<(JoinHandle<()>, Arc<AtomicBool>)>,
    params: rtrb::Producer<Box<Params>>,
    jobs: Option<mpsc::Sender<Job>>,
    streamer: Option<JoinHandle<()>>,
    shared: Arc<Shared>,
    session: Option<Arc<Session>>,
    generation: u64,
    bounds: Bounds,
    channels: usize,
    states: Vec<SlotState>,
    version: u64,
    pub device: String,
    pub rate: u32,
    // WARNING: declared after `_stream` so the audio thread never drops the last reference to a plugin.
    plugins: Vec<LivePlugin>,
    retired: Vec<LivePlugin>,
    failed: Vec<(u64, PathBuf, PluginError)>,
    blocked: Vec<PathBuf>,
    marker: Option<PathBuf>,
    events: Vec<PluginEvent>,
    reloaded: bool,
}

pub struct Pull {
    callback: Callback,
}

impl Pull {
    pub fn fill(&mut self, out: &mut [f32]) {
        self.callback.fill(out);
    }

    pub fn ready(&self) -> bool {
        let cb = &self.callback;
        let state = cb.shared.state.load(Ordering::Acquire);
        let generation = generation_of(state);
        if !playing(state) {
            return true;
        }
        match &cb.feed {
            Some(feed) if tag(feed.generation) == generation => {
                feed.rings.iter().zip(&feed.owed).all(|(r, owed)| *owed == 0 && r.slots() >= BLOCK * cb.channels)
            }
            _ => tag(cb.shared.primed.load(Ordering::Acquire)) == generation,
        }
    }
}

impl Player {
    pub fn open(rate: u32, output: Output) -> Result<Player, PlayerError> {
        match output {
            Output::Device(host) => Player::open_device(host, rate),
            Output::Null => Ok(Player::open_null(rate)),
        }
    }

    pub fn manual(rate: u32, channels: usize) -> (Player, Pull) {
        let (player, callback) = Player::parts(rate, channels.max(1), "Manual".into());
        (player, Pull { callback })
    }

    fn parts(rate: u32, channels: usize, device: String) -> (Player, Callback) {
        let shared = Arc::new(Shared::default());
        let (params, params_rx) = rtrb::RingBuffer::new(RING_SLOTS);
        let (feeds_tx, feeds) = rtrb::RingBuffer::new(RING_SLOTS);
        let (used_params, used_params_rx) = rtrb::RingBuffer::new(RING_SLOTS);
        let (used_feeds, used_feeds_rx) = rtrb::RingBuffer::new(RING_SLOTS);
        let (jobs, jobs_rx) = mpsc::channel();
        let streamer = Streamer {
            jobs: jobs_rx,
            feeds: feeds_tx,
            used_params: used_params_rx,
            used_feeds: used_feeds_rx,
            shared: shared.clone(),
            channels,
        };
        let streamer = std::thread::Builder::new().name("fm-studio streamer".into()).spawn(move || streamer.run()).ok();
        let callback = Callback::new((rate, channels), shared.clone(), params_rx, feeds, (used_params, used_feeds));
        let player = Player {
            _stream: None,
            pacer: None,
            params,
            jobs: Some(jobs),
            streamer,
            shared,
            session: None,
            generation: 0,
            bounds: Bounds::WHOLE,
            channels,
            states: Vec::new(),
            version: 0,
            device,
            rate,
            plugins: Vec::new(),
            retired: Vec::new(),
            failed: Vec::new(),
            blocked: Vec::new(),
            marker: None,
            events: Vec::new(),
            reloaded: false,
        };
        (player, callback)
    }

    fn open_null(rate: u32) -> Player {
        let (mut player, mut callback) = Player::parts(rate, NULL_CHANNELS, "No output".into());
        let alive = Arc::new(AtomicBool::new(true));
        let running = alive.clone();
        let period = Duration::from_secs_f64(BLOCK as f64 / f64::from(rate.max(1)));
        let pacer = std::thread::Builder::new()
            .name("fm-studio null output".into())
            .spawn(move || {
                let mut buf = vec![0.0f32; BLOCK * NULL_CHANNELS];
                let mut next = Instant::now();
                while running.load(Ordering::Relaxed) {
                    callback.fill(&mut buf);
                    next += period;
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                }
            })
            .ok();
        player.pacer = pacer.map(|p| (p, alive));
        player
    }

    fn open_device(host: AudioHost, rate: u32) -> Result<Player, PlayerError> {
        let host = host.cpal();
        let device = host.default_output_device().ok_or(PlayerError::NoDevice)?;
        let exact = device
            .supported_output_configs()?
            .filter(|c| c.channels() == 2)
            .filter_map(|c| c.try_with_sample_rate(rate))
            .min_by_key(|c| format_rank(c.sample_format()));
        let supported = match exact {
            Some(c) => c,
            None => device.default_output_config()?,
        };
        let format = supported.sample_format();
        let mut config: StreamConfig = supported.into();
        config.sample_rate = rate;
        let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Audio output".into());
        let (mut player, callback) = Player::parts(rate, usize::from(config.channels), name);
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, config, callback)?,
            SampleFormat::I32 => build::<i32>(&device, config, callback)?,
            SampleFormat::I16 => build::<i16>(&device, config, callback)?,
            _ => return Err(PlayerError::NoConfig(rate)),
        };
        stream.play()?;
        player._stream = Some(stream);
        Ok(player)
    }

    pub fn set_session(&mut self, session: Arc<Session>) {
        self.reloaded |= self.sync_plugins(&session);
        let old = self.session.as_deref();
        let rebuild = self.reloaded || !old.is_some_and(|old| rack::same_structure(old, &session));
        let same = !rebuild && old.is_some_and(|old| same_clips(old, &session) && old.rack_latencies() == session.rack_latencies());
        let playing = self.is_playing();
        let refill = !same && playing;
        let generation = self.generation + u64::from(refill);
        let slots = session.slot_states(&self.states, &mut self.version);
        let (rate, channels) = (self.rate, self.channels);
        let empty = || Racks::new(&Session::empty(rate, channels), channels.min(2), channels, 0, &mut |_| None);
        let racks = (rebuild && !playing).then(empty);
        let params = Params { slots: slots.clone(), racks, ..Params::of(&session, generation) };
        if self.params.push(Box::new(params)).is_err() {
            log::warn!("player: the parameter ring is full");
            return;
        }
        self.reloaded = false;
        self.states = slots;
        self.session = Some(session);
        if refill {
            self.start(self.position());
        }
    }

    fn sync_plugins(&mut self, session: &Session) -> bool {
        self.retired.retain(|p| Arc::strong_count(&p.shared) > 1);
        let (rate, width) = (session.rate, rack::plugin_width(session, self.channels.min(2)));
        let wanted: Vec<(&Slot, &PluginSlot)> = session
            .slots()
            .filter(|(_, s)| s.settings.kind == EffectKind::Plugin)
            .filter_map(|(_, s)| Some((s, s.plugin.as_deref()?)))
            .collect();
        let (kept, gone): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.plugins).into_iter().partition(|live| wanted.iter().any(|(s, p)| live.serves(s, p, rate, width)));
        let mut changed = !gone.is_empty();
        self.retire(gone);
        self.plugins = kept;
        self.failed.retain(|(id, bundle, error)| {
            wanted.iter().any(|(s, p)| s.id == *id && p.info.path == *bundle)
                && !(matches!(error, PluginError::Missing(_)) && bundle.exists())
        });
        for (slot, plugin) in wanted {
            if let Some(at) = self.plugins.iter().position(|p| p.slot == slot.id) {
                let live = &mut self.plugins[at];
                let restored = if live.control.last_state() == Some(&plugin.state) {
                    Ok(false)
                } else {
                    live.control.set_state(&plugin.state).map(|()| true)
                };
                match restored {
                    Err(error) => {
                        let refused = self.plugins.remove(at);
                        self.retire(vec![refused]);
                        self.fail(slot.id, &plugin.info, error);
                        changed = true;
                        continue;
                    }
                    Ok(restored) if restored || live.bypass != slot.bypass => {
                        live.control.set_bypass(slot.bypass);
                        live.bypass = slot.bypass;
                    }
                    Ok(_) => {}
                }
                if live.control.latency() != live.shared.latency() {
                    live.shared.set_latency(live.control.latency());
                    self.events.push(PluginEvent::Loaded { slot: slot.id, latency: live.control.latency() });
                }
            } else if !self.failed.iter().any(|(id, bundle, _)| *id == slot.id && *bundle == plugin.info.path) {
                changed |= self.load(slot, plugin, rate, width);
            }
        }
        changed
    }

    fn retire(&mut self, gone: Vec<LivePlugin>) {
        self.retired.extend(gone.into_iter().map(|mut live| {
            live.control.close_editor();
            live
        }));
    }

    fn fail(&mut self, slot: u64, info: &PluginInfo, error: PluginError) {
        self.failed.push((slot, info.path.clone(), error.clone()));
        self.events.push(PluginEvent::Failed { slot, name: info.name.clone(), error });
    }

    fn load(&mut self, slot: &Slot, plugin: &PluginSlot, rate: u32, width: usize) -> bool {
        let (info, bypass) = (&plugin.info, slot.bypass);
        let slot = slot.id;
        let loaded = if self.blocked.contains(&info.path) {
            Err(PluginError::Load(BLOCKED.into()))
        } else {
            marked(self.marker.as_deref(), &info.path, || {
                let mut loaded = Plugin::load(&info.path, &info.class_id, ProcessMode::Realtime, rate, width, MAX_BLOCK)?;
                loaded.set_state(&plugin.state)?;
                Ok(loaded)
            })
        };
        let loaded = match loaded {
            Ok(loaded) => loaded,
            Err(error) => {
                self.fail(slot, info, error);
                return false;
            }
        };
        let latency = loaded.latency();
        let (processor, mut control) = loaded.split();
        control.set_bypass(bypass);
        let shared = SharedPlugin::new(Fitted::new(processor, width, MAX_BLOCK));
        self.plugins.push(LivePlugin { slot, info: info.clone(), rate, width, control, shared, bypass });
        self.events.push(PluginEvent::Loaded { slot, latency });
        true
    }

    pub fn plugin(&mut self, slot: u64) -> Option<&mut PluginControl> {
        self.plugins.iter_mut().find(|p| p.slot == slot).map(|p| &mut p.control)
    }

    pub fn take_plugin_events(&mut self) -> Vec<PluginEvent> {
        self.retired.retain(|p| Arc::strong_count(&p.shared) > 1);
        std::mem::take(&mut self.events)
    }

    pub fn set_load_marker(&mut self, path: Option<PathBuf>) {
        self.marker = path;
    }

    pub fn set_blocked(&mut self, bundles: Vec<PathBuf>) {
        self.failed.retain(|(_, bundle, _)| !self.blocked.contains(bundle) || bundles.contains(bundle));
        self.blocked = bundles;
    }

    pub fn play(&mut self, from: u64) {
        self.play_whole(from, false);
    }

    pub fn play_whole(&mut self, from: u64, looping: bool) {
        self.bounds = Bounds::of(Bounds::WHOLE.span, looping, false);
        self.start(from);
    }

    pub fn play_span(&mut self, from: u64, span: Span, looping: bool) {
        self.bounds = Bounds::of(span, looping, false);
        self.start(from);
    }

    pub fn play_span_into_silence(&mut self, from: u64, span: Span, looping: bool) {
        self.bounds = Bounds::of(span, looping, true);
        self.start(from);
    }

    pub fn set_looping(&mut self, looping: bool) {
        let bounds = Bounds::of(self.bounds.span, looping, self.bounds.past_end);
        let changed = bounds.looping != self.bounds.looping;
        self.bounds = bounds;
        if changed && self.is_playing() {
            self.start(self.position());
        }
    }

    fn start(&mut self, from: u64) {
        self.plugins.iter().for_each(|p| p.control.clear_tail());
        self.generation += 1;
        let bounds = self.session.as_ref().map_or(self.bounds, |s| self.bounds.within(s.frames()));
        let from = if bounds.looping && from >= bounds.span.end { bounds.span.start } else { from };
        self.shared.state.store(state(from, self.generation, true), Ordering::SeqCst);
        let (Some(jobs), Some(session)) = (&self.jobs, &self.session) else { return };
        let job = Job {
            generation: self.generation,
            session: session.clone(),
            from,
            bounds,
            latency: session.warm_up_frames(),
            preroll: session.preroll_frames(),
            plugins: self.plugins.iter().map(|p| (p.slot, p.shared.claim())).collect(),
            slots: self.states.clone(),
        };
        if jobs.send(job).is_err() {
            log::warn!("player: the streamer thread has stopped");
        }
    }

    pub fn stop(&mut self) {
        self.shared.state.fetch_and(!1, Ordering::AcqRel);
    }

    pub fn position(&self) -> u64 {
        position_of(self.shared.state.load(Ordering::Acquire))
    }

    pub fn is_playing(&self) -> bool {
        playing(self.shared.state.load(Ordering::Acquire))
    }

    pub fn meter(&self) -> [f32; 2] {
        self.shared.meter.each_ref().map(|m| f32::from_bits(m.swap(0, Ordering::Relaxed)))
    }

    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    pub fn output_latency(&self) -> Option<Duration> {
        self.shared.latency.get()
    }

    pub fn callback_stats(&self) -> CallbackStats {
        self.shared.timing.read(false)
    }

    pub fn take_callback_stats(&self) -> CallbackStats {
        self.shared.timing.read(true)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        drop(self.jobs.take());
        if let Some((pacer, alive)) = self.pacer.take() {
            alive.store(false, Ordering::Relaxed);
            join(Some(pacer));
        }
        join(self.streamer.take());
    }
}

fn join(handle: Option<JoinHandle<()>>) {
    if let Some(handle) = handle
        && handle.join().is_err()
    {
        log::warn!("player: a worker thread panicked");
    }
}

fn same_clips(a: &Session, b: &Session) -> bool {
    a.tracks.len() == b.tracks.len()
        && a.tracks
            .iter()
            .zip(&b.tracks)
            .all(|(x, y)| x.clips.len() == y.clips.len() && x.clips.iter().zip(&y.clips).all(|(c, d)| same_clip(c, d)))
}

fn same_clip(a: &Clip, b: &Clip) -> bool {
    let source = match (&a.source, &b.source) {
        (Some(x), Some(y)) => Arc::ptr_eq(x, y),
        (None, None) => true,
        _ => false,
    };
    source
        && (a.offset, a.len, a.at, a.fade_in, a.fade_out, a.gain) == (b.offset, b.len, b.at, b.fade_in, b.fade_out, b.gain)
        && a.volume == b.volume
        && a.pan == b.pan
}

fn format_rank(f: SampleFormat) -> u8 {
    match f {
        SampleFormat::F32 => 0,
        SampleFormat::I32 => 1,
        SampleFormat::I16 => 2,
        _ => 3,
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    mut callback: Callback,
) -> Result<cpal::Stream, cpal::Error> {
    let shared = callback.shared.clone();
    device.build_output_stream(
        config,
        move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
            let at = info.timestamp();
            callback.shared.latency.note(at.playback, at.callback);
            callback.fill(out);
        },
        move |_| stream_failed(&shared),
        None,
    )
}

#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;
