use super::*;
use crate::app::AudioMode;
use crate::dialog::{Dialog, Kind};
use crate::multi::Param;
use crate::spectral::Tool;
use fm_studio_engine::{AudioData, Clip, Peaks, Session, Span, Track};
use rune::Mods;
use std::sync::Arc;

fn chord(c: char, shift: bool) -> KeyEvent {
    KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ctrl: true, shift, ..Mods::default() } }
}

fn mac_chord(c: char, shift: bool) -> KeyEvent {
    KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, logo: true, shift, ..Mods::default() } }
}

#[test]
fn plain_chords_map_to_their_commands() {
    assert_eq!(command(&chord('x', false)), Some(Command::Cut));
    assert_eq!(command(&chord('c', false)), Some(Command::Copy));
    assert_eq!(command(&chord('v', false)), Some(Command::Paste));
    assert_eq!(command(&chord('z', false)), Some(Command::Undo));
    assert_eq!(command(&chord('s', false)), Some(Command::Save));
    assert_eq!(command(&chord('o', false)), Some(Command::Open));
    assert_eq!(command(&chord('a', false)), Some(Command::SelectAll));
}

#[test]
fn shift_turns_undo_into_redo_and_save_into_save_as() {
    assert_eq!(command(&chord('z', true)), Some(Command::Redo));
    assert_eq!(command(&chord('s', true)), Some(Command::SaveAs));
}

#[test]
fn other_shifted_chords_do_nothing() {
    for c in ['x', 'c', 'v', 'o', 'q'] {
        assert_eq!(command(&chord(c, true)), None);
    }
}

#[test]
fn shift_a_deselects_and_shift_e_exports_as_in_audition() {
    assert_eq!(command(&chord('a', true)), Some(Command::DeselectAll));
    assert_eq!(command(&chord('e', true)), Some(Command::Export));
    assert_eq!(command(&chord('e', false)), None);
}

#[test]
fn w_closes_as_in_audition() {
    assert_eq!(command(&chord('w', false)), Some(Command::Close));
    assert_eq!(command(&chord('w', true)), None);
}

#[test]
fn r_repeats_the_last_command_as_in_audition() {
    assert_eq!(command(&chord('r', false)), Some(Command::Repeat));
    assert_eq!(command(&chord('r', true)), None);
}

#[test]
fn ctrl_alt_shift_k_splits_all_and_other_alt_chords_do_nothing() {
    let base = if cfg!(target_os = "macos") { mac_chord } else { chord };
    let alt = |c: char, shift: bool| KeyEvent { key: Key::Command(c), mods: Mods { alt: true, ..base(c, shift).mods } };
    assert_eq!(command(&alt('k', true)), Some(Command::SplitAll));
    assert_eq!(command(&alt('k', false)), None);
    assert_eq!(command(&alt('s', false)), None);
}

#[test]
fn alt_comma_and_alt_period_nudge_clips() {
    let alt = |t: &str| KeyEvent { key: Key::Text(t.into()), mods: Mods { alt: true, ..Mods::default() } };
    assert_eq!(clip_nudge(&alt(",")), Some(false));
    assert_eq!(clip_nudge(&alt(".")), Some(true));
    assert_eq!(clip_nudge(&plain(Key::Text(",".into()))), None);
}

#[test]
fn q_quits_except_on_macos_where_the_app_menu_owns_it() {
    let want = if cfg!(target_os = "macos") { None } else { Some(Command::Quit) };
    assert_eq!(command(&chord('q', false)), want);
}

#[test]
fn nine_shows_the_waveform_and_zero_the_multitrack_as_in_audition() {
    assert_eq!(view(&plain(Key::Text("9".into()))), Some(Mode::Waveform));
    assert_eq!(view(&plain(Key::Text("0".into()))), Some(Mode::Multitrack));
    assert_eq!(view(&plain(Key::Text("8".into()))), None);
}

#[test]
fn plain_keys_are_not_commands() {
    let delete = KeyEvent { key: Key::Delete, mods: Mods::default() };
    assert_eq!(command(&delete), None);
}

#[test]
fn mac_command_chords_map_like_ctrl_chords() {
    for c in ['o', 'a', 'x', 'c', 'v', 'z', 's'] {
        for shift in [false, true] {
            assert_eq!(command(&mac_chord(c, shift)), command(&chord(c, shift)));
        }
    }
    assert_eq!(command(&mac_chord('s', false)), Some(Command::Save));
    assert_eq!(command(&mac_chord('z', true)), Some(Command::Redo));
}

#[test]
fn mac_control_letters_are_not_commands() {
    for c in ["o", "a", "x", "c", "v", "z", "s"] {
        let control = KeyEvent { key: Key::Text(c.into()), mods: Mods { ctrl: true, ..Mods::default() } };
        assert_eq!(command(&control), None);
    }
}

#[test]
fn n_starts_a_new_session_and_shift_n_a_new_audio_file() {
    assert_eq!(command(&chord('n', false)), Some(Command::NewSession));
    assert_eq!(command(&chord('n', true)), Some(Command::NewFile));
}

#[test]
fn k_splits_and_shift_k_does_nothing() {
    assert_eq!(command(&chord('k', false)), Some(Command::Split));
    assert_eq!(command(&chord('k', true)), None);
}

fn plain(key: Key) -> KeyEvent {
    KeyEvent { key, mods: Mods::default() }
}

fn tone(frames: usize) -> Arc<Peaks> {
    Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.25; frames]]))))
}

fn waveform() -> State {
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    s.load_generated("take.wav", tone(1_000));
    s.selection = Some(Span::between(100, 400));
    s
}

fn multitrack() -> State {
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    let mut session = Session::empty(48_000, 1);
    let mut track = Track::new("Host");
    track.clips.push(Clip::whole(tone(1_000), 0));
    session.tracks.push(track);
    s.multi.set_session(session, None);
    s.set_mode(Mode::Multitrack);
    s.multi.selected = Some((0, 0));
    s
}

fn clips(s: &State) -> usize {
    s.multi.session().map_or(0, |x| x.tracks[0].clips.iter().filter(|c| c.source.is_some()).count())
}

#[test]
fn backspace_and_delete_both_delete() {
    for key in [Key::Backspace, Key::Delete] {
        assert!(is_delete(&plain(key.clone()), false));
        assert!(!is_delete(&plain(key.clone()), true));
        let chord = KeyEvent { key, mods: Mods { ctrl: true, ..Mods::default() } };
        assert!(!is_delete(&chord, false));
    }
    assert!(!is_delete(&plain(Key::Text("x".into())), false));
}

#[test]
fn either_key_deletes_the_waveform_selection() {
    for key in [Key::Backspace, Key::Delete] {
        let mut s = waveform();

        assert!(delete_key(&mut s, &plain(key)));

        assert_eq!(s.frames(), 700);
    }
}

#[test]
fn either_key_deletes_the_selected_clip() {
    for key in [Key::Backspace, Key::Delete] {
        let mut s = multitrack();

        assert!(delete_key(&mut s, &plain(key)));

        assert_eq!(clips(&s), 0);
    }
}

#[test]
fn backspace_in_a_mixer_value_edits_the_text_and_keeps_the_clip() {
    let mut s = multitrack();
    s.multi.begin_edit(Param::Master);

    assert!(!delete_key(&mut s, &plain(Key::Backspace)));

    assert_eq!(clips(&s), 1);
}

#[test]
fn backspace_in_an_effect_dialog_keeps_the_audio() {
    let mut s = waveform();
    s.dialog = Some(Dialog::new(Kind::Eq));

    assert!(!delete_key(&mut s, &plain(Key::Backspace)));

    assert_eq!(s.frames(), 1_000);
}

#[test]
fn backspace_in_a_focused_field_keeps_the_audio() {
    let mut s = waveform();
    s.spare_edit.focused = true;

    assert!(!delete_key(&mut s, &plain(Key::Backspace)));

    assert_eq!(s.frames(), 1_000);
}

#[test]
fn t_crops_and_l_loops_and_neither_saves() {
    assert_eq!(command(&chord('t', false)), Some(Command::Crop));
    assert_eq!(command(&chord('l', false)), Some(Command::Loop));
    assert_eq!(command(&chord('t', true)), None);
    assert_eq!(command(&chord('l', true)), None);
}

fn text(t: &str) -> KeyEvent {
    plain(Key::Text(t.into()))
}

#[test]
fn key_repeat_never_toggles_play_record_or_loop() {
    let shift_space = KeyEvent { key: Key::Text(" ".into()), mods: Mods { shift: true, ..Mods::default() } };
    for e in [text(" "), shift_space, chord('l', false)] {
        assert!(ignores_repeat(&e, true, false), "{e:?}");
        assert!(!ignores_repeat(&e, false, false), "{e:?}");
    }
}

#[test]
fn key_repeat_adds_no_more_markers_unless_typing() {
    for e in [text("m"), text("M")] {
        assert!(ignores_repeat(&e, true, false), "{e:?}");
        assert!(!ignores_repeat(&e, false, false), "{e:?}");
        assert!(!ignores_repeat(&e, true, true), "{e:?}");
    }
}

#[test]
fn key_repeat_still_nudges() {
    for key in [Key::Left, Key::Right] {
        assert!(!ignores_repeat(&plain(key), true, false));
    }
    assert!(!ignores_repeat(&text("="), true, false));
}

#[test]
fn plain_l_is_left_free_for_audition_shuttle() {
    assert!(!is_toggle(&text("l")));
    assert_eq!(command(&text("l")), None);
}

fn alt(text: &str, mods: Mods) -> KeyEvent {
    KeyEvent { key: Key::Text(text.into()), mods: Mods { alt: true, ..mods } }
}

#[test]
fn alt_and_a_digit_pick_a_favorite() {
    assert_eq!(favorite(&alt("1", Mods::default())), Some(0));
    assert_eq!(favorite(&alt("9", Mods::default())), Some(8));
    assert_eq!(favorite(&alt("0", Mods::default())), None);
    assert_eq!(favorite(&alt("a", Mods::default())), None);
    assert_eq!(favorite(&KeyEvent { key: Key::Text("1".into()), mods: Mods::default() }), None);
}

#[test]
fn altgr_and_shifted_digits_are_not_favorites() {
    assert_eq!(favorite(&alt("1", Mods { ctrl: true, cmd: true, ..Mods::default() })), None);
    assert_eq!(favorite(&alt("1", Mods { shift: true, ..Mods::default() })), None);
}

#[test]
fn alt_equals_minus_and_backslash_zoom_tracks_vertically() {
    assert_eq!(vertical_zoom(&alt("=", Mods::default())), Some(VerticalZoom::In));
    assert_eq!(vertical_zoom(&alt("-", Mods::default())), Some(VerticalZoom::Out));
    assert_eq!(vertical_zoom(&alt("\\", Mods::default())), Some(VerticalZoom::Fit));
    assert_eq!(vertical_zoom(&KeyEvent { key: Key::Text("=".into()), mods: Mods::default() }), None);
    assert_eq!(vertical_zoom(&alt("=", Mods { shift: true, ..Mods::default() })), None);
    assert_eq!(vertical_zoom(&alt("=", Mods { ctrl: true, cmd: true, ..Mods::default() })), None);
}

#[test]
fn alt_digits_stay_favorites_beside_vertical_zoom() {
    assert_eq!(vertical_zoom(&alt("1", Mods::default())), None);
    assert_eq!(favorite(&alt("1", Mods::default())), Some(0));
    assert_eq!(favorite(&alt("=", Mods::default())), None);
}

#[test]
fn ctrl_u_heals_and_plain_letters_pick_spectral_tools() {
    assert_eq!(command(&chord('u', false)), Some(Command::AutoHeal));
    let plain = |t: &str| KeyEvent { key: Key::Text(t.into()), mods: Mods::default() };
    assert_eq!(tool(&plain("t")), Some(Tool::Time));
    assert_eq!(tool(&plain("E")), Some(Tool::Marquee));
    assert_eq!(tool(&plain("b")), Some(Tool::Heal));
    assert_eq!(tool(&plain("d")), None);
    assert_eq!(tool(&KeyEvent { key: Key::Text("e".into()), mods: Mods { shift: true, ..Mods::default() } }), None);
}
