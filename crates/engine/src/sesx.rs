use crate::rack::{RACK_OUTPUT_MAX_DB, RACK_OUTPUT_MIN_DB};
use crate::session_file::{BIT_DEPTHS, MAX_FRAMES, MAX_RATE};
use crate::sesx_effects::{RackEntry, SlotImport, Unmapped, entry, mapped_effect, named_preset, param};
use crate::{
    Bus, BusSend, Clip, Crossfade, Edge, EffectSettings, Fade, FadeShape, Height, Join, Peaks, RackTarget, Route, Session, SessionError,
    Slot, Track, gain_to_db, load,
};
use roxmltree::{Document, Node, ParsingOptions};
use std::fmt;
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};
use std::sync::Arc;

pub struct Imported {
    pub session: Session,
    pub notes: Vec<ImportNote>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ImportNote {
    MissingFile { path: PathBuf, clips: usize },
    UnreadableFile { path: PathBuf, error: String, clips: usize },
    RateMismatch { path: PathBuf, rate: u32, session: u32, clips: usize },
    Shortened { path: PathBuf, clips: usize },
    MutedClips { track: String, clips: usize },
    TooLate { track: String, clips: usize },
    Unsupported { feature: String, place: String },
    Placeholder { effect: String, place: String, decoded: Option<String> },
    Clamped { effect: String, setting: String, place: String, value: f32, used: f32, unit: String },
}

fn amount(v: f32) -> String {
    if v.abs() < 1.0 { format!("{v:.2}") } else { format!("{v:.1}") }
}

impl fmt::Display for ImportNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportNote::MissingFile { path, clips } => {
                write!(f, "Missing file: {} ({} left out)", path.display(), count(*clips))
            }
            ImportNote::UnreadableFile { path, error, clips } => {
                write!(f, "Unreadable file: {} ({} left out): {error}", path.display(), count(*clips))
            }
            ImportNote::RateMismatch { path, rate, session, clips } => {
                write!(f, "{} is {rate} Hz, the session is {session} Hz ({} left out)", path.display(), count(*clips))
            }
            ImportNote::Shortened { path, clips } => {
                write!(f, "{} is shorter than the session uses ({} cut short or left out)", path.display(), count(*clips))
            }
            ImportNote::MutedClips { track, clips } => write!(f, "{} left out on {track}", count_of("muted", *clips)),
            ImportNote::TooLate { track, clips } => {
                write!(f, "{} left out on {track}: past the end of the supported timeline", count(*clips))
            }
            ImportNote::Unsupported { feature, place } => write!(f, "{feature} not imported ({place})"),
            ImportNote::Placeholder { effect, place, decoded } => {
                write!(f, "{effect} on {place} has no FM Studio equivalent yet: kept in the rack, audio passes through it")?;
                decoded.as_ref().map_or(Ok(()), |d| write!(f, " (Audition settings: {d})"))
            }
            ImportNote::Clamped { effect, setting, place, value, used, unit } => {
                let (used, value) = (amount(*used), amount(*value));
                write!(f, "{effect} {setting} on {place} set to {used}{unit}: Audition's {value}{unit} is past FM Studio's range")
            }
        }
    }
}

fn count(clips: usize) -> String {
    if clips == 1 { "1 clip".into() } else { format!("{clips} clips") }
}

fn count_of(kind: &str, clips: usize) -> String {
    if clips == 1 { format!("1 {kind} clip") } else { format!("{clips} {kind} clips") }
}

struct Mix {
    gain: f32,
    mute: bool,
    pan: f32,
}

struct Raw {
    file: String,
    clip: Clip,
    z: i64,
    link: Link,
}

struct Link {
    id: String,
    head: String,
    tail: String,
}

struct RawTrack {
    track: Track,
    clips: Vec<Raw>,
    effects: RackImport,
}

#[derive(Default)]
struct RackImport {
    entries: Vec<RackEntry>,
    output_db: f32,
}

pub fn import_sesx(path: &Path) -> Result<Imported, SessionError> {
    let path = &std::path::absolute(path)?;
    let text = String::from_utf8(std::fs::read(path)?).map_err(|_| not_a_session())?;
    let options = ParsingOptions { allow_dtd: true, ..ParsingOptions::default() };
    let doc = Document::parse_with_options(text.strip_prefix('\u{feff}').unwrap_or(&text), options)
        .map_err(|e| SessionError::Parse(e.to_string()))?;
    let root = doc.root_element();
    let session = child(root, "session").filter(|_| root.has_tag_name("sesx")).ok_or_else(not_a_session)?;
    let rate = session
        .attribute("sampleRate")
        .and_then(|r| r.parse::<u32>().ok())
        .filter(|r| (1..=MAX_RATE).contains(r))
        .ok_or_else(|| SessionError::Parse("the session has no valid sample rate".into()))?;
    let mut notes = Vec::new();
    let channels = match session.attribute("audioChannelType").unwrap_or("stereo") {
        "mono" => 1,
        "stereo" => 2,
        other => {
            unsupported(&mut notes, format!("{other} channel layout"), "session");
            2
        }
    };
    if child(session, "metronome").is_some_and(|m| m.attribute("enabled") == Some("true")) {
        unsupported(&mut notes, "Metronome", "session");
    }
    let tracks = child(session, "tracks");
    let elements = || tracks.into_iter().flat_map(|t| t.children()).filter(Node::is_element);
    let master = elements().find(|t| t.has_tag_name("masterTrack"));
    let master_id = master.and_then(|m| m.attribute("id"));
    let mut out = Session::multitrack(rate, channels);
    out.min_length = session.attribute("duration").and_then(|d| d.parse::<u64>().ok()).filter(|d| *d <= MAX_FRAMES).unwrap_or(0);
    if let Some(bits) = session.attribute("bitDepth") {
        match bits.parse::<u16>() {
            Ok(depth) if BIT_DEPTHS.contains(&depth) => out.bit_depth = depth,
            _ => unsupported(&mut notes, format!("{bits}-bit sample depth"), "session"),
        }
    }
    let mut master_effects = RackImport::default();
    if let Some(m) = master {
        let mix = levels(m, "Master", "", &mut notes);
        out.master = if mix.mute { 0.0 } else { mix.gain };
        if mix.pan != 0.0 {
            unsupported(&mut notes, "Pan", "Master");
        }
        master_effects = effects(m, "Master", rate, &mut notes);
        out.master_height = height(m);
    }
    let bus_ids: Vec<&str> = elements().filter(|t| t.has_tag_name("busTrack")).map(|t| t.attribute("id").unwrap_or_default()).collect();
    let routes = Routes { master: master_id, buses: &bus_ids, rate };
    let mut raw = Vec::new();
    for t in elements() {
        let name = child(t, "trackParameters").and_then(|p| child(p, "name")).and_then(|n| n.text()).unwrap_or("Track");
        match t.tag_name().name() {
            "audioTrack" => raw.push(audio_track(t, name, &routes, &mut notes)),
            "masterTrack" => {}
            "busTrack" => {
                let (bus, entries) = bus_track(t, name, &routes, &mut notes);
                out.buses.push(bus);
                let target = RackTarget::Bus(out.buses.len() - 1);
                fill(&mut out, target, &entries);
            }
            "videoTrack" if t.attribute("visible") == Some("false") => {}
            "videoTrack" => unsupported(&mut notes, "Video track", name),
            other => unsupported(&mut notes, readable(other), name),
        }
    }
    let mut sources = decode(root, path, rate, &raw, &mut notes);
    for t in raw {
        let mut late = 0;
        let mut clips: Vec<Placed> = Vec::new();
        for r in t.clips {
            let Some(source) = sources.iter_mut().find(|s| s.id == r.file) else { continue };
            let len = r.clip.len;
            if len == 0 {
                continue;
            }
            if r.clip.at.checked_add(len).is_none_or(|end| end > MAX_FRAMES) {
                late += 1;
                continue;
            }
            let fitted = fit(r.clip, source.peaks.clone());
            if fitted.as_ref().is_none_or(|c| c.len < len) {
                source.shortened += 1;
            }
            clips.extend(fitted.map(|clip| Placed { clip, z: r.z, link: r.link }));
        }
        if late > 0 {
            notes.push(ImportNote::TooLate { track: t.track.name.clone(), clips: late });
        }
        out.tracks.push(t.track);
        let track = out.tracks.len() - 1;
        fill(&mut out, RackTarget::Track(track), &t.effects);
        stack(&mut out, track, clips);
    }
    fill(&mut out, RackTarget::Master, &master_effects);
    notes.extend(sources.into_iter().filter(|s| s.shortened > 0).map(|s| ImportNote::Shortened { path: s.path, clips: s.shortened }));
    Ok(Imported { session: out, notes })
}

fn not_a_session() -> SessionError {
    SessionError::Parse("not an Adobe Audition session".into())
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.has_tag_name(name))
}

fn unsupported(notes: &mut Vec<ImportNote>, feature: impl Into<String>, place: &str) {
    let note = ImportNote::Unsupported { feature: feature.into(), place: place.into() };
    if !notes.contains(&note) {
        notes.push(note);
    }
}

fn height(t: Node) -> Height {
    let params = child(t, "trackParameters");
    let px = params.and_then(|p| p.attribute("trackHeight")).and_then(|h| h.parse::<f32>().ok()).filter(|h| h.is_finite() && *h > 0.0);
    Height { px, collapsed: params.is_some_and(|p| p.attribute("trackMinimized") == Some("true")) }
}

fn frames(node: Node, attr: &str) -> u64 {
    node.attribute(attr).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0).map_or(0, |v| v.round() as u64)
}

fn pan(percent: f32) -> f32 {
    (percent / 100.0).clamp(-1.0, 1.0)
}

fn readable(tag: &str) -> String {
    let words: String = tag.chars().flat_map(|c| if c.is_uppercase() { vec![' ', c] } else { vec![c] }).collect();
    capitalized(&words.to_lowercase())
}

fn capitalized(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

fn levels(owner: Node, place: &str, scope: &str, notes: &mut Vec<ImportNote>) -> Mix {
    let mut mix = Mix { gain: 1.0, mute: false, pan: 0.0 };
    let components = owner.descendants().filter(|n| {
        n.has_tag_name("component")
            && n.ancestors()
                .take_while(|a| *a != owner)
                .all(|a| !["audioClip", "sendList", "effectsRack"].iter().any(|tag| a.has_tag_name(*tag)))
    });
    for c in components {
        let kind = c.attribute("componentID").unwrap_or_default();
        let label = match kind {
            "Audition.Fader" => "volume",
            "Audition.Mute" => "mute",
            "Audition.StereoPanner" => "pan",
            _ => c.attribute("name").unwrap_or(kind),
        };
        let automated = c.descendants().any(|n| n.has_tag_name("parameterKeyframe"));
        match kind {
            "Audition.Fader" if automated => mix.gain = 1.0,
            "Audition.Fader" => mix.gain = param(c, 0).unwrap_or(1.0).max(0.0),
            "Audition.Mute" => mix.mute = param(c, 1).is_some_and(|v| v != 0.0),
            "Audition.StereoPanner" => mix.pan = pan(param(c, 0).unwrap_or(0.0)),
            _ if c.attribute("powered") == Some("true") => unsupported(notes, capitalized(&format!("{scope}{label}")), place),
            _ => {}
        }
        if automated {
            unsupported(notes, capitalized(&format!("{scope}{label} automation")), place);
        }
    }
    mix
}

struct Routes<'a> {
    master: Option<&'a str>,
    buses: &'a [&'a str],
    rate: u32,
}

impl Routes<'_> {
    fn output(&self, t: Node, name: &str, notes: &mut Vec<ImportNote>) -> Route {
        let output = child(t, "trackAudioParameters").and_then(|p| child(p, "trackOutput"));
        match output.map(|o| (o.attribute("type").unwrap_or_default(), o.attribute("outputID").unwrap_or_default())) {
            Some(("trackID", id)) if Some(id) != self.master => match self.buses.iter().position(|b| *b == id) {
                Some(b) => Route::Bus(b),
                None => {
                    unsupported(notes, "Output to a missing track", name);
                    Route::Master
                }
            },
            Some(("hardwareOutput", _)) => {
                unsupported(notes, "Direct hardware output", name);
                Route::Master
            }
            _ => Route::Master,
        }
    }

    fn sends(&self, t: Node, name: &str, notes: &mut Vec<ImportNote>) -> Vec<BusSend> {
        let slots = child(t, "sendList").into_iter().flat_map(|l| l.children()).filter(|s| s.has_tag_name("sendSlot"));
        let mut sends = Vec::new();
        for slot in slots {
            let Some(target) = slot.attribute("sendOutputID").filter(|o| *o != "0") else { continue };
            let part = |id| slot.children().find(|c| c.attribute("id") == Some(id));
            let Some(send) = part("sendComponent") else { continue };
            if send.attribute("powered") != Some("true") || param(send, 0) == Some(0.0) {
                continue;
            }
            if send.descendants().any(|n| n.has_tag_name("parameterKeyframe")) {
                unsupported(notes, "Send level automation", name);
            }
            let Some(bus) = self.buses.iter().position(|b| *b == target) else {
                unsupported(notes, "Send to a missing track", name);
                continue;
            };
            sends.push(BusSend {
                bus,
                level: param(send, 1).unwrap_or(1.0).max(0.0),
                pan: pan(part("sendPan").and_then(|p| param(p, 0)).unwrap_or(0.0)),
                pre_fader: slot.attribute("preFader") == Some("true"),
            });
        }
        sends
    }
}

fn effects(t: Node, place: &str, rate: u32, notes: &mut Vec<ImportNote>) -> RackImport {
    let Some(rack) = child(t, "effectsRack") else { return RackImport::default() };
    let slots: Vec<Node> = rack.children().filter(|s| s.has_tag_name("slot")).collect();
    if rack.attribute("preFader") == Some("false") && !slots.is_empty() {
        unsupported(notes, "Post-fader effects rack", place);
    }
    let entries: Vec<RackEntry> = slots.into_iter().filter_map(|s| Some(entry(s, child(s, "component")?, rate))).collect();
    for e in &entries {
        match &e.effect {
            SlotImport::Kept { effect, decoded } => {
                notes.push(ImportNote::Placeholder { effect: effect.name.clone(), place: place.into(), decoded: decoded.clone() })
            }
            SlotImport::Mapped { settings, unmapped } => mapped_notes(settings, unmapped, place, notes),
        }
    }
    RackImport { entries, output_db: rack_output_db(rack, place, notes) }
}

fn rack_level(rack: Node, id: &str) -> Option<f32> {
    rack.children().find(|c| c.has_tag_name("component") && c.attribute("id") == Some(id)).and_then(|c| param(c, 0))
}

fn rack_output_db(rack: Node, place: &str, notes: &mut Vec<ImportNote>) -> f32 {
    if rack_level(rack, "rackInput").is_some_and(|g| g != 1.0) {
        unsupported(notes, "Rack input gain", place);
    }
    if rack_level(rack, "rackMix").is_some_and(|m| m != 0.0) {
        unsupported(notes, "Rack mix", place);
    }
    let Some(gain) = rack_level(rack, "rackOutput") else { return 0.0 };
    let value = gain_to_db(gain.max(0.0));
    let used = value.clamp(RACK_OUTPUT_MIN_DB, RACK_OUTPUT_MAX_DB);
    if used != value {
        let setting = "output gain".into();
        notes.push(ImportNote::Clamped { effect: "Rack".into(), setting, place: place.into(), value, used, unit: " dB".into() });
    }
    used
}

fn mapped_notes(settings: &EffectSettings, unmapped: &[Unmapped], place: &str, notes: &mut Vec<ImportNote>) {
    let effect = settings.kind.name();
    for part in unmapped {
        match part {
            Unmapped::Feature(feature) => unsupported(notes, format!("{effect} {feature}"), place),
            Unmapped::Clamped { setting, unit, value, used } => notes.push(ImportNote::Clamped {
                effect: effect.into(),
                setting: (*setting).into(),
                place: place.into(),
                value: *value,
                used: *used,
                unit: (*unit).into(),
            }),
        }
    }
}

pub(crate) fn resolve_kept(session: &mut Session, notes: &mut Vec<ImportNote>) -> usize {
    let rate = session.rate;
    let tracks = session.tracks.iter_mut().map(|t| (t.name.as_str(), &mut t.rack));
    let buses = session.buses.iter_mut().map(|b| (b.name.as_str(), &mut b.rack));
    let mut resolved = 0;
    for (place, rack) in tracks.chain(buses).chain([("Master", &mut session.master_rack)]) {
        for slot in &mut rack.slots {
            resolved += usize::from(resolve(slot, place, rate, notes));
        }
    }
    resolved
}

fn resolve(slot: &mut Slot, place: &str, rate: u32, notes: &mut Vec<ImportNote>) -> bool {
    let Some(kept) = &slot.imported else { return false };
    let Ok(doc) = Document::parse(&kept.component) else { return false };
    let Some(SlotImport::Mapped { settings, unmapped }) = mapped_effect(doc.root_element(), rate) else { return false };
    mapped_notes(&settings, &unmapped, place, notes);
    slot.settings = settings;
    slot.preset = named_preset(&kept.preset);
    slot.imported = None;
    true
}

fn fill(session: &mut Session, target: RackTarget, rack: &RackImport) {
    if let Some(r) = session.rack_mut(target) {
        r.output_db = rack.output_db;
    }
    for e in &rack.entries {
        let index = session.rack(target).map_or(0, |r| r.slots.len());
        let id = match &e.effect {
            SlotImport::Mapped { settings, .. } => session.insert_slot(target, index, settings.clone(), None),
            SlotImport::Kept { effect, .. } => session.insert_imported(target, index, effect.clone()),
        };
        if let Some(slot) = id.and_then(|id| session.slot_mut(target, id)) {
            slot.bypass = !e.on;
            slot.preset = e.preset.clone();
        }
    }
}

fn bus_track(t: Node, name: &str, routes: &Routes, notes: &mut Vec<ImportNote>) -> (Bus, RackImport) {
    let mix = levels(t, name, "", notes);
    if routes.output(t, name, notes) != Route::Master {
        unsupported(notes, "Routing a bus to a bus", name);
    }
    if !routes.sends(t, name, notes).is_empty() {
        unsupported(notes, "Send from a bus", name);
    }
    if child(t, "trackAudioParameters").is_some_and(|p| p.attribute("solo") == Some("true")) {
        unsupported(notes, "Solo on a bus", name);
    }
    let entries = effects(t, name, routes.rate, notes);
    let mut bus = Bus::new(name);
    bus.gain = mix.gain;
    bus.pan = mix.pan;
    bus.mute = mix.mute;
    bus.height = height(t);
    (bus, entries)
}

fn audio_track(t: Node, name: &str, routes: &Routes, notes: &mut Vec<ImportNote>) -> RawTrack {
    let mix = levels(t, name, "", notes);
    let params = child(t, "trackAudioParameters");
    let mut track = Track::new(name);
    track.output = routes.output(t, name, notes);
    track.sends = routes.sends(t, name, notes);
    let effects = effects(t, name, routes.rate, notes);
    track.gain = mix.gain;
    track.pan = mix.pan;
    track.mute = mix.mute;
    track.solo = params.is_some_and(|p| p.attribute("solo") == Some("true"));
    track.height = height(t);
    let mut clips = Vec::new();
    let mut muted = 0;
    for c in t.children().filter(|c| c.has_tag_name("audioClip")) {
        let clip_mix = levels(c, name, "clip ", notes);
        if clip_mix.pan != 0.0 {
            unsupported(notes, "Clip pan", name);
        }
        if clip_mix.mute {
            muted += 1;
            continue;
        }
        if c.attribute("looped") == Some("true") {
            unsupported(notes, "Looped clip", name);
        }
        let at = frames(c, "startPoint");
        let (fade_in, fade_out) = (child(c, "fadeIn"), child(c, "fadeOut"));
        let crossfade = c.attribute("clipAutoCrossfade") != Some("false");
        let join = |fade: Option<Node>| Join {
            crossfade,
            asymmetric: fade.and_then(|f| f.attribute("crossFadeLinkType")).is_none_or(|l| l.contains("Asymmetric")),
        };
        let clip = Clip {
            source: None,
            offset: frames(c, "sourceInPoint"),
            len: frames(c, "endPoint").saturating_sub(at),
            at,
            fade_in: fade(fade_in, name, notes),
            fade_out: fade(fade_out, name, notes),
            gain: clip_mix.gain,
            head: join(fade_in),
            tail: join(fade_out),
            ..Clip::silence(0, 0)
        };
        let z = c.attribute("zOrder").and_then(|z| z.parse().ok()).unwrap_or(0);
        let attr = |name| c.attribute(name).unwrap_or_default().to_string();
        let link = Link { id: attr("id"), head: attr("crossFadeHeadClipID"), tail: attr("crossFadeTailClipID") };
        clips.push(Raw { file: c.attribute("fileID").unwrap_or_default().to_string(), clip, z, link });
    }
    if muted > 0 {
        notes.push(ImportNote::MutedClips { track: name.into(), clips: muted });
    }
    RawTrack { track, clips, effects }
}

fn fade(node: Option<Node>, place: &str, notes: &mut Vec<ImportNote>) -> Fade {
    let Some(node) = node else { return Fade::CLIP };
    let len = frames(node, "endPoint").saturating_sub(frames(node, "startPoint"));
    let shape = match node.attribute("type").unwrap_or_default() {
        "cosine" => FadeShape::SCurve,
        "log" => FadeShape::Logarithmic,
        "" | "lin" | "linear" => FadeShape::Linear,
        other => {
            unsupported(notes, format!("{} fade shape", capitalized(other)), place);
            FadeShape::Linear
        }
    };
    Fade { len, shape, skip: 0 }
}

fn native(path: &str) -> PathBuf {
    PathBuf::from(path.replace(['\\', '/'], MAIN_SEPARATOR_STR))
}

struct Source {
    id: String,
    path: PathBuf,
    peaks: Arc<Peaks>,
    shortened: usize,
}

fn decode(root: Node, path: &Path, rate: u32, tracks: &[RawTrack], notes: &mut Vec<ImportNote>) -> Vec<Source> {
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut used: Vec<(&str, usize)> = Vec::new();
    for r in tracks.iter().flat_map(|t| &t.clips) {
        match used.iter_mut().find(|(id, _)| *id == r.file) {
            Some((_, n)) => *n += 1,
            None => used.push((&r.file, 1)),
        }
    }
    let files: Vec<Node> = child(root, "files").into_iter().flat_map(|f| f.children()).filter(|f| f.has_tag_name("file")).collect();
    let mut sources = Vec::new();
    for (id, clips) in used {
        let file = files.iter().find(|f| f.attribute("id") == Some(id));
        let written = |attr| file.and_then(|f| f.attribute(attr)).filter(|p: &&str| !p.is_empty());
        let (relative, absolute) = (written("relativePath"), written("absolutePath"));
        let path = PathBuf::from(absolute.or(relative).map_or_else(|| format!("file {id}"), str::to_string));
        let candidates = [relative.map(|p| dir.join(native(p))), absolute.map(native)];
        let Some(found) = candidates.iter().flatten().find(|p| p.is_file()) else {
            notes.push(ImportNote::MissingFile { path, clips });
            continue;
        };
        match load(found) {
            Ok(peaks) if peaks.data().rate != rate => {
                notes.push(ImportNote::RateMismatch { path, rate: peaks.data().rate, session: rate, clips })
            }
            Ok(peaks) => sources.push(Source { id: id.to_string(), path, peaks: Arc::new(peaks), shortened: 0 }),
            Err(e) => notes.push(ImportNote::UnreadableFile { path, error: e.to_string(), clips }),
        }
    }
    sources
}

fn fit(clip: Clip, source: Arc<Peaks>) -> Option<Clip> {
    let frames = source.data().frames() as u64;
    let len = clip.len.min(frames.saturating_sub(clip.offset));
    let fade_in = Fade { len: clip.fade_in.len.min(len), ..clip.fade_in };
    let fade_out = Fade { len: clip.fade_out.len.min(len), ..clip.fade_out };
    (len > 0).then_some(Clip { source: Some(source), len, fade_in, fade_out, ..clip })
}

struct Placed {
    clip: Clip,
    z: i64,
    link: Link,
}

fn crossfaded(a: &Placed, b: &Placed) -> bool {
    let overlap = a.clip.end().saturating_sub(b.clip.at);
    let faded = a.clip.fade_out.len >= overlap && b.clip.fade_in.len >= overlap;
    let linked = (!a.link.id.is_empty() && b.link.head == a.link.id) || (!b.link.id.is_empty() && a.link.tail == b.link.id);
    faded || linked
}

fn partial(a: &Clip, b: &Clip) -> bool {
    a.at < b.at && b.at < a.end() && a.end() < b.end()
}

fn stack(session: &mut Session, track: usize, mut clips: Vec<Placed>) {
    clips.sort_by_key(|p| p.z);
    let mut joins: Vec<[Option<bool>; 2]> = vec![[None; 2]; clips.len()];
    let mut faded: Vec<(usize, usize)> = Vec::new();
    for i in 0..clips.len() {
        for j in i + 1..clips.len() {
            let (out, into) = if clips[i].clip.at <= clips[j].clip.at { (i, j) } else { (j, i) };
            if !partial(&clips[out].clip, &clips[into].clip) {
                continue;
            }
            let crossfade = crossfaded(&clips[out], &clips[into]);
            if crossfade {
                faded.push((i, j));
            }
            let facing = if j == into { Edge::Start } else { Edge::End };
            let slot = &mut joins[j][facing.index()];
            *slot = Some(slot.unwrap_or(false) || crossfade);
        }
    }
    let mut zs = Vec::with_capacity(clips.len());
    for (placed, flags) in clips.into_iter().zip(joins) {
        let mut clip = placed.clip;
        for edge in Edge::BOTH {
            if let Some(crossfade) = flags[edge.index()] {
                clip.join_mut(edge).crossfade = crossfade;
            }
        }
        zs.push(session.add_clip(track, clip).and_then(|i| Some(session.tracks.get(track)?.clips[i].z)));
    }
    let pairs: Vec<(u64, u64)> = faded.iter().filter_map(|&(i, j)| Some((zs[i]?, zs[j]?))).collect();
    let Some(t) = session.tracks.get_mut(track) else { return };
    let imported = |t: &Track, x: &Crossfade| {
        let (a, b) = (t.clips[x.out].z, t.clips[x.into].z);
        pairs.contains(&(a.min(b), a.max(b)))
    };
    let overlaps = loop {
        let overlaps = t.overlaps();
        let Some(x) = overlaps.crossfades().iter().find(|x| !imported(t, x)).copied() else { break overlaps };
        t.clips[x.front].join_mut(x.front_edge()).crossfade = false;
    };
    for (i, clip) in t.clips.iter_mut().enumerate() {
        for edge in Edge::BOTH {
            if overlaps.crossfade(i, edge).is_some() {
                *clip.fade_mut(edge) = clip.fade(edge).emptied();
            }
        }
    }
}

#[cfg(test)]
#[path = "sesx_tests.rs"]
mod tests;
