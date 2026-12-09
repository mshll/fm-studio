use fm_studio_engine::{
    AudioData, Bus, BusSend, Clip, EffectKind, EffectSettings, Peaks, Player, Pull, RackTarget, Session, Slot, build,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const BLOCK: usize = 512;
const SECONDS: usize = 60;
const ROUNDS: usize = 12;
const STEADY_FILLS: usize = 200;

fn channel(seed: u64, frames: usize) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let noise = (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            let syllable = (i as f32 * std::f32::consts::TAU * 4.0 / RATE as f32).sin().max(0.0);
            syllable * (0.4 * (i as f32 * 0.031).sin() + 0.1 * noise)
        })
        .collect()
}

fn source(seed: u64) -> Arc<Peaks> {
    let frames = RATE as usize * SECONDS;
    let data = AudioData::from_vecs(RATE, vec![channel(seed, frames), channel(seed ^ 0x9e37_79b9, frames)]);
    Arc::new(Peaks::build(Arc::new(data)))
}

fn dynamics() -> EffectSettings {
    let mut s = EffectSettings::of(EffectKind::Dynamics);
    s.bands_on[..4].copy_from_slice(&[true; 4]);
    s
}

fn delay(time_ms: f32) -> EffectSettings {
    let mut s = EffectSettings::of(EffectKind::Delay);
    s.values[0] = time_ms;
    s
}

fn dads_chain() -> Session {
    let mut session = Session::empty(RATE, 2);
    let voice = session.add_track("Voice Over");
    session.place(voice, Clip::whole(source(11), 0));
    let music = session.add_track("Music");
    session.place(music, Clip::whole(source(23), 0));
    session.buses.push(Bus::new("Reverb"));
    session.tracks[voice].sends.push(BusSend { bus: 0, level: 0.25, pan: 0.0, pre_fader: true });
    let eq = || EffectSettings::of(EffectKind::Eq);
    let racks = [
        (
            RackTarget::Track(voice),
            vec![EffectSettings::of(EffectKind::DeReverb), dynamics(), eq(), eq(), EffectSettings::of(EffectKind::DeEsser), dynamics()],
        ),
        (RackTarget::Track(music), vec![EffectSettings::of(EffectKind::DynamicsProcessing), eq()]),
        (RackTarget::Bus(0), vec![EffectSettings::of(EffectKind::Reverb), delay(-250.0)]),
        (RackTarget::Master, vec![EffectSettings::of(EffectKind::Multiband), eq(), EffectSettings::of(EffectKind::Mastering)]),
    ];
    for (target, slots) in racks {
        for (i, settings) in slots.into_iter().enumerate() {
            session.insert_slot(target, i, settings, None).expect("slot");
        }
    }
    session
}

fn rack_latency(session: &Session, target: RackTarget) -> u64 {
    let rack = session.rack(target).expect("rack");
    rack.slots
        .iter()
        .map(|slot: &Slot| build(slot, session.rate, 2, 2, BLOCK).map_or(0, |e| e.latency()))
        .sum()
}

fn read_ahead(session: &Session) -> u64 {
    let track = (0..session.tracks.len()).map(|t| rack_latency(session, RackTarget::Track(t))).max().unwrap_or(0);
    let bus = (0..session.buses.len()).map(|b| rack_latency(session, RackTarget::Bus(b))).max().unwrap_or(0);
    track + bus + rack_latency(session, RackTarget::Master)
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn await_ready(pull: &Pull) -> Duration {
    let started = Instant::now();
    while !pull.ready() {
        std::thread::yield_now();
    }
    started.elapsed()
}

fn timed_fill(pull: &mut Pull, out: &mut [f32]) -> Duration {
    let started = Instant::now();
    pull.fill(out);
    started.elapsed()
}

struct Round {
    gap: Duration,
    first: Duration,
    steady_max: Duration,
}

fn summary(label: &str, rounds: &[Round]) {
    let stat = |f: &dyn Fn(&Round) -> Duration| {
        let mut v: Vec<f64> = rounds.iter().map(|r| ms(f(r))).collect();
        v.sort_by(f64::total_cmp);
        (v[0], v[v.len() / 2], v[v.len() - 1])
    };
    let budget = BLOCK as f64 * 1e3 / f64::from(RATE);
    println!("{label} ({} rounds, {BLOCK}-frame fills, budget {budget:.2} ms), min / median / max ms:", rounds.len());
    for (name, (lo, mid, hi)) in [
        ("  start -> ready (silent gap)", stat(&|r| r.gap)),
        ("  first fill after ready", stat(&|r| r.first)),
        ("  max of next fills", stat(&|r| r.steady_max)),
    ] {
        println!("{name:<32} {lo:>8.2} {mid:>8.2} {hi:>8.2}");
    }
}

fn after_start(pull: &mut Pull, out: &mut [f32], gap: Duration) -> Round {
    let first = timed_fill(pull, out);
    let mut steady_max = Duration::ZERO;
    for _ in 0..STEADY_FILLS {
        await_ready(pull);
        steady_max = steady_max.max(timed_fill(pull, out));
    }
    Round { gap, first, steady_max }
}

fn main() {
    let echo = Arc::new(dads_chain());
    let mut plain = Session::clone(&echo);
    plain.buses[0].rack.slots[1].settings = delay(250.0);
    let plain = Arc::new(plain);
    for (name, session) in [("bus Delay -250 ms", &echo), ("bus Delay +250 ms", &plain)] {
        let frames = read_ahead(session);
        println!("{name}: read-ahead {frames} frames = {:.1} ms at {RATE} Hz", frames as f64 * 1e3 / f64::from(RATE));
    }
    println!();

    let (mut player, mut pull) = Player::manual(RATE, 2);
    let mut out = vec![0.0; BLOCK * 2];
    player.set_session(echo.clone());

    let mut plays = Vec::new();
    for round in 0..ROUNDS {
        player.stop();
        let started = Instant::now();
        player.play((round as u64 + 1) * u64::from(RATE));
        await_ready(&pull);
        plays.push(after_start(&mut pull, &mut out, started.elapsed()));
    }
    summary("Play from stopped", &plays);

    let mut seeks = Vec::new();
    for round in 0..ROUNDS {
        let started = Instant::now();
        player.play((round as u64 + 20) * u64::from(RATE));
        await_ready(&pull);
        seeks.push(after_start(&mut pull, &mut out, started.elapsed()));
    }
    summary("Seek while playing", &seeks);

    let mut edits = Vec::new();
    for round in 0..ROUNDS {
        let next = if round % 2 == 0 { plain.clone() } else { echo.clone() };
        let started = Instant::now();
        player.set_session(next);
        await_ready(&pull);
        edits.push(after_start(&mut pull, &mut out, started.elapsed()));
    }
    summary("Bus Delay sign flip while playing (latency 0 <-> 500 ms)", &edits);
    println!("underruns: {}", player.underruns());
}
