use fm_studio_engine::{AudioData, Clip, EffectKind, EffectSettings, Peaks, Player, Pull, RackTarget, Renderer, Session};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const BLOCK: usize = 512;
const SECONDS: usize = 30;
const ROUNDS: usize = 15;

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

fn dereverb() -> EffectSettings {
    let mut s = EffectSettings::of(EffectKind::DeReverb);
    (s.values, s.choice) = (vec![15.41, 0.0, 0.0], 1);
    s
}

fn session(tracks: usize, master: bool, bypassed: usize) -> Session {
    let mut session = Session::empty(RATE, 2);
    for t in 0..tracks {
        let track = session.add_track(format!("Track {t}"));
        session.place(track, Clip::whole(source(11 + t as u64), 0));
        session.insert_slot(RackTarget::Track(track), 0, dereverb(), None).expect("slot");
        session.tracks[track].rack.slots[0].bypass = t < bypassed;
    }
    if master {
        session.insert_slot(RackTarget::Master, 0, dereverb(), None).expect("slot");
        session.master_rack.slots[0].bypass = tracks < bypassed;
    }
    session
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn await_ready(pull: &Pull) {
    while !pull.ready() {
        std::thread::yield_now();
    }
}

fn stats(mut v: Vec<f64>) -> (f64, f64, f64) {
    v.sort_by(f64::total_cmp);
    (v[0], v[v.len() / 2], v[v.len() - 1])
}

fn seeks(session: &Arc<Session>) -> (f64, f64, f64) {
    let (mut player, mut pull) = Player::manual(RATE, 2);
    let mut out = vec![0.0; BLOCK * 2];
    player.set_session(session.clone());
    player.play(u64::from(RATE));
    await_ready(&pull);
    let times = (0..ROUNDS)
        .map(|round| {
            pull.fill(&mut out);
            let started = Instant::now();
            player.play((round as u64 + 5) * u64::from(RATE));
            await_ready(&pull);
            ms(started.elapsed())
        })
        .collect();
    stats(times)
}

fn renders(session: &Session) -> (f64, f64, f64) {
    let times = (0..ROUNDS)
        .map(|round| {
            let started = Instant::now();
            let renderer = Renderer::new(session, (round as u64 + 5) * u64::from(RATE), 2).expect("renders");
            let elapsed = ms(started.elapsed());
            drop(renderer);
            elapsed
        })
        .collect();
    stats(times)
}

fn main() {
    let cases = [
        ("1 track DeReverb", session(1, false, 0)),
        ("8 tracks + master DeReverb", session(8, true, 0)),
        ("8 tracks, no master DeReverb", session(8, false, 0)),
        ("8 tracks + master, 7 tracks bypassed", session(8, true, 7)),
        ("8 tracks + master, all bypassed", session(8, true, 9)),
    ];
    println!("{ROUNDS} rounds, min / median / max ms");
    for (name, session) in cases {
        let session = Arc::new(session);
        let (lo, mid, hi) = seeks(&session);
        println!("{name:<42} seek -> ready  {lo:>7.2} {mid:>7.2} {hi:>7.2}");
        let (lo, mid, hi) = renders(&session);
        println!("{:<42} export start   {lo:>7.2} {mid:>7.2} {hi:>7.2}", "");
    }
}
