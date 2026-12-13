use crate::sesx::resolve_kept;
use crate::{
    Bus, BusSend, Clip, EffectKind, EffectSettings, Envelope, Fade, FadeShape, Height, ImportNote, ImportedEffect, Join, LoadError, Marker,
    NoisePrint, Peaks, PluginInfo, PluginSlot, PluginState, Point, RACK_OUTPUT_MAX_DB, RACK_OUTPUT_MIN_DB, Rack, Route, Session, Slot,
    Track, WavFormat, db_to_gain, gain_to_db, load, resample, save_wav,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FORMAT: &str = "fm-studio-session";
const VERSION: u32 = 6;
const MAX_CHANNELS: usize = 32;
const PLUGIN_FORMAT: &str = "vst3";
pub(crate) const MAX_RATE: u32 = 768_000;
pub(crate) const BIT_DEPTHS: [u16; 3] = [16, 24, 32];
pub(crate) const MAX_FRAMES: u64 = 1 << 40;
pub(crate) const MAX_ID: u64 = 1 << 53;

#[derive(Debug)]
pub enum SessionError {
    Io(io::Error),
    Parse(String),
    Source { path: PathBuf, error: LoadError },
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionError::Io(e) => write!(f, "could not read or write the session: {e}"),
            SessionError::Parse(e) => write!(f, "the session file is damaged: {e}"),
            SessionError::Source { path, error } => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for SessionError {}

impl From<io::Error> for SessionError {
    fn from(e: io::Error) -> SessionError {
        SessionError::Io(e)
    }
}

#[derive(Deserialize)]
struct HeaderJson {
    format: String,
    version: u32,
}

#[derive(Serialize, Deserialize)]
struct SessionJson {
    format: String,
    version: u32,
    rate: u32,
    channels: usize,
    bit_depth: u16,
    #[serde(default, skip_serializing_if = "is_zero")]
    min_length: u64,
    master_db: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    master_rack: Vec<SlotJson>,
    #[serde(default, skip_serializing_if = "is_unity")]
    master_rack_output_db: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    master_height: Option<f32>,
    #[serde(default, skip_serializing_if = "is_false")]
    master_collapsed: bool,
    sources: Vec<SourceJson>,
    tracks: Vec<TrackJson>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    buses: Vec<BusJson>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    markers: Vec<MarkerJson>,
    #[serde(default, skip_serializing_if = "is_zero")]
    last_slot_id: u64,
}

#[derive(Serialize, Deserialize)]
struct SourceJson {
    path: String,
}

#[derive(Serialize, Deserialize)]
struct TrackJson {
    name: String,
    gain_db: Option<f32>,
    pan: f32,
    mute: bool,
    solo: bool,
    armed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rack: Vec<SlotJson>,
    #[serde(default, skip_serializing_if = "is_unity")]
    rack_output_db: f32,
    clips: Vec<ClipJson>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sends: Vec<SendJson>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    height: Option<f32>,
    #[serde(default, skip_serializing_if = "is_false")]
    collapsed: bool,
}

#[derive(Serialize, Deserialize)]
struct BusJson {
    name: String,
    gain_db: Option<f32>,
    pan: f32,
    mute: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rack: Vec<SlotJson>,
    #[serde(default, skip_serializing_if = "is_unity")]
    rack_output_db: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    height: Option<f32>,
    #[serde(default, skip_serializing_if = "is_false")]
    collapsed: bool,
}

#[derive(Serialize, Deserialize)]
struct SendJson {
    bus: usize,
    level_db: Option<f32>,
    pan: f32,
    pre_fader: bool,
}

#[derive(Serialize, Deserialize)]
struct ClipJson {
    source: Option<usize>,
    offset: u64,
    len: u64,
    at: u64,
    fade_in: FadeJson,
    fade_out: FadeJson,
    gain_db: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    volume: Vec<PointJson>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pan: Vec<PointJson>,
    z: u64,
    head: JoinJson,
    tail: JoinJson,
}

#[derive(Serialize, Deserialize)]
struct JoinJson {
    crossfade: bool,
    asymmetric: bool,
}

impl From<Join> for JoinJson {
    fn from(j: Join) -> JoinJson {
        JoinJson { crossfade: j.crossfade, asymmetric: j.asymmetric }
    }
}

impl From<JoinJson> for Join {
    fn from(j: JoinJson) -> Join {
        Join { crossfade: j.crossfade, asymmetric: j.asymmetric }
    }
}

#[derive(Serialize, Deserialize)]
struct PointJson {
    pos: u64,
    value: f32,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SlotJson {
    id: u64,
    effect: EffectSettings,
    bypass: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    print: Option<PrintJson>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plugin: Option<PluginJson>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    imported: Option<ImportedEffect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preset: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct PluginJson {
    format: String,
    path: PathBuf,
    class_id: String,
    name: String,
    vendor: String,
    version: String,
    latency: u64,
    component: String,
    controller: String,
}

impl PluginJson {
    fn of(slot: &PluginSlot) -> PluginJson {
        let info = slot.info.clone();
        PluginJson {
            format: PLUGIN_FORMAT.into(),
            path: info.path,
            class_id: info.class_id,
            name: info.name,
            vendor: info.vendor,
            version: info.version,
            latency: slot.latency,
            component: STANDARD.encode(&slot.state.component),
            controller: STANDARD.encode(&slot.state.controller),
        }
    }

    fn slot(self) -> Option<PluginSlot> {
        if self.format != PLUGIN_FORMAT {
            return None;
        }
        let state = PluginState { component: STANDARD.decode(&self.component).ok()?, controller: STANDARD.decode(&self.controller).ok()? };
        let info = PluginInfo { path: self.path, class_id: self.class_id, name: self.name, vendor: self.vendor, version: self.version };
        Some(PluginSlot { info, state, latency: self.latency })
    }
}

#[derive(Serialize, Deserialize)]
struct PrintJson {
    rate: u32,
    power: Vec<Vec<f32>>,
}

#[derive(Serialize, Deserialize)]
struct MarkerJson {
    id: u64,
    name: String,
    at: u64,
    len: u64,
}

#[derive(Serialize, Deserialize)]
struct FadeJson {
    len: u64,
    shape: FadeShape,
    skip: u64,
}

impl From<Fade> for FadeJson {
    fn from(f: Fade) -> FadeJson {
        FadeJson { len: f.len, shape: f.shape, skip: f.skip }
    }
}

impl From<FadeJson> for Fade {
    fn from(f: FadeJson) -> Fade {
        Fade { len: f.len, shape: f.shape, skip: f.skip }
    }
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn is_unity(db: &f32) -> bool {
    *db == 0.0
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn sized(px: Option<f32>) -> Option<f32> {
    px.filter(|h| h.is_finite() && *h > 0.0)
}

fn height(px: Option<f32>, collapsed: bool, owner: &str) -> Result<Height, SessionError> {
    if px.is_some() && sized(px).is_none() {
        return Err(SessionError::Parse(format!("{owner} has an invalid height")));
    }
    Ok(Height { px, collapsed })
}

fn to_db(gain: f32) -> Option<f32> {
    Some(gain_to_db(gain)).filter(|db| db.is_finite())
}

fn from_db(db: Option<f32>) -> f32 {
    db.map_or(0.0, db_to_gain)
}

fn finite_pan(pan: f32) -> f32 {
    if pan.is_finite() { pan } else { 0.0 }
}

fn points_json(envelope: &Envelope) -> Vec<PointJson> {
    envelope.points.iter().filter(|p| p.value.is_finite()).map(|p| PointJson { pos: p.pos, value: p.value }).collect()
}

fn finite_settings(settings: &EffectSettings) -> EffectSettings {
    let defaults = EffectSettings::of(settings.kind).values;
    let value = |(i, v): (usize, &f32)| if v.is_finite() { *v } else { defaults.get(i).copied().unwrap_or(0.0) };
    EffectSettings { values: settings.values.iter().enumerate().map(value).collect(), ..settings.clone() }
}

pub(crate) fn rack_json(rack: &Rack) -> Vec<SlotJson> {
    rack.slots
        .iter()
        .map(|s| SlotJson {
            id: s.id,
            effect: finite_settings(&s.settings),
            bypass: s.bypass,
            print: s
                .print
                .as_ref()
                .filter(|p| p.power().iter().flatten().all(|v| v.is_finite()))
                .map(|p| PrintJson { rate: p.rate(), power: p.power().to_vec() }),
            plugin: s.plugin.as_deref().map(PluginJson::of),
            imported: s.imported.as_deref().cloned(),
            preset: s.preset.clone(),
        })
        .collect()
}

fn envelope(points: Vec<PointJson>, track: &str) -> Result<Envelope, SessionError> {
    let ordered = points.windows(2).all(|w| w[0].pos < w[1].pos);
    if !ordered || points.iter().any(|p| !p.value.is_finite()) {
        return Err(SessionError::Parse(format!("an envelope on \"{track}\" is out of order or not a number")));
    }
    Ok(Envelope { points: points.into_iter().map(|p| Point { pos: p.pos, value: p.value }).collect() })
}

pub(crate) fn rack(slots: Vec<SlotJson>, output_db: f32, owner: &str) -> Result<Rack, SessionError> {
    if !(RACK_OUTPUT_MIN_DB..=RACK_OUTPUT_MAX_DB).contains(&output_db) {
        return Err(SessionError::Parse(format!("the rack output gain on {owner} is out of range")));
    }
    let slots = slots
        .into_iter()
        .map(|s| {
            let print = s.print.map(|p| NoisePrint::from_parts(p.rate, p.power).map(Arc::new));
            let is_plugin = s.effect.kind == EffectKind::Plugin;
            let plugin = s.plugin.map(|p| p.slot().map(Arc::new));
            if s.id > MAX_ID
                || print.as_ref().is_some_and(Option::is_none)
                || s.effect.values.iter().any(|v| !v.is_finite())
                || !plugin.as_ref().map_or(!is_plugin, |p| is_plugin && p.is_some())
                || s.imported.is_some() != (s.effect.kind == EffectKind::Imported)
            {
                return Err(SessionError::Parse(format!("an effect on {owner} is damaged")));
            }
            let (print, plugin) = (print.flatten(), plugin.flatten());
            Ok(Slot { id: s.id, settings: s.effect, bypass: s.bypass, print, plugin, imported: s.imported.map(Arc::new), preset: s.preset })
        })
        .collect::<Result<_, _>>()?;
    Ok(Rack { slots, output_db })
}

fn markers(markers: Vec<MarkerJson>) -> Result<Vec<Marker>, SessionError> {
    let mut markers: Vec<Marker> = markers
        .into_iter()
        .map(|m| {
            if m.at.checked_add(m.len).is_none_or(|end| end > MAX_FRAMES) {
                return Err(SessionError::Parse(format!("marker \"{}\" lies past the end of any session", m.name)));
            }
            if m.id > MAX_ID {
                return Err(SessionError::Parse(format!("marker \"{}\" has an id above 2^53", m.name)));
            }
            Ok(Marker { id: m.id, name: m.name, at: m.at, len: m.len })
        })
        .collect::<Result<_, _>>()?;
    markers.sort_by_key(|m| m.id);
    if let Some(w) = markers.windows(2).find(|w| w[0].id == w[1].id) {
        return Err(SessionError::Parse(format!("two markers share id {}", w[0].id)));
    }
    markers.sort_by_key(|m| (m.at, m.id));
    Ok(markers)
}

pub fn write_session(
    session: &Session,
    path: &Path,
    source: &mut dyn FnMut(&Arc<Peaks>) -> io::Result<PathBuf>,
) -> Result<(), SessionError> {
    let path = &std::path::absolute(path)?;
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut seen: Vec<(Arc<Peaks>, usize)> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    let mut tracks = Vec::with_capacity(session.tracks.len());
    for track in &session.tracks {
        let mut clips = Vec::with_capacity(track.clips.len());
        for clip in &track.clips {
            let source = match &clip.source {
                None => None,
                Some(peaks) => Some(match seen.iter().find(|(s, _)| Arc::ptr_eq(s, peaks)) {
                    Some(&(_, i)) => i,
                    None => {
                        let path = stored(&source(peaks)?, dir);
                        let i = paths.iter().position(|p| *p == path).unwrap_or_else(|| {
                            paths.push(path);
                            paths.len() - 1
                        });
                        seen.push((peaks.clone(), i));
                        i
                    }
                }),
            };
            clips.push(ClipJson {
                source,
                offset: clip.offset,
                len: clip.len,
                at: clip.at,
                fade_in: clip.fade_in.into(),
                fade_out: clip.fade_out.into(),
                gain_db: to_db(clip.gain),
                volume: points_json(&clip.volume),
                pan: points_json(&clip.pan),
                z: clip.z,
                head: clip.head.into(),
                tail: clip.tail.into(),
            });
        }
        tracks.push(TrackJson {
            name: track.name.clone(),
            gain_db: to_db(track.gain),
            pan: finite_pan(track.pan),
            mute: track.mute,
            solo: track.solo,
            armed: track.armed,
            rack: rack_json(&track.rack),
            rack_output_db: track.rack.output_db,
            clips,
            output: match track.output {
                Route::Master => None,
                Route::Bus(b) => Some(b),
            },
            sends: track
                .sends
                .iter()
                .map(|s| SendJson { bus: s.bus, level_db: to_db(s.level), pan: finite_pan(s.pan), pre_fader: s.pre_fader })
                .collect(),
            height: sized(track.height.px),
            collapsed: track.height.collapsed,
        });
    }
    let file = SessionJson {
        format: FORMAT.into(),
        version: VERSION,
        rate: session.rate,
        channels: session.channels,
        bit_depth: session.bit_depth,
        min_length: session.min_length,
        master_db: to_db(session.master),
        master_rack: rack_json(&session.master_rack),
        master_rack_output_db: session.master_rack.output_db,
        master_height: sized(session.master_height.px),
        master_collapsed: session.master_height.collapsed,
        sources: paths.into_iter().map(|path| SourceJson { path }).collect(),
        tracks,
        buses: session
            .buses
            .iter()
            .map(|b| BusJson {
                name: b.name.clone(),
                gain_db: to_db(b.gain),
                pan: finite_pan(b.pan),
                mute: b.mute,
                rack: rack_json(&b.rack),
                rack_output_db: b.rack.output_db,
                height: sized(b.height.px),
                collapsed: b.height.collapsed,
            })
            .collect(),
        markers: session.markers.iter().map(|m| MarkerJson { id: m.id, name: m.name.clone(), at: m.at, len: m.len }).collect(),
        last_slot_id: session.last_slot_id,
    };
    let json = serde_json::to_vec_pretty(&file).map_err(|e| SessionError::Io(io::Error::other(e)))?;
    write_atomic(path, &json)?;
    Ok(())
}

pub fn save_session(session: &Session, path: &Path) -> Result<(), SessionError> {
    let path = &std::path::absolute(path)?;
    let dir = path.parent().unwrap_or(Path::new(""));
    let stem = path.file_stem().map_or_else(Default::default, |s| s.to_string_lossy().into_owned());
    let track_of = |peaks: &Arc<Peaks>| {
        session
            .tracks
            .iter()
            .find(|t| t.clips.iter().any(|c| c.source.as_ref().is_some_and(|s| Arc::ptr_eq(s, peaks))))
            .map_or("", |t| t.name.as_str())
    };
    write_session(session, path, &mut |peaks| origin(peaks, dir, &stem, track_of(peaks)))
}

fn origin(peaks: &Arc<Peaks>, dir: &Path, stem: &str, track: &str) -> io::Result<PathBuf> {
    let data = peaks.data();
    if let Some(origin) = data.origin.current() {
        return Ok(origin);
    }
    let folder = dir.join(format!("{stem} Recorded"));
    std::fs::create_dir_all(&folder)?;
    let name: String = track.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    let target = (1..)
        .map(|n| folder.join(format!("{name}_{n}.wav")))
        .find(|p| !p.exists())
        .ok_or_else(|| io::Error::other("no free file name for the recording"))?;
    save_wav(&Session::single(peaks.clone(), name), WavFormat::Float32, &target)?;
    data.origin.set(target.clone());
    Ok(target)
}

fn stored(origin: &Path, dir: &Path) -> String {
    match origin.strip_prefix(dir) {
        Ok(relative) if !dir.as_os_str().is_empty() => {
            relative.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
        }
        _ => origin.to_string_lossy().into_owned(),
    }
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path.file_name().map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
    let tmp = path.with_file_name(format!(".{name}.fm-studio-tmp"));
    let result =
        File::create(&tmp).and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all())).and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        match std::fs::remove_file(&tmp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                log::warn!("could not remove {}: {e}", tmp.display())
            }
            _ => {}
        }
    }
    result
}

pub fn load_session(path: &Path) -> Result<Session, SessionError> {
    load_session_with_notes(path).map(|loaded| loaded.session)
}

pub struct Opened {
    pub session: Session,
    pub notes: Vec<ImportNote>,
    pub resolved: usize,
}

pub fn load_session_with_notes(path: &Path) -> Result<Opened, SessionError> {
    let mut session = read_session(path)?;
    let mut notes = Vec::new();
    let resolved = resolve_kept(&mut session, &mut notes);
    Ok(Opened { session, notes, resolved })
}

fn read_session(path: &Path) -> Result<Session, SessionError> {
    let path = &std::path::absolute(path)?;
    let bytes = std::fs::read(path)?;
    let header: HeaderJson = serde_json::from_slice(&bytes).map_err(|e| SessionError::Parse(e.to_string()))?;
    if header.format != FORMAT {
        return Err(SessionError::Parse(format!("not a session file (format \"{}\")", header.format)));
    }
    if header.version != VERSION {
        return Err(SessionError::Parse(format!("version {} is not supported", header.version)));
    }
    let file: SessionJson = serde_json::from_slice(&bytes).map_err(|e| SessionError::Parse(e.to_string()))?;
    if !(1..=MAX_CHANNELS).contains(&file.channels) {
        return Err(SessionError::Parse(format!("{} channels (1 to {MAX_CHANNELS} are supported)", file.channels)));
    }
    if !(1..=MAX_RATE).contains(&file.rate) {
        return Err(SessionError::Parse(format!("a rate of {} Hz (1 to {MAX_RATE} Hz are supported)", file.rate)));
    }
    if !BIT_DEPTHS.contains(&file.bit_depth) {
        return Err(SessionError::Parse(format!("a bit depth of {} (16, 24 or 32 are supported)", file.bit_depth)));
    }
    if file.min_length > MAX_FRAMES {
        return Err(SessionError::Parse("the session length is past 2^40 frames".into()));
    }
    if file.last_slot_id > MAX_ID {
        return Err(SessionError::Parse("the last effect id is above 2^53".into()));
    }
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut decoded: Vec<(PathBuf, Arc<Peaks>)> = Vec::new();
    let mut sources = Vec::with_capacity(file.sources.len());
    for source in &file.sources {
        let full = dir.join(&source.path);
        let peaks = match decoded.iter().find(|(p, _)| *p == full) {
            Some((_, peaks)) => peaks.clone(),
            None => {
                let peaks = Arc::new(load(&full).map_err(|error| SessionError::Source { path: full.clone(), error })?);
                let peaks = resample(&peaks, file.rate)?;
                decoded.push((full, peaks.clone()));
                peaks
            }
        };
        sources.push(peaks);
    }
    let count = file.buses.len();
    let tracks: Vec<Track> = file.tracks.into_iter().map(|t| track(t, &sources, count)).collect::<Result<_, _>>()?;
    let buses: Vec<Bus> = file.buses.into_iter().map(bus).collect::<Result<_, _>>()?;
    let master_rack = rack(file.master_rack, file.master_rack_output_db, "the master")?;
    let master_height = height(file.master_height, file.master_collapsed, "the master")?;
    let racks = tracks.iter().map(|t| &t.rack).chain(buses.iter().map(|b| &b.rack)).chain([&master_rack]);
    let mut ids: Vec<u64> = racks.flat_map(|r| r.slots.iter().map(|s| s.id)).collect();
    ids.sort_unstable();
    if let Some(w) = ids.windows(2).find(|w| w[0] == w[1]) {
        return Err(SessionError::Parse(format!("two effects share id {}", w[0])));
    }
    Ok(Session {
        tracks,
        buses,
        master: from_db(file.master_db),
        master_rack,
        master_height,
        markers: markers(file.markers)?,
        last_slot_id: file.last_slot_id,
        bit_depth: file.bit_depth,
        min_length: file.min_length,
        ..Session::multitrack(file.rate, file.channels)
    })
}

fn bus(b: BusJson) -> Result<Bus, SessionError> {
    let owner = format!("\"{}\"", b.name);
    let rack = rack(b.rack, b.rack_output_db, &owner)?;
    let height = height(b.height, b.collapsed, &owner)?;
    Ok(Bus { gain: from_db(b.gain_db), pan: b.pan.clamp(-1.0, 1.0), mute: b.mute, rack, name: b.name, height })
}

fn track(t: TrackJson, sources: &[Arc<Peaks>], buses: usize) -> Result<Track, SessionError> {
    let mut clips = t
        .clips
        .into_iter()
        .map(|c| {
            let source = c
                .source
                .map(|i| sources.get(i).cloned().ok_or_else(|| SessionError::Parse(format!("clip uses missing source {i}"))))
                .transpose()?;
            let frames = source.as_ref().map_or(u64::MAX, |s| s.data().frames() as u64);
            if c.len == 0
                || c.offset.checked_add(c.len).is_none_or(|end| end > frames)
                || c.at.checked_add(c.len).is_none_or(|end| end > MAX_FRAMES)
            {
                return Err(SessionError::Parse(format!("a clip on \"{}\" lies outside its source", t.name)));
            }
            let (fade_in, fade_out) = (Fade::from(c.fade_in), Fade::from(c.fade_out));
            if [&fade_in, &fade_out].iter().any(|f| f.len > MAX_FRAMES || (f.skip > 0 && f.skip >= f.len)) {
                return Err(SessionError::Parse(format!("a fade on \"{}\" skips its whole curve", t.name)));
            }
            Ok(Clip {
                source,
                offset: c.offset,
                len: c.len,
                at: c.at,
                fade_in,
                fade_out,
                gain: from_db(c.gain_db),
                volume: envelope(c.volume, &t.name)?,
                pan: envelope(c.pan, &t.name)?,
                z: c.z,
                head: c.head.into(),
                tail: c.tail.into(),
            })
        })
        .collect::<Result<Vec<Clip>, SessionError>>()?;
    clips.sort_by_key(|c| c.at);
    let owner = format!("\"{}\"", t.name);
    let rack = rack(t.rack, t.rack_output_db, &owner)?;
    let height = height(t.height, t.collapsed, &owner)?;
    let missing = || SessionError::Parse(format!("\"{}\" feeds a bus that is not in the session", t.name));
    let output = match t.output {
        None => Route::Master,
        Some(b) if b < buses => Route::Bus(b),
        Some(_) => return Err(missing()),
    };
    let sends = t
        .sends
        .into_iter()
        .map(|s| {
            let send = BusSend { bus: s.bus, level: from_db(s.level_db), pan: s.pan.clamp(-1.0, 1.0), pre_fader: s.pre_fader };
            if s.bus < buses { Ok(send) } else { Err(missing()) }
        })
        .collect::<Result<_, _>>()?;
    Ok(Track {
        name: t.name,
        clips,
        gain: from_db(t.gain_db),
        pan: t.pan.clamp(-1.0, 1.0),
        mute: t.mute,
        solo: t.solo,
        armed: t.armed,
        rack,
        output,
        sends,
        height,
    })
}

#[cfg(test)]
#[path = "session_file_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mixdown_tests.rs"]
mod mixdown_tests;
