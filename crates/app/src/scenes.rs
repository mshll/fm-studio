use crate::app::{Announce, AudioMode, Mode, State};
use crate::dialog::{Dialog, Kind};
use crate::recovery;
use fm_studio_engine::{Clip, Fade, FadeShape, PeakBuilder, Peaks, SampleWriter, Session, Span, Track};
use std::f32::consts::TAU;
use std::sync::Arc;

type Scene = (&'static str, fn(&mut State));
type Lane = (&'static str, Voice, f32, &'static [(f32, f32, f32)]);

pub const SCENES: &[Scene] = &[
    ("record", record),
    ("record-resample", record_resample),
    ("effect", effect),
    ("multitrack", multitrack),
    ("crash-edit", crash_edit),
    ("crash-record", crash_record),
    ("crash-recover", crash_recover),
];

const RATE: u32 = 48_000;
const CD_RATE: u32 = 44_100;
const BLOCK: usize = 4_096;

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }
}

#[derive(Clone, Copy)]
enum Voice {
    Speech { pitch: f32, seed: u32 },
    Music { root: f32 },
    Tone { level: f32 },
}

fn sample(voice: Voice, t: f32, noise: &mut Noise) -> f32 {
    match voice {
        Voice::Speech { pitch, seed } => {
            let syllable = (t * 3.7 + seed as f32 * 0.37).fract();
            let phrase = ((t * 0.31 + seed as f32 * 0.11).fract() < 0.78) as u8 as f32;
            let env = (syllable * std::f32::consts::PI).sin().powi(2) * phrase;
            let f0 = pitch * (1.0 + 0.08 * (t * 1.3 + seed as f32).sin());
            let voiced: f32 = (1..=8).map(|k| (TAU * f0 * k as f32 * t).sin() / (k as f32).powf(1.2)).sum();
            env * (0.32 * voiced + 0.04 * noise.next())
        }
        Voice::Music { root } => {
            let bar = (t / 2.0).floor();
            let chord = [1.0, 1.335, 1.5, 0.89][bar as usize % 4];
            let pulse = 0.6 + 0.4 * (TAU * 2.0 * t).cos().abs();
            let tones: f32 = [1.0, 1.26, 1.5].iter().map(|m| (TAU * root * chord * m * t).sin()).sum();
            0.12 * pulse * tones
        }
        Voice::Tone { level } => level * noise.next(),
    }
}

fn generate(voice: Voice, seconds: f32, channels: usize) -> Option<Arc<Peaks>> {
    generate_at(RATE, voice, seconds, channels)
}

fn generate_at(rate: u32, voice: Voice, seconds: f32, channels: usize) -> Option<Arc<Peaks>> {
    let frames = (seconds * rate as f32) as usize;
    let mut writer = SampleWriter::new(rate, channels).ok()?;
    let mut peaks = PeakBuilder::new(channels);
    let mut noise = Noise(7);
    let mut planar = vec![vec![0.0f32; BLOCK]; channels];
    let mut done = 0;
    while done < frames {
        let n = (frames - done).min(BLOCK);
        for i in 0..n {
            let t = (done + i) as f32 / rate as f32;
            let v = sample(voice, t, &mut noise);
            for (c, ch) in planar.iter_mut().enumerate() {
                ch[i] = v * (1.0 - 0.1 * c as f32);
            }
        }
        let slices: Vec<&[f32]> = planar.iter().map(|c| &c[..n]).collect();
        writer.write_planar(&slices).ok()?;
        peaks.push_planar(&slices);
        done += n;
    }
    let data = writer.finish().ok()?;
    Some(Arc::new(peaks.finish(Arc::new(data))))
}

fn record(s: &mut State) {
    s.audio = AudioMode::Simulated;
    if let Some(take) = generate(Voice::Speech { pitch: 130.0, seed: 1 }, 6.0, 2) {
        s.load_generated("Interview.wav", take);
    }
    s.cursor = 3 * u64::from(RATE);
    s.record();
}

fn record_resample(s: &mut State) {
    s.audio = AudioMode::Simulated;
    if let Some(take) = generate_at(CD_RATE, Voice::Speech { pitch: 130.0, seed: 1 }, 6.0, 2) {
        s.load_generated("Interview 44k.wav", take);
    }
    s.cursor = 3 * u64::from(CD_RATE);
    s.record();
}

fn crash_edit(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let Some(take) = generate(Voice::Speech { pitch: 130.0, seed: 2 }, 6.0, 2) else { return };
    s.load_generated("Crash edit.wav", take);
    s.selection = Some(Span::between(0, u64::from(RATE)));
    s.delete();
    s.announce = Some(Announce::Autosaved);
}

fn crash_record(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let mut session = Session::empty(CD_RATE, 2);
    let mut track = Track::new("Host");
    if let Some(source) = generate_at(CD_RATE, Voice::Speech { pitch: 120.0, seed: 5 }, 3.0, 2) {
        track.clips.push(Clip::whole(source, 0));
    }
    track.armed = true;
    session.tracks.push(track);
    s.multi.set_session(session, None);
    s.set_mode(Mode::Multitrack);
    s.set_latency_ms(25);
    s.multi.cursor = u64::from(CD_RATE);
    s.record();
    s.announce = Some(Announce::BackedUp);
}

fn crash_recover(s: &mut State) {
    let found = s.data_dir.as_deref().map(recovery::found).unwrap_or_default();
    let Some(dir) = found.first() else {
        println!("RECOVERED nothing");
        return;
    };
    s.recover(dir);
    let wave = s.doc.as_ref().map_or((0, false), |d| (d.frames(), d.document.is_dirty()));
    let take = s.multi.session().and_then(|m| {
        let clips = &m.tracks.first()?.clips;
        let bed = clips.first()?.source.clone()?;
        let take = clips.iter().find(|c| c.source.as_ref().is_some_and(|x| !Arc::ptr_eq(x, &bed)))?;
        Some((take.at, take.len, m.rate))
    });
    let (at, len, rate) = take.unwrap_or_default();
    println!(
        "RECOVERED wave_frames={} wave_dirty={} multi_dirty={} take_at={at} take_len={len} rate={rate}",
        wave.0,
        wave.1,
        s.multi.is_dirty()
    );
    s.announce = Some(Announce::Autosaved);
}

fn effect(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let Some(take) = generate(Voice::Speech { pitch: 118.0, seed: 3 }, 12.0, 2) else { return };
    s.load_generated("Voice over.wav", take);
    let mut dialog = Dialog::new(Kind::Eq);
    dialog.params[1].set(2.5);
    dialog.params[4].set(-4.0);
    dialog.params[5].set(1.4);
    dialog.params[10].set(3.0);
    dialog.bands_on[4] = false;
    s.dialog = Some(dialog);
}

fn clip(source: &Arc<Peaks>, at: f32, fade_in: f32, fade_out: f32) -> Clip {
    let mut c = Clip::whole(source.clone(), (at * RATE as f32) as u64);
    c.fade_in = Fade { len: (fade_in * RATE as f32) as u64, shape: FadeShape::SCurve, skip: 0 };
    c.fade_out = Fade { len: (fade_out * RATE as f32) as u64, shape: FadeShape::Logarithmic, skip: 0 };
    c
}

fn multitrack(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let mut session = Session::empty(RATE, 2);
    let lanes: [Lane; 8] = [
        ("Host", Voice::Speech { pitch: 120.0, seed: 1 }, 14.0, &[(2.0, 0.0, 0.0), (34.0, 0.0, 0.5)]),
        ("Guest", Voice::Speech { pitch: 190.0, seed: 4 }, 16.0, &[(16.5, 0.0, 0.0), (49.0, 0.2, 1.0)]),
        ("Music bed", Voice::Music { root: 220.0 }, 20.0, &[(0.0, 2.5, 4.0), (46.0, 3.0, 6.0)]),
        ("Room tone", Voice::Tone { level: 0.01 }, 60.0, &[(0.0, 1.0, 1.0)]),
        ("Stinger", Voice::Music { root: 330.0 }, 3.0, &[(14.5, 0.0, 1.5), (31.5, 0.0, 1.5)]),
        ("Ad read", Voice::Speech { pitch: 140.0, seed: 7 }, 12.0, &[(21.0, 0.3, 0.3)]),
        ("Intro VO", Voice::Speech { pitch: 105.0, seed: 9 }, 5.0, &[(0.5, 0.0, 0.8)]),
        ("SFX", Voice::Tone { level: 0.3 }, 0.6, &[(9.0, 0.0, 0.3), (27.0, 0.0, 0.3), (44.0, 0.0, 0.3)]),
    ];
    for (name, voice, seconds, placements) in lanes {
        let mut track = Track::new(name);
        if let Some(source) = generate(voice, seconds, 2) {
            track.clips = placements.iter().map(|(at, i, o)| clip(&source, *at, *i, *o)).collect();
        }
        session.tracks.push(track);
    }
    session.tracks[2].gain = 0.5;
    session.tracks[2].pan = -0.2;
    session.tracks[3].mute = true;
    session.tracks[1].pan = 0.25;
    session.tracks[0].solo = true;
    session.tracks[0].armed = true;
    s.multi.set_session(session, None);
    s.set_mode(Mode::Multitrack);
    s.multi.cursor = 4 * u64::from(RATE);
    s.toggle_play();
}
