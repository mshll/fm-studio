use super::*;
use crate::{AudioData, Peaks, peak_db};

fn tone(rate: u32, frames: usize) -> Session {
    let wave: Vec<f32> = (0..frames).map(|i| 0.25 * (i as f32 * 0.05).sin()).collect();
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(rate, vec![wave])))), "Tone")
}

fn whole(session: &Session) -> Span {
    Span::between(0, session.frames())
}

fn run(chain: &Chain, session: Session, print: Option<Arc<NoisePrint>>, cancel: bool) -> io::Result<Session> {
    let span = whole(&session);
    chain.apply(session, span, print, &AtomicBool::new(cancel)).map(|(next, _)| next)
}

#[test]
fn every_id_maps_back_to_its_effect() {
    for k in EffectKind::ALL {
        assert_eq!(EffectKind::from_id(k.id()), Some(k));
    }
    assert_eq!(EffectKind::from_id("in:Simulated input"), None);
}

#[test]
fn a_chain_runs_its_steps_in_order_on_each_file() {
    let mut amplify = EffectSettings::of(EffectKind::Amplify);
    amplify.values[0] = -6.0;
    let chain = Chain { steps: vec![amplify, EffectSettings::of(EffectKind::Reverse)] };
    let session = tone(48_000, 48_000);
    let peak = |s: &Session| peak_db(s, whole(s));
    let first = run(&chain, session.clone(), None, false).expect("first");
    let second = run(&chain, session.clone(), None, false).expect("second");
    assert_eq!(first.frames(), session.frames());
    assert!((peak(&first) - peak(&session) + 6.0).abs() < 0.05);
    assert!((peak(&second) - peak(&first)).abs() < 1e-6);
}

#[test]
fn a_cancelled_chain_stops_before_its_next_step() {
    let chain = Chain { steps: vec![EffectSettings::of(EffectKind::Reverse)] };
    let e = run(&chain, tone(48_000, 4_800), None, true).err().expect("stopped");
    assert_eq!(e.kind(), io::ErrorKind::Interrupted);
}

#[test]
fn noise_reduction_refuses_a_file_at_another_rate_than_the_print() {
    let nr = Chain { steps: vec![EffectSettings::of(EffectKind::NoiseReduction)] };
    let print = NoisePrint::capture(&tone(44_100, 44_100), Span::between(0, 44_100)).expect("print");
    let e = run(&nr, tone(48_000, 48_000), Some(Arc::new(print)), false).err().expect("refused");
    assert_eq!(e.to_string(), "the noise print is 44100 Hz and this file is 48000 Hz");
    let matching = NoisePrint::capture(&tone(48_000, 48_000), Span::between(0, 48_000)).expect("print");
    assert_eq!(run(&nr, tone(48_000, 48_000), Some(Arc::new(matching)), false).expect("reduced").frames(), 48_000);
    assert!(run(&nr, tone(48_000, 48_000), None, false).is_err());
}

#[test]
fn settings_keep_their_field_order_in_json() {
    let mut amplify = EffectSettings::of(EffectKind::Amplify);
    amplify.values[0] = -3.5;
    let json = serde_json::to_string(&Chain { steps: vec![amplify.clone()] }).expect("json");
    assert_eq!(
        json,
        r#"{"steps":[{"kind":"amplify","values":[-3.5],"choice":0,"bands_on":[true,true,true,true,true,true,true,true,true]}]}"#
    );
    let back: Chain = serde_json::from_str(&json).expect("parses");
    assert_eq!(back.steps, vec![amplify]);
}

#[test]
fn an_unknown_effect_id_is_refused() {
    let json = r#"{"kind":"flanger","values":[],"choice":0,"bands_on":[true,true,true,true,true]}"#;
    assert!(serde_json::from_str::<EffectSettings>(json).is_err());
}

#[test]
fn only_effects_that_keep_no_whole_file_state_run_live() {
    let live: Vec<EffectKind> = EffectKind::ALL.into_iter().filter(|k| k.is_live()).collect();
    assert_eq!(
        live,
        [
            EffectKind::Amplify,
            EffectKind::Compressor,
            EffectKind::Limiter,
            EffectKind::Dynamics,
            EffectKind::NoiseReduction,
            EffectKind::Hum,
            EffectKind::Eq,
            EffectKind::Delay,
            EffectKind::Invert,
            EffectKind::Plugin
        ]
    );
}

#[test]
fn measuring_steps_stop_on_cancel_before_their_first_block() {
    let mut loudness = EffectSettings::of(EffectKind::Normalize);
    loudness.choice = 1;
    for step in [EffectSettings::of(EffectKind::Normalize), loudness, EffectSettings::of(EffectKind::Dc)] {
        let session = tone(48_000, 48_000);
        let e = step.apply(&session, whole(&session), None, &AtomicBool::new(true)).err().expect("stopped");
        assert_eq!(e.kind(), io::ErrorKind::Interrupted, "{:?}", step.kind);
    }
}

#[test]
fn a_plugin_has_no_settings_and_cannot_run_in_a_chain() {
    let plugin = EffectSettings::of(EffectKind::Plugin);
    let session = tone(48_000, 4_800);

    let refused = plugin.apply(&session, whole(&session), None, &AtomicBool::new(false)).err().expect("refused");

    assert!(!EffectKind::Plugin.has_settings());
    assert!(plugin.values.is_empty() && plugin.effect(None).is_none());
    assert_eq!(refused.to_string(), "Plugin cannot run in an effect chain");
}

#[test]
fn a_five_band_eq_from_an_older_version_loads_into_the_matching_bands() {
    let json = r#"{"kind":"eq","values":[100,3,0.7,250,-2,1,1000,0,1,4000,4,1.5,8000,-1,0.7],"choice":0,"bands_on":[true,false,true,true,true]}"#;

    let eq = serde_json::from_str::<EffectSettings>(json).expect("parses").eq();

    let band = |b: usize| (eq.bands[b].freq, eq.bands[b].gain_db, eq.bands[b].q, eq.bands[b].enabled);
    assert_eq!([band(1), band(2), band(3), band(4), band(7)], [
        (100.0, 3.0, 0.7, true),
        (250.0, -2.0, 1.0, false),
        (1_000.0, 0.0, 1.0, true),
        (4_000.0, 4.0, 1.5, true),
        (8_000.0, -1.0, 0.7, true),
    ]);
    assert!(!eq.bands[0].enabled && !eq.bands[8].enabled);
    assert_eq!((eq.bands[5].gain_db, eq.bands[6].gain_db, eq.gain_db), (0.0, 0.0, 0.0));
}

#[test]
fn settings_from_an_older_version_fill_the_new_band_switches() {
    let json = r#"{"kind":"amplify","values":[1.5],"choice":0,"bands_on":[true,true,true,true,true]}"#;

    let settings = serde_json::from_str::<EffectSettings>(json).expect("parses");

    assert_eq!(settings.bands_on, [true; EQ_BANDS]);
}
