use super::*;
use std::sync::atomic::AtomicUsize;

#[test]
fn title_names_the_app_without_a_file() {
    assert_eq!(title(None), "FM Studio");
}

#[test]
fn title_marks_unsaved_changes() {
    assert_eq!(title(Some(("take.wav", false))), "take.wav - FM Studio");
    assert_eq!(title(Some(("take.wav", true))), "take.wav* - FM Studio");
}

#[test]
fn save_name_swaps_the_extension_for_wav() {
    assert_eq!(save_name(Path::new("C:/audio/interview.mp3")), "interview.wav");
    assert_eq!(save_name(Path::new("C:/audio/take.wav")), "take.wav");
}

#[test]
fn wav_extension_is_added_only_when_missing() {
    assert_eq!(with_wav_extension(PathBuf::from("C:/a/take")), PathBuf::from("C:/a/take.wav"));
    assert_eq!(with_wav_extension(PathBuf::from("C:/a/take.mp3")), PathBuf::from("C:/a/take.mp3.wav"));
    assert_eq!(with_wav_extension(PathBuf::from("C:/a/take.WAV")), PathBuf::from("C:/a/take.WAV"));
}

#[test]
fn close_waits_for_a_running_save_even_when_clean() {
    assert_eq!(close_step(true, false), CloseStep::AfterSave);
    assert_eq!(close_step(true, true), CloseStep::AfterSave);
}

#[test]
fn close_asks_only_when_dirty() {
    assert_eq!(close_step(false, true), CloseStep::Ask);
    assert_eq!(close_step(false, false), CloseStep::Close);
}

#[test]
fn a_save_that_leaves_the_doc_dirty_saves_again_before_the_pending_action() {
    assert_eq!(after_save(Some(Pending::Close), true), AfterSave::Ask(Pending::Close));
    assert_eq!(after_save(Some(Pending::Close), false), AfterSave::Run(Pending::Close));
    assert_eq!(after_save(None, true), AfterSave::Nothing);
}

#[test]
fn restart_to_update_asks_to_save_first_only_when_dirty() {
    assert_eq!(after_save(Some(Pending::Update), true), AfterSave::Ask(Pending::Update));
    assert_eq!(after_save(Some(Pending::Update), false), AfterSave::Run(Pending::Update));
}

#[test]
fn restart_to_update_waits_for_a_save_or_another_pending_action() {
    assert!(update_allowed(false, None));
    assert!(!update_allowed(true, None));
    assert!(!update_allowed(false, Some(&Pending::Close)));
    assert!(!update_allowed(false, Some(&Pending::Update)));
}

#[test]
fn a_later_launch_opens_its_first_argument_against_its_own_folder() {
    let args = [OsString::from("take.wav"), OsString::from("other.wav")];
    assert_eq!(launch_path(&args, Some(Path::new("C:/audio"))), Some(PathBuf::from("C:/audio/take.wav")));
    assert_eq!(launch_path(&args, None), Some(PathBuf::from("take.wav")));
}

#[test]
fn a_later_launch_keeps_an_absolute_path_and_ignores_an_empty_one() {
    let absolute = std::env::temp_dir().join("mix").join("final.wav");
    let args = [absolute.clone().into_os_string()];
    assert_eq!(launch_path(&args, Some(Path::new("C:/audio"))), Some(absolute));
    assert_eq!(launch_path(&[], Some(Path::new("C:/audio"))), None);
}

#[test]
fn closing_asks_about_both_the_file_and_the_session() {
    assert_eq!(concerns(&Pending::Close), (true, true));
    assert_eq!(concerns(&Pending::Update), (true, true));
}

#[test]
fn opening_a_session_asks_only_about_the_session() {
    assert_eq!(concerns(&Pending::Open(PathBuf::from("C:/a/show.FMSESSION"))), (false, true));
    assert_eq!(concerns(&Pending::NewSession), (false, true));
}

#[test]
fn opening_audio_or_a_new_file_asks_only_about_the_file() {
    assert_eq!(concerns(&Pending::Open(PathBuf::from("C:/a/take.wav"))), (true, false));
    assert_eq!(concerns(&Pending::NewFile), (true, false));
}

#[test]
fn closing_asks_only_about_what_it_closes() {
    assert_eq!(concerns(&Pending::CloseFile), (true, false));
    assert_eq!(concerns(&Pending::CloseSession), (false, true));
}

#[test]
fn closing_a_file_leaves_nothing_to_edit_or_recover() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.select_all();
    s.delete();
    assert!(s.is_dirty());
    s.close_file();
    assert!(s.doc.is_none() && s.selection.is_none() && s.player.is_none());
    assert!(s.want().wave.is_none());
    assert!(!s.holds_recovery());
}

#[test]
fn closing_a_session_keeps_the_open_file() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.set_mode(Mode::Multitrack);
    s.multi.set_session(Session::empty(48_000, 2), None);
    multi::add_track(&mut s);
    let generation = s.multi.generation();
    multi::close_session(&mut s);
    assert!(s.multi.session().is_none() && !s.multi.is_dirty());
    assert!(s.multi.generation() > generation);
    assert!(s.doc.is_some());
}

#[test]
fn the_file_still_plays_after_the_session_is_closed() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 48_000));
    s.set_mode(Mode::Multitrack);
    let mut session = Session::empty(44_100, 2);
    session.add_track("Voice");
    session.place(0, Clip::whole(generated(44_100, 44_100), 0));
    s.multi.set_session(session, None);
    multi::close_session(&mut s);
    s.set_mode(Mode::Waveform);
    s.toggle_play();
    assert_eq!(s.player.as_ref().map(|p| (p.rate, p.is_playing())), Some((48_000, true)));
    s.stop();
}

#[test]
fn the_session_still_plays_after_the_file_is_closed() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 48_000));
    let mut session = Session::empty(44_100, 2);
    session.add_track("Voice");
    session.place(0, Clip::whole(generated(44_100, 44_100), 0));
    s.multi.set_session(session, None);
    s.close_file();
    s.set_mode(Mode::Multitrack);
    s.toggle_play();
    assert_eq!(s.player.as_ref().map(|p| (p.rate, p.is_playing())), Some((44_100, true)));
    s.stop();
}

#[test]
fn close_waits_for_a_save_a_take_or_an_opening_file() {
    let mut s = simulated();
    assert!(!s.can_close());
    s.load_generated("A.wav", generated(48_000, 4_800));
    assert!(s.can_close());
    s.saving = true;
    assert!(!s.can_close());
    s.saving = false;
    s.opening = Some(missing_wav());
    assert!(!s.can_close());
}

#[test]
fn close_in_multitrack_needs_a_session_that_is_not_loading() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.set_mode(Mode::Multitrack);
    assert!(!s.can_close());
    s.multi.set_session(Session::empty(48_000, 2), None);
    assert!(s.can_close());
    s.multi.adding = 1;
    assert!(!s.can_close());
}

fn fx_waker(s: &State) -> std::sync::mpsc::Receiver<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let waker: Waker = Arc::new(move || {
        if let Ok(tx) = tx.lock() {
            tx.send(()).expect("test is waiting");
        }
    });
    assert!(s.shared.waker.set(waker).is_ok());
    rx
}

#[test]
fn repeat_applies_the_last_effect_to_the_new_selection_as_its_own_step() {
    let mut s = simulated();
    let rx = fx_waker(&s);
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.selection = Some(Span::between(0, 100));
    s.run_effect(Kind::Invert);
    wait_for_fx(&mut s, &rx);
    s.selection = Some(Span::between(200, 300));

    s.repeat_last();

    assert_eq!(s.fx.running.as_deref(), Some("Invert"));
    wait_for_fx(&mut s, &rx);
    let sample = |s: &State, at: u64| s.doc.as_ref().map(|d| d.session().columns(0, at as f64, 1.0, 1)[0].max);
    assert_eq!(sample(&s, 50), Some(0.0));
    assert!(sample(&s, 260).is_some_and(|v| (v + 0.1).abs() < 1e-6));
    assert!(sample(&s, 160).is_some_and(|v| (v - 0.1).abs() < 1e-6));
    s.undo();
    assert!(s.can_undo());
}

#[test]
fn repeat_keeps_the_settings_applied_in_the_effect_window() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    let mut dialog = Dialog::new(Kind::Amplify);
    dialog.params[0].set(-6.0);
    let values = dialog.values();
    s.dialog = Some(dialog);

    s.apply_dialog();

    assert_eq!(s.repeat, Some(Repeat::Effect(values)));
}

#[test]
fn silence_and_heal_repeat_but_a_noise_print_does_not() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.select_all();
    s.run_effect(Kind::Silence);
    assert_eq!(s.repeat, Some(Repeat::Silence));
    s.capture_noise_print();
    assert_eq!(s.repeat, Some(Repeat::Silence));
}

#[test]
fn repeating_noise_reduction_needs_a_print() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.repeat = Some(Repeat::Effect(Values::of(Kind::NoiseReduction)));

    s.repeat_last();

    assert!(!s.fx.busy());
    assert_eq!(s.error.as_deref(), Some(crate::favorites::NEEDS_PRINT));
}

#[test]
fn repeat_is_off_in_multitrack_and_before_any_effect() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    assert!(!s.can_repeat());
    s.repeat = Some(Repeat::Silence);
    assert!(s.can_repeat());
    s.set_mode(Mode::Multitrack);
    assert!(!s.can_repeat());
}

#[test]
fn amplitude_zoom_doubles_per_step_within_its_range_and_resets_with_a_new_file() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.zoom_amplitude(VerticalZoom::Out);
    assert_eq!(s.amplitude, 0);
    for _ in 0..10 {
        s.zoom_amplitude(VerticalZoom::In);
    }
    assert_eq!(s.amplitude, wave::MAX_ZOOM);
    s.zoom_amplitude(VerticalZoom::Fit);
    assert_eq!(s.amplitude, 0);
    s.zoom_amplitude(VerticalZoom::In);
    s.load_generated("B.wav", generated(48_000, 4_800));
    assert_eq!(s.amplitude, 0);
}

fn simulated() -> State {
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    s
}

fn generated(rate: u32, frames: usize) -> Arc<Peaks> {
    let wave: Vec<f32> = (0..frames).map(|i| (i % 100) as f32 / 100.0 - 0.5).collect();
    Arc::new(Peaks::build(Arc::new(fm_studio_engine::AudioData::from_vecs(rate, vec![wave.clone(), wave]))))
}

fn missing_wav() -> PathBuf {
    std::env::temp_dir().join("fm-studio-app-tests-missing.wav")
}

#[test]
fn recording_waits_while_a_file_opens() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.open(missing_wav());
    s.record();
    assert!(!s.rec.is_recording());
    assert_eq!(s.opening, Some(missing_wav()));
}

#[test]
fn recording_waits_while_a_session_opens() {
    let mut s = simulated();
    s.set_mode(Mode::Multitrack);
    let mut session = Session::empty(48_000, 2);
    session.tracks.push(Track::new("Voice"));
    session.tracks[0].armed = true;
    s.multi.set_session(session, None);
    s.multi.opening = Some(PathBuf::from("show.fmsession"));
    s.record();
    assert!(!s.rec.is_recording());
}

#[test]
fn a_take_past_the_end_fills_the_gap_with_silence() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    let id = s.doc.as_ref().map_or(0, |d| d.id);
    s.place_take(id, generated(48_000, 100), 9_600, None);
    let session = s.doc.as_ref().map(|d| d.session().clone()).expect("doc");
    let covered: u64 = session.tracks[0].clips.iter().map(|c| c.len).sum();
    assert_eq!((session.frames(), covered), (9_700, 9_700));
}

#[test]
fn dont_save_skips_the_file_prompt_once_the_session_is_saved() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.skip_file_prompt(Pending::Quit);
    assert!(s.skips_file_prompt(&Pending::Quit));
}

#[test]
fn an_edit_after_dont_save_asks_about_the_file_again() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.skip_file_prompt(Pending::Quit);
    s.select_all();
    s.delete();
    assert!(!s.skips_file_prompt(&Pending::Quit));
}

#[test]
fn a_session_save_that_did_not_finish_asks_about_the_file_again() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.multi.set_session(Session::empty(48_000, 2), None);
    s.set_mode(Mode::Multitrack);
    multi::add_track(&mut s);
    s.skip_file_prompt(Pending::Quit);
    assert!(!s.skips_file_prompt(&Pending::Quit));
}

#[test]
fn an_effect_landing_in_multitrack_leaves_session_playback_alone() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 48_000));
    let (id, base) = s.doc.as_ref().map(|d| (d.id, d.session().clone())).expect("doc");
    s.fx.running = Some("Invert".into());
    let generation = s.fx.next();
    s.fx.running = None;
    s.set_mode(Mode::Multitrack);
    let mut session = Session::empty(44_100, 2);
    session.add_track("Voice");
    session.place(0, Clip::whole(generated(44_100, 44_100 * 60), 0));
    s.multi.set_session(session, None);
    s.multi.cursor = 44_100 * 30;
    s.toggle_play();
    let span = Span::between(0, 4_800);
    let mut next = Session::clone(&base);
    next.silence(span);
    s.finish_fx(fx::Done { generation, doc: id, base, span, result: Ok(fx::Outcome::Edit(next, span)) });
    let playing = s.player.as_ref().map(|p| (p.rate, p.is_playing()));
    assert_eq!((s.playhead, playing), (Some(44_100 * 30), Some((44_100, true))));
    s.stop();
}

#[test]
fn opening_an_audio_file_from_multitrack_shows_the_waveform() {
    let mut s = simulated();
    s.set_mode(Mode::Multitrack);
    s.open(missing_wav());
    assert_eq!(s.mode, Mode::Waveform);
}

#[test]
fn a_new_doc_closes_the_effect_dialog() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.run_effect(Kind::Eq);
    s.load_generated("B.wav", generated(48_000, 4_800));
    assert!(s.dialog.is_none());
}

#[test]
fn switching_views_closes_the_effect_dialog() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.run_effect(Kind::Eq);
    s.set_mode(Mode::Multitrack);
    assert!(s.dialog.is_none());
}

#[test]
fn noise_reduction_refuses_a_print_of_another_rate_on_apply() {
    let mut s = simulated();
    let a = Session::single(generated(48_000, 48_000), "A");
    s.noise_print = NoisePrint::capture(&a, Span::between(0, 48_000)).map(Arc::new);
    s.load_generated("B.wav", generated(44_100, 44_100));
    s.dialog = Some(Dialog::new(Kind::NoiseReduction));
    s.apply_dialog();
    assert!(!s.fx.busy());
    assert_eq!(s.error.as_deref(), Some("The noise print is 48000 Hz and this file is 44100 Hz"));
}

#[test]
fn saving_waits_for_a_running_effect() {
    let mut s = simulated();
    s.fx.running = Some("Normalize".into());
    assert!(s.refuse_save());
    assert_eq!(s.error.as_deref(), Some("Wait for Normalize to finish, then save"));
}

#[test]
fn saving_goes_ahead_with_no_effect_running() {
    let mut s = simulated();
    assert!(!s.refuse_save());
    assert_eq!(s.error, None);
}

fn armed_session(rate: u32) -> Session {
    let mut session = Session::empty(rate, 2);
    let t = session.add_track("Voice");
    session.tracks[t].armed = true;
    session
}

#[test]
fn recording_into_an_empty_session_opens_the_input_at_its_own_rate_with_no_undo_step() {
    let mut s = simulated();
    s.set_mode(Mode::Multitrack);
    s.multi.set_session(armed_session(44_100), None);
    s.record();
    let (input, undo) = (s.rec.rate(), s.multi.can_undo());
    s.finish_record();
    assert_eq!((input, undo), (Some(48_000), false));
}

#[test]
fn recording_into_a_session_with_audio_keeps_its_rate() {
    let mut s = simulated();
    s.set_mode(Mode::Multitrack);
    let mut session = armed_session(44_100);
    session.place(0, Clip::whole(generated(44_100, 4_410), 0));
    s.multi.set_session(session, None);
    s.record();
    let input = s.rec.rate();
    s.finish_record();
    assert_eq!((input, s.multi.session().map(|x| x.rate)), (Some(44_100), Some(44_100)));
}

#[test]
fn a_session_save_that_was_cancelled_forgets_dont_save() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.skip_file_prompt(Pending::Quit);
    s.forget_unfinished_skip();
    assert!(!s.skips_file_prompt(&Pending::Quit));
}

#[test]
fn a_session_save_in_flight_keeps_dont_save() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.skip_file_prompt(Pending::Quit);
    s.pending = Some(Pending::Quit);
    s.forget_unfinished_skip();
    assert!(s.skips_file_prompt(&Pending::Quit));
}

fn wait_for_fx(s: &mut State, rx: &std::sync::mpsc::Receiver<()>) {
    rx.recv().expect("the job finished");
    let finished = s.shared.fx.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
    for done in finished {
        s.finish_fx(done);
    }
}

#[test]
fn a_paste_at_another_rate_is_resampled_in_one_undo_step() {
    let mut s = simulated();
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let waker: Waker = Arc::new(move || {
        if let Ok(tx) = tx.lock() {
            tx.send(()).expect("test is waiting");
        }
    });
    assert!(s.shared.waker.set(waker).is_ok());
    let source = Session::single(generated(44_100, 44_100), "B");
    s.clipboard = Some(source.copy(Span::between(0, 44_100)));
    s.load_generated("A.wav", generated(48_000, 4_800));

    s.paste();
    assert_eq!(s.fx.running.as_deref(), Some("Paste"));
    wait_for_fx(&mut s, &rx);

    assert_eq!(s.frames(), 4_800 + 48_000);
    assert_eq!(s.selection, Some(Span::between(0, 48_000)));
    s.undo();
    assert_eq!(s.frames(), 4_800);
    assert!(!s.can_undo());
}

#[test]
fn the_latency_report_adds_the_extra_setting_to_what_was_measured() {
    let mut s = simulated();
    s.settings.latency_ms = 25;
    s.measured = Measured { output: Some(Duration::from_millis(10)), input: None };

    let report = s.latency_report();

    assert_eq!(report.output_ms, Some(10.0));
    assert_eq!(report.input_ms, None);
    assert_eq!(report.extra_ms, 25);
    assert!((report.total_ms - 35.0).abs() < 1e-9);
}

#[test]
fn the_latency_setting_is_clamped_and_saved() {
    let dir = temp_data("latency");
    let mut s = simulated();
    s.data_dir = Some(dir.path().to_path_buf());

    s.set_latency_ms(5_000);

    assert_eq!(s.settings.latency_ms, 1_000);
    assert_eq!(Settings::load(dir.path()).latency_ms, 1_000);
}

static HOST_OPENS: AtomicUsize = AtomicUsize::new(0);
static PLUGIN_HOST_OPENS: AtomicUsize = AtomicUsize::new(0);

fn counted(rate: u32, _: Output) -> Result<Player, PlayerError> {
    HOST_OPENS.fetch_add(1, Ordering::SeqCst);
    Player::open(rate, Output::Null)
}

fn counted_with_plugins(rate: u32, _: Output) -> Result<Player, PlayerError> {
    PLUGIN_HOST_OPENS.fetch_add(1, Ordering::SeqCst);
    Player::open(rate, Output::Null)
}

fn asio_fails(rate: u32, output: Output) -> Result<Player, PlayerError> {
    match output {
        Output::Device(AudioHost::Asio) => Err(PlayerError::NoDevice),
        _ => Player::open(rate, Output::Null),
    }
}

fn settings_dir(name: &str, host: AudioHost) -> tempfile::TempDir {
    let dir = temp_data(name);
    let mut settings = Settings::default();
    settings.audio_host = host;
    settings.save(dir.path()).expect("settings saved");
    dir
}

#[test]
fn choosing_an_audio_system_saves_it_and_reopens_the_open_audio() {
    let dir = temp_data("audio-host");
    let mut s = simulated();
    s.opener = counted;
    s.data_dir = Some(dir.path().to_path_buf());
    s.load_generated("A.wav", generated(48_000, 48_000 * 60));
    s.toggle_play();
    s.rec.input = fm_studio_engine::Input::Named("Line in".into());
    s.rec.open(s.audio, Some(22_050)).expect("open the input");
    let opened = HOST_OPENS.load(Ordering::SeqCst);

    s.set_audio_host(AudioHost::Asio);

    assert_eq!(HOST_OPENS.load(Ordering::SeqCst), opened + 1);
    assert_eq!((s.audio_host(), Settings::load(dir.path()).audio_host), (AudioHost::Asio, AudioHost::Asio));
    let player = s.player.as_ref().map(|p| (p.rate, p.is_playing()));
    assert_eq!((s.playhead, player), (None, Some((48_000, false))));
    assert_eq!((&s.rec.input, s.rec.rate()), (&fm_studio_engine::Input::Default, Some(22_050)));
    s.rec.close();
}

#[test]
fn a_new_audio_system_gets_the_session_with_the_live_plugin_settings() {
    let dir = temp_data("host-plugin");
    let bundle = crate::test_plugin::install(dir.path());
    let info = fm_studio_engine::scan_bundle(&bundle).expect("scanned").remove(0);
    let mut s = simulated();
    s.opener = counted_with_plugins;
    multi::new_session(&mut s);
    plugins::insert(&mut s, fm_studio_engine::RackTarget::Master, info);
    let slot = s.multi.session().and_then(|x| x.master_rack.slots.first()).map(|x| x.id).expect("a slot");
    let turned = fm_studio_engine::PluginState { component: 0.75f64.to_le_bytes().to_vec(), controller: Vec::new() };
    s.player.as_mut().and_then(|p| p.plugin(slot)).expect("live").set_state(&turned).expect("state set");
    let opened = PLUGIN_HOST_OPENS.load(Ordering::SeqCst);

    s.set_audio_host(AudioHost::Asio);

    assert_eq!(PLUGIN_HOST_OPENS.load(Ordering::SeqCst), opened + 1);
    let live = s.player.as_mut().and_then(|p| p.plugin(slot)).map(|c| c.state());
    assert_eq!(live, Some(Ok(turned.clone())));
    let kept = s.multi.session().and_then(|x| x.master_rack.slots.first()).and_then(|x| x.plugin.as_ref()).map(|p| p.state.clone());
    assert_eq!(kept, Some(turned));
}

#[test]
fn an_audio_system_that_fails_to_start_is_swapped_for_this_run_only() {
    let dir = settings_dir("host-fails", AudioHost::Asio);
    let mut s = State::new();
    s.audio = AudioMode::Device(AudioHost::Asio);
    s.opener = asio_fails;
    s.data_dir = Some(dir.path().to_path_buf());
    s.settings = Settings::load(dir.path());

    s.ensure_player(48_000);

    assert_eq!((s.audio, s.player.as_ref().map(|p| p.rate)), (AudioMode::Device(AudioHost::System), Some(48_000)));
    let system = AudioHost::System.name();
    assert_eq!(s.error, Some(format!("ASIO could not start: no audio output device. Using {system}.")));
    assert_eq!((s.settings.audio_host, Settings::load(dir.path()).audio_host), (AudioHost::Asio, AudioHost::Asio));
}

#[test]
fn an_audio_system_that_closed_the_app_while_opening_is_dropped_for_the_system_one() {
    let dir = settings_dir("host-crashed", AudioHost::Asio);
    let marker = dir.path().join(AUDIO_MARKER);
    std::fs::write(&marker, "ASIO\n").expect("marker written");
    let mut s = State::new();
    s.settings = Settings::load(dir.path());

    s.guard_audio(dir.path());

    let system = AudioHost::System.name();
    assert_eq!(s.error, Some(format!("ASIO closed FM Studio while it started. Using {system} until you choose ASIO again.")));
    assert_eq!((s.settings.audio_host, Settings::load(dir.path()).audio_host), (AudioHost::System, AudioHost::System));
    assert!(!marker.exists());
}

#[test]
fn an_audio_system_that_opened_cleanly_is_kept() {
    let dir = settings_dir("host-clean", AudioHost::Asio);
    let mut s = State::new();
    s.settings = Settings::load(dir.path());

    s.guard_audio(dir.path());

    assert_eq!((s.error.as_ref(), s.settings.audio_host), (None, AudioHost::Asio));
}

#[test]
fn a_saved_audio_system_missing_at_startup_is_kept_for_the_next_launch() {
    let dir = settings_dir("host-missing", AudioHost::Asio);
    let mut s = State::new();
    s.audio = AudioMode::Device(AudioHost::System);
    s.data_dir = Some(dir.path().to_path_buf());
    s.settings = Settings::load(dir.path());

    s.start_audio(&[AudioHost::System]);

    assert_eq!(s.audio, AudioMode::Device(AudioHost::System));
    assert_eq!(s.error, Some(format!("ASIO is not available. Using {}.", AudioHost::System.name())));
    assert_eq!((s.settings.audio_host, Settings::load(dir.path()).audio_host), (AudioHost::Asio, AudioHost::Asio));
    std::fs::remove_dir_all(&dir).expect("clean up");
}

#[test]
fn the_audio_system_is_not_changed_while_recording() {
    let mut s = simulated();
    s.record();
    assert!(s.rec.is_recording(), "{:?}", s.error);

    s.set_audio_host(AudioHost::Asio);

    assert_eq!((s.audio_host(), s.rec.is_recording()), (AudioHost::System, true));
    s.finish_record();
}

#[test]
fn without_a_data_dir_the_latency_setting_is_kept_in_memory() {
    let mut s = simulated();

    s.set_latency_ms(-30);

    assert_eq!((s.settings.latency_ms, s.error.as_deref()), (-30, None));
}

#[test]
fn an_interrupted_take_with_no_snapshot_opens_as_its_own_file() {
    let temp = temp_data("recover");
    let dir = temp.path();
    let take = Session::single(generated(48_000, 4_800), "take");
    fm_studio_engine::save_wav(&take, WavFormat::Float32, &dir.join(recovery::TAKE)).expect("backup");
    let meta = r#"{"target":"Waveform","at":0,"tracks":[],"rate":48000,"latency_ms":0.0}"#;
    std::fs::write(dir.join("take.json"), meta).expect("describe");
    let mut s = simulated();

    s.recover(dir);

    let doc = s.doc.as_ref().expect("recovered doc");
    assert_eq!((doc.name.as_str(), doc.frames(), doc.document.is_dirty()), ("Recovered take.wav", 4_800, true));
    assert!(dir.exists());
    s.end_recovery();
    assert!(!dir.exists());
}

#[test]
fn a_landed_take_with_no_snapshot_opens_as_its_own_file() {
    let temp = temp_data("recover-landed");
    let dir = temp.path();
    let take = Session::single(generated(48_000, 4_800), "take");
    fm_studio_engine::save_wav(&take, WavFormat::Float32, &dir.join("src-0.wav")).expect("landed backup");
    let meta = r#"{"target":"Waveform","at":144000,"tracks":[],"rate":48000,"latency_ms":0.0,"file":"src-0.wav"}"#;
    std::fs::write(dir.join("take-0.json"), meta).expect("describe");
    let mut s = simulated();

    s.recover(dir);

    let doc = s.doc.as_ref().expect("recovered doc");
    assert_eq!((doc.name.as_str(), doc.frames(), doc.document.is_dirty()), ("Recovered take.wav", 4_800, true));
    assert_eq!(s.error, None);
    s.end_recovery();
    assert!(!dir.exists());
}

fn temp_data(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-app-data-{name}-")).tempdir().expect("temp dir")
}

fn wakes(s: &State) -> std::sync::mpsc::Receiver<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let waker: Waker = Arc::new(move || {
        if let Ok(tx) = tx.lock() {
            tx.send(()).expect("test is waiting");
        }
    });
    assert!(s.shared.waker.set(waker).is_ok());
    rx
}

fn folder(r: &Recovery) -> PathBuf {
    r.take_path().parent().map(Path::to_path_buf).expect("recovery folder")
}

fn crashed(data: &Path, want: Want) -> PathBuf {
    let mut r = Recovery::claim(data).expect("claim");
    let (tx, rx) = std::sync::mpsc::channel();
    r.soon();
    r.tick(want, move || tx.send(()).expect("test is waiting"));
    rx.recv().expect("autosaved");
    let dir = folder(&r);
    drop(r);
    wait_unlocked(&dir);
    dir
}

/// A child process another test forks can hold the lock until it execs, so a crashed folder can look alive for a moment.
fn wait_unlocked(dir: &Path) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !std::fs::File::open(dir.join("lock")).is_ok_and(|lock| lock.try_lock().is_ok()) {
        assert!(std::time::Instant::now() < deadline, "{} stayed locked", dir.display());
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wave_want() -> Want {
    let meta = WaveMeta { name: "A.wav".into(), path: PathBuf::from("A.wav"), format: None, rate: 48_000 };
    Want { wave: Some((Arc::new(Session::single(generated(48_000, 4_800), "A")), meta)), multi: None }
}

#[test]
fn a_session_saved_after_a_partial_recovery_keeps_its_audio_once_the_folder_goes() {
    let data = temp_data("partial");
    let mut session = armed_session(48_000);
    session.place(0, Clip::whole(generated(48_000, 4_800), 0));
    let old = crashed(data.path(), Want { wave: None, multi: Some((Arc::new(session), MultiMeta { path: None })) });
    std::fs::write(old.join("waveform.json"), b"{}").expect("damage the folder");
    let mut s = simulated();
    s.recover(&old);
    assert!(s.error.is_some());
    let saved = data.path().join("show.fmsession");

    fm_studio_engine::save_session(s.multi.session().expect("recovered session"), &saved).expect("save");
    recovery::discard(&old);

    let back = fm_studio_engine::load_session(&saved).expect("the saved session loads");
    assert_eq!(back.frames(), 4_800);
}

#[test]
fn a_partly_recovered_folder_is_offered_again_only_for_what_failed() {
    let data = temp_data("partial-offer");
    let mut session = armed_session(48_000);
    session.place(0, Clip::whole(generated(48_000, 4_800), 0));
    let wave = wave_want().wave;
    let old = crashed(data.path(), Want { wave, multi: Some((Arc::new(session), MultiMeta { path: None })) });
    std::fs::write(old.join("multitrack.json"), b"not json").expect("damage the folder");
    let mut s = simulated();
    s.recover(&old);
    assert!(s.error.is_some() && s.doc.is_some());

    s.end_recovery();

    assert_eq!(recovery::found(data.path()), vec![old.clone()]);
    let again = recovery::read(&old);
    assert!(again.wave.is_none() && !again.problems.is_empty());
}

#[test]
fn a_take_with_nowhere_to_go_stays_in_the_folder() {
    let data = temp_data("partial-take");
    let mut r = Recovery::claim(data.path()).expect("claim");
    fm_studio_engine::save_wav(&Session::single(generated(48_000, 4_800), ""), WavFormat::Float32, &r.take_path()).expect("backup");
    r.start_take(&TakeMeta {
        target: TakeTarget::Multitrack,
        at: 0,
        tracks: vec![0],
        rate: 48_000,
        latency_ms: 0.0,
        file: None,
        limit: None,
        document: None,
    })
    .expect("describe");
    let (tx, rx) = std::sync::mpsc::channel();
    r.soon();
    r.tick(wave_want(), move || tx.send(()).expect("test is waiting"));
    rx.recv().expect("autosaved");
    let old = folder(&r);
    drop(r);
    let mut s = simulated();
    s.recover(&old);
    assert!(s.error.is_some() && s.doc.is_some());

    s.end_recovery();

    assert_eq!(recovery::read(&old).takes.len(), 1);
}

#[test]
fn a_folder_with_nothing_recovered_is_offered_again() {
    let data = temp_data("nothing-recovered");
    let old = crashed(data.path(), wave_want());
    std::fs::write(old.join("waveform.json"), b"{}").expect("damage the folder");
    let mut s = simulated();
    s.recover(&old);
    assert!(s.error.is_some());

    s.end_recovery();

    assert_eq!(recovery::found(data.path()), vec![old]);
}

#[test]
fn a_crashed_take_too_short_for_the_shift_is_dropped_without_keeping_the_folder() {
    let data = temp_data("short-take");
    let mut r = Recovery::claim(data.path()).expect("claim");
    fm_studio_engine::save_wav(&Session::single(generated(48_000, 100), ""), fm_studio_engine::WavFormat::Float32, &r.take_path())
        .expect("backup");
    r.start_take(&TakeMeta {
        target: TakeTarget::Multitrack,
        at: 0,
        tracks: vec![0],
        rate: 48_000,
        latency_ms: 25.0,
        file: None,
        limit: None,
        document: None,
    })
    .expect("describe");
    let (tx, rx) = std::sync::mpsc::channel();
    r.soon();
    r.tick(Want { wave: None, multi: Some((Arc::new(armed_session(48_000)), MultiMeta { path: None })) }, move || {
        tx.send(()).expect("test is waiting")
    });
    rx.recv().expect("autosaved");
    let old = folder(&r);
    drop(r);
    let mut s = simulated();

    s.recover(&old);

    assert_eq!(s.error, None);
    assert_eq!(s.recovered_from.as_ref().map(|(dir, _)| dir.as_path()), Some(old.as_path()));
}

#[test]
fn a_recovered_take_keeps_to_the_selection_it_was_recording_over() {
    let data = temp_data("take-limit");
    let mut r = Recovery::claim(data.path()).expect("claim");
    fm_studio_engine::save_wav(&Session::single(generated(48_000, 4_800), ""), WavFormat::Float32, &r.take_path()).expect("backup");
    let meta = TakeMeta {
        target: TakeTarget::Waveform,
        at: 1_000,
        tracks: Vec::new(),
        rate: 48_000,
        latency_ms: 0.0,
        file: None,
        limit: Some(1_000),
        document: None,
    };
    r.start_take(&meta).expect("describe");
    let (tx, rx) = std::sync::mpsc::channel();
    r.soon();
    r.tick(wave_want(), move || tx.send(()).expect("test is waiting"));
    rx.recv().expect("autosaved");
    let old = folder(&r);
    drop(r);
    let mut s = simulated();

    s.recover(&old);

    assert_eq!((s.error.as_deref(), s.doc.as_ref().map(Doc::frames)), (None, Some(4_800)));
    s.end_recovery();
}

#[test]
fn the_old_folder_goes_only_once_the_recovered_work_is_autosaved() {
    let data = temp_data("settle");
    let old = crashed(data.path(), wave_want());
    let mut s = simulated();
    let woken = wakes(&s);
    s.recovery = Some(Recovery::claim(data.path()).expect("claim"));
    s.recover(&old);
    assert!(old.exists());

    s.autosave();
    woken.recv().expect("autosaved");
    s.autosave();

    assert!(!old.exists());
    let back = recovery::read(&folder(s.recovery.as_ref().expect("autosave is on")));
    assert!(back.problems.is_empty(), "{:?}", back.problems);
    assert_eq!(back.wave.map(|(w, _)| w.frames()), Some(4_800));
    s.end_recovery();
}

#[test]
fn a_file_given_at_launch_waits_while_recovered_work_is_unsaved() {
    let data = temp_data("launch");
    let old = crashed(data.path(), wave_want());
    let mut s = simulated();
    s.recover(&old);

    s.open_at_launch(missing_wav());

    assert_eq!(s.opening, None);
    assert_eq!(s.doc.as_ref().map(|d| (d.name.as_str(), d.document.is_dirty())), Some(("A.wav", true)));
    assert_eq!(s.launch, Some(missing_wav()));
    s.end_recovery();
}

fn slot(s: &State) -> Option<crate::dialog::Values> {
    s.multi.shown().and_then(|x| x.tracks.first()).and_then(|t| t.rack.slots.first()).map(|x| x.settings.clone())
}

#[test]
fn recovering_a_session_closes_the_rack_dialog_and_keeps_the_recovered_slot() {
    use crate::dialog::Values;
    use fm_studio_engine::RackTarget;
    let data = temp_data("rack-dialog");
    let t = RackTarget::Track(0);
    let mut recovered = armed_session(48_000);
    recovered.insert_slot(t, 0, Values::of(Kind::Compressor), None).expect("recovered slot");
    let old = crashed(data.path(), Want { wave: None, multi: Some((Arc::new(recovered), MultiMeta { path: None })) });
    let mut s = simulated();
    s.set_mode(Mode::Multitrack);
    let mut open = armed_session(48_000);
    let id = open.insert_slot(t, 0, Values::of(Kind::Amplify), None).expect("open slot");
    s.multi.set_session(open, None);
    multi::edit_effect(&mut s, t, id);
    if let Some(d) = s.dialog.as_mut() {
        d.params[0].set(6.0);
    }
    multi::rack_dialog_changed(&mut s);

    s.recover(&old);

    assert!(s.dialog.is_none());
    assert_eq!(slot(&s), Some(Values::of(Kind::Compressor)));
}

fn voiced(level: f32) -> Session {
    let mut session = Session::empty(48_000, 2);
    let t = session.add_track("Voice");
    let wave: Vec<f32> = (0..4_800).map(|i| level * ((i % 100) as f32 / 100.0 - 0.5)).collect();
    let peaks = Peaks::build(Arc::new(fm_studio_engine::AudioData::from_vecs(48_000, vec![wave.clone(), wave])));
    session.place(t, fm_studio_engine::Clip::whole(Arc::new(peaks), 0));
    session
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; 1_024];
    fm_studio_engine::Renderer::new(session, 0, 2).expect("renders").render(&mut out);
    out
}

#[test]
fn recovering_a_session_in_multitrack_binds_the_player_to_it() {
    let data = temp_data("rebind");
    let old = crashed(data.path(), Want { wave: None, multi: Some((Arc::new(voiced(1.0)), MultiMeta { path: None })) });
    let mut s = simulated();
    s.set_mode(Mode::Multitrack);
    let open = voiced(0.25);
    s.multi.set_session(open.clone(), None);
    let (player, mut pull) = Player::manual(48_000, 2);
    s.player = Some(player);
    multi::sync_player(&mut s);

    s.recover(&old);
    s.player.as_mut().expect("player").play(0);
    while !pull.ready() {
        std::thread::yield_now();
    }
    let mut out = vec![0.0; 1_024];
    pull.fill(&mut out);

    let recovered = s.multi.session().cloned().expect("recovered");
    assert!(out == rendered(&recovered), "the player did not play the recovered session");
    assert!(out != rendered(&open), "the player played the session open before recovery");
    s.stop();
}

#[test]
fn recovering_a_session_in_multitrack_reports_its_missing_plugin_at_once() {
    use fm_studio_engine::{PluginInfo, PluginSlot, PluginState, RackTarget};
    let data = temp_data("rebind-plugin");
    let info = PluginInfo {
        path: data.path().join("Gone.vst3"),
        class_id: "0".repeat(32),
        name: "Gone".into(),
        vendor: String::new(),
        version: "1.0".into(),
    };
    let mut recovered = voiced(1.0);
    recovered.insert_plugin(RackTarget::Master, 0, PluginSlot { info, state: PluginState::default(), latency: 0 });
    let old = crashed(data.path(), Want { wave: None, multi: Some((Arc::new(recovered), MultiMeta { path: None })) });
    let mut s = simulated();
    s.set_mode(Mode::Multitrack);
    s.multi.set_session(voiced(0.25), None);

    s.recover(&old);

    let expected = "Gone could not load: the plugin file is missing. It stays in the rack but does nothing.";
    assert_eq!(s.error.as_deref(), Some(expected));
}

#[test]
fn a_partial_recovery_in_multitrack_keeps_saying_so_over_a_missing_plugin() {
    use fm_studio_engine::{PluginInfo, PluginSlot, PluginState, RackTarget};
    let data = temp_data("partial-plugin");
    let info = PluginInfo {
        path: data.path().join("Gone.vst3"),
        class_id: "0".repeat(32),
        name: "Gone".into(),
        vendor: String::new(),
        version: "1.0".into(),
    };
    let mut recovered = voiced(1.0);
    recovered.insert_plugin(RackTarget::Master, 0, PluginSlot { info, state: PluginState::default(), latency: 0 });
    let old = crashed(data.path(), Want { wave: None, multi: Some((Arc::new(recovered), MultiMeta { path: None })) });
    std::fs::write(old.join("take.json"), "not json").expect("broken take");
    let mut s = simulated();
    s.set_mode(Mode::Multitrack);
    s.multi.set_session(voiced(0.25), None);

    s.recover(&old);

    let error = s.error.clone().unwrap_or_default();
    assert!(error.starts_with("Some changes could not be recovered: "), "{error}");
}

#[test]
fn a_file_given_at_launch_opens_at_once_with_nothing_unsaved() {
    let mut s = simulated();

    s.open_at_launch(missing_wav());

    assert_eq!((s.opening.clone(), s.launch.clone()), (Some(missing_wav()), None));
}

#[test]
fn stopping_work_to_leave_names_the_leave() {
    assert_eq!(stop_label(&Pending::Quit), "Stop and Quit");
    assert_eq!(stop_label(&Pending::Close), "Stop and Quit");
    assert_eq!(stop_label(&Pending::Update), "Stop and Restart");
}

#[test]
fn selection_only_play_plans_the_selection_span_and_does_not_loop() {
    let plan = play_plan(48_000, Some(Span::between(12_000, 24_000)), 30_000, false);

    assert_eq!(plan, Some(Plan { from: 12_000, span: Some(Span::between(12_000, 24_000)), looping: false }));
}

#[test]
fn loop_plans_the_selection_or_the_whole_file() {
    let selected = play_plan(48_000, Some(Span::between(12_000, 24_000)), 0, true);
    let whole = play_plan(48_000, None, 30_000, true);

    assert_eq!(selected.map(|p| (p.from, p.span, p.looping)), Some((12_000, Some(Span::between(12_000, 24_000)), true)));
    assert_eq!(whole.map(|p| (p.from, p.span, p.looping)), Some((30_000, None, true)));
}

#[test]
fn play_from_the_end_starts_over_and_an_empty_file_plays_nothing() {
    assert_eq!(play_plan(48_000, None, 48_000, false).map(|p| p.from), Some(0));
    assert_eq!(play_plan(48_000, Some(Span::between(48_000, 50_000)), 100, false).map(|p| (p.from, p.span)), Some((100, None)));
    assert_eq!(play_plan(0, None, 0, true), None);
}

#[test]
fn a_whole_file_loop_runs_to_the_new_end_after_an_edit_makes_the_file_longer() {
    use fm_studio_engine::{AudioData, Peaks};
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    s.load_generated("Loop.wav", Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![vec![0.25; 48_000]])))));
    let (player, mut pull) = Player::manual(48_000, 2);
    s.player = Some(player);
    s.looping = true;
    s.selection = Some(Span::between(0, 24_000));
    s.copy();
    s.selection = None;
    s.cursor = 47_000;
    s.toggle_play();

    s.paste();
    for _ in 0..4 {
        while !pull.ready() {
            std::thread::yield_now();
        }
        pull.fill(&mut [0.0; 1_024]);
    }

    let player = s.player.as_ref().expect("player");
    assert_eq!(s.doc.as_ref().map(|d| d.session().frames()), Some(72_000));
    assert!(player.position() > 48_000, "wrapped at the old end: {}", player.position());
    s.stop();
}

fn wide(frames: usize) -> State {
    let mut s = simulated();
    s.set_view_width(1_000.0);
    s.load_generated("A.wav", generated(48_000, frames));
    s
}

#[test]
fn playing_a_selection_puts_the_cursor_at_its_start() {
    let mut s = wide(48_000);
    s.selection = Some(Span::between(12_000, 24_000));

    s.toggle_play();
    let (playhead, cursor) = (s.playhead, s.cursor);
    s.stop();

    assert_eq!((playhead, cursor), (Some(12_000), 12_000));
}

#[test]
fn a_take_stops_once_it_covers_the_limit_in_document_frames() {
    assert!(!reached_limit(9_999, 44_100, 44_100, 10_000));
    assert!(reached_limit(10_000, 44_100, 44_100, 10_000));
    assert!(!reached_limit(10_884, 48_000, 44_100, 10_000));
    assert!(reached_limit(10_885, 48_000, 44_100, 10_000));
}

#[test]
fn a_take_at_another_rate_is_cut_to_the_limit_after_resampling() {
    let mut session = Session::single(generated(44_100, 44_100), "A");

    let placed = place_wave_take(&mut session, generated(48_000, 48_000), 30_000, Some(10_000));

    assert_eq!(placed, Ok(Span::between(30_000, 40_000)));
    assert_eq!(session.frames(), 44_100);
}

#[test]
fn shift_click_extends_from_the_far_edge() {
    let mut s = wide(48_000);
    s.selection = Some(Span::between(10_000, 20_000));

    s.press_at(500.0, 1, true);
    assert_eq!(s.selection, Some(Span::between(10_000, 24_000)));

    s.press_at(100.0, 1, true);
    assert_eq!(s.selection, Some(Span::between(4_800, 24_000)));
}

#[test]
fn shift_click_with_nothing_selected_extends_from_the_cursor() {
    let mut s = wide(48_000);
    s.cursor = 9_600;

    s.press_at(400.0, 1, true);
    assert_eq!(s.selection, Some(Span::between(9_600, 19_200)));

    s.drag_to(500.0);
    assert_eq!(s.selection, Some(Span::between(9_600, 24_000)));
}

#[test]
fn double_click_selects_the_visible_range() {
    let mut s = wide(48_000);
    s.zoom_at(0.0, 0.5);
    s.scroll_by(250.0);

    s.press_at(300.0, 2, false);
    s.drag_to(900.0);

    assert_eq!(s.selection, Some(Span::between(6_000, 30_000)));
}

#[test]
fn triple_click_selects_the_whole_file() {
    let mut s = wide(48_000);
    s.zoom_at(0.0, 0.5);

    s.press_at(300.0, 3, false);

    assert_eq!(s.selection, Some(Span::between(0, 48_000)));
}

#[test]
fn dragging_the_end_edge_moves_only_that_edge() {
    let mut s = wide(48_000);
    s.selection = Some(Span::between(10_000, 20_000));

    s.grab_edge(Side::End);
    s.drag_to(300.0);
    assert_eq!(s.selection, Some(Span::between(10_000, 14_400)));

    s.drag_to(100.0);
    s.release_drag();
    assert_eq!(s.selection, Some(Span::between(4_800, 10_000)));
}

#[test]
fn dragging_the_start_edge_moves_only_that_edge() {
    let mut s = wide(48_000);
    s.selection = Some(Span::between(10_000, 20_000));

    s.grab_edge(Side::Start);
    s.drag_to(250.0);
    assert_eq!(s.selection, Some(Span::between(12_000, 20_000)));

    s.drag_to(500.0);
    assert_eq!(s.selection, Some(Span::between(20_000, 24_000)));
}

#[test]
fn dragging_past_the_right_edge_scrolls_the_view_at_most_48_points_a_move() {
    let mut s = wide(48_000);
    s.zoom_at(0.0, 0.5);
    s.press_at(900.0, 1, false);

    s.drag_to(2_000.0);

    assert_eq!(s.viewport.start, 48.0 * 24.0);
    assert_eq!(s.selection, Some(Span::between(21_600, 1_152 + 24_000)));
}

#[test]
fn dragging_past_the_left_edge_scrolls_back() {
    let mut s = wide(48_000);
    s.zoom_at(0.0, 0.5);
    s.scroll_by(500.0);
    s.press_at(100.0, 1, false);

    s.drag_to(-20.0);

    assert_eq!(s.viewport.start, 12_000.0 - 20.0 * 24.0);
    assert_eq!(s.selection, Some(Span::between(11_520, 14_400)));
}

#[test]
fn crop_keeps_only_the_selection_and_one_undo_restores_the_file() {
    let mut s = wide(48_000);
    s.zoom_at(0.0, 0.5);
    s.selection = Some(Span::between(12_000, 36_000));

    s.crop();

    assert_eq!((s.frames(), s.selection, s.cursor), (24_000, None, 0));
    assert_eq!((s.viewport.start, s.viewport.frames_per_point, s.fit), (0.0, 24.0, true));
    s.undo();
    assert_eq!(s.frames(), 48_000);
    assert!(!s.can_undo());
}

#[test]
fn left_and_right_nudge_by_a_twentieth_of_the_view() {
    let mut s = wide(48_000);
    s.selection = Some(Span::between(10_000, 20_000));
    s.cursor = 10_000;

    s.nudge(true);
    assert_eq!((s.cursor, s.selection), (12_400, None));

    s.nudge(false);
    s.nudge(false);
    assert_eq!(s.cursor, 7_600);
}

#[test]
fn nudging_stops_at_the_start_and_the_end() {
    let mut s = wide(48_000);
    s.cursor = 1_000;
    s.nudge(false);
    assert_eq!(s.cursor, 0);

    s.cursor = 47_000;
    s.nudge(true);
    assert_eq!(s.cursor, 48_000);
}

#[test]
fn escape_clears_the_selection_when_stopped() {
    let mut s = wide(48_000);
    s.selection = Some(Span::between(10_000, 20_000));

    s.escape();

    assert_eq!(s.selection, None);
}

#[test]
fn escape_while_playing_stops_and_keeps_the_selection() {
    let mut s = wide(48_000);
    s.selection = Some(Span::between(10_000, 20_000));
    s.toggle_play();

    s.escape();

    assert_eq!((s.playhead, s.selection), (None, Some(Span::between(10_000, 20_000))));
}

#[test]
fn going_to_start_clears_the_selection_and_reveals_frame_zero() {
    let mut s = wide(48_000);
    s.zoom_at(0.0, 0.1);
    s.scroll_by(800.0);
    s.selection = Some(Span::between(30_000, 32_000));

    s.go_to_start();

    assert_eq!((s.cursor, s.selection, s.viewport.start), (0, None, 0.0));
}

#[test]
fn scrubbing_moves_the_cursor_and_clears_the_selection() {
    let mut s = wide(48_000);
    s.selection = Some(Span::between(10_000, 20_000));

    s.scrub(100.0, Phase::Down);
    s.scrub(250.0, Phase::Move);
    s.scrub(250.0, Phase::Up);

    assert_eq!((s.cursor, s.selection, s.playhead), (12_000, None, None));
}

#[test]
fn scrubbing_during_playback_resumes_from_the_new_point() {
    let mut s = wide(48_000);
    s.toggle_play();

    s.scrub(100.0, Phase::Down);
    let held = s.playhead;
    s.scrub(250.0, Phase::Up);
    let resumed = s.playhead;
    s.stop();

    assert_eq!((held, resumed), (None, Some(12_000)));
}

#[test]
fn looping_turns_on_and_off() {
    let mut s = wide(48_000);

    s.toggle_loop();
    assert!(s.looping);
    s.toggle_loop();
    assert!(!s.looping);
}

#[test]
fn paste_into_a_blank_untitled_file_keeps_the_clipboards_rate_and_channels() {
    let mut s = simulated();
    let source =
        Session::single(Arc::new(Peaks::build(Arc::new(fm_studio_engine::AudioData::from_vecs(44_100, vec![vec![0.1; 44_100]])))), "B");
    s.clipboard = Some(source.copy(Span::between(0, 44_100)));
    s.new_file();

    s.paste();

    assert_eq!(s.fx.running, None);
    let doc = s.doc.as_ref().expect("doc");
    assert_eq!((doc.rate(), doc.session().channels, doc.frames()), (44_100, 1, 44_100));
}

#[test]
fn paste_into_a_file_with_audio_still_resamples() {
    let mut s = wide(4_800);
    let source = Session::single(generated(44_100, 44_100), "B");
    s.clipboard = Some(source.copy(Span::between(0, 44_100)));

    s.paste();

    assert_eq!(s.fx.running.as_deref(), Some("Paste"));
}

#[test]
fn fit_stays_on_across_a_width_change_and_turns_off_after_a_zoom() {
    let mut s = wide(48_000);

    s.set_view_width(500.0);
    assert_eq!((s.fit, s.viewport.frames_per_point), (true, 96.0));

    s.zoom(0.5);
    s.set_view_width(800.0);
    assert!(!s.fit);
    assert_eq!(s.viewport.frames_per_point, 48.0);
}

#[test]
fn an_edit_refits_the_view_while_fit_is_on() {
    let mut s = wide(48_000);
    s.selection = Some(Span::between(0, 24_000));

    s.delete();

    assert_eq!(s.viewport.frames_per_point, 24.0);
}

#[test]
fn scrolling_or_centering_turns_fit_off_and_fit_view_turns_it_back_on() {
    let mut s = wide(48_000);
    s.zoom_at(0.0, 0.5);
    s.fit_view();
    assert!(s.fit);

    s.center_on(24_000.0);
    assert!(!s.fit);
    s.fit_view();
    s.scroll_by(10.0);
    assert!(!s.fit);
}

#[test]
fn the_overview_marker_tracks_the_cursor_across_the_whole_file() {
    let mut s = wide(48_000);
    s.cursor = 12_000;

    s.sync_live();

    assert_eq!(s.live_overview.get(), [250.0, 0.0]);
}

fn landed_jobs(s: &mut State, woken: &std::sync::mpsc::Receiver<()>) {
    loop {
        woken.recv().expect("wake");
        let done = s.shared.fx.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        if !done.is_empty() {
            done.into_iter().for_each(|d| s.finish_fx(d));
            return;
        }
    }
}

fn opened(s: &mut State, woken: &std::sync::mpsc::Receiver<()>) {
    while s.opening.is_some() {
        woken.recv().expect("wake");
        let opened = s.shared.inbox.lock().ok().and_then(|mut i| i.take());
        if let Some((_, opened)) = opened {
            s.opening = None;
            match opened {
                Ok(opened) => s.set_doc(opened),
                Err(e) => s.error = Some(e),
            }
        }
    }
}

fn amplify(db: f32) -> crate::settings::Favorite {
    let mut v = crate::dialog::Values::of(Kind::Amplify);
    v.values[..2].fill(db);
    crate::settings::Favorite { name: "Louder".into(), chain: fm_studio_engine::Chain { steps: vec![v] } }
}

#[test]
fn a_favorite_applies_its_chain_to_the_selection_as_one_undo_step() {
    let mut s = simulated();
    let woken = wakes(&s);
    s.load_generated("A.wav", generated(48_000, 9_600));
    s.settings.favorites = vec![amplify(6.0)];
    s.selection = Some(Span::between(0, 4_800));

    crate::favorites::apply(&mut s, 0);
    assert_eq!(s.fx.running.as_deref(), Some("Louder"));
    landed_jobs(&mut s, &woken);

    let session = s.doc.as_ref().expect("doc").session().clone();
    let mut out = vec![0.0; 4];
    fm_studio_engine::render_all(&session, 10, &mut out[..2], 2);
    fm_studio_engine::render_all(&session, 4_810, &mut out[2..], 2);
    let gain = fm_studio_engine::db_to_gain(6.0);
    assert!((out[0] + 0.4 * gain).abs() < 1e-4, "{out:?}");
    assert!((out[2] + 0.4).abs() < 1e-6, "{out:?}");
    assert_eq!(s.selection, Some(Span::between(0, 4_800)));
    s.undo();
    assert!(!s.can_undo());
}

#[test]
fn a_favorite_with_noise_reduction_needs_a_print_at_the_file_rate() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(44_100, 44_100));
    let nr = crate::dialog::Values::of(Kind::NoiseReduction);
    s.settings.favorites = vec![crate::settings::Favorite { name: "Clean".into(), chain: fm_studio_engine::Chain { steps: vec![nr] } }];

    crate::favorites::apply(&mut s, 0);
    assert_eq!(s.error.as_deref(), Some("Capture a noise print first (Shift+P)"));
    let a = Session::single(generated(48_000, 48_000), "A");
    s.noise_print = NoisePrint::capture(&a, Span::between(0, 48_000)).map(Arc::new);
    crate::favorites::apply(&mut s, 0);
    assert_eq!(s.error.as_deref(), Some("The noise print is 48000 Hz and this file is 44100 Hz"));
    assert!(!s.fx.busy());
}

fn marker(name: &str, at: u64, len: u64) -> Marker {
    Marker { id: 0, name: name.into(), at, len }
}

#[test]
fn opening_a_file_loads_its_markers_without_an_undo_step() {
    let data = temp_data("markers-open");
    std::fs::create_dir_all(data.path()).expect("dir");
    let path = data.path().join("Show.wav");
    fm_studio_engine::save_wav(&Session::single(generated(48_000, 9_600), "Show"), WavFormat::Int16, &path).expect("wav");
    write_markers(&path, 48_000, &[marker("Intro", 100, 0), marker("Ad", 4_800, 2_400)]).expect("markers");
    let mut s = simulated();
    let woken = wakes(&s);

    s.open(path);
    opened(&mut s, &woken);

    let doc = s.doc.as_ref().expect("doc");
    let names: Vec<(&str, u64, u64)> = doc.session().markers.iter().map(|m| (m.name.as_str(), m.at, m.len)).collect();
    assert_eq!(names, vec![("Intro", 100, 0), ("Ad", 4_800, 2_400)]);
    assert!(!doc.document.is_dirty() && !doc.document.can_undo());
}

#[test]
fn a_damaged_marker_file_opens_the_audio_anyway_and_says_so() {
    let data = temp_data("markers-bad");
    std::fs::create_dir_all(data.path()).expect("dir");
    let path = data.path().join("Show.wav");
    fm_studio_engine::save_wav(&Session::single(generated(48_000, 4_800), "Show"), WavFormat::Int16, &path).expect("wav");
    std::fs::write(fm_studio_engine::markers_path(&path), b"{ not json").expect("damage");
    let mut s = simulated();
    let woken = wakes(&s);

    s.open(path);
    opened(&mut s, &woken);

    assert_eq!(s.frames(), 4_800);
    assert!(s.error.as_deref().is_some_and(|e| e.starts_with("The markers of Show.wav could not be read")), "{:?}", s.error);
}

#[test]
fn saving_writes_the_markers_beside_the_file() {
    let data = temp_data("markers-save");
    std::fs::create_dir_all(data.path()).expect("dir");
    let path = data.path().join("Show.wav");
    let mut s = simulated();
    let woken = wakes(&s);
    s.load_generated("Show.wav", generated(48_000, 9_600));
    s.commit_markers(vec![marker("Intro", 100, 0)]);
    assert!(s.is_dirty());

    s.start_save(path.clone(), WavFormat::Int16);
    woken.recv().expect("saved");

    let back = read_markers(&path, 48_000).expect("markers");
    assert_eq!(back.iter().map(|m| (m.name.as_str(), m.at)).collect::<Vec<_>>(), vec![("Intro", 100)]);
}

fn saved(s: &mut State, woken: &std::sync::mpsc::Receiver<()>) -> Saved {
    loop {
        woken.recv().expect("wake");
        if let Some(saved) = s.shared.saves.lock().ok().and_then(|mut i| i.take()) {
            return saved;
        }
    }
}

#[test]
fn a_failed_marker_write_keeps_the_file_dirty_and_drops_the_pending_quit() {
    let data = temp_data("markers-fail");
    std::fs::create_dir_all(data.path()).expect("dir");
    let path = data.path().join("Show.wav");
    std::fs::create_dir_all(fm_studio_engine::markers_path(&path)).expect("a folder where the marker file goes");
    let mut s = simulated();
    let woken = wakes(&s);
    s.load_generated("Show.wav", generated(48_000, 4_800));
    s.commit_markers(vec![marker("Intro", 100, 0)]);
    s.pending = Some(Pending::Quit);

    s.start_save(path.clone(), WavFormat::Int16);
    let done = saved(&mut s, &woken);

    assert_eq!(s.land_save(done), None);
    assert!(s.is_dirty());
    assert!(s.error.as_deref().is_some_and(|e| e.starts_with("The markers of Show.wav could not be saved")), "{:?}", s.error);
    assert_eq!(s.doc.as_ref().map(|d| d.path.clone()), Some(path));
}

#[test]
fn saving_leaves_an_unreadable_marker_file_alone_until_the_markers_change() {
    let data = temp_data("markers-unread");
    std::fs::create_dir_all(data.path()).expect("dir");
    let path = data.path().join("Show.wav");
    fm_studio_engine::save_wav(&Session::single(generated(48_000, 4_800), "Show"), WavFormat::Int16, &path).expect("wav");
    let sidecar = fm_studio_engine::markers_path(&path);
    std::fs::write(&sidecar, b"{ not json").expect("damage");
    let mut s = simulated();
    let woken = wakes(&s);
    s.open(path.clone());
    opened(&mut s, &woken);

    s.commit_markers(vec![marker("Intro", 100, 0)]);
    s.undo();
    s.start_save(path.clone(), WavFormat::Int16);
    let first = saved(&mut s, &woken);
    s.land_save(first);
    assert_eq!(std::fs::read(&sidecar).expect("kept"), b"{ not json");

    s.commit_markers(vec![marker("Intro", 100, 0)]);
    s.start_save(path.clone(), WavFormat::Int16);
    let second = saved(&mut s, &woken);
    s.land_save(second);
    assert_eq!(read_markers(&path, 48_000).expect("rewritten").len(), 1);

    s.commit_markers(Vec::new());
    s.start_save(path.clone(), WavFormat::Int16);
    let third = saved(&mut s, &woken);
    s.land_save(third);
    assert!(!sidecar.exists());
}

#[test]
fn markers_wait_for_a_running_effect() {
    let mut s = simulated();
    s.load_generated("A.wav", generated(48_000, 4_800));
    s.fx.running = Some("Normalize".into());

    s.commit_markers(vec![marker("Intro", 100, 0)]);

    assert!(s.doc.as_ref().is_some_and(|d| d.session().markers.is_empty() && !d.document.can_undo()));
}

#[test]
fn the_recovery_question_names_the_work_in_the_folder() {
    assert_eq!(recovery_question(&[]), "FM Studio closed before your changes were saved. Recover them?");
    assert_eq!(recovery_question(&["A.wav".into()]), "FM Studio closed before your changes to A.wav were saved. Recover them?");
    assert_eq!(
        recovery_question(&["A.wav".into(), "B.wav".into(), "Show.fmsession".into()]),
        "FM Studio closed before your changes to A.wav, B.wav and Show.fmsession were saved. Recover them?"
    );
}

#[test]
fn every_crashed_folder_is_offered_one_at_a_time_newest_first() {
    let data = temp_data("every");
    let folders: Vec<PathBuf> = (0..3).map(|_| crashed(data.path(), wave_want())).collect();
    let found = recovery::found(data.path());
    assert_eq!(found, folders.iter().rev().cloned().collect::<Vec<_>>());
    let mut s = simulated();
    let mut asked = Vec::new();
    s.unoffered = found;

    let mut answers = vec![Offer::Discard, Offer::Recover].into_iter();
    s.offer_next(|dir, count| {
        asked.push((dir.to_path_buf(), count));
        answers.next().unwrap_or(Offer::Later)
    });

    assert_eq!(
        asked,
        vec![
            (folders[2].clone(), Some("Recovered work 1 of 3".to_string())),
            (folders[1].clone(), Some("Recovered work 2 of 3".to_string())),
        ]
    );
    assert!(!folders[2].exists() && folders[1].exists() && folders[0].exists());
    assert!(s.is_dirty());
    s.offer_next(|_, _| panic!("nothing is offered while recovered work is unsaved"));

    s.recovered_from = None;
    if let Some(d) = &mut s.doc {
        let saved = d.session().clone();
        d.document.mark_saved(&saved);
    }
    s.offer_next(|dir, count| {
        assert_eq!(dir, folders[0]);
        assert_eq!(count.as_deref(), Some("Recovered work 3 of 3"));
        Offer::Later
    });
    assert!(s.unoffered.is_empty() && folders[0].exists());
}

#[test]
fn a_single_crashed_folder_is_offered_without_a_count() {
    let data = temp_data("single");
    let folder = crashed(data.path(), wave_want());
    let mut s = simulated();
    s.unoffered = recovery::found(data.path());
    let mut asked = Vec::new();

    s.offer_next(|dir, count| {
        asked.push((dir.to_path_buf(), count));
        Offer::Later
    });

    assert_eq!(asked, vec![(folder, None)]);
}

#[test]
fn the_recovery_dialog_shows_the_count_as_its_detail() {
    let names = ["A.wav".to_string()];
    let counted = recovery_dialog(&names, recovery_count(1, 3));
    assert_eq!(counted.message_text(), recovery_question(&names));
    assert_eq!(counted.detail_text(), Some("Recovered work 1 of 3"));
    let labels: Vec<&str> = counted.button_list().iter().map(MessageButton::label).collect();
    assert_eq!(labels, ["Recover", "Discard"]);

    let alone = recovery_dialog(&names, recovery_count(1, 1));
    assert_eq!(alone.message_text(), recovery_question(&names));
    assert_eq!(alone.detail_text(), None);
}

fn one_second_session() -> State {
    let mut s = simulated();
    s.set_mode(Mode::Multitrack);
    let mut session = Session::empty(48_000, 2);
    session.tracks.push(Track::new("Voice"));
    session.tracks[0].clips.push(Clip::whole(generated(48_000, 48_000), 0));
    s.multi.set_session(session, None);
    s.multi.viewport.width = 1_000.0;
    s.multi.viewport.frames_per_point = 48.0;
    s
}

#[test]
fn multitrack_left_and_right_nudge_by_a_twentieth_of_the_view() {
    let mut s = one_second_session();
    s.multi.selection = Some(Span::between(10_000, 20_000));
    s.multi.cursor = 10_000;

    s.nudge(true);
    assert_eq!((s.multi.cursor, s.multi.selection), (12_400, None));

    s.nudge(false);
    s.nudge(false);
    assert_eq!(s.multi.cursor, 7_600);
}

#[test]
fn multitrack_escape_clears_the_selection_when_stopped_and_stops_while_playing() {
    let mut s = one_second_session();
    s.multi.selection = Some(Span::between(10_000, 20_000));
    s.toggle_play();

    s.escape();
    assert_eq!((s.playhead, s.multi.selection), (None, Some(Span::between(10_000, 20_000))));

    s.escape();
    assert_eq!(s.multi.selection, None);
}

#[test]
fn multitrack_fit_shows_the_whole_timeline() {
    let mut s = one_second_session();
    s.multi.viewport.start = 20_000.0;

    s.fit();

    let extent = s.multi.extent() as f64;
    assert_eq!(s.multi.viewport.start, 0.0);
    assert!((s.multi.viewport.visible() - extent).abs() < 1.0, "{} of {extent}", s.multi.viewport.visible());
}

#[test]
fn a_multitrack_selection_past_the_last_clip_plays_only_the_selection() {
    let mut s = one_second_session();
    s.multi.cursor = 120_000;
    s.multi.selection = Some(Span::between(96_000, 120_000));

    s.toggle_play();
    let playing = s.player.as_ref().is_some_and(fm_studio_engine::Player::is_playing);
    let (playhead, cursor) = (s.playhead, s.multi.cursor);
    s.stop();

    assert_eq!((playhead, cursor, playing), (Some(96_000), 96_000, true));
}

#[test]
fn a_plugin_window_leaves_the_main_window_title_alone() {
    let mut s = State::new();
    s.audio = AudioMode::Simulated;
    crate::multi::new_session(&mut s);
    let mut rt = rune::Runtime::new(s, crate::view::view, (1280.0, 760.0), rune::Env::new(true, 1.0));

    rt.set_window_key(Some("plugin-1"));
    rt.update(|s, tx| s.sync_title(tx));
    assert_eq!(rt.state.title, "FM Studio");
    rt.set_window_key(None);
    rt.update(|s, tx| s.sync_title(tx));

    assert_ne!(rt.state.title, "FM Studio");
}

#[test]
fn native_file_dialogs_are_compiled_in() {
    let _ = rune::FileDialogs::native();
}

fn landed_before_any_autosave(data: &Path, target: TakeTarget, tracks: Vec<usize>, document: &Path) -> PathBuf {
    let mut r = Recovery::claim(data).expect("claim");
    let take = generated(48_000, 4_800);
    fm_studio_engine::save_wav(&Session::single(take.clone(), ""), WavFormat::Float32, &r.take_path()).expect("backup");
    let meta = TakeMeta {
        target,
        at: 2_400,
        tracks,
        rate: 48_000,
        latency_ms: 0.0,
        file: None,
        limit: None,
        document: Some(document.to_path_buf()),
    };
    r.start_take(&meta).expect("describe");
    r.adopt_take(&take);
    let old = folder(&r);
    drop(r);
    old
}

fn holds_frames(session: &Session, frames: usize) -> bool {
    session.tracks.iter().flat_map(|t| &t.clips).any(|c| c.source.as_ref().is_some_and(|p| p.data().frames() == frames))
}

#[test]
fn a_take_recorded_into_another_file_waits_for_that_file() {
    let data = temp_data("two-files");
    std::fs::create_dir_all(data.path()).expect("data");
    let (a, b) = (data.path().join("A.wav"), data.path().join("B.wav"));
    for (path, frames) in [(&a, 9_600), (&b, 14_400)] {
        fm_studio_engine::save_wav(&Session::single(generated(48_000, frames), ""), WavFormat::Int24, path).expect("file");
    }
    let mut r = Recovery::claim(data.path()).expect("claim");
    for (document, frames) in [(&a, 4_800), (&b, 2_400)] {
        let take = generated(48_000, frames);
        fm_studio_engine::save_wav(&Session::single(take.clone(), ""), WavFormat::Float32, &r.take_path()).expect("backup");
        let meta = TakeMeta {
            target: TakeTarget::Waveform,
            at: 2_400,
            tracks: Vec::new(),
            rate: 48_000,
            latency_ms: 0.0,
            file: None,
            limit: None,
            document: Some(document.clone()),
        };
        r.start_take(&meta).expect("describe");
        r.adopt_take(&take);
    }
    let old = folder(&r);
    drop(r);
    let mut s = simulated();

    s.recover(&old);

    let doc = s.doc.as_ref().expect("recovered doc");
    assert_eq!(doc.path, a);
    assert!(holds_frames(doc.session(), 4_800) && !holds_frames(doc.session(), 2_400));
    assert!(s.error.as_deref().is_some_and(|e| e.contains("B.wav")), "{:?}", s.error);
    s.end_recovery();
    let again = recovery::read(&old);
    let left: Vec<_> = again.takes.iter().map(|(p, meta)| (p.data().frames(), meta.document.clone())).collect();
    assert_eq!(left, vec![(2_400, Some(b.clone()))]);
}

fn holds_take(session: &Session) -> bool {
    session.tracks.iter().flat_map(|t| &t.clips).any(|c| c.source.as_ref().is_some_and(|p| p.data().frames() == 4_800))
}

#[test]
fn a_take_that_landed_before_its_files_first_autosave_comes_back_in_that_file() {
    let data = temp_data("take-in-file");
    std::fs::create_dir_all(data.path()).expect("data");
    let file = data.path().join("Interview.wav");
    fm_studio_engine::save_wav(&Session::single(generated(48_000, 9_600), ""), WavFormat::Int24, &file).expect("file");
    let old = landed_before_any_autosave(data.path(), TakeTarget::Waveform, Vec::new(), &file);
    let mut s = simulated();

    s.recover(&old);

    let doc = s.doc.as_ref().expect("recovered doc");
    assert_eq!(
        (doc.name.as_str(), doc.path.as_path(), doc.format, doc.frames()),
        ("Interview.wav", file.as_path(), Some(WavFormat::Int24), 9_600)
    );
    assert!(doc.document.is_dirty() && holds_take(doc.session()), "the take is in the file");
    assert_eq!(s.error, None);
    s.end_recovery();
}

#[test]
fn a_take_that_landed_before_its_sessions_first_autosave_comes_back_in_that_session() {
    let data = temp_data("take-in-session");
    std::fs::create_dir_all(data.path()).expect("data");
    let path = data.path().join("Show.fmsession");
    let mut session = Session::multitrack(48_000, 2);
    session.tracks.push(fm_studio_engine::Track::new("Voice"));
    fm_studio_engine::save_session(&session, &path).expect("session");
    let old = landed_before_any_autosave(data.path(), TakeTarget::Multitrack, vec![0], &path);
    let mut s = simulated();

    s.recover(&old);

    assert!(s.doc.is_none(), "no file of its own");
    assert_eq!(s.multi.path(), Some(path.as_path()));
    assert!(s.multi.session().is_some_and(|x| holds_take(x)), "the take is on the track");
    assert_eq!(s.error, None);
    s.end_recovery();
}

#[test]
fn a_take_names_its_file_only_while_the_file_matches_the_disk() {
    let data = temp_data("take-names-file");
    std::fs::create_dir_all(data.path()).expect("data");
    let file = data.path().join("Interview.wav");
    fm_studio_engine::save_wav(&Session::single(generated(48_000, 9_600), ""), WavFormat::Int24, &file).expect("file");
    for dirty in [false, true] {
        let mut s = simulated();
        s.recovery = Some(Recovery::claim(data.path()).expect("claim"));
        let session = Session::single(generated(48_000, 9_600), "Interview.wav");
        let document = if dirty { Document::unsaved(session) } else { Document::new(session) };
        s.doc = Some(Doc { id: 1, name: "Interview.wav".into(), path: file.clone(), document, format: None, markers_unread: false });

        s.record();
        let dir = s.recovery.as_ref().map(folder).expect("recovery");
        let meta: TakeMeta = serde_json::from_slice(&std::fs::read(dir.join("take.json")).expect("take record")).expect("take meta");
        s.finish_record();
        s.end_recovery();

        assert_eq!(meta.document, (!dirty).then(|| file.clone()), "dirty {dirty}");
    }
}

fn tone_doc(s: &mut State) {
    let wave: Vec<f32> = (0..48_000).map(|i| 0.5 * (std::f32::consts::TAU * 1_000.0 * i as f32 / 48_000.0).sin()).collect();
    s.load_generated("Tone.wav", Arc::new(Peaks::build(Arc::new(fm_studio_engine::AudioData::from_vecs(48_000, vec![wave])))));
}

fn waking(s: &mut State) -> std::sync::mpsc::Receiver<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let waker: Waker = Arc::new(move || {
        if let Ok(tx) = tx.lock() {
            tx.send(()).expect("test is waiting");
        }
    });
    assert!(s.shared.waker.set(waker).is_ok());
    rx
}

fn mono(s: &State) -> Vec<f32> {
    let session = s.doc.as_ref().expect("doc").session().clone();
    let mut out = vec![0.0; session.frames() as usize];
    fm_studio_engine::render_all(&session, 0, &mut out, 1);
    out
}

fn mark_box(s: &mut State, span: Span, band: fm_studio_engine::Band) {
    s.spectral.shown = true;
    s.selection = Some(span);
    s.spectral.marquee = Some(crate::spectral::Marquee { span, band });
}

#[test]
fn delete_with_a_spectral_box_keeps_the_length_and_is_one_undo_step() {
    let mut s = simulated();
    let rx = waking(&mut s);
    tone_doc(&mut s);
    let before = mono(&s);
    mark_box(&mut s, Span::between(12_000, 24_000), fm_studio_engine::Band { low_hz: 500.0, high_hz: 2_000.0 });

    s.delete();
    wait_for_fx(&mut s, &rx);

    let after = mono(&s);
    assert_eq!(after.len(), before.len());
    assert!(after[14_000..22_000].iter().all(|v| v.abs() < 1e-3));
    assert_eq!(s.selection, Some(Span::between(12_000, 24_000)));
    assert!(crate::spectral::active(&s).is_some());
    s.undo();
    assert_eq!(mono(&s), before);
    assert!(!s.can_undo());
}

#[test]
fn auto_heal_with_a_box_is_one_undo_step() {
    let mut s = simulated();
    let rx = waking(&mut s);
    tone_doc(&mut s);
    let before = mono(&s);
    mark_box(&mut s, Span::between(20_000, 20_500), fm_studio_engine::Band::FULL);

    s.auto_heal();
    assert_eq!(s.fx.running.as_deref(), Some("Auto Heal"));
    wait_for_fx(&mut s, &rx);

    assert!(s.can_undo());
    assert_eq!(mono(&s)[..20_000], before[..20_000]);
    s.undo();
    assert!(!s.can_undo());
}

#[test]
fn auto_heal_without_a_box_heals_the_time_selection() {
    let mut s = simulated();
    let rx = waking(&mut s);
    tone_doc(&mut s);
    s.selection = Some(Span::between(20_000, 20_500));

    s.auto_heal();
    wait_for_fx(&mut s, &rx);

    assert!(s.can_undo());
}

#[test]
fn an_effect_with_a_box_changes_only_the_boxed_band() {
    let mut s = simulated();
    let rx = waking(&mut s);
    tone_doc(&mut s);
    let before = mono(&s);
    mark_box(&mut s, Span::between(12_000, 24_000), fm_studio_engine::Band { low_hz: 4_000.0, high_hz: 6_000.0 });

    s.run_effect(Kind::Invert);
    wait_for_fx(&mut s, &rx);

    let after = mono(&s);
    let at_1k = |v: &[f32]| {
        let (re, im) = v.iter().enumerate().fold((0.0f64, 0.0f64), |(re, im), (i, x)| {
            let phase = std::f64::consts::TAU * 1_000.0 * i as f64 / 48_000.0;
            (re + f64::from(*x) * phase.cos(), im + f64::from(*x) * phase.sin())
        });
        re.hypot(im)
    };
    let moved = 20.0 * (at_1k(&after[12_000..24_000]) / at_1k(&before[12_000..24_000])).log10();
    assert!(moved.abs() < 0.01, "a 1 kHz tone moved by {moved} dB under a 4-6 kHz box");
    assert_eq!(after[..12_000], before[..12_000]);
    assert_eq!(after[24_000..], before[24_000..]);
    assert!(s.can_undo());
}

fn two_tone_doc(s: &mut State) {
    let tone = |hz: f32, amp: f32| (0..48_000).map(move |i| amp * (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin());
    let wave: Vec<f32> = tone(1_000.0, 0.5).zip(tone(5_000.0, 0.05)).map(|(a, b)| a + b).collect();
    s.load_generated("Tones.wav", Arc::new(Peaks::build(Arc::new(fm_studio_engine::AudioData::from_vecs(48_000, vec![wave])))));
}

fn clipboard_audio(s: &State) -> Vec<f32> {
    let clipboard = s.clipboard.as_ref().expect("a clipboard");
    let mut blank = Session::clone(s.doc.as_ref().expect("doc").session());
    blank.delete(Span::between(0, blank.frames()));
    blank.paste(Span::at(0), clipboard).expect("paste");
    let mut out = vec![0.0; blank.frames() as usize];
    fm_studio_engine::render_all(&blank, 0, &mut out, 1);
    out
}

fn level_at(v: &[f32], hz: f64) -> f64 {
    let (re, im) = v.iter().enumerate().fold((0.0f64, 0.0f64), |(re, im), (i, x)| {
        let phase = std::f64::consts::TAU * hz * i as f64 / 48_000.0;
        (re + f64::from(*x) * phase.cos(), im + f64::from(*x) * phase.sin())
    });
    2.0 * re.hypot(im) / v.len() as f64
}

#[test]
fn copy_with_a_box_takes_only_the_boxed_band_and_leaves_the_file_alone() {
    let mut s = simulated();
    let rx = waking(&mut s);
    two_tone_doc(&mut s);
    let (before, dirty) = (mono(&s), s.is_dirty());
    mark_box(&mut s, Span::between(12_000, 36_000), fm_studio_engine::Band { low_hz: 4_000.0, high_hz: 6_000.0 });

    s.copy();
    wait_for_fx(&mut s, &rx);

    let copied = clipboard_audio(&s);
    let inner = &copied[3_000..21_000];
    assert_eq!(copied.len(), 24_000);
    assert!((level_at(inner, 5_000.0) - 0.05).abs() < 0.001, "{}", level_at(inner, 5_000.0));
    assert!(level_at(inner, 1_000.0) < 1e-4, "{}", level_at(inner, 1_000.0));
    assert_eq!(mono(&s), before);
    assert!(!s.can_undo() && s.is_dirty() == dirty);
}

#[test]
fn cut_with_a_box_moves_the_band_to_the_clipboard_in_one_undo_step() {
    let mut s = simulated();
    let rx = waking(&mut s);
    two_tone_doc(&mut s);
    let before = mono(&s);
    let span = Span::between(12_000, 36_000);
    mark_box(&mut s, span, fm_studio_engine::Band { low_hz: 4_000.0, high_hz: 6_000.0 });

    s.cut();
    wait_for_fx(&mut s, &rx);

    let (after, copied) = (mono(&s), clipboard_audio(&s));
    assert_eq!(after.len(), before.len());
    let worst = (0..24_000).map(|i| (after[12_000 + i] + copied[i] - before[12_000 + i]).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-5, "{worst}");
    assert!(level_at(&after[15_000..33_000], 5_000.0) < 1e-4);
    assert_eq!(s.selection, Some(span));
    s.undo();
    assert_eq!(mono(&s), before);
    assert!(!s.can_undo());
}

#[test]
fn normalize_with_a_box_brings_the_boxed_band_to_the_target() {
    let mut s = simulated();
    let rx = waking(&mut s);
    two_tone_doc(&mut s);
    let before = mono(&s);
    mark_box(&mut s, Span::between(12_000, 36_000), fm_studio_engine::Band { low_hz: 4_000.0, high_hz: 6_000.0 });
    let mut dialog = Dialog::new(Kind::Normalize);
    dialog.params[0].set(-6.0);
    s.dialog = Some(dialog);

    s.apply_dialog();
    wait_for_fx(&mut s, &rx);

    let after = mono(&s);
    let inner = &after[15_000..33_000];
    let target = 10f64.powf(-6.0 / 20.0);
    println!("5 kHz {:.4} (target {target:.4}), 1 kHz {:.4}", level_at(inner, 5_000.0), level_at(inner, 1_000.0));
    assert!((level_at(inner, 5_000.0) / target - 1.0).abs() < 0.03);
    assert!((level_at(inner, 1_000.0) - level_at(&before[15_000..33_000], 1_000.0)).abs() < 1e-3);
}

#[test]
fn a_new_time_selection_drops_the_box() {
    let mut s = simulated();
    tone_doc(&mut s);
    mark_box(&mut s, Span::between(12_000, 24_000), fm_studio_engine::Band::FULL);

    s.select_all();

    assert!(crate::spectral::active(&s).is_none());
}

#[test]
fn dragging_a_selection_edge_carries_the_box_with_it() {
    let mut s = simulated();
    tone_doc(&mut s);
    s.viewport.width = 480.0;
    s.viewport.fit(48_000);
    let band = fm_studio_engine::Band { low_hz: 100.0, high_hz: 900.0 };
    mark_box(&mut s, Span::between(12_000, 24_000), band);

    s.grab_edge(Side::End);
    s.drag_to(360.0);
    s.release_drag();

    assert_eq!(crate::spectral::active(&s).map(|m| (m.span, m.band)), Some((Span::between(12_000, 36_000), band)));
}

#[test]
fn hiding_the_spectral_display_drops_the_box() {
    let mut s = simulated();
    tone_doc(&mut s);
    mark_box(&mut s, Span::between(12_000, 24_000), fm_studio_engine::Band::FULL);
    assert!(crate::spectral::active(&s).is_some());

    s.spectral.toggle();
    s.spectral.toggle();

    assert!(crate::spectral::active(&s).is_none());
}

#[test]
fn opening_another_file_drops_the_box() {
    let mut s = simulated();
    tone_doc(&mut s);
    mark_box(&mut s, Span::between(0, 48_000), fm_studio_engine::Band::FULL);

    tone_doc(&mut s);
    s.select_all();

    assert!(crate::spectral::active(&s).is_none());
}

#[test]
fn a_preview_with_a_box_plays_only_the_boxed_change() {
    let wave: Vec<f32> = (0..48_000).map(|i| 0.5 * (std::f32::consts::TAU * 1_000.0 * i as f32 / 48_000.0).sin()).collect();
    let base = Session::single(Arc::new(Peaks::build(Arc::new(fm_studio_engine::AudioData::from_vecs(48_000, vec![wave.clone()])))), "a");
    let span = Span::between(12_000, 24_000);
    let invert: fx::Work =
        Box::new(|session, span| fm_studio_engine::preview(session, span, &mut fm_studio_engine::Invert, 48_000).map(fx::Outcome::Preview));

    let boxed = fx::within(invert, fm_studio_engine::Band { low_hz: 4_000.0, high_hz: 6_000.0 })(&base, span);

    let Ok(fx::Outcome::Preview(preview)) = boxed else { panic!("a preview") };
    let mut heard = vec![0.0; preview.frames() as usize];
    fm_studio_engine::render_all(&preview, 0, &mut heard, 1);
    assert_eq!(heard.len(), 12_000);
    let worst = heard[200..11_800].iter().zip(&wave[12_200..23_800]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 2e-3, "the preview moved a 1 kHz tone by {worst}");
}

#[test]
fn a_box_does_not_come_back_when_a_later_selection_matches_its_span() {
    let mut s = simulated();
    tone_doc(&mut s);
    mark_box(&mut s, Span::between(0, 48_000), fm_studio_engine::Band { low_hz: 100.0, high_hz: 900.0 });

    s.press_at(10.0, 1, false);
    s.select_all();

    assert!(crate::spectral::active(&s).is_none());
}
