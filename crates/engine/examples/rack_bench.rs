#[path = "../src/plugin/test_plugin.rs"]
mod test_plugin;

use fm_studio_engine::{
    AudioData, CallbackStats, Clip, EffectKind, EffectSettings, NoisePrint, Peaks, Planar, Player, PluginEvent,
    PluginSlot, PluginState, RackTarget, Session, Slot, Span, build, scan_bundle,
};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const BLOCK: usize = 1024;
const ROUNDS: usize = 4_000;
const TRACKS: usize = 8;
const SECONDS: usize = 30;
const PLAYED_SECONDS: usize = 20;

fn channel(seed: u64, frames: usize) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let noise = (state >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            0.5 * (i as f32 * 0.029).sin() + 0.2 * (i as f32 * 0.17).sin() + 0.05 * noise
        })
        .collect()
}

fn source(seed: u64, frames: usize) -> Arc<Peaks> {
    let data = AudioData::from_vecs(RATE, vec![channel(seed, frames), channel(seed ^ 0x9e37_79b9, frames)]);
    Arc::new(Peaks::build(Arc::new(data)))
}

fn settings(kind: EffectKind) -> EffectSettings {
    let mut s = EffectSettings::of(kind);
    match kind {
        EffectKind::Amplify => s.values = vec![-3.0],
        EffectKind::Compressor => s.values = vec![-24.0, 4.0, 5.0, 120.0, 3.0],
        EffectKind::Limiter => s.values = vec![-3.0, 2.0, 5.0, 50.0],
        EffectKind::Dynamics => s.bands_on[..4].copy_from_slice(&[true; 4]),
        EffectKind::Eq => {
            for (i, v) in [(4, 3.0), (10, -2.0), (13, 2.0), (16, -3.0), (22, 2.0)] {
                s.values[i] = v;
            }
        }
        _ => {}
    }
    s
}

fn per_instance(print: &Arc<NoisePrint>) {
    let budget = Duration::from_secs_f64(BLOCK as f64 / f64::from(RATE));
    let input = [channel(1, BLOCK), channel(2, BLOCK)];
    println!("One instance, {BLOCK}-frame stereo blocks at {RATE} Hz (budget {:.2} ms)", budget.as_secs_f64() * 1e3);
    println!("{:<24} {:>12} {:>10}", "effect", "ns/block", "% budget");
    let mut true_peak = settings(EffectKind::Limiter);
    true_peak.choice = 1;
    let live = EffectKind::ALL.into_iter().filter(|k| k.is_live() && *k != EffectKind::Plugin).map(|k| (k.name().to_string(), settings(k)));
    for (name, settings) in live.chain([("Hard Limiter, True Peak".to_string(), true_peak)]) {
        let slot = Slot { id: 1, settings, bypass: false, print: Some(print.clone()), plugin: None, imported: None, preset: None };
        let mut effect = build(&slot, RATE, 2, 2, BLOCK).expect("live effect");
        let mut block = Planar::new(2, BLOCK);
        let started = Instant::now();
        for _ in 0..ROUNDS {
            for (c, samples) in input.iter().enumerate() {
                block.channel_mut(c).copy_from_slice(samples);
            }
            effect.process(&mut block);
        }
        let per_block = started.elapsed() / ROUNDS as u32;
        let percent = 100.0 * per_block.as_secs_f64() / budget.as_secs_f64();
        println!("{name:<24} {:>12} {:>9.2}%", per_block.as_nanos(), percent);
    }
}

fn mix_session() -> Session {
    let frames = RATE as usize * SECONDS;
    let mut session = Session::empty(RATE, 2);
    for t in 0..TRACKS {
        let track = session.add_track(format!("Track {t}"));
        session.place(track, Clip::whole(source(t as u64 + 11, frames), 0));
        for kind in [EffectKind::Eq, EffectKind::Compressor, EffectKind::Limiter] {
            let index = session.tracks[track].rack.slots.len();
            session.insert_slot(RackTarget::Track(track), index, settings(kind), None).expect("slot");
        }
    }
    session
}

fn play(session: &Arc<Session>, frames: usize) -> (CallbackStats, u64) {
    let (mut player, mut pull) = Player::manual(RATE, 2);
    player.set_session(session.clone());
    if let Some(PluginEvent::Failed { name, error, .. }) =
        player.take_plugin_events().into_iter().find(|e| matches!(e, PluginEvent::Failed { .. }))
    {
        panic!("{name}: {error}");
    }
    player.play(0);
    let mut out = vec![0.0; frames * 2];
    for _ in 0..PLAYED_SECONDS * RATE as usize / frames {
        while !pull.ready() {
            std::thread::yield_now();
        }
        pull.fill(&mut out);
    }
    (player.take_callback_stats(), player.underruns())
}

fn header(first: &str) {
    println!("{first:>8} {:>12} {:>12} {:>10} {:>10} {:>9} {:>10}", "mean", "max", "mean %", "max %", "over", "underruns");
}

fn row(label: &str, frames: usize, (stats, underruns): (CallbackStats, u64)) {
    let budget = frames as f64 / f64::from(RATE);
    println!(
        "{label:>8} {:>9.1} us {:>9.1} us {:>9.2}% {:>9.2}% {:>9} {:>10}",
        stats.mean.as_secs_f64() * 1e6,
        stats.max.as_secs_f64() * 1e6,
        100.0 * stats.mean.as_secs_f64() / budget,
        100.0 * stats.max.as_secs_f64() / budget,
        stats.over_budget,
        underruns,
    );
}

fn played(session: &Arc<Session>) {
    println!();
    println!("{TRACKS} tracks x (Eq, Compressor, Limiter) through Player::manual, {PLAYED_SECONDS} s played per size");
    header("frames");
    for frames in [256, 512, 1024] {
        row(&frames.to_string(), frames, play(session, frames));
    }
}

fn plain_session() -> Session {
    let frames = RATE as usize * SECONDS;
    let mut session = Session::empty(RATE, 2);
    for t in 0..TRACKS {
        let track = session.add_track(format!("Track {t}"));
        session.place(track, Clip::whole(source(t as u64 + 11, frames), 0));
    }
    session
}

fn plugged(bundle: &Path) {
    let classes = scan_bundle(bundle).expect("the test plugin scans");
    let info = classes.into_iter().find(|c| c.class_id == test_plugin::CLASS_ID).expect("the test filter");
    let plain = plain_session();
    let mut session = plain.clone();
    let plugin = PluginSlot { info, state: PluginState::default(), latency: 0 };
    for target in (0..TRACKS).map(RackTarget::Track).chain([RackTarget::Master]) {
        session.insert_plugin(target, 0, plugin.clone()).expect("slot");
    }
    println!();
    println!(
        "{TRACKS} tracks, the test plugin on every track and the master vs none, {BLOCK}-frame callbacks, {PLAYED_SECONDS} s"
    );
    header("session");
    row("none", BLOCK, play(&Arc::new(plain), BLOCK));
    row("plugins", BLOCK, play(&Arc::new(session), BLOCK));
}

fn main() {
    let noise = Session::single(source(7, RATE as usize), "noise");
    let print = Arc::new(NoisePrint::capture(&noise, Span::between(0, u64::from(RATE))).expect("print"));
    per_instance(&print);
    played(&Arc::new(mix_session()));
    let dir = std::env::temp_dir().join(format!("fm-studio-rack-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("bench folder");
    plugged(&test_plugin::install(&dir));
    if let Err(e) = std::fs::remove_dir_all(&dir) {
        eprintln!("could not remove {}: {e}", dir.display());
    }
}
