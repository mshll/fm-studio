use super::*;
use crate::app::AudioMode;
use fm_studio_engine::{AudioData, Clip, Document, Peaks, Player, Track};
use rune::Mods;

const FRAMES: u64 = 48_000;

fn peaks() -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.25; FRAMES as usize]]))))
}

fn fitted() -> Viewport {
    Viewport { start: 0.0, frames_per_point: 100.0, width: 480.0 }
}

fn wave() -> State {
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    s.load_generated("Show.wav", peaks());
    s.viewport = fitted();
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
    s.multi.set_session(session, None);
    s.multi.viewport = fitted();
    s
}

fn plain(text: &str) -> KeyEvent {
    KeyEvent { key: Key::Text(text.into()), mods: Mods::default() }
}

fn jump_key(key: Key) -> KeyEvent {
    KeyEvent { key, mods: Mods { cmd: true, ctrl: true, alt: true, ..Mods::default() } }
}

fn mac_jump_key(key: Key) -> KeyEvent {
    KeyEvent { key, mods: Mods { cmd: true, logo: true, alt: true, ..Mods::default() } }
}

fn markers(s: &State) -> Vec<(String, u64, u64)> {
    session(s).map_or(Vec::new(), |x| x.markers.iter().map(|m| (m.name.clone(), m.at, m.len)).collect())
}

fn can_undo(s: &State) -> bool {
    match s.mode {
        Mode::Waveform => s.doc.as_ref().is_some_and(|d| d.document.can_undo()),
        Mode::Multitrack => s.multi.can_undo(),
    }
}

fn undo(s: &mut State) {
    match s.mode {
        Mode::Waveform => s.undo(),
        Mode::Multitrack => s.multi.undo(),
    }
}

fn with_markers(s: &mut State, at: &[(u64, u64)]) -> Vec<u64> {
    let mut next = Session::clone(session(s).unwrap());
    let ids = at.iter().map(|&(at, len)| next.add_marker(at, len)).collect();
    match s.mode {
        Mode::Waveform => s.doc.as_mut().unwrap().document = Document::new(next),
        Mode::Multitrack => {
            s.multi.set_session(next, None);
            s.multi.viewport = fitted();
        }
    }
    ids
}

#[test]
fn m_adds_a_point_marker_at_the_cursor_in_one_undo_step() {
    let mut s = wave();
    s.cursor = 12_000;

    assert!(on_key(&mut s, &plain("m")));

    assert_eq!(markers(&s), [("Marker 01".to_string(), 12_000, 0)]);
    assert!(s.doc.as_ref().is_some_and(|d| d.document.is_dirty()));
    undo(&mut s);
    assert!(markers(&s).is_empty());
    assert!(!can_undo(&s));
}

#[test]
fn m_over_a_selection_adds_a_range_marker() {
    let mut s = wave();
    s.selection = Some(Span::between(4_800, 9_600));

    on_key(&mut s, &plain("M"));

    assert_eq!(markers(&s), [("Marker 01".to_string(), 4_800, 4_800)]);
}

#[test]
fn m_while_playing_marks_the_playhead() {
    let mut s = wave();
    s.cursor = 100;
    s.playhead = Some(30_000);

    on_key(&mut s, &plain("m"));

    assert_eq!(markers(&s), [("Marker 01".to_string(), 30_000, 0)]);
}

#[test]
fn m_with_a_modifier_or_while_typing_adds_nothing() {
    let mut s = wave();

    assert!(!on_key(&mut s, &KeyEvent { key: Key::Text("m".into()), mods: Mods { shift: true, ..Mods::default() } }));
    s.spare_edit.focused = true;
    assert!(!on_key(&mut s, &plain("m")));

    assert!(markers(&s).is_empty());
}

#[test]
fn m_without_a_file_does_nothing() {
    let mut s = State::new();
    s.audio = AudioMode::Simulated;

    assert!(!on_key(&mut s, &plain("m")));
}

#[test]
fn jump_keys_move_the_cursor_between_markers() {
    let mut s = wave();
    with_markers(&mut s, &[(10_000, 0), (20_000, 5_000), (40_000, 0)]);
    s.cursor = 15_000;

    assert!(on_key(&mut s, &jump_key(Key::Right)));
    assert_eq!(s.cursor, 20_000);
    assert_eq!(s.selection, None);
    on_key(&mut s, &mac_jump_key(Key::Right));
    assert_eq!(s.cursor, 40_000);
    on_key(&mut s, &jump_key(Key::Right));
    assert_eq!(s.cursor, 40_000);
    on_key(&mut s, &jump_key(Key::Left));
    on_key(&mut s, &jump_key(Key::Left));
    assert_eq!(s.cursor, 10_000);
}

#[test]
fn jumping_while_playing_continues_from_the_marker() {
    let mut s = wave();
    with_markers(&mut s, &[(30_000, 0)]);
    s.toggle_play();
    assert!(s.playhead.is_some());

    on_key(&mut s, &jump_key(Key::Right));

    assert_eq!(s.playhead, Some(30_000));
    assert_eq!(s.cursor, 30_000);
    s.stop();
}

#[test]
fn previous_while_playing_just_past_the_marker_jumped_to_goes_one_further_back() {
    let mut s = wave();
    with_markers(&mut s, &[(10_000, 0), (30_000, 0)]);
    s.cursor = 20_000;
    s.toggle_play();
    on_key(&mut s, &jump_key(Key::Right));
    s.playhead = Some(30_000 + 4_800);

    on_key(&mut s, &jump_key(Key::Left));
    assert_eq!(s.cursor, 10_000);

    on_key(&mut s, &jump_key(Key::Right));
    s.playhead = Some(30_000 + 48_000 / 2);
    on_key(&mut s, &jump_key(Key::Left));
    assert_eq!(s.cursor, 30_000);
    s.stop();
}

#[test]
fn jumping_while_looping_keeps_the_loop() {
    let mut s = wave();
    with_markers(&mut s, &[(FRAMES - 100, 0)]);
    let (player, mut pull) = Player::manual(48_000, 2);
    s.player = Some(player);
    s.looping = true;
    s.toggle_play();

    on_key(&mut s, &jump_key(Key::Right));
    while !pull.ready() {
        std::thread::yield_now();
    }
    pull.fill(&mut [0.0; 1_024]);

    let player = s.player.as_ref().expect("player");
    assert!(player.is_playing());
    assert!(player.position() < FRAMES - 100, "{}", player.position());
    s.stop();
}

#[test]
fn a_rename_commits_on_submit_in_one_undo_step() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0)]);

    press(&mut s, ids[0], 2);
    assert!(is_renaming(&s));
    s.markers.edit = TextEdit::new("Intro");
    commit_rename(&mut s);

    assert!(!is_renaming(&s));
    assert_eq!(markers(&s), [("Intro".to_string(), 1_000, 0)]);
    undo(&mut s);
    assert_eq!(markers(&s), [("Marker 01".to_string(), 1_000, 0)]);
}

#[test]
fn a_blank_or_unchanged_rename_adds_no_undo_step() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0)]);

    for text in ["   ", "Marker 01"] {
        begin_rename(&mut s, ids[0]);
        s.markers.edit = TextEdit::new(text);
        commit_rename(&mut s);
    }

    assert_eq!(markers(&s), [("Marker 01".to_string(), 1_000, 0)]);
    assert!(!can_undo(&s));
}

#[test]
fn escape_cancels_a_rename() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0)]);
    begin_rename(&mut s, ids[0]);
    s.markers.edit = TextEdit::new("Intro");

    assert!(on_key(&mut s, &KeyEvent { key: Key::Escape, mods: Mods::default() }));
    commit_rename(&mut s);

    assert!(!is_renaming(&s));
    assert_eq!(markers(&s), [("Marker 01".to_string(), 1_000, 0)]);
    assert!(!can_undo(&s));
}

#[test]
fn keys_go_to_the_field_while_renaming() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0)]);
    begin_rename(&mut s, ids[0]);

    assert!(keys::typing(&s));
    assert!(!on_key(&mut s, &plain("m")));
    assert_eq!(markers(&s).len(), 1);
}

fn both_views() -> State {
    let mut s = multi();
    with_markers(&mut s, &[(2_000, 0)]);
    s.set_mode(Mode::Waveform);
    s.load_generated("Show.wav", peaks());
    s.viewport = fitted();
    s
}

#[test]
fn a_rename_does_not_carry_over_to_the_other_view() {
    let mut s = both_views();
    let ids = with_markers(&mut s, &[(1_000, 0)]);
    begin_rename(&mut s, ids[0]);

    s.set_mode(Mode::Multitrack);

    assert!(!is_renaming(&s));
}

#[test]
fn renaming_another_marker_commits_the_open_rename_first() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0), (2_000, 0)]);
    begin_rename(&mut s, ids[0]);
    s.markers.edit = TextEdit::new("Intro");

    begin_rename(&mut s, ids[1]);

    assert_eq!(markers(&s), [("Intro".to_string(), 1_000, 0), ("Marker 02".to_string(), 2_000, 0)]);
    assert_eq!((renaming(&s), s.markers.edit.text.as_str()), (Some(ids[1]), "Marker 02"));
}

#[test]
fn a_drag_does_not_carry_over_to_the_other_view() {
    let mut s = both_views();
    let ids = with_markers(&mut s, &[(1_000, 0)]);
    press(&mut s, ids[0], 1);

    s.set_mode(Mode::Multitrack);
    drag_by(&mut s, 50.0);
    release(&mut s, false);

    assert_eq!(markers(&s), [("Marker 01".to_string(), 2_000, 0)]);
    assert!(!can_undo(&s));
    assert_eq!(s.markers.drag, None);
}

#[test]
fn delete_from_the_menu_removes_the_marker_in_one_undo_step() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0), (2_000, 0)]);

    picked(&mut s, ids[0], "delete");

    assert_eq!(markers(&s), [("Marker 02".to_string(), 2_000, 0)]);
    undo(&mut s);
    assert_eq!(markers(&s).len(), 2);
}

#[test]
fn a_drag_moves_the_marker_in_one_undo_step_on_release() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0)]);

    press(&mut s, ids[0], 1);
    drag_by(&mut s, 20.0);
    drag_by(&mut s, 50.0);
    assert_eq!(markers(&s)[0].1, 1_000);
    assert_eq!(shown(&s)[0].at, 6_000);
    release(&mut s, false);

    assert_eq!(markers(&s)[0].1, 6_000);
    undo(&mut s);
    assert_eq!(markers(&s)[0].1, 1_000);
    assert!(!can_undo(&s));
}

#[test]
fn a_drag_keeps_a_range_inside_the_file() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(10_000, 8_000)]);

    press(&mut s, ids[0], 1);
    drag_by(&mut s, 1_000.0);
    release(&mut s, false);

    assert_eq!(markers(&s)[0].1, FRAMES - 8_000);
}

#[test]
fn a_press_under_three_points_is_a_click_that_moves_the_cursor() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0)]);
    s.cursor = 30_000;

    press(&mut s, ids[0], 1);
    drag_by(&mut s, 2.0);
    release(&mut s, false);

    assert_eq!(markers(&s)[0].1, 1_000);
    assert_eq!(s.cursor, 1_000);
    assert_eq!(selected(&s), Some(ids[0]));
    assert!(!can_undo(&s));
}

#[test]
fn clicking_a_range_marker_selects_its_range() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(4_000, 2_000)]);

    press(&mut s, ids[0], 1);
    release(&mut s, false);

    assert_eq!(s.selection, Some(Span::between(4_000, 6_000)));
    assert_eq!(s.cursor, 4_000);
}

#[test]
fn a_cancelled_drag_leaves_the_marker() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0)]);
    s.cursor = 30_000;

    press(&mut s, ids[0], 1);
    drag_by(&mut s, 50.0);
    release(&mut s, true);

    assert_eq!(markers(&s)[0].1, 1_000);
    assert_eq!(s.cursor, 30_000);
    assert!(!can_undo(&s));
}

#[test]
fn multitrack_m_marks_the_session_cursor_and_selection() {
    let mut s = multi();
    s.multi.cursor = 7_000;

    on_key(&mut s, &plain("m"));
    s.multi.selection = Some(Span::between(9_000, 12_000));
    on_key(&mut s, &plain("m"));

    assert_eq!(markers(&s), [("Marker 01".to_string(), 7_000, 0), ("Marker 02".to_string(), 9_000, 3_000)]);
    assert!(s.multi.is_dirty());
    undo(&mut s);
    assert_eq!(markers(&s).len(), 1);
}

#[test]
fn multitrack_jump_drag_and_rename_use_the_session() {
    let mut s = multi();
    let ids = with_markers(&mut s, &[(5_000, 0), (20_000, 0)]);

    on_key(&mut s, &jump_key(Key::Right));
    assert_eq!(s.multi.cursor, 5_000);
    press(&mut s, ids[1], 1);
    drag_by(&mut s, -100.0);
    release(&mut s, false);
    begin_rename(&mut s, ids[0]);
    s.markers.edit = TextEdit::new("Ad break");
    commit_rename(&mut s);

    assert_eq!(markers(&s), [("Ad break".to_string(), 5_000, 0), ("Marker 02".to_string(), 10_000, 0)]);
    assert!(s.doc.is_none());
}

#[test]
fn only_a_range_marker_offers_export_range() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0), (2_000, 4_000)]);

    let point = menu(&s, ids[0]);
    let range = menu(&s, ids[1]);

    assert!(point.find("rename").is_some() && point.find("delete").is_some());
    assert!(point.find("export").is_none());
    assert_eq!(range.find("export").map(|i| (i.title(), i.is_enabled())), Some(("Export Range…", true)));
}

#[test]
fn each_view_shows_and_selects_its_own_markers() {
    let mut s = both_views();
    let ids = with_markers(&mut s, &[(1_000, 0)]);
    select(&mut s, ids[0]);

    s.set_mode(Mode::Multitrack);

    assert_eq!(shown(&s).iter().map(|m| m.at).collect::<Vec<_>>(), [2_000]);
    assert_eq!(selected(&s), None);
}

#[test]
fn opening_another_file_forgets_the_selected_marker() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0)]);
    select(&mut s, ids[0]);

    s.load_generated("Other.wav", peaks());
    with_markers(&mut s, &[(3_000, 0)]);

    assert_eq!(selected(&s), None);
}

#[test]
fn a_new_file_forgets_the_selected_marker() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(1_000, 0)]);
    select(&mut s, ids[0]);

    s.new_file();

    assert_eq!(selected(&s), None);
}

#[test]
fn a_marker_change_keeps_the_view_where_it_is() {
    let mut s = wave();
    let ids = with_markers(&mut s, &[(30_000, 0)]);
    s.viewport = Viewport { start: 28_000.0, frames_per_point: 10.0, width: 480.0 };
    s.cursor = 0;

    press(&mut s, ids[0], 1);
    drag_by(&mut s, 40.0);
    release(&mut s, false);
    s.playhead = Some(31_000);
    on_key(&mut s, &plain("m"));

    assert_eq!(markers(&s).iter().map(|m| m.1).collect::<Vec<_>>(), [30_400, 31_000]);
    assert_eq!(s.viewport.start, 28_000.0);
}
