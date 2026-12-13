use super::*;
use crate::{Span, render_all};

struct Dir(tempfile::TempDir);

impl Dir {
    fn new(name: &str) -> Dir {
        Dir(tempfile::Builder::new().prefix(&format!("fm-studio-sesx-{name}-")).tempdir().expect("temp dir"))
    }

    fn wav(&self, name: &str, rate: u32, channels: &[Vec<f32>]) -> PathBuf {
        let path = self.0.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let spec = hound::WavSpec {
            channels: channels.len() as u16,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..channels[0].len() {
            for c in channels {
                w.write_sample(c[i]).unwrap();
            }
        }
        w.finalize().unwrap();
        path
    }

    fn sesx(&self, body: &str) -> PathBuf {
        let path = self.0.path().join("show.sesx");
        let text = format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<!DOCTYPE sesx>\n<sesx version=\"1.7\">\n{body}\n</sesx>\n"
        );
        std::fs::write(&path, text).unwrap();
        path
    }
}

fn faded(len: u64, shape: FadeShape) -> Fade {
    let mut fade = Fade::NONE;
    fade.len = len;
    fade.shape = shape;
    fade
}

fn wave(n: usize, step: f32) -> Vec<f32> {
    (0..n).map(|i| (i as f32 * step).sin() * 0.8).collect()
}

fn peaks(path: &Path) -> Arc<Peaks> {
    Arc::new(load(path).unwrap())
}

const EQ_OFF: &str = r#"<component componentGuid="a3e26f19" componentID="Audition.EQ" id="trackEQ" name="EQ" powered="false"><parameter index="0" name="Low Shelf Frequency" parameterValue="0.0009"/><parameter index="1" name="Low Shelf Gain" parameterValue="0.5"/></component>"#;

const SENDS_OFF: &str = r#"<sendList><sendSlot preFader="false" sendOutputID="0" slotIndex="0"><component componentGuid="47e5" id="sendComponent" powered="false"><parameter index="0" name="On/Off" parameterValue="0"/><parameter index="1" name="Level" parameterValue="0"/></component><component id="sendPan" powered="true"/></sendSlot><sendSlot preFader="false" sendOutputID="0" slotIndex="1"><component id="sendComponent" powered="false"/><component id="sendPan" powered="true"/></sendSlot></sendList>"#;

const KEYS: &str = r#"<parameterKeyframes enableSplines="false" readOnly="false"><parameterKeyframe sampleOffset="10" select="false" type="linear" value="0.2"/></parameterKeyframes>"#;

fn fader(id: &str, volume: f64, keys: &str) -> String {
    format!(
        r#"<component componentGuid="c393" componentID="Audition.Fader" id="{id}" name="volume" powered="true"><parameter index="0" name="volume" parameterValue="{volume}">{keys}</parameter><parameter index="1" name="static gain" parameterValue="1"/></component>"#
    )
}

fn mute(id: &str, on: bool) -> String {
    format!(
        r#"<component componentGuid="39d2" componentID="Audition.Mute" id="{id}" name="Mute" powered="true"><parameter index="0" parameterValue="0"/><parameter index="1" name="mute" parameterValue="{}"/></component>"#,
        u8::from(on)
    )
}

fn panner(id: &str, pan: f64) -> String {
    format!(
        r#"<component componentGuid="fec1" componentID="Audition.StereoPanner" id="{id}" name="StereoPanner" powered="true"><parameter index="0" name="Pan" parameterValue="{}"/></component>"#,
        pan * 100.0
    )
}

struct T {
    id: u32,
    name: &'static str,
    params: &'static str,
    volume: f64,
    volume_keys: &'static str,
    mute: bool,
    pan: f64,
    solo: bool,
    output: u32,
    rack: String,
    effects: String,
    sends: String,
    clips: Vec<C>,
}

impl T {
    fn new(id: u32, name: &'static str) -> T {
        T {
            id,
            name,
            params: r#"trackHeight="134" trackHue="-1" trackMinimized="false""#,
            volume: 1.0,
            volume_keys: "",
            mute: false,
            pan: 0.0,
            solo: false,
            output: 10000,
            rack: EQ_OFF.into(),
            effects: String::new(),
            sends: SENDS_OFF.into(),
            clips: Vec::new(),
        }
    }

    fn xml(&self) -> String {
        let T { id, name, params, volume, volume_keys, mute: muted, pan, solo, output, rack, effects, sends, clips } = self;
        let clips: String = clips.iter().map(C::xml).collect();
        format!(
            r#"<audioTrack automationLaneOpenState="false" id="{id}" index="1" select="false" visible="true"><trackParameters {params}><name>{name}</name></trackParameters><trackAudioParameters audioChannelType="stereo" automationMode="1" monitoring="false" recordArmed="true" solo="{solo}" soloSafe="false"><trackOutput outputID="{output}" type="trackID"/><trackInput inputID="1"/>{}{}{}{rack}</trackAudioParameters>{effects}{sends}<editParameter parameterIndex="0" slotIndex="4294967280"/>{clips}</audioTrack>"#,
            fader("trackFader", *volume, volume_keys),
            mute("trackMute", *muted),
            panner("trackPan", *pan)
        )
    }
}

struct C {
    file: u32,
    start: u64,
    end: u64,
    source_in: u64,
    z: i64,
    gain: f64,
    gain_keys: &'static str,
    mute: bool,
    pan: f64,
    fade_in: (u64, &'static str),
    fade_out: (u64, &'static str),
    id: u32,
    head: i64,
    tail: i64,
    auto: bool,
    links: (&'static str, &'static str),
}

impl C {
    fn new(file: u32, start: u64, end: u64, source_in: u64) -> C {
        C {
            file,
            start,
            end,
            source_in,
            z: 0,
            gain: 1.0,
            gain_keys: "",
            mute: false,
            pan: 0.0,
            fade_in: (0, "cosine"),
            fade_out: (0, "cosine"),
            id: 0,
            head: -1,
            tail: -1,
            auto: true,
            links: ("linkedAsymmetric", "linkedAsymmetric"),
        }
    }

    fn xml(&self) -> String {
        let len = self.end - self.start;
        let (id, head, tail, auto, (link_in, link_out)) = (self.id, self.head, self.tail, self.auto, self.links);
        format!(
            r#"<audioClip clipAutoCrossfade="{auto}" crossFadeHeadClipID="{head}" crossFadeTailClipID="{tail}" endPoint="{}" fileID="{}" hue="-1" id="{id}" lockedInTime="false" looped="false" name="Clip" offline="false" select="false" sourceInPoint="{}" sourceOutPoint="{}" startPoint="{}" zOrder="{}">{}{}{}<fadeIn crossFadeLinkType="{link_in}" endPoint="{}" shape="19" startPoint="0" type="{}"/><fadeOut crossFadeLinkType="{link_out}" endPoint="{len}" shape="-48" startPoint="{}" type="{}"/><editParameter parameterIndex="0" slotIndex="4294967280"/><channelMap><channel index="0" sourceIndex="0"/></channelMap></audioClip>"#,
            self.end,
            self.file,
            self.source_in,
            self.source_in + len,
            self.start,
            self.z,
            fader("clipGain", self.gain, self.gain_keys),
            mute("clipMute", self.mute),
            panner("clipPan", self.pan),
            self.fade_in.0,
            self.fade_in.1,
            len - self.fade_out.0,
            self.fade_out.1
        )
    }
}

struct S {
    rate: u32,
    channels: &'static str,
    bit_depth: &'static str,
    duration: u64,
    master: f64,
    tracks: Vec<T>,
    extra_tracks: String,
    master_effects: String,
    files: Vec<(u32, String, Option<String>)>,
}

impl S {
    fn new(tracks: Vec<T>, files: Vec<(u32, String, Option<String>)>) -> S {
        S {
            rate: 48_000,
            channels: "stereo",
            bit_depth: "16",
            duration: 2000,
            master: 1.0,
            tracks,
            extra_tracks: String::new(),
            master_effects: String::new(),
            files,
        }
    }

    fn xml(&self) -> String {
        let tracks: String = self.tracks.iter().map(T::xml).collect();
        let files: String = self
            .files
            .iter()
            .map(|(id, absolute, relative)| {
                let relative = relative.as_ref().map(|r| format!(r#" relativePath="{r}""#)).unwrap_or_default();
                format!(r#"<file absolutePath="{absolute}" id="{id}" mediaHandler="AmioWav"{relative}/>"#)
            })
            .collect();
        format!(
            r#"<session appBuild="25.6.6.5" appVersion="25.6" audioChannelType="{}" bitDepth="{}" duration="{}" sampleRate="{}"><tracks>{tracks}{}<masterTrack automationLaneOpenState="false" id="10000" index="9" select="false" visible="true"><trackParameters trackHeight="234" trackHue="-1" trackMinimized="false"><name>Master</name></trackParameters><trackAudioParameters audioChannelType="stereo" automationMode="1" monitoring="false" recordArmed="false" solo="false" soloSafe="true"><trackOutput outputID="1" type="hardwareOutput"/><trackInput inputID="-1"/>{}{}{}{EQ_OFF}</trackAudioParameters>{}</masterTrack></tracks><sessionState ctiPosition="0" smpteStart="0"><mixingOptionState defaultPanModeLogarithmic="false" panPower="-3"/></sessionState><metronome enabled="false" soundSet="sticks"><metronomeTrack automationLaneOpenState="false" id="40000" index="0" select="false" visible="false"><trackParameters trackHeight="55" trackHue="-1" trackMinimized="true"><name>Metronome</name></trackParameters></metronomeTrack></metronome></session>
<files>{files}</files>"#,
            self.channels,
            self.bit_depth,
            self.duration,
            self.rate,
            self.extra_tracks,
            fader("trackFader", self.master, ""),
            mute("trackMute", false),
            panner("trackPan", 0.0),
            self.master_effects
        )
    }
}

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize * session.channels];
    render_all(session, 0, &mut out, session.channels);
    out
}

fn assert_close(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len());
    let worst = a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
    assert!(worst <= 1e-6, "renders differ by {worst}");
}

fn spans(track: &Track) -> Vec<(u64, u64, u64)> {
    track.clips.iter().map(|c| (c.at, c.len, c.offset)).collect()
}

fn assert_tidy(session: &Session) {
    for t in &session.tracks {
        assert!(t.clips.windows(2).all(|w| w[0].at <= w[1].at), "clips on {} are unsorted", t.name);
    }
}

#[test]
fn a_multitrack_session_maps_every_field_and_renders_the_same() {
    let dir = Dir::new("map");
    let a = dir.wav("Imported Files/a.wav", 48_000, &[wave(1000, 0.05)]);
    let b = dir.wav("Imported Files/b.wav", 48_000, &[wave(800, 0.11), wave(800, 0.07)]);
    let mut host = T::new(10001, "Host");
    host.volume = 0.501_187_205_314_636;
    host.solo = true;
    let mut first = C::new(0, 100, 400, 50);
    first.gain = 1.5;
    first.fade_in = (40, "cosine");
    first.fade_out = (30, "log");
    let mut second = C::new(1, 500, 700, 0);
    second.fade_in = (20, "linear");
    host.clips = vec![first, second];
    let mut music = T::new(10002, "Music");
    music.mute = true;
    music.pan = -0.25;
    music.clips = vec![C::new(1, 0, 300, 100)];
    let mut guest = T::new(10003, "Guest");
    guest.solo = true;
    guest.pan = 0.5;
    let mut late = C::new(0, 200, 600, 300);
    late.gain = 0.25;
    guest.clips = vec![late];
    let mut s = S::new(
        vec![host, music, guest],
        vec![
            (0, "/Volumes/projects/Show/Imported Files/a.wav".into(), Some("Imported Files/a.wav".into())),
            (1, "/Volumes/projects/Show/Imported Files/b.wav".into(), Some("Imported Files/b.wav".into())),
        ],
    );
    s.master = 0.8;

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    assert_eq!(imported.notes, vec![]);
    let got = &imported.session;
    assert_eq!((got.rate, got.channels), (48_000, 2));
    assert!((got.master - 0.8).abs() < 1e-6);
    let names: Vec<&str> = got.tracks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Host", "Music", "Guest"]);
    let mixes: Vec<(bool, bool, f32, bool)> = got.tracks.iter().map(|t| (t.mute, t.solo, t.pan, t.armed)).collect();
    assert_eq!(mixes, [(false, true, 0.0, false), (true, false, -0.25, false), (false, true, 0.5, false)]);
    assert!((got.tracks[0].gain - 0.501_187_2).abs() < 1e-6);
    assert_eq!(spans(&got.tracks[0]), vec![(100, 300, 50), (500, 200, 0)]);
    let host = &got.tracks[0].clips;
    assert_eq!((host[0].fade_in, host[0].fade_out), (faded(40, FadeShape::SCurve), faded(30, FadeShape::Logarithmic)));
    assert_eq!((host[1].fade_in, host[1].fade_out), (faded(20, FadeShape::Linear), faded(0, FadeShape::SCurve)));
    assert_eq!((host[0].gain, host[1].gain), (1.5, 1.0));
    assert_eq!(spans(&got.tracks[1]), vec![(0, 300, 100)]);
    assert_eq!(spans(&got.tracks[2]), vec![(200, 400, 300)]);
    assert_eq!(got.tracks[2].clips[0].gain, 0.25);

    let (a, b) = (peaks(&a), peaks(&b));
    let clip = |source: &Arc<Peaks>, offset, len, at| Clip {
        source: Some(source.clone()),
        offset,
        len,
        at,
        fade_in: Fade::NONE,
        fade_out: Fade::NONE,
        gain: 1.0,
        ..Clip::silence(0, 0)
    };
    let mut expected = Session::multitrack(48_000, 2);
    let mut t = Track::new("Host");
    t.gain = 0.501_187_2;
    t.solo = true;
    t.clips = vec![
        Clip { fade_in: faded(40, FadeShape::SCurve), fade_out: faded(30, FadeShape::Logarithmic), gain: 1.5, ..clip(&a, 50, 300, 100) },
        Clip { fade_in: faded(20, FadeShape::Linear), ..clip(&b, 0, 200, 500) },
    ];
    expected.tracks.push(t);
    let mut t = Track::new("Music");
    t.mute = true;
    t.pan = -0.25;
    t.clips = vec![clip(&b, 100, 300, 0)];
    expected.tracks.push(t);
    let mut t = Track::new("Guest");
    t.solo = true;
    t.pan = 0.5;
    t.clips = vec![Clip { gain: 0.25, ..clip(&a, 300, 400, 200) }];
    expected.tracks.push(t);
    expected.master = 0.8;
    assert_close(&rendered(got), &rendered(&expected));
}

#[test]
fn a_missing_file_skips_only_its_clips_and_a_stale_relative_path_falls_back_to_the_absolute_one() {
    let dir = Dir::new("missing");
    dir.wav("a.wav", 48_000, &[wave(500, 0.05)]);
    let moved = dir.wav("elsewhere/c.wav", 48_000, &[wave(500, 0.02)]);
    let mut t = T::new(10001, "Track 1");
    t.clips = vec![C::new(0, 0, 100, 0), C::new(1, 100, 200, 0), C::new(1, 300, 400, 0), C::new(2, 400, 450, 10)];
    let s = S::new(
        vec![t],
        vec![
            (0, r"D:\Old\a.wav".into(), Some("a.wav".into())),
            (1, r"D:\Shows\Host.wav".into(), Some("Imported Files/Host.wav".into())),
            (2, slash(&moved), Some("Imported Files/c.wav".into())),
        ],
    );

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    assert_eq!(imported.notes, vec![ImportNote::MissingFile { path: PathBuf::from(r"D:\Shows\Host.wav"), clips: 2 }]);
    assert_eq!(spans(&imported.session.tracks[0]), vec![(0, 100, 0), (400, 50, 10)]);
}

#[test]
fn features_in_use_are_reported_once_each() {
    let dir = Dir::new("unsupported");
    let a = dir.wav("a.wav", 48_000, &[wave(500, 0.05)]);
    let mut one = T::new(10001, "Track 1");
    one.volume_keys = KEYS;
    one.rack = r#"<component componentGuid="a3e2" componentID="Audition.EQ" id="trackEQ" name="EQ" powered="true"><parameter index="0" name="Low Shelf Frequency" parameterValue="0.0009"/></component>"#.into();
    one.effects = rack(false, &[DEESSER]);
    one.clips = vec![C::new(0, 0, 100, 0)];
    let mut two = T::new(10002, "Track 2");
    two.output = 10005;
    two.sends = SENDS_OFF.replacen(r#"sendOutputID="0" slotIndex="1""#, r#"sendOutputID="10005" slotIndex="1""#, 1);
    let mut panned = C::new(0, 200, 300, 0);
    panned.pan = 0.5;
    panned.gain_keys = KEYS;
    two.clips = vec![panned];
    let mut s = S::new(vec![one, two], vec![(0, slash(&a), None)]);
    s.extra_tracks = r#"<busTrack automationLaneOpenState="false" id="10005" index="3" select="false" visible="true"><trackParameters><name>Bus A</name></trackParameters><trackAudioParameters solo="false"><trackOutput outputID="10000" type="trackID"/></trackAudioParameters></busTrack>"#.into();

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    let note = |feature: &str, place: &str| ImportNote::Unsupported { feature: feature.into(), place: place.into() };
    assert_eq!(
        imported.notes,
        vec![
            note("Volume automation", "Track 1"),
            note("EQ", "Track 1"),
            note("Post-fader effects rack", "Track 1"),
            ImportNote::Placeholder { effect: "DeEsser".into(), place: "Track 1".into(), decoded: None },
            note("Clip volume automation", "Track 2"),
            note("Clip pan", "Track 2"),
        ]
    );
    let names: Vec<&str> = imported.session.tracks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Track 1", "Track 2"]);
    assert_eq!(imported.session.tracks[1].clips.len(), 1);
}

#[test]
fn unused_eq_and_sends_are_not_reported() {
    let dir = Dir::new("unused");
    let a = dir.wav("a.wav", 48_000, &[wave(100, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    t.clips = vec![C::new(0, 0, 100, 0)];

    let imported = import_sesx(&dir.sesx(&S::new(vec![t], vec![(0, slash(&a), None)]).xml())).unwrap();

    assert_eq!(imported.notes, vec![]);
}

#[test]
fn a_crossfade_chain_stays_on_its_track_and_crossfades_over_each_overlap() {
    let dir = Dir::new("crossfade");
    let a = dir.wav("a.wav", 48_000, &[wave(1000, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    let mut first = C::new(0, 0, 300, 0);
    first.fade_in = (20, "log");
    first.fade_out = (50, "log");
    let mut second = C::new(0, 250, 600, 0);
    second.fade_in = (50, "lin");
    second.fade_out = (40, "log");
    second.links = ("linkedSymmetric", "linkedSymmetric");
    let mut third = C::new(0, 560, 900, 0);
    third.fade_in = (40, "cosine");
    t.clips = vec![first, second, third];

    let imported = import_sesx(&dir.sesx(&S::new(vec![t], vec![(0, slash(&a), None)]).xml())).unwrap();

    assert_eq!(imported.notes, vec![]);
    let track = &imported.session.tracks[0];
    assert_tidy(&imported.session);
    assert_eq!(imported.session.tracks.len(), 1);
    assert_eq!(spans(track), vec![(0, 300, 0), (250, 350, 0), (560, 340, 0)]);
    let spans: Vec<Span> = track.crossfades().iter().map(|x| x.span).collect();
    assert_eq!(spans, [Span { start: 250, end: 300 }, Span { start: 560, end: 600 }]);
    let edges: Vec<(Fade, Fade, bool, bool)> =
        track.clips.iter().map(|c| (c.fade_in, c.fade_out, c.head.asymmetric, c.tail.asymmetric)).collect();
    let (log, cosine) = (|len| faded(len, FadeShape::Logarithmic), |len| faded(len, FadeShape::SCurve));
    assert_eq!(
        edges,
        [(log(20), log(0), true, true), (faded(0, FadeShape::Linear), log(0), false, false), (cosine(0), cosine(0), true, true)]
    );
    assert_eq!(track.crossfades().iter().map(|x| x.asymmetric).collect::<Vec<_>>(), [false, true]);
    assert_eq!(track.fades(1).map(|f| (f.0.len, f.1.len)), Some((50, 40)));
}

#[test]
fn clips_linked_by_id_crossfade_even_when_their_fades_are_shorter_than_the_overlap() {
    let dir = Dir::new("linked");
    let a = dir.wav("a.wav", 48_000, &[wave(1000, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    let mut first = C::new(0, 0, 300, 0);
    first.id = 7;
    first.tail = 8;
    let mut second = C::new(0, 200, 600, 0);
    second.id = 8;
    second.head = 7;
    second.z = 1;
    t.clips = vec![first, second];

    let imported = import_sesx(&dir.sesx(&S::new(vec![t], vec![(0, slash(&a), None)]).xml())).unwrap();

    let track = &imported.session.tracks[0];
    assert_eq!(track.crossfades().iter().map(|x| x.span).collect::<Vec<_>>(), [Span { start: 200, end: 300 }]);
}

#[test]
fn an_overlap_without_a_crossfade_keeps_both_clips_with_the_higher_z_order_in_front() {
    let dir = Dir::new("z-order");
    let a = dir.wav("a.wav", 48_000, &[wave(1000, 0.05)]);
    let mut lower_first = T::new(10001, "Track 1");
    let mut over = C::new(0, 200, 600, 0);
    over.z = 5;
    lower_first.clips = vec![C::new(0, 0, 400, 0), over];
    let mut higher_first = T::new(10002, "Track 2");
    let mut under = C::new(0, 0, 400, 0);
    under.z = 5;
    higher_first.clips = vec![under, C::new(0, 200, 600, 0)];

    let imported = import_sesx(&dir.sesx(&S::new(vec![lower_first, higher_first], vec![(0, slash(&a), None)]).xml())).unwrap();

    assert_eq!(imported.notes, vec![]);
    assert_tidy(&imported.session);
    let tracks = &imported.session.tracks;
    assert_eq!(tracks.len(), 2);
    assert_eq!(spans(&tracks[0]), vec![(0, 400, 0), (200, 400, 0)]);
    assert_eq!(spans(&tracks[1]), vec![(0, 400, 0), (200, 400, 0)]);
    assert!(tracks.iter().all(|t| t.crossfades().is_empty()));
    let front: Vec<Vec<(u64, bool, bool)>> =
        tracks.iter().map(|t| t.clips.iter().map(|c| (c.z, c.head.crossfade, c.tail.crossfade)).collect()).collect();
    assert_eq!(front, [vec![(0, true, true), (1, false, true)], vec![(1, true, false), (0, true, true)]]);
}

#[test]
fn a_rate_mismatch_skips_the_file_a_backslash_path_resolves_and_clips_clamp_to_their_source() {
    let dir = Dir::new("rate");
    let slow = dir.wav("slow.wav", 44_100, &[wave(500, 0.05)]);
    let short = dir.wav("short.wav", 48_000, &[wave(300, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    let mut long = C::new(1, 0, 500, 100);
    long.fade_out = (300, "cosine");
    t.clips = vec![C::new(0, 600, 700, 0), long, C::new(1, 800, 900, 300)];
    let backslashed = short.to_string_lossy().replace('/', r"\");

    let imported = import_sesx(&dir.sesx(&S::new(vec![t], vec![(0, slash(&slow), None), (1, backslashed.clone(), None)]).xml())).unwrap();

    assert_eq!(
        imported.notes,
        vec![
            ImportNote::RateMismatch { path: PathBuf::from(slash(&slow)), rate: 44_100, session: 48_000, clips: 1 },
            ImportNote::Shortened { path: PathBuf::from(backslashed), clips: 2 },
        ]
    );
    let clips = &imported.session.tracks[0].clips;
    assert_eq!(spans(&imported.session.tracks[0]), vec![(0, 200, 100)]);
    assert_eq!(clips[0].fade_out, faded(200, FadeShape::SCurve));
}

#[test]
fn a_file_that_is_not_a_session_fails() {
    let dir = Dir::new("not-a-session");
    let path = dir.0.path().join("x.sesx");
    std::fs::write(&path, "<?xml version=\"1.0\"?><project/>").unwrap();

    assert!(matches!(import_sesx(&path), Err(SessionError::Parse(_))));
    assert!(matches!(import_sesx(&dir.0.path().join("absent.sesx")), Err(SessionError::Io(_))));
}

#[test]
fn notes_read_as_one_line_each() {
    let path = PathBuf::from("Host.wav");
    let lines: Vec<String> = [
        ImportNote::MissingFile { path: path.clone(), clips: 2 },
        ImportNote::UnreadableFile { path: path.clone(), error: "the file has no audio".into(), clips: 1 },
        ImportNote::RateMismatch { path: path.clone(), rate: 44_100, session: 48_000, clips: 3 },
        ImportNote::Shortened { path, clips: 2 },
        ImportNote::MutedClips { track: "Track 1".into(), clips: 1 },
        ImportNote::MutedClips { track: "Track 1".into(), clips: 2 },
        ImportNote::TooLate { track: "Track 1".into(), clips: 1 },
        ImportNote::Unsupported { feature: "Volume automation".into(), place: "Track 2".into() },
    ]
    .iter()
    .map(ToString::to_string)
    .collect();

    assert_eq!(
        lines,
        [
            "Missing file: Host.wav (2 clips left out)",
            "Unreadable file: Host.wav (1 clip left out): the file has no audio",
            "Host.wav is 44100 Hz, the session is 48000 Hz (3 clips left out)",
            "Host.wav is shorter than the session uses (2 clips cut short or left out)",
            "1 muted clip left out on Track 1",
            "2 muted clips left out on Track 1",
            "1 clip left out on Track 1: past the end of the supported timeline",
            "Volume automation not imported (Track 2)",
        ]
    );
}

#[test]
fn muted_clips_are_left_out_and_counted() {
    let dir = Dir::new("muted");
    let a = dir.wav("a.wav", 48_000, &[wave(500, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    let mut muted = C::new(0, 100, 200, 0);
    muted.mute = true;
    t.clips = vec![C::new(0, 0, 100, 0), muted];

    let imported = import_sesx(&dir.sesx(&S::new(vec![t], vec![(0, slash(&a), None)]).xml())).unwrap();

    assert_eq!(imported.notes, vec![ImportNote::MutedClips { track: "Track 1".into(), clips: 1 }]);
    assert_eq!(spans(&imported.session.tracks[0]), vec![(0, 100, 0)]);
}

#[test]
fn an_automated_fader_imports_at_unity_and_is_reported() {
    let dir = Dir::new("automated");
    let a = dir.wav("a.wav", 48_000, &[wave(500, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    t.volume = 0.25;
    t.volume_keys = KEYS;
    let mut quiet = C::new(0, 0, 100, 0);
    quiet.gain = 0.008_2;
    quiet.gain_keys = KEYS;
    t.clips = vec![quiet];

    let imported = import_sesx(&dir.sesx(&S::new(vec![t], vec![(0, slash(&a), None)]).xml())).unwrap();

    let track = &imported.session.tracks[0];
    assert_eq!((track.gain, track.clips[0].gain), (1.0, 1.0));
    assert_eq!(imported.notes.len(), 2);
}

#[test]
fn a_clip_past_the_timeline_limit_is_left_out_with_a_note() {
    let dir = Dir::new("far");
    let a = dir.wav("a.wav", 48_000, &[wave(500, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    t.clips = vec![C::new(0, 0, 100, 0)];
    let far = C::new(0, 0, 100, 0).xml().replacen(r#"startPoint="0""#, r#"startPoint="18446744073709549568""#, 1).replacen(
        r#"endPoint="100""#,
        r#"endPoint="18446744073709551615""#,
        1,
    );
    let xml = S::new(vec![t], vec![(0, slash(&a), None)]).xml().replacen("</audioTrack>", &format!("{far}</audioTrack>"), 1);

    let imported = import_sesx(&dir.sesx(&xml)).unwrap();

    assert_eq!(imported.notes, vec![ImportNote::TooLate { track: "Track 1".into(), clips: 1 }]);
    assert_eq!(spans(&imported.session.tracks[0]), vec![(0, 100, 0)]);
    assert_eq!(imported.session.frames(), 100);
}

#[test]
fn looped_clips_master_pan_and_direct_hardware_output_are_reported() {
    let dir = Dir::new("looped");
    let a = dir.wav("a.wav", 48_000, &[wave(500, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    t.clips = vec![C::new(0, 0, 100, 0)];
    let xml = S::new(vec![t], vec![(0, slash(&a), None)])
        .xml()
        .replacen(r#"looped="false""#, r#"looped="true""#, 1)
        .replacen(r#"<trackOutput outputID="10000" type="trackID"/>"#, r#"<trackOutput outputID="1" type="hardwareOutput"/>"#, 1)
        .replacen(&panner("trackPan", 0.0), &panner("trackPan", 0.5), 2);

    let imported = import_sesx(&dir.sesx(&xml)).unwrap();

    let note = |feature: &str, place: &str| ImportNote::Unsupported { feature: feature.into(), place: place.into() };
    assert_eq!(imported.notes, vec![note("Pan", "Master"), note("Direct hardware output", "Track 1"), note("Looped clip", "Track 1")]);
}

#[test]
fn non_finite_values_read_as_defaults_and_odd_tags_read_as_words() {
    let dir = Dir::new("odd");
    let a = dir.wav("a.wav", 48_000, &[wave(500, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    t.volume = 1e39;
    t.pan = f64::NAN;
    let mut c = C::new(0, 0, 100, 0);
    c.gain = 1e39;
    c.fade_in = (10, "");
    t.clips = vec![c];
    let mut s = S::new(vec![t], vec![(0, slash(&a), None)]);
    s.extra_tracks = r#"<midiTrack id="10009"><trackParameters><name>Keys</name></trackParameters></midiTrack>"#.into();

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    let track = &imported.session.tracks[0];
    assert_eq!((track.gain, track.pan, track.clips[0].gain), (1.0, 0.0, 1.0));
    assert_eq!(track.clips[0].fade_in, faded(10, FadeShape::Linear));
    assert_eq!(imported.notes, vec![ImportNote::Unsupported { feature: "Midi track".into(), place: "Keys".into() }]);
}

#[test]
fn track_heights_import_from_each_tracks_own_parameters() {
    let dir = Dir::new("heights");
    let mut voice = T::new(10001, "Voice");
    voice.params = r#"trackHeight="254.5" trackHue="-1" trackMinimized="false""#;
    let mut music = T::new(10002, "Music");
    music.params = r#"trackHeight="40" trackHue="-1" trackMinimized="true""#;
    let mut s = S::new(vec![voice, music], vec![]);
    s.extra_tracks = bus_xml(10003, "Reverb", 1.0, 10000, "", "").replacen(r#"trackMinimized="false""#, r#"trackMinimized="true""#, 1);
    let xml = s.xml().replacen(
        r#"trackHeight="234" trackHue="-1" trackMinimized="false""#,
        r#"trackHeight="48" trackHue="-1" trackMinimized="true""#,
        1,
    );

    let imported = import_sesx(&dir.sesx(&xml)).unwrap();

    let session = &imported.session;
    let tracks: Vec<Height> = session.tracks.iter().map(|t| t.height).collect();
    assert_eq!(tracks, [Height { px: Some(254.5), collapsed: false }, Height { px: Some(40.0), collapsed: true }]);
    assert_eq!(session.buses[0].height, Height { px: Some(253.0), collapsed: true });
    assert_eq!(session.master_height, Height { px: Some(48.0), collapsed: true });
    assert_eq!(imported.notes, vec![]);
}

#[test]
fn a_missing_or_unusable_track_height_reads_as_the_default() {
    let dir = Dir::new("no-heights");
    let tracks =
        ["", r#"trackHeight="0""#, r#"trackHeight="-20""#, r#"trackHeight="NaN""#, r#"trackHeight="inf""#, r#"trackHeight="tall""#]
            .into_iter()
            .zip(10001..)
            .map(|(params, id)| T { params, ..T::new(id, "Track") })
            .collect();
    let mut s = S::new(tracks, vec![]);
    s.extra_tracks = r#"<busTrack id="10009"><trackParameters><name>Bus A</name></trackParameters></busTrack>"#.into();
    let xml = s.xml().replacen(r#"trackHeight="234" trackHue="-1" trackMinimized="false""#, "", 1);

    let imported = import_sesx(&dir.sesx(&xml)).unwrap();

    let session = &imported.session;
    assert_eq!(session.tracks.len(), 6);
    assert!(session.tracks.iter().all(|t| t.height == Height::default()));
    assert_eq!((session.buses[0].height, session.master_height), (Height::default(), Height::default()));
}

fn send_slot(target: u32, pre_fader: bool, level: f64, pan: f64) -> String {
    format!(
        r#"<sendSlot preFader="{pre_fader}" sendOutputID="{target}" slotIndex="0"><component componentGuid="36c2" componentID="Audition.Send" id="sendComponent" powered="true"><parameter index="0" name="Power On/Off" parameterValue="1"/><parameter index="1" name="Level" parameterValue="{level}"/></component>{}</sendSlot>"#,
        panner("sendPan", pan)
    )
}

fn bus_xml(id: u32, name: &str, volume: f64, output: u32, sends: &str, effects: &str) -> String {
    format!(
        r#"<busTrack automationLaneOpenState="false" id="{id}" index="3" select="false" visible="true"><trackParameters trackHeight="253" trackHue="-1" trackMinimized="false"><name>{name}</name></trackParameters><trackAudioParameters audioChannelType="stereo" automationMode="1" monitoring="false" recordArmed="false" solo="false" soloSafe="true"><trackOutput outputID="{output}" type="trackID"/><trackInput inputID="-1"/>{}{}{}{EQ_OFF}</trackAudioParameters>{effects}<editParameter parameterIndex="0" slotIndex="4294967280"/><sendList>{sends}</sendList></busTrack>"#,
        fader("trackFader", volume, ""),
        mute("trackMute", false),
        panner("trackPan", 0.0)
    )
}

#[test]
fn bus_tracks_sends_and_outputs_import_as_routing() {
    let dir = Dir::new("routing");
    let mut voice = T::new(10001, "Voice Over");
    voice.sends = format!("<sendList>{}</sendList>", send_slot(10003, true, 0.251_188_64, -0.5));
    let mut music = T::new(10002, "Music");
    music.output = 10004;
    let mut s = S::new(vec![voice, music], vec![]);
    let unassigned = send_slot(0, false, 0.32, 0.0);
    s.extra_tracks = bus_xml(10003, "Reverb", 0.5, 10000, &unassigned, "") + &bus_xml(10004, "Stems", 1.0, 10000, "", "");

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    assert_eq!(imported.notes, vec![]);
    let session = &imported.session;
    let buses: Vec<(&str, f32)> = session.buses.iter().map(|b| (b.name.as_str(), b.gain)).collect();
    assert_eq!(buses, [("Reverb", 0.5), ("Stems", 1.0)]);
    let send = BusSend { bus: 0, level: 0.251_188_64, pan: -0.5, pre_fader: true };
    assert_eq!((session.tracks[0].output, &session.tracks[0].sends), (Route::Master, &vec![send]));
    assert_eq!((session.tracks[1].output, &session.tracks[1].sends), (Route::Bus(1), &vec![]));
}

#[test]
fn routing_the_importer_cannot_follow_is_reported() {
    let dir = Dir::new("routing-notes");
    let mut voice = T::new(10001, "Voice Over");
    voice.output = 10009;
    voice.sends = format!("<sendList>{}</sendList>", send_slot(10008, false, 1.0, 0.0));
    let mut s = S::new(vec![voice], vec![]);
    s.extra_tracks = bus_xml(10003, "A", 1.0, 10004, &send_slot(10004, false, 1.0, 0.0), "") + &bus_xml(10004, "B", 1.0, 10000, "", "");

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    let note = |feature: &str, place: &str| ImportNote::Unsupported { feature: feature.into(), place: place.into() };
    assert_eq!(
        imported.notes,
        vec![
            note("Output to a missing track", "Voice Over"),
            note("Send to a missing track", "Voice Over"),
            note("Routing a bus to a bus", "A"),
            note("Send from a bus", "A"),
        ]
    );
    assert_eq!(imported.session.tracks[0].output, Route::Master);
    assert!(imported.session.tracks[0].sends.is_empty());
}

const DEESSER: &str = r#"<slot powered="false" slotIndex="2"><component componentID="f0e1d2c3-0000-0000-0000-000000000000" name="DeEsser" presetName="(Custom)"><presetChunkData><![CDATA[AiBu]]></presetChunkData></component></slot>"#;

fn rack(pre_fader: bool, slots: &[&str]) -> String {
    let parts =
        ["rackMix", "rackInput", "rackOutput"].map(|id| format!(r#"<component componentID="Audition.Fader" id="{id}" powered="true"/>"#));
    format!(r#"<effectsRack preFader="{pre_fader}">{}{}</effectsRack>"#, parts.concat(), slots.concat())
}

fn rack_of(session: &Session, target: RackTarget) -> Vec<(String, bool)> {
    let slots = &session.rack(target).unwrap().slots;
    slots.iter().map(|s| (s.imported.as_ref().map_or_else(|| s.settings.kind.name().to_string(), |i| i.name.clone()), !s.bypass)).collect()
}

#[test]
fn rack_slots_import_as_effects_or_placeholders() {
    use crate::sesx_effects::tests::{DADS_DEESSER, deesser_xml, dynamics_xml, eq_xml, hard_limiter_xml};
    let dir = Dir::new("racks");
    let mut voice = T::new(10001, "Voice Over");
    let limiter = hard_limiter_xml([0.97, 2.0 / 3.0, 0.133_333, 0.375, 1.0]);
    let deesser = deesser_xml(DADS_DEESSER).replacen(r#"powered="true""#, r#"powered="false""#, 1);
    voice.effects = rack(true, &[&eq_xml(&[(6, 0.6)]), &dynamics_xml(true, false, &[]), &deesser, &limiter]);
    let reverb = r#"<slot powered="true" slotIndex="0"><component componentID="Audition.StudioReverb" name="Studio Reverb" presetName="Vocal"><parameter index="0" name="Decay" parameterValue="0.3"/></component></slot>"#;
    let mut s = S::new(vec![voice], vec![]);
    s.extra_tracks = bus_xml(10003, "Reverb", 1.0, 10000, "", &rack(true, &[reverb]));
    s.master_effects = rack(true, &[&eq_xml(&[(43, 1.0)])]);

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    let held = |effect: &str, place: &str, decoded: Option<&str>| ImportNote::Placeholder {
        effect: effect.into(),
        place: place.into(),
        decoded: decoded.map(Into::into),
    };
    assert_eq!(imported.notes, vec![held("Studio Reverb", "Reverb", None)]);
    let session = &imported.session;
    let named = |list: &[(&str, bool)]| list.iter().map(|(n, on)| (n.to_string(), *on)).collect::<Vec<_>>();
    assert_eq!(
        rack_of(session, RackTarget::Track(0)),
        named(&[("Parametric Equalizer", true), ("Dynamics", true), ("DeEsser", false), ("Hard Limiter", true)])
    );
    assert_eq!(rack_of(session, RackTarget::Bus(0)), named(&[("Studio Reverb", true)]));
    assert_eq!(rack_of(session, RackTarget::Master), named(&[("Parametric Equalizer", false)]));
    let eq = session.rack(RackTarget::Track(0)).unwrap().slots[0].settings.eq();
    assert!((eq.bands[2].gain_db - 9.6).abs() < 1e-3);
    let deesser = &session.rack(RackTarget::Track(0)).unwrap().slots[2];
    assert!(deesser.imported.is_none());
    assert_eq!((deesser.settings.values.as_slice(), deesser.settings.choice), (&[-26.288, 6_828.4, 6_744.42, 0.0][..], 1));
    let kept = session.rack(RackTarget::Bus(0)).unwrap().slots[0].imported.clone().unwrap();
    assert_eq!((kept.preset.as_str(), kept.component.starts_with("<component")), ("Vocal", true));
}

fn describe(slot: &crate::Slot) -> String {
    let on = if slot.bypass { "off" } else { "on" };
    let Some(kept) = &slot.imported else {
        let s = &slot.settings;
        if s.kind == crate::EffectKind::Dynamics {
            return format!("{} [{on}] {:?}, sections on {:?}", s.kind.name(), s.values, &s.bands_on[..4]);
        }
        if s.kind != crate::EffectKind::Eq {
            return format!("{} [{on}] {:?}", s.kind.name(), s.values);
        }
        let eq = s.eq();
        let bands = eq.bands.iter().map(|b| {
            let shape = if b.kind.is_pass() { format!("{} dB/oct", b.slope) } else { format!("{:+.2} dB Q {:.2}", b.gain_db, b.q) };
            format!("\n      {:?} {:.1} Hz {shape}{}", b.kind, b.freq, if b.enabled { "" } else { " (off)" })
        });
        return format!("{} [{on}] master {:+.2} dB{}", s.kind.name(), eq.gain_db, bands.collect::<String>());
    };
    let doc = roxmltree::Document::parse(&kept.component).unwrap();
    let component = doc.root_element();
    let params: Vec<String> = component
        .children()
        .filter(|p| p.has_tag_name("parameter"))
        .map(|p| format!("{}={}", p.attribute("index").unwrap_or("?"), p.attribute("parameterValue").unwrap_or("?")))
        .collect();
    let mut out = format!("{} \"{}\" [{on}] placeholder, {} bytes of XML", kept.name, kept.preset, kept.component.len());
    if !params.is_empty() {
        out += &format!("\n      params {}", params.join(" "));
    }
    let data = component.children().find(|n| n.has_tag_name("presetChunkData")).and_then(|n| n.text());
    if let Some(bytes) = data.and_then(|d| base64::Engine::decode(&base64::engine::general_purpose::STANDARD, d.trim()).ok()) {
        let head: String = bytes.iter().take(16).map(|b| format!("{b:02x}")).collect();
        let words = bytes.get(12..).unwrap_or_default().as_chunks::<4>().0.iter().take(24);
        let floats: Vec<String> = words.map(|c| format!("{:.4}", f32::from_le_bytes(*c))).collect();
        out += &format!("\n      chunk {} bytes, head {head}\n      f32 from byte 12: {}", bytes.len(), floats.join(" "));
    }
    out
}

#[test]
fn the_session_named_in_fm_studio_sesx_prints_its_mapping() {
    let Some(path) = std::env::var_os("FM_STUDIO_SESX") else { return };
    let imported = import_sesx(Path::new(&path)).unwrap();
    let s = &imported.session;
    let rack = |target| s.rack(target).map_or_else(String::new, |r| r.slots.iter().map(|x| format!("\n    {}", describe(x))).collect());
    for (i, t) in s.tracks.iter().enumerate() {
        let db = crate::gain_to_db(t.gain);
        let (pan, mute, solo, output, clips) = (t.pan, t.mute, t.solo, t.output, t.clips.len());
        println!("track {i} \"{}\": {db:+.2} dB, pan {pan:+.2}, mute {mute}, solo {solo}, output {output:?}, {clips} clips", t.name);
        for send in &t.sends {
            let bus = &s.buses[send.bus].name;
            println!("  send to \"{bus}\": {:+.2} dB, pan {:+.2}, pre-fader {}", crate::gain_to_db(send.level), send.pan, send.pre_fader);
        }
        println!("  rack:{}", rack(RackTarget::Track(i)));
    }
    for (i, b) in s.buses.iter().enumerate() {
        println!("bus {i} \"{}\": {:+.2} dB, pan {:+.2}, mute {}", b.name, crate::gain_to_db(b.gain), b.pan, b.mute);
        println!("  rack:{}", rack(RackTarget::Bus(i)));
    }
    println!("master: {:+.2} dB\n  rack:{}", crate::gain_to_db(s.master), rack(RackTarget::Master));
    for note in &imported.notes {
        println!("note: {note}");
    }
}

#[test]
fn a_deeply_nested_effects_rack_imports() {
    let dir = Dir::new("deep");
    let depth = 20_000;
    let nest = format!("{}<component componentID=\"x\" powered=\"true\"/>{}", "<g>".repeat(depth), "</g>".repeat(depth));
    let body = format!(
        r#"<session audioChannelType="stereo" sampleRate="48000"><tracks><audioTrack id="10001"><trackParameters><name>T</name></trackParameters><effectsRack preFader="true"><slot powered="true">{nest}</slot></effectsRack>{nest}</audioTrack></tracks></session>"#
    );
    let path = dir.sesx(&body);
    let result = import_sesx(&path);

    assert_eq!(result.map(|i| i.session.tracks.len()).ok(), Some(1));
}

#[test]
fn a_pan_value_is_read_as_percent() {
    let dir = Dir::new("pan-percent");
    let mut t = T::new(10001, "Track 1");
    t.pan = 0.01;

    let imported = import_sesx(&dir.sesx(&S::new(vec![t], vec![]).xml())).unwrap();

    assert!((imported.session.tracks[0].pan - 0.01).abs() < 1e-6);
}

#[test]
fn send_levels_import_as_audition_shows_them() {
    let dir = Dir::new("send-taps");
    let mut voice = T::new(10001, "Voice Over");
    voice.sends = format!("<sendList>{}{}</sendList>", send_slot(10003, true, 0.25, 0.0), send_slot(10003, false, 0.25, 0.0));
    let mut s = S::new(vec![voice], vec![]);
    s.extra_tracks = bus_xml(10003, "Reverb", 1.0, 10000, "", "");

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    let levels: Vec<(f32, bool)> = imported.session.tracks[0].sends.iter().map(|s| (s.level, s.pre_fader)).collect();
    assert_eq!(levels, [(0.25, true), (0.25, false)]);
}

#[test]
fn an_imported_session_mixes_with_audition_pan_law() {
    let dir = Dir::new("pan-law");
    let a = dir.wav("a.wav", 48_000, &[vec![0.5; 100], vec![0.5; 100]]);
    let mut t = T::new(10001, "Track 1");
    t.pan = -0.5;
    t.clips = vec![C::new(0, 0, 100, 0)];

    let imported = import_sesx(&dir.sesx(&S::new(vec![t], vec![(0, slash(&a), None)]).xml())).unwrap();

    let out = rendered(&imported.session);
    let db = [crate::gain_to_db(out[0] / 0.5), crate::gain_to_db(out[1] / 0.5)];
    assert!((db[0] + 0.97).abs() < 0.01 && (db[1] + 6.99).abs() < 0.01, "{db:?}");
}

#[test]
fn a_limiter_ceiling_down_to_auditions_minus_100_db_imports_without_a_note() {
    use crate::sesx_effects::tests::hard_limiter_xml;
    let dir = Dir::new("ceiling");
    let mut voice = T::new(10001, "Voice Over");
    voice.effects = rack(true, &[&hard_limiter_xml([0.6, 2.0 / 3.0, 0.0, 0.0, 1.0])]);

    let imported = import_sesx(&dir.sesx(&S::new(vec![voice], vec![]).xml())).unwrap();

    let notes: Vec<String> = imported.notes.iter().map(ToString::to_string).collect();
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn a_delay_slot_imports_as_our_delay_without_notes() {
    use crate::sesx_effects::tests::delay_xml;
    let dir = Dir::new("delay");
    let mut voice = T::new(10001, "Voice Over");
    voice.effects = rack(true, &[&delay_xml([1.0, 0.0, 0.641, 0.705_1, 0.0, 0.506, 0.0, 0.0625])]);

    let imported = import_sesx(&dir.sesx(&S::new(vec![voice], vec![]).xml())).unwrap();

    assert!(imported.notes.is_empty(), "{:?}", imported.notes);
    let slot = &imported.session.rack(RackTarget::Track(0)).unwrap().slots[0];
    assert_eq!((slot.settings.kind, slot.imported.is_none(), slot.bypass), (crate::EffectKind::Delay, true, false));
    let want = [500.0, 0.0, 64.1, 205.1, 0.0, 50.6];
    assert!(slot.settings.values.iter().zip(want).all(|(v, w)| (v - w).abs() < 1e-3), "{:?}", slot.settings.values);
}

#[test]
fn a_multiband_on_the_master_rack_imports_as_our_multiband_without_notes() {
    use crate::sesx_effects::tests::{FHD_SETTINGS, fhd_multiband, multiband_xml};
    let dir = Dir::new("multiband");
    let mut s = S::new(vec![T::new(10001, "Voice Over")], vec![]);
    s.master_effects = rack(true, &[&multiband_xml(&fhd_multiband())]);

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    assert!(imported.notes.is_empty(), "{:?}", imported.notes);
    let slot = &imported.session.rack(RackTarget::Master).unwrap().slots[0];
    assert_eq!((slot.settings.kind, slot.imported.is_none(), slot.bypass), (crate::EffectKind::Multiband, true, false));
    assert_eq!(slot.settings.values, FHD_SETTINGS);
}

#[test]
fn a_mastering_on_the_master_rack_imports_as_our_mastering_without_notes() {
    use crate::sesx_effects::tests::{FHD_MASTERING, FHD_MASTERING_SETTINGS, mastering_xml};
    let dir = Dir::new("mastering");
    let mut s = S::new(vec![T::new(10001, "Voice Over")], vec![]);
    s.master_effects = rack(true, &[&mastering_xml(&FHD_MASTERING)]);

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    assert!(imported.notes.is_empty(), "{:?}", imported.notes);
    let slot = &imported.session.rack(RackTarget::Master).unwrap().slots[0];
    assert_eq!((slot.settings.kind, slot.imported.is_none(), slot.bypass), (crate::EffectKind::Mastering, true, false));
    assert_eq!((slot.settings.values.as_slice(), slot.settings.choice), (&FHD_MASTERING_SETTINGS[..], 1));
}

#[test]
fn a_studio_reverb_slot_on_a_bus_imports_as_our_reverb_without_notes() {
    use crate::sesx_effects::tests::{GREAT_HALL, delay_xml, reverb_xml};
    let dir = Dir::new("reverb");
    let mut s = S::new(vec![T::new(10001, "Voice Over")], vec![]);
    let delay = delay_xml([0.75, 0.0, 0.5, 0.25, 1.0, 0.2, 0.5, 0.0625]).replace(r#"slotIndex="3""#, r#"slotIndex="1""#);
    s.extra_tracks = bus_xml(10003, "Reverb", 1.0, 10000, "", &rack(true, &[&reverb_xml(&GREAT_HALL), &delay]));

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    assert!(imported.notes.is_empty(), "{:?}", imported.notes);
    let slots = &imported.session.rack(RackTarget::Bus(0)).unwrap().slots;
    let kinds: Vec<_> = slots.iter().map(|s| (s.settings.kind, s.imported.is_none(), s.bypass)).collect();
    assert_eq!(kinds, [(crate::EffectKind::Reverb, true, false), (crate::EffectKind::Delay, true, false)]);
}

#[test]
fn a_powered_off_dynamics_processing_slot_imports_as_ours_bypassed_without_notes() {
    use crate::sesx_effects::tests::{MUSIC_UNDER_VOICE, MUSIC_UNDER_VOICE_SETTINGS, dynamics_processing_xml};
    let dir = Dir::new("dynamics-processing");
    let mut music = T::new(10002, "Music");
    music.effects = rack(true, &[&dynamics_processing_xml(&MUSIC_UNDER_VOICE, false)]);
    let s = S::new(vec![music], vec![]);

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    assert!(imported.notes.is_empty(), "{:?}", imported.notes);
    let slot = &imported.session.rack(RackTarget::Track(0)).unwrap().slots[0];
    assert_eq!((slot.settings.kind, slot.imported.is_none(), slot.bypass), (crate::EffectKind::DynamicsProcessing, true, true));
    assert!(slot.settings.values.iter().zip(MUSIC_UNDER_VOICE_SETTINGS).all(|(v, w)| (v - w).abs() < 1e-2), "{:?}", slot.settings.values);
}

#[test]
fn a_dereverb_slot_imports_as_our_dereverb_without_notes() {
    use crate::sesx_effects::tests::{DADS_DEREVERB, dereverb_xml};
    let dir = Dir::new("dereverb");
    let mut voice = T::new(10001, "Voice Over");
    voice.effects = rack(true, &[&dereverb_xml(DADS_DEREVERB)]);
    let s = S::new(vec![voice], vec![]);

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    assert!(imported.notes.is_empty(), "{:?}", imported.notes);
    let slot = &imported.session.rack(RackTarget::Track(0)).unwrap().slots[0];
    assert_eq!((slot.settings.kind, slot.imported.is_none(), slot.bypass), (crate::EffectKind::DeReverb, true, false));
    assert!((slot.settings.values[0] - 15.41).abs() < 1e-4 && slot.settings.choice == 1, "{:?}", slot.settings);
}

#[test]
fn a_mapped_slot_keeps_its_audition_preset_name_and_a_kept_slot_has_none() {
    use crate::sesx_effects::tests::{GREAT_HALL, delay_xml, reverb_xml};
    let dir = Dir::new("preset-names");
    let mut voice = T::new(10001, "Voice Over");
    let delay = delay_xml([0.75, 0.0, 0.5, 0.25, 1.0, 0.2, 0.5, 0.0625]).replace(r#"slotIndex="3""#, r#"slotIndex="1""#);
    let kept = DEESSER.replace("(Custom)", "Robot Voice");
    voice.effects = rack(true, &[&reverb_xml(&GREAT_HALL), &delay, &kept]);

    let imported = import_sesx(&dir.sesx(&S::new(vec![voice], vec![]).xml())).unwrap();

    let slots = &imported.session.rack(RackTarget::Track(0)).unwrap().slots;
    let presets: Vec<(crate::EffectKind, Option<&str>)> = slots.iter().map(|s| (s.settings.kind, s.preset.as_deref())).collect();
    assert_eq!(
        presets,
        [(crate::EffectKind::Reverb, Some("Great Hall")), (crate::EffectKind::Delay, None), (crate::EffectKind::Imported, None)]
    );
}

fn levelled_rack(levels: [(&str, f64); 3]) -> String {
    let parts = levels.map(|(id, v)| {
        format!(
            r#"<component componentID="Audition.Fader" id="{id}" powered="true"><parameter index="0" parameterValue="{v}"/><parameter index="1" parameterValue="0"/></component>"#
        )
    });
    format!(r#"<effectsRack preFader="true">{}</effectsRack>"#, parts.concat())
}

#[test]
fn a_rack_output_level_imports_as_its_gain_and_input_or_mix_levels_are_reported() {
    let dir = Dir::new("rack-levels");
    let mut voice = T::new(10001, "Voice Over");
    voice.effects = levelled_rack([("rackMix", 0.0), ("rackInput", 1.0), ("rackOutput", 0.5)]);
    let mut s = S::new(vec![voice], vec![]);
    s.extra_tracks = bus_xml(10003, "Reverb", 1.0, 10000, "", &levelled_rack([("rackMix", 0.0), ("rackInput", 2.0), ("rackOutput", 1.0)]));
    s.master_effects = levelled_rack([("rackMix", 0.5), ("rackInput", 1.0), ("rackOutput", -0.5)]);

    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    let note = |feature: &str, place: &str| ImportNote::Unsupported { feature: feature.into(), place: place.into() };
    let session = &imported.session;
    assert!((session.tracks[0].rack.output_db + 6.0206).abs() < 1e-3, "{}", session.tracks[0].rack.output_db);
    assert_eq!(session.buses[0].rack.output_db, 0.0);
    assert_eq!(session.master_rack.output_db, crate::RACK_OUTPUT_MIN_DB);
    assert_eq!(imported.notes.len(), 3, "{:?}", imported.notes);
    assert!(imported.notes.contains(&note("Rack input gain", "Reverb")));
    assert!(imported.notes.contains(&note("Rack mix", "Master")));
    assert!(imported.notes.iter().any(|n| n.to_string().starts_with("Rack output gain on Master set to")), "{:?}", imported.notes);
}

#[test]
fn the_session_bit_depth_imports_and_an_odd_one_is_reported() {
    let dir = Dir::new("bits");
    let mut s = S::new(Vec::new(), Vec::new());
    assert_eq!(import_sesx(&dir.sesx(&s.xml())).unwrap().session.bit_depth, 16);

    s.bit_depth = "20";
    let imported = import_sesx(&dir.sesx(&s.xml())).unwrap();

    assert_eq!(imported.session.bit_depth, 32);
    assert_eq!(imported.notes, [ImportNote::Unsupported { feature: "20-bit sample depth".into(), place: "session".into() }]);
}

#[test]
fn an_empty_template_keeps_its_length() {
    let dir = Dir::new("template");
    let mut s = S::new(vec![T::new(10001, "Voice Over"), T::new(10002, "Music")], Vec::new());
    (s.rate, s.duration) = (44_100, 1_323_000);

    let session = import_sesx(&dir.sesx(&s.xml())).unwrap().session;

    assert_eq!((session.frames(), session.length()), (0, 1_323_000));
}

#[test]
fn a_clip_past_the_session_length_extends_it() {
    let dir = Dir::new("past");
    let a = dir.wav("a.wav", 48_000, &[wave(500, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    t.clips = vec![C::new(0, 100, 400, 0)];
    let mut s = S::new(vec![t], vec![(0, slash(&a), None)]);
    s.duration = 250;

    let session = import_sesx(&dir.sesx(&s.xml())).unwrap().session;

    assert_eq!((session.min_length, session.length()), (250, 400));
}

#[test]
fn a_front_clip_crossfades_only_the_neighbour_audition_crossfaded_and_keeps_its_other_fade() {
    let dir = Dir::new("per-pair");
    let a = dir.wav("a.wav", 48_000, &[wave(1000, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    let mut first = C::new(0, 0, 300, 0);
    first.fade_out = (50, "cosine");
    let mut middle = C::new(0, 250, 550, 0);
    middle.z = 1;
    middle.fade_in = (50, "lin");
    middle.fade_out = (30, "log");
    let last = C::new(0, 500, 800, 0);
    t.clips = vec![first, middle, last];

    let imported = import_sesx(&dir.sesx(&S::new(vec![t], vec![(0, slash(&a), None)]).xml())).unwrap();

    let track = &imported.session.tracks[0];
    let middle = track.clips.iter().position(|c| c.at == 250).expect("middle clip");
    assert_eq!(track.crossfades().iter().map(|x| (x.front, x.span)).collect::<Vec<_>>(), [(middle, Span { start: 250, end: 300 })]);
    let clip = &track.clips[middle];
    assert_eq!((clip.head.crossfade, clip.tail.crossfade), (true, false));
    assert_eq!((clip.fade_in, clip.fade_out), (faded(0, FadeShape::Linear), faded(30, FadeShape::Logarithmic)));
}

#[test]
fn a_zero_length_imported_fade_keeps_its_shape_for_a_later_crossfade() {
    let dir = Dir::new("zero-fade");
    let a = dir.wav("a.wav", 48_000, &[wave(1000, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    t.clips = vec![C::new(0, 0, 300, 0)];

    let mut session = import_sesx(&dir.sesx(&S::new(vec![t], vec![(0, slash(&a), None)]).xml())).unwrap().session;
    let source = session.tracks[0].clips[0].source.clone().expect("source");
    session.add_clip(0, Clip { fade_in: Fade::NONE, ..Clip::whole(source, 200) });
    session.restack(0, 0, true);

    let x = session.tracks[0].crossfades()[0];
    assert_eq!((x.front, x.span), (0, Span { start: 200, end: 300 }));
    assert_eq!(session.tracks[0].clips[0].fade_out, faded(0, FadeShape::SCurve));
}

#[test]
fn a_front_clip_audition_crossfaded_with_a_clip_beneath_another_covers_both_and_keeps_every_fade() {
    let dir = Dir::new("pair-under");
    let a = dir.wav("a.wav", 48_000, &[wave(1000, 0.05)]);
    let mut t = T::new(10001, "Track 1");
    let mut first = C::new(0, 0, 300, 0);
    first.fade_out = (50, "cosine");
    let mut mid = C::new(0, 100, 400, 0);
    mid.z = 1;
    let mut front = C::new(0, 250, 700, 0);
    front.z = 2;
    front.fade_in = (50, "cosine");
    t.clips = vec![first, mid, front];

    let imported = import_sesx(&dir.sesx(&S::new(vec![t], vec![(0, slash(&a), None)]).xml())).unwrap();

    let track = &imported.session.tracks[0];
    assert_eq!(track.crossfades(), []);
    let at = |frame| track.clips.iter().find(|c| c.at == frame).expect("clip");
    assert_eq!(at(0).fade_out, faded(50, FadeShape::SCurve));
    assert_eq!(at(250).fade_in, faded(50, FadeShape::SCurve));
}
