use super::*;
use crate::app::AudioMode;
use crate::view::view;
use fm_studio_engine::{AudioData, Clip, Document, Peaks, Session, Track};
use rune::{Env, Runtime};
use std::sync::Arc;

const RATE: u64 = 48_000;

fn peaks() -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.25; 10 * RATE as usize]]))))
}

fn wave() -> State {
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    s.load_generated("Show.wav", peaks());
    let mut next = Session::clone(s.doc.as_ref().map(|d| d.session()).unwrap());
    next.add_marker(2 * RATE, 0);
    next.add_marker(5 * RATE, 2 * RATE);
    s.doc.as_mut().unwrap().document = Document::new(next);
    s
}

fn multi() -> State {
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    s.set_mode(Mode::Multitrack);
    let mut session = Session::empty(48_000, 2);
    let mut track = Track::new("Voice");
    track.clips.push(Clip::whole(peaks(), 0));
    session.tracks.push(track);
    session.add_marker(2 * RATE, 0);
    s.multi.set_session(session, None);
    s
}

fn run(s: State) -> Runtime<State> {
    let mut rt = Runtime::new(s, view, (1280.0, 760.0), Env::new(true, 1.0));
    for t in [0.0, 0.1, 0.2] {
        rt.frame(t);
    }
    rt
}

fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.rect).unwrap()
}

fn marker_at(rt: &Runtime<State>, id: u64) -> u64 {
    markers_ui::session(&rt.state).and_then(|x| x.marker(id)).map(|m| m.at).unwrap()
}

#[test]
fn no_ruler_label_sits_under_a_marker_flag() {
    for rt in [run(wave()), run(multi())] {
        let elements = rt.elements();
        let spans = |keyed: &dyn Fn(&str) -> bool| -> Vec<[f32; 4]> {
            elements.iter().filter(|e| e.key.as_deref().is_some_and(keyed)).map(|e| e.rect).collect()
        };
        let labels = spans(&|k| k.starts_with("ruler-label-"));
        let flags = spans(&|k| k.strip_prefix("marker-").is_some_and(|id| id.parse::<u64>().is_ok()));
        assert!(labels.len() >= 3 && !flags.is_empty(), "{labels:?} {flags:?}");

        for l in &labels {
            assert!(flags.iter().all(|f| l[0] + l[2] <= f[0] || f[0] + f[2] <= l[0]), "label {l:?} under a flag in {flags:?}");
        }
    }
}

#[test]
fn a_click_on_a_multitrack_flag_goes_to_the_marker_not_under_the_pointer() {
    let mut rt = run(multi());
    let r = rect(&rt, "marker-1");
    let (x, y) = (r[0] + r[2] * 0.75, r[1] + r[3] * 0.5);

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.3);

    assert_eq!(rt.state.multi.cursor, 2 * RATE);
}

#[test]
fn dragging_a_flag_moves_its_marker_once_on_release() {
    let mut rt = run(wave());
    let r = rect(&rt, "marker-1");
    let (x, y) = (r[0] + 4.0, r[1] + r[3] * 0.5);

    rt.pointer_down(x, y);
    rt.pointer_move(x + 20.0, y);
    rt.pointer_move(x + 60.0, y);
    assert_eq!(marker_at(&rt, 1), 2 * RATE);
    rt.pointer_up(x + 60.0, y);
    rt.frame(0.3);

    assert!(marker_at(&rt, 1) > 2 * RATE);
    assert!(rt.state.can_undo());
    rt.state.undo();
    assert!(!rt.state.can_undo());
}

#[test]
fn a_double_click_opens_a_focused_rename_field() {
    let mut rt = run(wave());
    let r = rect(&rt, "marker-1");
    let (x, y) = (r[0] + 4.0, r[1] + r[3] * 0.5);

    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    for t in [0.3, 0.4] {
        rt.frame(t);
    }

    assert!(markers_ui::is_renaming(&rt.state));
    let focused = rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
    assert_eq!(focused.as_deref(), Some("marker-rename-field"));
}

#[test]
fn a_press_inside_a_range_past_its_name_scrubs_the_ruler() {
    let mut rt = run(wave());
    let ruler = rect(&rt, "marker-flags");
    let x = ruler[0] + rt.state.viewport.x_of(6.5 * RATE as f64);
    let y = ruler[1] + 10.0;
    assert!(x > rect(&rt, "marker-2")[0] + rect(&rt, "marker-2")[2]);

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.3);

    assert!(rt.state.cursor.abs_diff(13 * RATE / 2) < RATE / 10, "{}", rt.state.cursor);
    assert_eq!(rt.state.selection, None);
}

fn double_click(rt: &mut Runtime<State>, key: &str, t: f64) {
    let r = rect(rt, key);
    let (x, y) = (r[0] + 4.0, r[1] + r[3] * 0.5);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    for dt in [0.0, 0.1] {
        rt.frame(t + dt);
    }
}

#[test]
fn renaming_a_second_marker_keeps_the_first_name_typed() {
    let mut rt = run(wave());
    double_click(&mut rt, "marker-1", 0.3);
    rt.key(rune::KeyEvent { key: rune::Key::Text("Intro".into()), mods: rune::Mods::default() });
    rt.frame(0.5);

    double_click(&mut rt, "marker-2", 0.6);

    let names: Vec<String> = markers_ui::shown(&rt.state).into_iter().map(|m| m.name).collect();
    assert_eq!(names, ["Intro", "Marker 02"]);
    assert_eq!(markers_ui::renaming(&rt.state), Some(2));
    let focused = rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
    assert_eq!(focused.as_deref(), Some("marker-rename-field"));
}

#[test]
fn a_right_click_on_a_range_flag_opens_its_menu() {
    let mut rt = run(wave());
    let r = rect(&rt, "marker-2");
    let (x, y) = (r[0] + 4.0, r[1] + r[3] * 0.5);

    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.3);

    let menu = rt.popup_menu().cloned().unwrap();
    assert!(menu.find("rename").is_some() && menu.find("export").is_some());
}

#[test]
fn a_press_on_a_lane_line_reaches_the_waveform() {
    let mut rt = run(wave());
    let lines = rect(&rt, "marker-lines");
    let x = rect(&rt, "marker-1")[0] - 1.0;
    let y = lines[1] + lines[3] * 0.5;

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.3);

    assert!(rt.state.cursor.abs_diff(2 * RATE) < RATE / 10);
}
