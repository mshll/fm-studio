use crate::app::{Announce, AudioMode, Mode, State};
use crate::dialog::{Dialog, Kind, Values};
use crate::favorites;
use crate::multi::envelope_edit::Line;
use crate::multi::{PointRef, Stats};
use crate::plugin_window;
use crate::plugins::{self, Entry, Status};
use crate::recovery;
use crate::settings::Favorite;
use crate::sheet;
use crate::spectral::{Marquee, Tool};
use fm_studio_engine::{
    Band, BatchProgress, Chain, Clip, Duck, Edge, Envelope, Fade, FadeShape, Height, PeakBuilder, Peaks, PluginError, PluginInfo,
    PluginParameter, PluginSlot, RackTarget, SampleWriter, Session, Span, Track, auto_duck,
};
use std::f32::consts::TAU;
use std::path::PathBuf;
use std::sync::Arc;

type Scene = (&'static str, fn(&mut State));
type Lane = (&'static str, Voice, f32, &'static [(f32, f32, f32)]);

pub const SCENES: &[Scene] = &[
    ("record", record),
    ("record-resample", record_resample),
    ("effect", effect),
    ("eq-rack", eq_rack),
    ("eq-rack-voice", eq_rack_voice),
    ("delay-rack", delay_rack),
    ("reverb-rack", reverb_rack),
    ("dynamics-rack", dynamics_rack),
    ("dynamics-processing-rack", dynamics_processing_rack),
    ("dynamics-processing-settings", dynamics_processing_settings),
    ("multiband-rack", multiband_rack),
    ("deesser-rack", deesser_rack),
    ("dereverb-rack", dereverb_rack),
    ("mastering-rack", mastering_rack),
    ("amplify-rack", amplify_rack),
    ("compressor-rack", compressor_rack),
    ("limiter-rack", limiter_rack),
    ("hum-rack", hum_rack),
    ("multitrack", multitrack),
    ("multitrack-tall", multitrack_tall),
    ("multitrack-collapsed", multitrack_collapsed),
    ("multitrack-crossfades", multitrack_crossfades),
    ("mixing", mixing),
    ("mixing-rack", mixing_rack),
    ("mixing-rack-plugins", mixing_rack_plugins),
    ("mixing-rack-preset-name", mixing_rack_preset_name),
    ("mixing-rack-factory-preset", mixing_rack_factory_preset),
    ("mixing-rack-smashed", mixing_rack_smashed),
    ("plugin-window", plugin_window),
    ("plugin-window-save", plugin_window_save),
    ("plugin-window-params", plugin_window_params),
    ("mixing-envelope", mixing_envelope),
    ("auto-duck", auto_duck_sheet),
    ("markers-wave", markers_wave),
    ("waveform-amplitude", waveform_amplitude),
    ("meters-wave", meters_wave),
    ("meters-multi", meters_multi),
    ("spectral-marquee", spectral_marquee),
    ("favorites", favorites_sheet),
    ("preferences-plugins", preferences_plugins),
    ("preferences-scanning", preferences_scanning),
    ("export", export_sheet),
    ("batch", batch_sheet),
    ("batch-running", batch_running),
    ("crash-edit", crash_edit),
    ("crash-record", crash_record),
    ("crash-landed", crash_landed),
    ("crash-recover", crash_recover),
    ("status-selection", status_selection),
    ("status-busy", status_busy),
    ("status-multitrack-selection", status_multitrack_selection),
    ("status-template", status_template),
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
    let mut session = Session::multitrack(CD_RATE, 2);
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

fn crash_landed(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let Some(bed) = generate(Voice::Speech { pitch: 122.0, seed: 7 }, 3.0, 2) else { return };
    s.load_generated("Crash landed.wav", bed);
    s.cursor = frames(3.0);
    s.record();
    s.announce = Some(Announce::Landed);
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
    dialog.params[4].set(2.5);
    dialog.params[7].set(-4.0);
    dialog.params[8].set(1.4);
    dialog.params[13].set(3.0);
    dialog.bands_on[7] = false;
    s.dialog = Some(dialog);
}

fn open_slot(s: &mut State, values: Values) {
    open_slot_on(s, RackTarget::Track(0), values);
}

fn open_slot_on(s: &mut State, target: RackTarget, values: Values) {
    s.audio = AudioMode::Simulated;
    let mut session = show();
    session.tracks[0].name = "Voice Over".into();
    let Some(id) = session.insert_slot(target, 0, values, None) else { return };
    s.multi.set_session(session, None);
    s.set_mode(Mode::Multitrack);
    crate::multi::edit_effect(s, target, id);
}

fn limiter_rack(s: &mut State) {
    let mut values = tuned(Kind::Limiter, &[(0, -1.0), (2, 12.0), (3, 200.0)]);
    values.choice = 1;
    open_slot(s, values);
}

fn eq_rack(s: &mut State) {
    open_slot(s, Values::of(Kind::Eq));
}

fn delay_rack(s: &mut State) {
    open_slot(s, tuned(Kind::Delay, &[(0, 500.0), (2, 64.1), (3, 205.1), (5, 50.6)]));
}

fn reverb_rack(s: &mut State) {
    let preset = [(0, 300.0), (1, 4000.0), (2, 60.25), (3, 85.0), (4, 70.0), (5, 100.0), (6, 6992.6), (7, 20.0), (9, 60.0), (10, 40.0)];
    open_slot(s, tuned(Kind::Reverb, &preset));
}

fn eq_rack_voice(s: &mut State) {
    let mut values = tuned(
        Kind::Eq,
        &[
            (0, 60.0),
            (1, 24.0),
            (3, 100.0),
            (4, 4.0),
            (5, 2.0),
            (6, 160.0),
            (7, -2.0),
            (8, 1.4),
            (9, 420.0),
            (10, -4.5),
            (12, 1_500.0),
            (13, 1.5),
            (15, 4_000.0),
            (16, 3.0),
            (17, 1.2),
            (18, 9_000.0),
            (19, 2.0),
            (21, 6_000.0),
            (22, 3.0),
            (24, 15_000.0),
            (25, 12.0),
            (27, -0.7),
        ],
    );
    values.bands_on[0] = true;
    values.bands_on[8] = true;
    open_slot(s, values);
}

fn dynamics_rack(s: &mut State) {
    let mut values = tuned(Kind::Dynamics, &[(0, -45.0), (4, -18.0), (5, 3.0), (8, 2.0)]);
    values.bands_on[0] = true;
    values.bands_on[1] = true;
    open_slot(s, values);
}

fn dynamics_processing_rack(s: &mut State) {
    let preset = [(0, 15.0776), (1, 83.893), (2, 0.5), (3, 90.026), (17, -25.0), (18, -25.0), (19, 0.0), (20, -25.0)];
    open_slot(s, tuned(Kind::DynamicsProcessing, &preset));
}

fn dynamics_processing_settings(s: &mut State) {
    dynamics_processing_rack(s);
    if let Some(d) = &mut s.dialog {
        d.tab = 1;
    }
}

fn multiband_rack(s: &mut State) {
    let thresholds = [-22.0, -22.0, -22.0, -30.0];
    let ratios = [2.3, 2.6, 2.6, 3.0];
    let attacks = [2.0, 3.0, 2.5, 3.0];
    let bands = (0..4).flat_map(|b| [(4 + 5 * b, thresholds[b]), (5 + 5 * b, ratios[b]), (6 + 5 * b, attacks[b])]);
    let limiter = [(24, -6.0), (25, -1.0), (26, 2.0), (27, 500.0)];
    let changes: Vec<(usize, f32)> = bands.chain(limiter).collect();
    open_slot(s, tuned(Kind::Multiband, &changes));
}

fn deesser_rack(s: &mut State) {
    open_slot(s, tuned(Kind::DeEsser, &[(0, -26.3), (1, 6828.4), (2, 6744.4)]));
}

fn dereverb_rack(s: &mut State) {
    let mut values = tuned(Kind::DeReverb, &[(0, 15.41)]);
    values.choice = 1;
    open_slot(s, values);
}

fn mastering_rack(s: &mut State) {
    let preset = [
        (0, 30.0),
        (2, 12.0),
        (3, 617.0),
        (4, 2.8),
        (5, 0.9),
        (6, 8747.0),
        (7, -1.1),
        (8, 12.0),
        (9, 25.0),
        (10, 25.0),
        (11, 60.0),
        (12, 45.0),
    ];
    let mut values = tuned(Kind::Mastering, &preset);
    values.choice = 1;
    values.bands_on[..3].copy_from_slice(&[false, true, true]);
    open_slot_on(s, RackTarget::Master, values);
}

fn amplify_rack(s: &mut State) {
    open_slot(s, Values::of(Kind::Amplify));
}

fn compressor_rack(s: &mut State) {
    open_slot(s, Values::of(Kind::Compressor));
}

fn hum_rack(s: &mut State) {
    open_slot(s, Values::of(Kind::Hum));
}

fn clip(source: &Arc<Peaks>, at: f32, fade_in: f32, fade_out: f32) -> Clip {
    let mut c = Clip::whole(source.clone(), (at * RATE as f32) as u64);
    c.fade_in = Fade { len: (fade_in * RATE as f32) as u64, shape: FadeShape::SCurve, skip: 0 };
    c.fade_out = Fade { len: (fade_out * RATE as f32) as u64, shape: FadeShape::Logarithmic, skip: 0 };
    c
}

const SHOW: [Lane; 8] = [
    ("Host", Voice::Speech { pitch: 120.0, seed: 1 }, 14.0, &[(2.0, 0.0, 0.0), (34.0, 0.0, 0.5)]),
    ("Guest", Voice::Speech { pitch: 190.0, seed: 4 }, 16.0, &[(16.5, 0.0, 0.0), (49.0, 0.2, 1.0)]),
    ("Music bed", Voice::Music { root: 220.0 }, 20.0, &[(0.0, 2.5, 4.0), (46.0, 3.0, 6.0)]),
    ("Room tone", Voice::Tone { level: 0.01 }, 60.0, &[(0.0, 1.0, 1.0)]),
    ("Stinger", Voice::Music { root: 330.0 }, 3.0, &[(14.5, 0.0, 1.5), (31.5, 0.0, 1.5)]),
    ("Ad read", Voice::Speech { pitch: 140.0, seed: 7 }, 12.0, &[(21.0, 0.3, 0.3)]),
    ("Intro VO", Voice::Speech { pitch: 105.0, seed: 9 }, 5.0, &[(0.5, 0.0, 0.8)]),
    ("SFX", Voice::Tone { level: 0.3 }, 0.6, &[(9.0, 0.0, 0.3), (27.0, 0.0, 0.3), (44.0, 0.0, 0.3)]),
];

fn show() -> Session {
    let mut session = Session::multitrack(RATE, 2);
    for (name, voice, seconds, placements) in SHOW {
        let mut track = Track::new(name);
        if let Some(source) = generate(voice, seconds, 2) {
            track.clips = placements.iter().map(|(at, i, o)| clip(&source, *at, *i, *o)).collect();
        }
        session.tracks.push(track);
    }
    session
}

fn multitrack(s: &mut State) {
    multitrack_shaped(s, Height::default());
}

fn multitrack_tall(s: &mut State) {
    multitrack_shaped(s, Height { px: Some(220.0), collapsed: false });
}

fn multitrack_collapsed(s: &mut State) {
    multitrack_shaped(s, Height { px: None, collapsed: true });
}

fn multitrack_shaped(s: &mut State, guest: Height) {
    s.audio = AudioMode::Simulated;
    let mut session = show();
    session.tracks[1].height = guest;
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

fn multitrack_crossfades(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let mut session = Session::multitrack(RATE, 2);
    let lanes: [(&str, Voice, f32, Voice, f32, f32); 3] = [
        ("Host", Voice::Speech { pitch: 120.0, seed: 1 }, 10.0, Voice::Speech { pitch: 140.0, seed: 7 }, 7.0, 6.0),
        ("Music bed", Voice::Music { root: 220.0 }, 12.0, Voice::Music { root: 330.0 }, 8.5, 7.5),
        ("Guest", Voice::Speech { pitch: 190.0, seed: 4 }, 16.0, Voice::Tone { level: 0.3 }, 5.0, 3.0),
    ];
    for (t, (name, back, back_len, front, at, front_len)) in lanes.into_iter().enumerate() {
        session.tracks.push(Track::new(name));
        let (Some(back), Some(front)) = (generate(back, back_len, 2), generate(front, front_len, 2)) else { continue };
        session.add_clip(t, Clip::whole(back, frames(0.5)));
        let mut front = Clip::whole(front, frames(at));
        front.set_crossfade(t != 2);
        session.add_clip(t, front);
    }
    session.set_asymmetric(0, 1, Edge::Start, false);
    session.set_fade_shape(0, 1, Edge::Start, FadeShape::Linear);
    s.multi.set_session(session, None);
    s.set_mode(Mode::Multitrack);
    s.multi.selected = Some((0, 1));
    s.multi.cursor = frames(8.0);
}

fn frames(seconds: f32) -> u64 {
    (seconds * RATE as f32) as u64
}

fn envelope(points: &[(f32, f32)]) -> Envelope {
    let mut env = Envelope::default();
    for &(at, value) in points {
        env.insert(frames(at), value);
    }
    env
}

fn tuned(kind: Kind, changes: &[(usize, f32)]) -> Values {
    let mut values = Values::of(kind);
    for &(i, v) in changes {
        if let Some(x) = values.values.get_mut(i) {
            *x = v;
        }
    }
    values
}

fn mixed() -> Session {
    let mut session = show();
    for t in 0..session.tracks.len() {
        let target = RackTarget::Track(t);
        session.insert_slot(target, 0, tuned(Kind::Eq, &[(4, 2.0), (7, -3.0), (22, 1.5)]), None);
        session.insert_slot(target, 1, tuned(Kind::Compressor, &[(0, -20.0), (1, 3.0)]), None);
        session.insert_slot(target, 2, tuned(Kind::Limiter, &[(0, -1.0)]), None);
    }
    session.insert_slot(RackTarget::Master, 0, tuned(Kind::Limiter, &[(0, -0.5)]), None);
    session.tracks[0].clips[0].volume = envelope(&[(1.0, 1.0), (1.5, 0.4), (4.5, 0.4), (5.0, 1.0)]);
    session.tracks[0].clips[0].pan = envelope(&[(6.0, 0.0), (8.0, -0.6), (10.0, 0.5)]);
    session.tracks[5].clips[0].volume = envelope(&[(0.0, 0.7), (6.0, 1.2)]);
    session.add_marker(frames(2.0), 0);
    session.add_marker(frames(16.5), 0);
    let ad = session.add_marker(frames(21.0), frames(12.0));
    session.rename_marker(ad, "Ad break");
    auto_duck(&session, 2, 0, &Duck::default())
}

fn mixing(s: &mut State) {
    s.audio = AudioMode::Simulated;
    s.multi.set_session(mixed(), None);
    s.set_mode(Mode::Multitrack);
    s.multi.cursor = frames(4.0);
    s.multi.stats = Some(Stats(None));
    s.toggle_play();
}

fn auto_duck_sheet(s: &mut State) {
    s.audio = AudioMode::Simulated;
    s.multi.set_session(show(), None);
    s.set_mode(Mode::Multitrack);
    s.multi.viewport.width = 1068.0;
    s.multi.fit();
    crate::multi::open_duck(s, 2);
}

fn mixing_rack(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let mut session = mixed();
    if let Some(slot) = session.tracks[0].rack.slots.get_mut(1) {
        slot.bypass = true;
    }
    s.multi.set_session(session, None);
    s.set_mode(Mode::Multitrack);
    s.multi.rack = Some(RackTarget::Track(0));
    s.multi.viewport.width = 798.0;
    s.multi.fit();
    s.multi.selected = Some((0, 0));
    s.multi.cursor = frames(4.0);
}

fn mixing_rack_factory_preset(s: &mut State) {
    rack_with_factory_preset(s, "Radio Announcer Voice");
}

fn mixing_rack_smashed(s: &mut State) {
    rack_with_factory_preset(s, "Smashed Dynamics");
}

fn rack_with_factory_preset(s: &mut State, name: &str) {
    mixing_rack(s);
    let picked = crate::rack_presets::menu(s).entries().iter().find_map(|e| match e {
        rune::PopupEntry::Item(item) if item.title() == name => Some(item.id().to_string()),
        _ => None,
    });
    if let Some(id) = picked {
        crate::rack_presets::pick(s, RackTarget::Track(0), &id, |_, _| false);
    }
}

fn mixing_rack_preset_name(s: &mut State) {
    mixing_rack(s);
    s.multi.rack_naming = Some((RackTarget::Track(0), rune::TextEdit::new("Voice Over")));
}

fn mixing_rack_plugins(s: &mut State) {
    s.audio = AudioMode::Simulated;
    s.set_mode(Mode::Multitrack);
    let mut session = mixed();
    let target = RackTarget::Track(0);
    let plugin = |name: &str| {
        let path = PathBuf::from(format!("VST3/{name}.vst3"));
        let info = PluginInfo { path, class_id: "0".repeat(32), name: name.into(), vendor: String::new(), version: "1.0".into() };
        PluginSlot { info, state: Default::default(), latency: 0 }
    };
    let ids = [plugin("Room Reverb"), plugin("De-Esser")].map(|p| (p.info.path.clone(), session.insert_plugin(target, 2, p)));
    s.multi.set_session(session, None);
    let [(reverb, Some(reverb_id)), (esser, Some(esser_id))] = ids else { return };
    s.plugins.mark(reverb_id, &reverb, Status::Live);
    s.plugins.mark(esser_id, &esser, plugins::failed(&PluginError::Missing(esser.clone())));
    s.multi.rack = Some(target);
    s.multi.viewport.width = 798.0;
    s.multi.fit();
    s.multi.selected = Some((0, 0));
    s.multi.cursor = frames(4.0);
}

fn plugin_window(s: &mut State) {
    mixing_rack_plugins(s);
    open_reverb(s, false);
}

fn plugin_window_save(s: &mut State) {
    mixing_rack_plugins(s);
    if let Some(id) = open_reverb(s, true) {
        plugin_window::start_naming(s, id);
    }
}

fn plugin_window_params(s: &mut State) {
    mixing_rack_plugins(s);
    let Some(id) = open_reverb(s, false) else { return };
    let param = |id: u32, name: &str, value: f64, text: &str, unit: &str| PluginParameter {
        id,
        name: name.into(),
        unit: unit.into(),
        steps: 0,
        value,
        text: text.into(),
    };
    let params = vec![
        param(0, "Dry Level", 0.8, "80", "%"),
        param(1, "Early Level", 0.1, "10", "%"),
        param(2, "Late Level", 0.2, "20", "%"),
        param(3, "Size", 0.12, "12", "m"),
        param(4, "Width", 1.0, "100", "%"),
        param(5, "Predelay", 0.04, "4", "ms"),
        param(6, "Decay", 0.0, "0.1", "s"),
        param(7, "Diffuse", 0.9, "90", "%"),
        param(8, "Low Cut Frequency Before The Early Reflections Stage", 0.02, "4", "Hz"),
        param(9, "High Cut", 0.8, "16000", "Hz"),
        param(10, "Low Crossover", 0.25, "500", "Hz"),
        param(11, "Low Multiplier", 0.5, "1.30", "x"),
    ];
    plugin_window::show_parameters(s, id, params);
}

fn open_reverb(s: &mut State, bypass: bool) -> Option<u64> {
    let mut session = Session::clone(s.multi.session()?);
    let target = RackTarget::Track(0);
    let id = session.rack(target)?.slots.iter().find(|x| x.plugin.as_ref().is_some_and(|p| p.info.name == "Room Reverb"))?.id;
    session.slot_mut(target, id)?.bypass = bypass;
    let title = format!("Room Reverb - {}", session.tracks[0].name);
    s.multi.set_session(session, None);
    plugin_window::open(s, id, title, false);
    Some(id)
}

fn preferences_plugins(s: &mut State) {
    s.audio = AudioMode::Simulated;
    sheet::open_preferences(s);
    let folders = [r"C:\Program Files\Common Files\VST3", r"C:\Program Files\VSTPlugins", r"D:\Audio\Plugins\Waves"];
    s.sheets.folders = Some(folders.map(PathBuf::from).to_vec());
    let failed = [
        (r"C:\Program Files\Common Files\VST3\Surge XT.vst3", "it is an instrument"),
        (r"C:\Program Files\VSTPlugins\OldVerb.dll", "it is a 32-bit plugin"),
        (r"D:\Audio\Plugins\Waves\WaveShell1-VST3 14.0_x64.vst3", "it did not finish loading within 60 seconds"),
    ];
    for (path, why) in failed {
        s.plugins.remember(Entry { path: PathBuf::from(path), modified: 0, plugins: Vec::new(), failed: Some(why.into()) });
    }
}

fn preferences_scanning(s: &mut State) {
    preferences_plugins(s);
    s.plugins.show_scanning();
}

fn export_sheet(s: &mut State) {
    markers_wave(s);
    sheet::open_export(s);
    s.sheets.export.loudness = 1;
}

fn batch_sheet(s: &mut State) {
    s.audio = AudioMode::Simulated;
    sheet::open_batch(s);
    let b = &mut s.sheets.batch;
    b.inputs = ["Interview 01.wav", "Interview 02.wav", "Interview 03.wav", "Promo read.wav"].map(PathBuf::from).to_vec();
    b.steps = vec![tuned(Kind::Eq, &[]), tuned(Kind::Compressor, &[(0, -24.0)]), tuned(Kind::Normalize, &[])];
    b.folder = Some(PathBuf::from(r"D:\Radio\Processed"));
    s.settings.favorites = vec![Favorite { name: "Voice Over".into(), chain: fm_studio_engine::Chain { steps: b.steps.clone() } }];
}

fn batch_running(s: &mut State) {
    batch_sheet(s);
    s.sheets.batch.run = Some(sheet::Running::shown(BatchProgress { file: 1, files: 4, fraction: 0.4 }, 35));
}

fn mixing_envelope(s: &mut State) {
    s.audio = AudioMode::Simulated;
    s.multi.set_session(mixed(), None);
    s.set_mode(Mode::Multitrack);
    s.multi.viewport.width = 1063.0;
    s.multi.viewport.start = frames(1.5) as f64;
    s.multi.viewport.frames_per_point = frames(12.0) as f64 / 1063.0;
    s.multi.selected = Some((0, 0));
    s.multi.point = Some(PointRef { track: 0, clip: 0, line: Line::Volume, index: 1 });
    s.multi.cursor = frames(6.0);
}

fn markers_wave(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let Some(take) = generate(Voice::Speech { pitch: 125.0, seed: 6 }, 12.0, 2) else { return };
    s.viewport.width = 1280.0;
    s.load_generated("Interview.wav", take);
    let Some(mut session) = s.doc.as_ref().map(|d| Session::clone(d.session())) else { return };
    session.add_marker(frames(1.5), 0);
    let intro = session.add_marker(frames(3.0), frames(3.5));
    session.rename_marker(intro, "Intro");
    session.add_marker(frames(9.0), 0);
    s.commit_markers(session.markers);
}

fn waveform_amplitude(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let Some(take) = generate(Voice::Speech { pitch: 125.0, seed: 6 }, 12.0, 2) else { return };
    s.viewport.width = 1280.0;
    s.load_generated("Interview.wav", take);
    s.amplitude = 2;
}

fn held_level(live: &[rune::Live<f32>; 2], frac: fn(f32) -> f32) {
    for (live, db) in live.iter().zip([-3.0, -14.0]) {
        live.set(1.0 - frac(10f32.powf(db / 20.0)));
    }
}

fn meters_wave(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let Some(take) = generate(Voice::Speech { pitch: 125.0, seed: 6 }, 12.0, 2) else { return };
    s.viewport.width = 1280.0;
    s.load_generated("Interview.wav", take);
    held_level(&s.play_cover, crate::record::meter_frac);
    held_level(&s.rec.cover, crate::record::meter_frac);
}

fn meters_multi(s: &mut State) {
    mixing(s);
    held_level(&s.multi.meter_cover, crate::multi::meter_frac);
}

fn spectral_marquee(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let Some(take) = generate(Voice::Speech { pitch: 125.0, seed: 6 }, 12.0, 2) else { return };
    s.viewport.width = 1280.0;
    s.load_generated("Interview.wav", take);
    s.spectral.toggle();
    s.spectral.tool = Tool::Marquee;
    let span = Span::between(frames(4.0), frames(6.5));
    s.selection = Some(span);
    s.spectral.marquee = Some(Marquee { span, band: Band { low_hz: 1_500.0, high_hz: 6_000.0 } });
}

fn favorites_sheet(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let Some(take) = generate(Voice::Speech { pitch: 125.0, seed: 8 }, 12.0, 2) else { return };
    s.viewport.width = 1280.0;
    s.load_generated("Interview.wav", take);
    let voice = Chain { steps: vec![tuned(Kind::Eq, &[]), tuned(Kind::Compressor, &[(0, -24.0)]), tuned(Kind::Limiter, &[])] };
    let level = Chain { steps: vec![tuned(Kind::Normalize, &[])] };
    s.settings.favorites = vec![Favorite { name: "Radio voice".into(), chain: voice }, Favorite { name: "Level out".into(), chain: level }];
    favorites::open_edit(s);
}

fn status_selection(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let Some(take) = generate_at(192_000, Voice::Speech { pitch: 125.0, seed: 6 }, 12.0, 2) else { return };
    s.load_generated("Friday interview with the mayor, full raw take (final).wav", take);
    if let Some(doc) = s.doc.as_mut() {
        doc.format = Some(fm_studio_engine::WavFormat::Float32);
    }
    s.selection = Some(crate::editor::Selection::between(192_000, 1_152_000));
}

fn status_busy(s: &mut State) {
    status_selection(s);
    s.sheets.exporting = Some(sheet::Exporting::shown("Friday interview with the mayor, full raw take (final).mp3", 42));
    s.fx.running = Some("Parametric Equalizer".into());
    s.error = Some("Could not save \"Friday interview with the mayor.wav\": the disk is full".into());
}

fn status_multitrack_selection(s: &mut State) {
    multitrack(s);
    s.multi.selection = Some(crate::editor::Selection::between(frames(2.0), frames(7.5)));
}

fn status_template(s: &mut State) {
    s.audio = AudioMode::Simulated;
    let mut session = Session::multitrack(CD_RATE, 2);
    session.bit_depth = 16;
    session.min_length = 1_323_000;
    session.tracks = vec![Track::new("Voice Over"), Track::new("Music")];
    s.multi.set_session(session, Some(PathBuf::from("2026.sesx")));
    s.set_mode(Mode::Multitrack);
}
