use super::*;
use crate::{AudioData, EffectKind, ImportNote, Join, RackTarget, render_all};
use std::path::Component;

struct Dir(tempfile::TempDir);

impl Dir {
    fn new(name: &str) -> Dir {
        Dir::under(&std::env::temp_dir(), name)
    }

    fn under(base: &Path, name: &str) -> Dir {
        Dir(tempfile::Builder::new().prefix(&format!("fm-studio-session-{name}-")).tempdir_in(base).expect("temp dir"))
    }
}

fn write_wav(path: &Path, rate: u32, channels: &[Vec<f32>]) -> Arc<Peaks> {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let spec = hound::WavSpec {
        channels: channels.len() as u16,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..channels[0].len() {
        for c in channels {
            w.write_sample(c[i]).unwrap();
        }
    }
    w.finalize().unwrap();
    Arc::new(load(path).unwrap())
}

fn wave(n: usize, step: f32) -> Vec<f32> {
    (0..n).map(|i| (i as f32 * step).sin() * 0.8).collect()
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

fn json(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn clip(source: &Arc<Peaks>, offset: u64, len: u64, at: u64) -> Clip {
    Clip { source: Some(source.clone()), offset, len, at, fade_in: Fade::NONE, fade_out: Fade::NONE, gain: 1.0, ..Clip::silence(0, 0) }
}

#[test]
fn round_trip_keeps_the_mix() {
    let dir = Dir::new("round-trip");
    let a = write_wav(&dir.0.path().join("audio").join("a.wav"), 48_000, &[wave(400, 0.05), wave(400, 0.031)]);
    let b = write_wav(&dir.0.path().join("b.wav"), 48_000, &[wave(300, 0.11)]);
    let mut s = Session::multitrack(48_000, 2);
    for name in ["Vox", "Gtr", "Keys"] {
        s.add_track(name);
    }
    let mut first = clip(&a, 10, 200, 5);
    first.fade_in = Fade { len: 40, shape: FadeShape::SCurve, skip: 0 };
    first.fade_out = Fade { len: 30, shape: FadeShape::Logarithmic, skip: 0 };
    s.tracks[0].clips = vec![first, Clip::silence(20, 205), clip(&a, 0, 50, 300)];
    s.tracks[0].gain = 0.5;
    s.tracks[0].pan = -0.3;
    s.tracks[0].armed = true;
    s.tracks[1].clips = vec![clip(&b, 0, 300, 100)];
    s.tracks[1].pan = 0.75;
    s.tracks[1].gain = 1.7;
    s.tracks[2].clips = vec![clip(&b, 20, 100, 0)];
    s.tracks[2].mute = true;
    s.master = 0.7;
    let path = dir.0.path().join("song.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    assert_close(&rendered(&loaded), &rendered(&s));
    assert_eq!((loaded.rate, loaded.channels), (48_000, 2));
    assert!((loaded.master - 0.7).abs() < 1e-6);
    let t = &loaded.tracks[0];
    assert_eq!((t.name.as_str(), t.pan, t.mute, t.solo, t.armed), ("Vox", -0.3, false, false, true));
    assert!((t.gain - 0.5).abs() < 1e-6);
    assert_eq!(t.clips[0].fade_in, Fade { len: 40, shape: FadeShape::SCurve, skip: 0 });
    assert_eq!(t.clips[0].fade_out, Fade { len: 30, shape: FadeShape::Logarithmic, skip: 0 });
    assert!(t.clips[1].source.is_none());
    assert!(loaded.tracks[2].mute);
}

#[test]
fn round_trip_keeps_overlapping_clips_their_stacking_and_crossfades() {
    let dir = Dir::new("layered");
    let a = write_wav(&dir.0.path().join("a.wav"), 48_000, &[wave(400, 0.05)]);
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("Vox");
    s.add_clip(0, clip(&a, 0, 300, 0));
    s.add_clip(0, Clip { tail: Join { crossfade: false, asymmetric: true }, ..clip(&a, 0, 100, 50) });
    s.add_clip(0, Clip { head: Join { crossfade: true, asymmetric: false }, ..clip(&a, 0, 300, 250) });
    s.restack(0, 0, true);
    let path = dir.0.path().join("layered.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    let stacking = |s: &Session| s.tracks[0].clips.iter().map(|c| (c.at, c.z, c.head, c.tail)).collect::<Vec<_>>();
    assert_eq!(stacking(&loaded), stacking(&s));
    assert_eq!(loaded.tracks[0].crossfades(), s.tracks[0].crossfades());
    assert_eq!(loaded.tracks[0].crossfades().len(), 1);
    assert_close(&rendered(&loaded), &rendered(&s));
}

#[test]
fn round_trip_keeps_solo() {
    let dir = Dir::new("solo");
    let a = write_wav(&dir.0.path().join("a.wav"), 48_000, &[wave(100, 0.2)]);
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("a");
    s.add_track("b");
    s.tracks[0].clips = vec![clip(&a, 0, 100, 0)];
    s.tracks[1].clips = vec![clip(&a, 0, 100, 0)];
    s.tracks[1].solo = true;
    s.tracks[1].pan = 1.0;
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    assert!(loaded.tracks[1].solo && !loaded.tracks[0].solo);
    assert_close(&rendered(&loaded), &rendered(&s));
}

#[test]
fn silence_clips_are_stored_as_null() {
    let dir = Dir::new("silence");
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("a");
    s.tracks[0].clips = vec![Clip::silence(50, 10)];
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();

    let v = json(&path);
    assert!(v["tracks"][0]["clips"][0]["source"].is_null());
    assert_eq!(v["sources"].as_array().unwrap().len(), 0);
    let loaded = load_session(&path).unwrap();
    assert_eq!(loaded.frames(), 60);
}

#[test]
fn zero_gain_round_trips_as_silence() {
    let dir = Dir::new("zero-gain");
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("a");
    s.tracks[0].gain = 0.0;
    s.master = 0.0;
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    assert_eq!((loaded.tracks[0].gain, loaded.master), (0.0, 0.0));
}

#[test]
fn json_follows_the_version_6_shape() {
    let dir = Dir::new("shape");
    let a = write_wav(&dir.0.path().join("a.wav"), 48_000, &[wave(10, 0.2)]);
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Track 1");
    let mut c = clip(&a, 0, 10, 0);
    c.fade_out = Fade { len: 4, shape: FadeShape::SCurve, skip: 0 };
    s.tracks[0].clips = vec![c];
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();

    let v = json(&path);
    assert_eq!(v["format"], "fm-studio-session");
    assert_eq!(v["version"], 6);
    assert_eq!(v["rate"], 48_000);
    assert_eq!(v["channels"], 2);
    assert_eq!(v["master_db"], 0.0);
    assert_eq!(v["tracks"][0]["gain_db"], 0.0);
    assert_eq!(v["tracks"][0]["clips"][0]["source"], 0);
    assert_eq!(v["tracks"][0]["clips"][0]["fade_in"], serde_json::json!({"len": 0, "shape": "linear", "skip": 0}));
    assert_eq!(v["tracks"][0]["clips"][0]["fade_out"], serde_json::json!({"len": 4, "shape": "s_curve", "skip": 0}));
    let stacking = ["z", "head", "tail"].map(|k| v["tracks"][0]["clips"][0][k].clone());
    let join = serde_json::json!({"crossfade": true, "asymmetric": true});
    assert_eq!(stacking, [serde_json::json!(0), join.clone(), join]);
    let absent = |o: &serde_json::Value, keys: &[&str]| keys.iter().all(|k| o.get(k).is_none());
    assert!(absent(&v, &["pan_law", "min_length", "master_rack", "markers", "master_height", "master_collapsed"]));
    assert!(absent(&v["tracks"][0], &["rack", "height", "collapsed"]));
    assert!(absent(&v["tracks"][0]["clips"][0], &["volume", "pan"]));
}

#[test]
fn a_loaded_session_uses_the_constant_power_law() {
    let dir = Dir::new("pan-law");
    let path = dir.0.path().join("s.fmsession");

    save_session(&Session::empty(48_000, 2), &path).unwrap();

    assert_eq!(load_session(&path).unwrap().pan_law, crate::PanLaw::ConstantPower);
}

#[test]
fn unsaved_audio_is_written_to_the_recorded_folder() {
    let dir = Dir::new("recorded");
    let take = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![wave(64, 0.3), wave(64, 0.1)]))));
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Vox: lead");
    s.tracks[0].clips = vec![clip(&take, 4, 50, 0), clip(&take, 0, 4, 60)];
    let path = dir.0.path().join("song.fmsession");

    save_session(&s, &path).unwrap();

    let written = dir.0.path().join("song Recorded").join("Vox_ lead_1.wav");
    assert_eq!(take.data().origin.path(), Some(written.clone()));
    let v = json(&path);
    assert_eq!(v["sources"], serde_json::json!([{"path": "song Recorded/Vox_ lead_1.wav"}]));
    let loaded = load_session(&path).unwrap();
    assert_close(&rendered(&loaded), &rendered(&s));
    let [c0, c1] = &loaded.tracks[0].clips[..] else { panic!("expected two clips") };
    assert!(Arc::ptr_eq(c0.source.as_ref().unwrap(), c1.source.as_ref().unwrap()));
}

#[test]
fn saving_again_reuses_the_written_take() {
    let dir = Dir::new("save-twice");
    let take = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![wave(16, 0.3)]))));
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("Vox");
    s.tracks[0].clips = vec![clip(&take, 0, 16, 0)];
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    s.tracks[0].gain = 0.25;
    save_session(&s, &path).unwrap();

    let recorded: Vec<_> = std::fs::read_dir(dir.0.path().join("s Recorded")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(recorded, ["Vox_1.wav"]);
    let files: Vec<_> = std::fs::read_dir(dir.0.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(files.len(), 2, "temporary file left behind: {files:?}");
    assert!((load_session(&path).unwrap().tracks[0].gain - 0.25).abs() < 1e-6);
}

#[test]
fn second_unsaved_take_gets_the_next_number() {
    let dir = Dir::new("numbering");
    let take = |v: f32| Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![v; 8]]))));
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("Vox");
    s.tracks[0].clips = vec![clip(&take(0.1), 0, 8, 0), clip(&take(0.2), 0, 8, 8)];
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();

    let v = json(&path);
    assert_eq!(v["sources"], serde_json::json!([{"path": "s Recorded/Vox_1.wav"}, {"path": "s Recorded/Vox_2.wav"}]));
}

#[test]
fn sources_outside_the_session_folder_keep_absolute_paths() {
    let dir = Dir::new("outside");
    let other = Dir::new("outside-audio");
    let inside = write_wav(&dir.0.path().join("in.wav"), 48_000, &[wave(10, 0.2)]);
    let outside = write_wav(&other.0.path().join("out.wav"), 48_000, &[wave(10, 0.3)]);
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("a");
    s.tracks[0].clips = vec![clip(&inside, 0, 10, 0), clip(&outside, 0, 10, 10)];
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();

    let v = json(&path);
    assert_eq!(v["sources"][0]["path"], "in.wav");
    assert_eq!(v["sources"][1]["path"], other.0.path().join("out.wav").to_string_lossy().as_ref());
    assert_close(&rendered(&load_session(&path).unwrap()), &rendered(&s));
}

#[test]
fn source_at_another_rate_is_resampled_and_keeps_its_origin() {
    let dir = Dir::new("rate");
    let a = write_wav(&dir.0.path().join("a.wav"), 44_100, &[wave(441, 0.02)]);
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("a");
    s.tracks[0].clips = vec![clip(&a, 0, 441, 0)];
    let path = dir.0.path().join("s.fmsession");
    save_session(&s, &path).unwrap();

    let loaded = load_session(&path).unwrap();

    let source = loaded.tracks[0].clips[0].source.clone().unwrap();
    assert_eq!((source.data().rate, source.data().frames()), (48_000, 480));
    assert_eq!(source.data().origin.current(), Some(dir.0.path().join("a.wav")));
    assert_eq!(json(&path)["sources"], serde_json::json!([{"path": "a.wav"}]));
}

#[test]
fn fade_skip_round_trips() {
    let dir = Dir::new("fade-skip");
    let a = write_wav(&dir.0.path().join("a.wav"), 48_000, &[wave(40, 0.2)]);
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("a");
    let mut c = clip(&a, 0, 40, 0);
    c.fade_in = Fade { len: 30, shape: FadeShape::SCurve, skip: 12 };
    c.fade_out = Fade { len: 20, shape: FadeShape::Linear, skip: 19 };
    s.tracks[0].clips = vec![c];
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    let c = &loaded.tracks[0].clips[0];
    assert_eq!((c.fade_in, c.fade_out), (s.tracks[0].clips[0].fade_in, s.tracks[0].clips[0].fade_out));
    assert_close(&rendered(&loaded), &rendered(&s));
}

#[test]
fn missing_source_names_the_file() {
    let dir = Dir::new("missing");
    let path = dir.0.path().join("s.fmsession");
    let body = r#"{"format":"fm-studio-session","version":6,"rate":48000,"channels":1,"bit_depth":32,"master_db":0.0,
        "sources":[{"path":"gone.wav"}],"tracks":[]}"#;
    std::fs::write(&path, body).unwrap();
    match load_session(&path).err().unwrap() {
        SessionError::Source { path, .. } => assert_eq!(path, dir.0.path().join("gone.wav")),
        e => panic!("expected Source, got {e}"),
    }
}

fn parse_error(name: &str, body: &str) -> bool {
    let dir = Dir::new(name);
    let path = dir.0.path().join("s.fmsession");
    std::fs::write(&path, body).unwrap();
    matches!(load_session(&path), Err(SessionError::Parse(_)))
}

#[test]
fn malformed_json_is_a_parse_error() {
    assert!(parse_error("malformed", "{\"format\": \"fm-studio-session\", "));
}

#[test]
fn wrong_format_or_version_is_a_parse_error() {
    assert!(parse_error(
        "format",
        r#"{"format":"other","version":6,"rate":48000,"channels":1,"bit_depth":32,"master_db":0.0,"sources":[],"tracks":[]}"#
    ));
    assert!(parse_error(
        "version",
        r#"{"format":"fm-studio-session","version":7,"rate":48000,"channels":1,"bit_depth":32,"master_db":0.0,"sources":[],"tracks":[]}"#
    ));
}

#[test]
fn a_version_4_file_is_rejected() {
    let dir = Dir::new("version-4");
    let path = dir.0.path().join("s.fmsession");
    let body = r#"{"format":"fm-studio-session","version":4,"rate":48000,"channels":2,"master_db":0.0,"sources":[],"tracks":[]}"#;
    std::fs::write(&path, body).unwrap();

    let error = load_session(&path).err().unwrap();

    assert_eq!(error.to_string(), "the session file is damaged: version 4 is not supported");
}

#[test]
fn clips_that_cannot_render_are_a_parse_error() {
    let dir = Dir::new("bad-clips");
    write_wav(&dir.0.path().join("a.wav"), 48_000, &[wave(10, 0.2)]);
    let session = |clips: &str| {
        format!(
            r#"{{"format":"fm-studio-session","version":6,"rate":48000,"channels":1,"bit_depth":32,"master_db":0.0,
            "sources":[{{"path":"a.wav"}}],"tracks":[{{"name":"t","gain_db":0.0,"pan":0.0,"mute":false,"solo":false,
            "armed":false,"clips":[{clips}]}}]}}"#
        )
    };
    let clip = |source: &str, offset: u64, len: u64, at: u64| {
        format!(
            r#"{{"source":{source},"offset":{offset},"len":{len},"at":{at},"fade_in":{{"len":0,"shape":"linear","skip":0}},"fade_out":{{"len":0,"shape":"linear","skip":0}},"gain_db":0.0,"z":0,"head":{{"crossfade":true,"asymmetric":true}},"tail":{{"crossfade":true,"asymmetric":true}}}}"#
        )
    };
    let path = dir.0.path().join("s.fmsession");
    let check = |clips: String| {
        std::fs::write(&path, session(&clips)).unwrap();
        load_session(&path)
    };

    assert!(matches!(check(clip("0", 5, 6, 0)), Err(SessionError::Parse(_))));
    assert!(matches!(check(clip("3", 0, 2, 0)), Err(SessionError::Parse(_))));
    assert!(matches!(check(clip("null", 0, 0, 0)), Err(SessionError::Parse(_))));
    let faded = |fade: &str| clip("0", 0, 5, 0).replacen(r#""len":0,"shape":"linear","skip":0"#, fade, 1);
    assert!(matches!(check(faded(r#""len":4,"shape":"linear","skip":4"#)), Err(SessionError::Parse(_))));
    assert!(matches!(check(faded(r#""len":0,"shape":"linear","skip":1"#)), Err(SessionError::Parse(_))));
    assert!(matches!(check(faded(r#""len":1099511627777,"shape":"linear","skip":0"#)), Err(SessionError::Parse(_))));
    assert_eq!(check(faded(r#""len":4,"shape":"linear","skip":3"#)).unwrap().tracks[0].clips[0].fade_in.skip, 3);
    let longer = check(faded(r#""len":8,"shape":"linear","skip":0"#)).unwrap().tracks[0].clips[0].fade_in;
    assert_eq!(longer, Fade { len: 8, shape: FadeShape::Linear, skip: 0 });
    assert_eq!(check(faded(r#""len":0,"shape":"linear","skip":0"#)).unwrap().tracks[0].clips[0].fade_in, Fade::NONE);
    assert_eq!(check(format!("{},{}", clip("0", 0, 5, 0), clip("null", 0, 5, 4))).unwrap().tracks[0].clips.len(), 2);
    let sorted = check(format!("{},{}", clip("0", 0, 5, 20), clip("null", 0, 5, 0))).unwrap();
    assert_eq!(sorted.tracks[0].clips.iter().map(|c| c.at).collect::<Vec<_>>(), [0, 20]);
}

fn header(rate: u32, channels: usize) -> String {
    format!(
        r#"{{"format":"fm-studio-session","version":6,"rate":{rate},"channels":{channels},"bit_depth":32,"master_db":0.0,"sources":[],"tracks":[]}}"#
    )
}

#[test]
fn a_channel_count_or_rate_out_of_range_is_a_parse_error() {
    for (rate, channels) in [(48_000, 0), (48_000, 33), (0, 2), (768_001, 2)] {
        assert!(parse_error("header", &header(rate, channels)), "rate {rate}, {channels} channels");
    }
    assert!(!parse_error("header", &header(768_000, 32)));
}

#[test]
fn a_clip_ending_past_2_pow_40_frames_is_a_parse_error() {
    let track = |at: u64| {
        format!(
            r#"{{"format":"fm-studio-session","version":6,"rate":48000,"channels":1,"bit_depth":32,"master_db":0.0,"sources":[],
            "tracks":[{{"name":"t","gain_db":0.0,"pan":0.0,"mute":false,"solo":false,"armed":false,
            "clips":[{{"source":null,"offset":0,"len":10,"at":{at},"fade_in":{{"len":0,"shape":"linear","skip":0}},"fade_out":{{"len":0,"shape":"linear","skip":0}},"gain_db":0.0,"z":0,"head":{{"crossfade":true,"asymmetric":true}},"tail":{{"crossfade":true,"asymmetric":true}}}}]}}]}}"#
        )
    };

    assert!(parse_error("far-clip", &track((1 << 40) - 9)));
    assert!(!parse_error("far-clip", &track((1 << 40) - 10)));
}

#[test]
fn a_source_whose_file_is_gone_is_written_to_the_recorded_folder_once() {
    let dir = Dir::new("gone-origin");
    let a = write_wav(&dir.0.path().join("a.wav"), 48_000, &[wave(40, 0.2)]);
    std::fs::remove_file(dir.0.path().join("a.wav")).unwrap();
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("Vox");
    s.tracks[0].clips = vec![clip(&a, 0, 40, 0)];
    let path = dir.0.path().join("s.fmsession");

    for _ in 0..3 {
        save_session(&s, &path).unwrap();
    }

    let recorded: Vec<_> = std::fs::read_dir(dir.0.path().join("s Recorded")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(recorded, ["Vox_1.wav"]);
    assert_eq!(json(&path)["sources"], serde_json::json!([{"path": "s Recorded/Vox_1.wav"}]));
    assert_close(&rendered(&load_session(&path).unwrap()), &rendered(&s));
}

#[test]
fn write_session_takes_source_paths_from_the_callback() {
    let dir = Dir::new("write-session");
    let other = Dir::new("write-session-elsewhere");
    let take = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![wave(16, 0.3)]))));
    let kept = write_wav(&dir.0.path().join("kept.wav"), 48_000, &[wave(16, 0.1)]);
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("Vox");
    s.tracks[0].clips = vec![clip(&take, 0, 8, 0), clip(&kept, 0, 16, 8), clip(&take, 8, 8, 24)];
    let path = dir.0.path().join("snap.fmsession");
    let mut asked = Vec::new();

    write_session(&s, &path, &mut |peaks| {
        asked.push(peaks.clone());
        Ok(if Arc::ptr_eq(peaks, &take) { dir.0.path().join("src").join("0.wav") } else { other.0.path().join("1.wav") })
    })
    .unwrap();

    assert_eq!(asked.len(), 2);
    assert!(Arc::ptr_eq(&asked[0], &take) && Arc::ptr_eq(&asked[1], &kept));
    let v = json(&path);
    let outside = other.0.path().join("1.wav").to_string_lossy().into_owned();
    assert_eq!(v["sources"], serde_json::json!([{"path": "src/0.wav"}, {"path": outside}]));
    assert_eq!(v["tracks"][0]["clips"][2]["source"], 0);
    assert_eq!(take.data().origin.path(), None);
    assert_eq!(kept.data().origin.current(), Some(dir.0.path().join("kept.wav")));
    assert!(!dir.0.path().join("snap Recorded").exists());
}

fn relative_to_cwd(path: &Path) -> PathBuf {
    let cwd = std::env::current_dir().unwrap();
    let shared = cwd.components().zip(path.components()).take_while(|(a, b)| a == b).count();
    let up = cwd.components().skip(shared).map(|_| Component::ParentDir);
    up.chain(path.components().skip(shared)).collect()
}

fn same_root_as_cwd() -> PathBuf {
    let cwd = std::env::current_dir().unwrap();
    let temp = std::env::temp_dir();
    if cwd.components().next() == temp.components().next() {
        temp
    } else {
        std::env::current_exe().unwrap().parent().unwrap().to_path_buf()
    }
}

#[test]
fn a_relative_session_path_stores_absolute_origins() {
    let dir = Dir::under(&same_root_as_cwd(), "relative");
    write_wav(&dir.0.path().join("a.wav"), 48_000, &[wave(20, 0.2)]);
    let take = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![wave(20, 0.3)]))));
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("Vox");
    s.tracks[0].clips = vec![clip(&take, 0, 20, 0)];
    let path = relative_to_cwd(&dir.0.path().join("s.fmsession"));
    assert!(path.is_relative());

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    let written = dir.0.path().join("s Recorded").join("Vox_1.wav").canonicalize().unwrap();
    let saved = take.data().origin.path().unwrap();
    let source = loaded.tracks[0].clips[0].source.clone().unwrap();
    let reloaded = source.data().origin.path().unwrap();
    assert!(saved.is_absolute() && reloaded.is_absolute());
    assert_eq!((saved.canonicalize().unwrap(), reloaded.canonicalize().unwrap()), (written.clone(), written));
}

#[test]
fn clip_gain_round_trips() {
    let dir = Dir::new("clip-gain");
    let a = write_wav(&dir.0.path().join("a.wav"), 48_000, &[wave(300, 0.05)]);
    let mut s = Session::multitrack(48_000, 1);
    s.add_track("a");
    s.tracks[0].clips =
        vec![Clip { gain: 0.25, ..clip(&a, 0, 100, 0) }, Clip { gain: 0.0, ..clip(&a, 100, 100, 100) }, clip(&a, 200, 100, 200)];
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    let gains: Vec<f32> = loaded.tracks[0].clips.iter().map(|c| c.gain).collect();
    assert!((gains[0] - 0.25).abs() < 1e-6 && gains[1..] == [0.0, 1.0], "{gains:?}");
    assert_close(&rendered(&loaded), &rendered(&s));
}

type ClipFields = (bool, u64, u64, u64, Fade, Fade, f32, Envelope, Envelope);

fn clip_fields(c: &Clip) -> ClipFields {
    (c.source.is_some(), c.offset, c.len, c.at, c.fade_in, c.fade_out, c.gain, c.volume.clone(), c.pan.clone())
}

fn assert_same(loaded: &Session, expected: &Session) {
    assert_eq!((loaded.rate, loaded.channels, loaded.master), (expected.rate, expected.channels, expected.master));
    assert_eq!(loaded.master_rack, expected.master_rack);
    assert_eq!(loaded.markers, expected.markers);
    let bus = |b: &crate::Bus| (b.name.clone(), b.gain, b.pan, b.mute, b.rack.clone());
    assert_eq!(loaded.buses.iter().map(bus).collect::<Vec<_>>(), expected.buses.iter().map(bus).collect::<Vec<_>>());
    assert_eq!(loaded.tracks.len(), expected.tracks.len());
    for (l, e) in loaded.tracks.iter().zip(&expected.tracks) {
        let mix = |t: &Track| (t.name.clone(), t.gain, t.pan, t.mute, t.solo, t.armed);
        assert_eq!(mix(l), mix(e));
        assert_eq!(l.rack, e.rack);
        assert_eq!((l.output, &l.sends), (e.output, &e.sends));
        let clips = |t: &Track| t.clips.iter().map(clip_fields).collect::<Vec<_>>();
        assert_eq!(clips(l), clips(e));
    }
    assert_close(&rendered(loaded), &rendered(expected));
}

fn print() -> Arc<NoisePrint> {
    let power = (0..2).map(|c| (0..1025).map(|i| ((i + c) as f32 * 0.37).sin().abs() * 1e-3).collect()).collect();
    Arc::new(NoisePrint::from_parts(48_000, power).unwrap())
}

fn points(points: &[(u64, f32)]) -> Envelope {
    Envelope { points: points.iter().map(|&(pos, value)| Point { pos, value }).collect() }
}

#[test]
fn racks_envelopes_and_markers_round_trip() {
    let dir = Dir::new("racks");
    let a = write_wav(&dir.0.path().join("a.wav"), 48_000, &[wave(400, 0.05), wave(400, 0.02)]);
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Vox");
    s.add_track("Bed");
    let mut c = clip(&a, 100, 200, 0);
    c.volume = points(&[(100, 1.0), (150, 0.25), (299, 1.7)]);
    c.pan = points(&[(120, -0.4)]);
    s.tracks[0].clips = vec![c, clip(&a, 0, 50, 200)];
    let mut eq = EffectSettings::of(EffectKind::Eq);
    eq.bands_on[2] = false;
    let comp = s.insert_slot(RackTarget::Track(0), 0, EffectSettings::of(EffectKind::Compressor), None).unwrap();
    s.insert_slot(RackTarget::Track(0), 1, EffectSettings::of(EffectKind::NoiseReduction), Some(print()));
    s.insert_slot(RackTarget::Track(1), 0, eq, None);
    s.insert_slot(RackTarget::Master, 0, EffectSettings::of(EffectKind::Limiter), None);
    s.slot_mut(RackTarget::Track(0), comp).unwrap().bypass = true;
    s.tracks[1].rack.output_db = -3.0;
    s.master_rack.output_db = 2.5;
    let intro = s.add_marker(30, 0);
    s.rename_marker(intro, "Intro");
    s.add_marker(10, 90);
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    assert_same(&loaded, &s);
    assert_eq!(loaded.tracks[0].rack.slots[1].print.as_deref(), Some(&*print()));
    let v = json(&path);
    assert_eq!(v["tracks"][0]["rack"][0]["bypass"], true);
    assert_eq!(v["tracks"][0]["rack"][1]["print"]["rate"], 48_000);
    assert_eq!(v["tracks"][0]["clips"][0]["pan"][0]["pos"], 120);
    assert!(v["tracks"][0]["clips"][1].get("volume").is_none());
    assert_eq!(v["master_rack"][0]["effect"]["kind"], "limiter");
    assert_eq!((v["tracks"][1]["rack_output_db"].as_f64(), v["master_rack_output_db"].as_f64()), (Some(-3.0), Some(2.5)));
    assert!(v["tracks"][0].get("rack_output_db").is_none());
    assert_eq!((loaded.tracks[1].rack.output_db, loaded.master_rack.output_db), (-3.0, 2.5));
    assert_eq!(v["markers"][1], serde_json::json!({"id": 1, "name": "Intro", "at": 30, "len": 0}));
}

fn v6(tracks: &str, rest: &str) -> String {
    format!(
        r#"{{"format":"fm-studio-session","version":6,"rate":48000,"channels":2,"bit_depth":32,"master_db":0.0,"sources":[],
        "tracks":[{tracks}]{rest}}}"#
    )
}

fn track_json(extra: &str, volume: &str) -> String {
    format!(
        r#"{{"name":"t","gain_db":0.0,"pan":0.0,"mute":false,"solo":false,"armed":false{extra},
        "clips":[{{"source":null,"offset":0,"len":10,"at":0,"fade_in":{{"len":0,"shape":"linear","skip":0}},
        "fade_out":{{"len":0,"shape":"linear","skip":0}},"gain_db":0.0,"volume":[{volume}],"z":0,"head":{{"crossfade":true,"asymmetric":true}},"tail":{{"crossfade":true,"asymmetric":true}}}}]}}"#
    )
}

const AMP: &str = r#"{"kind":"amplify","values":[0.0],"choice":0,"bands_on":[true,true,true,true,true,true,true,true,true]}"#;

#[test]
fn a_hand_written_file_loads() {
    let rack = format!(r#","rack":[{{"id":4,"effect":{AMP},"bypass":false}}]"#);
    let body = v6(&track_json(&rack, r#"{"pos":0,"value":0.5},{"pos":9,"value":1.0}"#), r#","markers":[]"#);

    assert!(!parse_error("hand-written-ok", &body));
}

#[test]
fn damaged_fields_are_parse_errors() {
    let slot = |id: u64, values: &str, print: &str| {
        format!(
            r#"{{"id":{id},"effect":{{"kind":"amplify","values":[{values}],"choice":0,"bands_on":[true,true,true,true,true,true,true,true,true]}},"bypass":false{print}}}"#
        )
    };
    let rack = |slots: &[String]| format!(r#","rack":[{}]"#, slots.join(","));
    let plain = track_json("", "");
    let master = format!(r#","master_rack":[{}]"#, slot(3, "0.0", ""));
    let twins = r#","markers":[{"id":1,"name":"a","at":0,"len":0},{"id":1,"name":"b","at":5,"len":0}]"#;
    let cases = [
        ("unsorted", v6(&track_json("", r#"{"pos":5,"value":1.0},{"pos":4,"value":1.0}"#), "")),
        ("same-pos", v6(&track_json("", r#"{"pos":5,"value":1.0},{"pos":5,"value":0.5}"#), "")),
        ("infinite", v6(&track_json("", r#"{"pos":5,"value":1e39}"#), "")),
        ("slot-ids", v6(&track_json(&rack(&[slot(1, "0.0", ""), slot(1, "0.0", "")]), ""), "")),
        ("slot-ids-master", v6(&track_json(&rack(&[slot(3, "0.0", "")]), ""), &master)),
        ("effect-value", v6(&track_json(&rack(&[slot(1, "1e39", "")]), ""), "")),
        ("print", v6(&track_json(&rack(&[slot(1, "0.0", r#","print":{"rate":48000,"power":[[1.0,2.0]]}"#)]), ""), "")),
        ("marker-far", v6(&plain, r#","markers":[{"id":1,"name":"a","at":1099511627776,"len":1}]"#)),
        ("marker-ids", v6(&plain, twins)),
        ("version-0", v6(&plain, "").replace(r#""version":6"#, r#""version":0"#)),
        ("slot-id-huge", v6(&track_json(&rack(&[slot(9_007_199_254_740_993, "0.0", "")]), ""), "")),
        ("marker-id-huge", v6(&plain, r#","markers":[{"id":9007199254740993,"name":"a","at":0,"len":0}]"#)),
        ("slot-counter-huge", v6(&plain, r#","last_slot_id":9007199254740993"#)),
    ];
    for (name, body) in cases {
        assert!(parse_error(name, &body), "{name} loaded");
    }
}

#[test]
fn ids_up_to_2_pow_53_load() {
    let rack = format!(r#","rack":[{{"id":9007199254740992,"effect":{AMP},"bypass":false}}]"#);
    let rest = r#","markers":[{"id":9007199254740992,"name":"a","at":0,"len":0}],"last_slot_id":9007199254740992"#;

    assert!(!parse_error("ids-2-pow-53", &v6(&track_json(&rack, ""), rest)));
}

#[test]
fn ids_issued_after_an_id_of_2_pow_53_still_load() {
    let dir = Dir::new("ids-after-2-pow-53");
    let rack = format!(r#","rack":[{{"id":9007199254740992,"effect":{AMP},"bypass":false}}]"#);
    let rest = r#","markers":[{"id":9007199254740992,"name":"a","at":0,"len":0}]"#;
    let path = dir.0.path().join("s.fmsession");
    std::fs::write(&path, v6(&track_json(&rack, ""), rest)).unwrap();
    let mut s = load_session(&path).unwrap();

    let slot = s.insert_slot(RackTarget::Master, 0, EffectSettings::of(EffectKind::Amplify), None);
    let marker = s.add_marker(5, 0);
    save_session(&s, &path).unwrap();

    assert_eq!((slot, marker), (None, 1));
    assert_eq!(load_session(&path).unwrap().markers.len(), 2);
}

#[test]
fn a_removed_slot_id_is_not_reused_after_save_and_load() {
    let dir = Dir::new("slot-counter");
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Vox");
    s.insert_slot(RackTarget::Track(0), 0, EffectSettings::of(EffectKind::Amplify), None);
    let newest = s.insert_slot(RackTarget::Track(0), 1, EffectSettings::of(EffectKind::Limiter), None).unwrap();
    s.remove_slot(RackTarget::Track(0), newest);
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let mut loaded = load_session(&path).unwrap();

    let next = loaded.insert_slot(RackTarget::Track(0), 1, EffectSettings::of(EffectKind::Limiter), None);
    assert_eq!(next, Some(newest + 1));
}

#[test]
fn numbers_that_are_not_finite_are_saved_as_values_that_load() {
    let dir = Dir::new("not-finite");
    let noise = AudioData::from_vecs(48_000, vec![vec![f32::NAN; 8_192]]);
    let noise = Session::single(Arc::new(Peaks::build(Arc::new(noise))), "noise");
    let print = Arc::new(NoisePrint::capture(&noise, crate::Span::between(0, 8_192)).unwrap());
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Vox");
    s.tracks[0].pan = f32::NAN;
    s.tracks[0].clips = vec![Clip { volume: points(&[(0, 1.0), (50, f32::NAN), (99, 0.5)]), ..Clip::silence(100, 0) }];
    let mut amplify = EffectSettings::of(EffectKind::Amplify);
    amplify.values[0] = f32::INFINITY;
    s.insert_slot(RackTarget::Track(0), 0, amplify, None);
    s.insert_slot(RackTarget::Master, 0, EffectSettings::of(EffectKind::NoiseReduction), Some(print));
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    assert_eq!(loaded.tracks[0].pan, 0.0);
    assert_eq!(loaded.tracks[0].clips[0].volume, points(&[(0, 1.0), (99, 0.5)]));
    assert_eq!(loaded.tracks[0].rack.slots[0].settings, EffectSettings::of(EffectKind::Amplify));
    assert!(loaded.master_rack.slots[0].print.is_none());
}

fn plugin_slot(path: PathBuf) -> crate::PluginSlot {
    let info = crate::PluginInfo {
        path,
        class_id: "464D53747564696F5465737446696C74".into(),
        name: "Gone Filter".into(),
        vendor: "Nobody".into(),
        version: "1.2.3".into(),
    };
    let state = crate::PluginState { component: vec![0, 255, 7, 128, 64], controller: b"ctl".to_vec() };
    crate::PluginSlot { info, state, latency: 64 }
}

#[test]
fn a_plugin_slot_whose_bundle_is_missing_keeps_its_state_through_save_and_load() {
    let dir = Dir::new("plugin");
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Vox");
    let plugin = plugin_slot(dir.0.path().join("Gone.vst3"));
    let id = s.insert_plugin(RackTarget::Track(0), 0, plugin.clone()).unwrap();
    let path = dir.0.path().join("s.fmsession");
    let again = dir.0.path().join("again.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();
    save_session(&loaded, &again).unwrap();

    let slot = &loaded.tracks[0].rack.slots[0];
    assert_eq!((slot.id, slot.settings.kind, slot.plugin.as_deref()), (id, EffectKind::Plugin, Some(&plugin)));
    assert_eq!(std::fs::read(&again).unwrap(), std::fs::read(&path).unwrap());
    let v = json(&path);
    assert_eq!(v["tracks"][0]["rack"][0]["plugin"]["format"], "vst3");
    assert_eq!(v["tracks"][0]["rack"][0]["plugin"]["component"], "AP8HgEA=");
    assert_eq!(v["tracks"][0]["rack"][0]["plugin"]["controller"], "Y3Rs");
    assert_eq!(v["tracks"][0]["rack"][0]["plugin"]["latency"], 64);
}

const IMPORTED: &str = r#","imported":{"name":"DeEsser","preset":"","component":"<component/>"}"#;

#[test]
fn damaged_plugin_slots_are_parse_errors() {
    let effect =
        |kind: &str| format!(r#"{{"kind":"{kind}","values":[],"choice":0,"bands_on":[true,true,true,true,true,true,true,true,true]}}"#);
    let plugin = |format: &str, component: &str| {
        format!(
            r#","plugin":{{"format":"{format}","path":"Gone.vst3","class_id":"00","name":"n","vendor":"v",
            "version":"1","latency":0,"component":"{component}","controller":""}}"#
        )
    };
    let slot = |kind: &str, plugin: &str| {
        let rack = format!(r#","rack":[{{"id":1,"effect":{},"bypass":false{plugin}}}]"#, effect(kind));
        v6(&track_json(&rack, ""), "")
    };
    assert!(!parse_error("plugin-ok", &slot("plugin", &plugin("vst3", "AP8H"))));
    assert!(!parse_error("imported-ok", &slot("imported", IMPORTED)));
    let cases = [
        ("plugin-without-data", slot("plugin", "")),
        ("plugin-bad-base64", slot("plugin", &plugin("vst3", "not base64!"))),
        ("plugin-format", slot("plugin", &plugin("vst2", "AP8H"))),
        ("plugin-on-amplify", slot("amplify", &plugin("vst3", "AP8H"))),
        ("imported-without-data", slot("imported", "")),
        ("imported-on-amplify", slot("amplify", IMPORTED)),
    ];
    for (name, body) in cases {
        assert!(parse_error(name, &body), "{name} loaded");
    }
}

#[test]
fn buses_sends_and_routing_round_trip() {
    let dir = Dir::new("buses");
    let a = write_wav(&dir.0.path().join("a.wav"), 48_000, &[wave(100, 0.1)]);
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Voice");
    s.add_track("Music");
    s.tracks[0].clips = vec![clip(&a, 0, 100, 0)];
    s.tracks[1].clips = vec![clip(&a, 0, 100, 0)];
    let mut reverb = crate::Bus::new("Reverb");
    reverb.gain = crate::db_to_gain(-6.0);
    reverb.pan = -0.25;
    s.buses = vec![reverb, crate::Bus::new("Stems")];
    s.tracks[0].sends = vec![crate::BusSend { bus: 0, level: crate::db_to_gain(-12.0), pan: 0.5, pre_fader: true }];
    s.tracks[1].output = crate::Route::Bus(1);
    s.insert_slot(RackTarget::Bus(0), 0, EffectSettings::of(EffectKind::Eq), None).unwrap();
    let kept =
        crate::ImportedEffect { name: "DeEsser".into(), preset: "(Custom)".into(), component: "<component name=\"DeEsser\"/>".into() };
    s.insert_imported(RackTarget::Master, 0, kept).unwrap();
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    assert_same(&loaded, &s);
    let v = json(&path);
    assert_eq!(v["buses"][0]["name"], "Reverb");
    assert_eq!(v["tracks"][0]["sends"][0]["pre_fader"], true);
    assert_eq!(v["tracks"][1]["output"], 1);
    assert!(v["tracks"][0].get("output").is_none());
}

fn order(session: &Session, target: RackTarget) -> Vec<(u64, EffectKind)> {
    session.rack(target).unwrap().slots.iter().map(|s| (s.id, s.settings.kind)).collect()
}

#[test]
fn reordered_racks_keep_their_order_through_save_and_load() {
    let dir = Dir::new("reordered");
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Vox");
    s.buses = vec![crate::Bus::new("Reverb")];
    let targets = [RackTarget::Track(0), RackTarget::Bus(0), RackTarget::Master];
    let mut expected = Vec::new();
    for target in targets {
        let amplify = s.insert_slot(target, 0, EffectSettings::of(EffectKind::Amplify), None).unwrap();
        let limiter = s.insert_slot(target, 1, EffectSettings::of(EffectKind::Limiter), None).unwrap();
        let plugin = s.insert_plugin(target, 2, plugin_slot(dir.0.path().join("Gone.vst3"))).unwrap();
        s.move_slot(target, plugin, 0);
        s.move_slot(target, amplify, usize::MAX);
        expected.push(vec![(plugin, EffectKind::Plugin), (limiter, EffectKind::Limiter), (amplify, EffectKind::Amplify)]);
    }
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    assert_eq!(targets.map(|t| order(&s, t)).to_vec(), expected);
    assert_eq!(targets.map(|t| order(&loaded, t)).to_vec(), expected);
}

#[test]
fn a_send_or_output_to_a_missing_bus_is_a_parse_error() {
    let send = r#","sends":[{"bus":0,"level_db":0.0,"pan":0.0,"pre_fader":false}]"#;
    let output = r#","output":2"#;
    let bus = r#","buses":[{"name":"b","gain_db":0.0,"pan":0.0,"mute":false}]"#;

    assert!(parse_error("missing-send", &v6(&track_json(send, ""), "")));
    assert!(parse_error("missing-output", &v6(&track_json(output, ""), bus)));
    assert!(!parse_error("present-send", &v6(&track_json(send, ""), bus)));
}

#[test]
fn an_imported_eq_with_a_nan_q_saves_and_reopens() {
    let dir = Dir::new("nan-eq");
    let mut s = Session::multitrack(48_000, 2);
    let mut eq = EffectSettings::of(EffectKind::Eq);
    eq.values[8] = f32::NAN;
    s.insert_slot(RackTarget::Master, 0, eq, None).unwrap();
    let path = dir.0.path().join("song.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path);

    assert!(loaded.is_ok(), "{:?}", loaded.err().map(|e| e.to_string()));
}

#[test]
fn heights_round_trip() {
    let dir = Dir::new("heights");
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Voice");
    s.add_track("Music");
    s.add_track("Bed");
    s.tracks[0].height = Height { px: Some(220.5), collapsed: false };
    s.tracks[1].height = Height { px: None, collapsed: true };
    s.buses = vec![crate::Bus::new("Reverb"), crate::Bus::new("Stems")];
    s.buses[0].height = Height { px: Some(90.0), collapsed: true };
    s.master_height = Height { px: Some(64.0), collapsed: true };
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    let tracks: Vec<Height> = loaded.tracks.iter().map(|t| t.height).collect();
    assert_eq!(tracks, [s.tracks[0].height, s.tracks[1].height, Height::default()]);
    let buses: Vec<Height> = loaded.buses.iter().map(|b| b.height).collect();
    assert_eq!(buses, [s.buses[0].height, Height::default()]);
    assert_eq!(loaded.master_height, s.master_height);
    let v = json(&path);
    assert_eq!((&v["tracks"][0]["height"], v["tracks"][0].get("collapsed")), (&serde_json::json!(220.5), None));
    assert_eq!((v["tracks"][1].get("height"), &v["tracks"][1]["collapsed"]), (None, &serde_json::json!(true)));
    assert!(v["tracks"][2].get("height").is_none() && v["tracks"][2].get("collapsed").is_none());
    assert!(v["buses"][1].get("height").is_none() && v["buses"][1].get("collapsed").is_none());
    assert_eq!((&v["master_height"], &v["master_collapsed"]), (&serde_json::json!(64.0), &serde_json::json!(true)));
}

#[test]
fn a_height_that_cannot_load_is_not_saved() {
    let dir = Dir::new("height-unsaved");
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Voice");
    s.tracks[0].height = Height { px: Some(f32::NAN), collapsed: true };
    s.master_height = Height { px: Some(0.0), collapsed: false };
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    assert_eq!((loaded.tracks[0].height, loaded.master_height), (Height { px: None, collapsed: true }, Height::default()));
}

#[test]
fn a_height_that_is_not_positive_or_not_finite_is_a_parse_error() {
    let damaged = |body: &str| {
        let dir = Dir::new("height-damaged");
        let path = dir.0.path().join("s.fmsession");
        std::fs::write(&path, body).unwrap();
        load_session(&path).err().map(|e| e.to_string())
    };
    let bus = |px: &str| format!(r#","buses":[{{"name":"Reverb","gain_db":0.0,"pan":0.0,"mute":false,"height":{px}}}]"#);
    let track = |px: &str| v6(&track_json(&format!(r#","height":{px}"#), ""), "").replacen(r#""name":"t""#, r#""name":"Voice""#, 1);

    for px in ["0", "0.0", "-5", "1e39"] {
        assert_eq!(damaged(&track(px)).as_deref(), Some("the session file is damaged: \"Voice\" has an invalid height"), "{px}");
        assert_eq!(damaged(&v6("", &bus(px))).as_deref(), Some("the session file is damaged: \"Reverb\" has an invalid height"));
        let master = v6("", &format!(r#","master_height":{px}"#));
        assert_eq!(damaged(&master).as_deref(), Some("the session file is damaged: the master has an invalid height"));
    }
    assert_eq!(damaged(&track("0.5")), None);
}

#[test]
fn a_file_without_heights_loads_every_row_at_its_default() {
    let dir = Dir::new("no-heights");
    let path = dir.0.path().join("s.fmsession");
    let bus = r#","buses":[{"name":"b","gain_db":0.0,"pan":0.0,"mute":false}]"#;
    std::fs::write(&path, v6(&track_json("", ""), bus)).unwrap();

    let loaded = load_session(&path).unwrap();

    assert_eq!(
        (loaded.tracks[0].height, loaded.buses[0].height, loaded.master_height),
        (Height::default(), Height::default(), Height::default())
    );
}

fn kept(name: &str, slot: &str) -> ImportedEffect {
    let component = &slot[slot.find("<component").unwrap()..slot.rfind("</slot>").unwrap()];
    ImportedEffect { name: name.into(), preset: "(Custom)".into(), component: component.into() }
}

fn kept_session(dereverb: [f32; 7]) -> (Session, Vec<u64>) {
    use crate::sesx_effects::tests::{FHD_MASTERING, dereverb_xml, hard_limiter_xml, mastering_xml};
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Voice Over");
    let t = RackTarget::Track(0);
    let unknown = ImportedEffect {
        name: "Pitch Shifter".into(),
        preset: String::new(),
        component: r#"<component componentID="unknown" name="Pitch Shifter"/>"#.into(),
    };
    let unlinked = hard_limiter_xml([0.9, 0.5, 0.0, 0.375, 0.0]);
    let ids = [
        s.insert_imported(t, 0, kept("Mastering", &mastering_xml(&FHD_MASTERING))),
        s.insert_imported(t, 1, kept("DeReverb", &dereverb_xml(dereverb))),
        s.insert_imported(t, 2, unknown),
        s.insert_imported(RackTarget::Master, 0, kept("Hard Limiter", &unlinked)),
    ];
    let ids: Vec<u64> = ids.into_iter().map(Option::unwrap).collect();
    s.slot_mut(t, ids[1]).unwrap().bypass = true;
    (s, ids)
}

fn saved_and_loaded(name: &str, s: &Session) -> crate::Opened {
    let dir = Dir::new(name);
    let path = dir.0.path().join("show.fmsession");
    save_session(s, &path).unwrap();
    load_session_with_notes(&path).unwrap()
}

#[test]
fn kept_audition_slots_load_as_the_effects_we_now_have() {
    use crate::sesx_effects::tests::{DADS_DEREVERB, FHD_MASTERING_SETTINGS};
    let (s, ids) = kept_session(DADS_DEREVERB);

    let loaded = saved_and_loaded("kept-resolve", &s).session;

    let slots = &loaded.tracks[0].rack.slots;
    let summary = |slot: &Slot| (slot.id, slot.settings.kind, slot.bypass, slot.imported.is_none());
    assert_eq!(
        slots[..2].iter().map(summary).collect::<Vec<_>>(),
        [(ids[0], EffectKind::Mastering, false, true), (ids[1], EffectKind::DeReverb, true, true)]
    );
    let mastering = &slots[0].settings;
    assert_eq!(mastering.values, FHD_MASTERING_SETTINGS);
    assert_eq!((&mastering.bands_on[..3], mastering.choice), (&[false, true, true][..], 1));
    let dereverb = &slots[1].settings;
    assert!(dereverb.values.iter().zip([15.41, 0.0, 0.0]).all(|(v, w)| (v - w).abs() < 1e-4), "{:?}", dereverb.values);
    assert_eq!(dereverb.choice, 1);
    assert_eq!(slots[2], s.tracks[0].rack.slots[2]);
    assert_eq!(summary(&loaded.master_rack.slots[0]), (ids[3], EffectKind::Limiter, false, true));
    assert_eq!(loaded.last_slot_id, s.last_slot_id);
}

#[test]
fn a_resolved_slot_reports_its_import_notes_and_a_still_kept_slot_reports_none() {
    use crate::sesx_effects::tests::DADS_DEREVERB;
    let mut loud = DADS_DEREVERB;
    loud[0] = 1.25;
    let (s, _) = kept_session(loud);

    let notes = saved_and_loaded("kept-notes", &s).notes;

    let clamped = ImportNote::Clamped {
        effect: "DeReverb".into(),
        setting: "DeReverb amount".into(),
        place: "Voice Over".into(),
        value: 125.0,
        used: 100.0,
        unit: "%".into(),
    };
    assert_eq!(notes, [clamped]);
}

#[test]
fn a_kept_slot_whose_component_is_not_xml_stays_kept() {
    let mut s = Session::multitrack(48_000, 2);
    let broken = ImportedEffect { name: "DeReverb".into(), preset: String::new(), component: "<component componentID=".into() };
    s.insert_imported(RackTarget::Master, 0, broken).unwrap();

    let loaded = saved_and_loaded("kept-broken", &s);

    assert!(loaded.notes.is_empty(), "{:?}", loaded.notes);
    assert_eq!(loaded.session.master_rack, s.master_rack);
}

#[test]
fn a_slot_keeps_its_preset_name_across_save_and_load() {
    let dir = Dir::new("preset-name");
    let mut s = Session::multitrack(48_000, 2);
    s.add_track("Vox");
    let t = RackTarget::Track(0);
    let named = s.insert_slot(t, 0, EffectSettings::of(EffectKind::Reverb), None).unwrap();
    s.insert_slot(t, 1, EffectSettings::of(EffectKind::Amplify), None).unwrap();
    s.slot_mut(t, named).unwrap().preset = Some("Great Hall".into());
    let path = dir.0.path().join("s.fmsession");

    save_session(&s, &path).unwrap();
    let loaded = load_session(&path).unwrap();

    let presets: Vec<Option<&str>> = loaded.tracks[0].rack.slots.iter().map(|x| x.preset.as_deref()).collect();
    assert_eq!(presets, [Some("Great Hall"), None]);
    let v = json(&path);
    assert_eq!(v["tracks"][0]["rack"][0]["preset"], "Great Hall");
    assert!(v["tracks"][0]["rack"][1].get("preset").is_none());
}

#[test]
fn a_resolved_slot_takes_its_audition_preset_name() {
    let (mut s, ids) = kept_session(crate::sesx_effects::tests::DADS_DEREVERB);
    let t = RackTarget::Track(0);
    let imported = s.slot_mut(t, ids[0]).unwrap().imported.as_mut().unwrap();
    Arc::make_mut(imported).preset = "Pop Master".into();

    let loaded = saved_and_loaded("kept-preset", &s).session;

    let presets: Vec<Option<&str>> = loaded.tracks[0].rack.slots.iter().map(|x| x.preset.as_deref()).collect();
    assert_eq!(presets, [Some("Pop Master"), None, None]);
}

#[test]
fn the_bit_depth_round_trips_and_an_odd_one_is_a_parse_error() {
    let dir = Dir::new("bits");
    let path = dir.0.path().join("s.fmsession");
    let s = Session { bit_depth: 16, ..Session::multitrack(44_100, 2) };

    save_session(&s, &path).unwrap();

    assert_eq!(load_session(&path).unwrap().bit_depth, 16);
    assert!(parse_error("bits", &header(48_000, 2).replace(r#""bit_depth":32"#, r#""bit_depth":20"#)));
}

#[test]
fn the_session_length_round_trips() {
    let dir = Dir::new("length");
    let mut s = Session::multitrack(44_100, 2);
    s.add_track("Voice Over");
    s.min_length = 1_323_000;
    let path = dir.0.path().join("template.fmsession");

    save_session(&s, &path).unwrap();

    assert_eq!(json(&path)["min_length"], 1_323_000);
    assert_eq!(load_session(&path).unwrap().length(), 1_323_000);
}

#[test]
fn a_session_length_past_2_pow_40_frames_is_a_parse_error() {
    let length = |frames: u64| {
        format!(
            r#"{{"format":"fm-studio-session","version":6,"rate":48000,"channels":1,"bit_depth":32,"min_length":{frames},"master_db":0.0,"sources":[],"tracks":[]}}"#
        )
    };

    assert!(parse_error("long", &length((1 << 40) + 1)));
    assert!(!parse_error("long", &length(1 << 40)));
}
