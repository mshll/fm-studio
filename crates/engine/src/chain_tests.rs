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
    amplify.values[..2].fill(-6.0);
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
    amplify.values[..2].fill(-3.5);
    let json = serde_json::to_string(&Chain { steps: vec![amplify.clone()] }).expect("json");
    assert_eq!(
        json,
        r#"{"steps":[{"kind":"amplify","values":[-3.5,-3.5,1.0],"choice":0,"bands_on":[true,true,true,true,true,true,true,true,true]}]}"#
    );
    let back: Chain = serde_json::from_str(&json).expect("parses");
    assert_eq!(back.steps, vec![amplify]);
}

#[test]
fn an_unknown_effect_id_is_refused() {
    let json = r#"{"kind":"flanger","values":[],"choice":0,"bands_on":[true,true,true,true,true,true,true,true,true]}"#;
    let error = serde_json::from_str::<EffectSettings>(json).expect_err("refused");
    assert!(error.to_string().contains("flanger"), "{error}");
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
            EffectKind::DynamicsProcessing,
            EffectKind::Multiband,
            EffectKind::DeEsser,
            EffectKind::NoiseReduction,
            EffectKind::DeReverb,
            EffectKind::Hum,
            EffectKind::Eq,
            EffectKind::Delay,
            EffectKind::Reverb,
            EffectKind::Mastering,
            EffectKind::Invert,
            EffectKind::Plugin
        ]
    );
}

#[test]
fn every_step_a_chain_can_run_stops_on_cancel_before_its_first_block() {
    let print = Arc::new(NoisePrint::capture(&tone(48_000, 48_000), Span::between(0, 48_000)).expect("print"));
    let mut loudness = EffectSettings::of(EffectKind::Normalize);
    loudness.choice = 1;
    let steps = EffectKind::ALL.into_iter().map(EffectSettings::of).chain([loudness]);
    let session = tone(48_000, 48_000);
    let mut runnable = Vec::new();
    for step in steps {
        let apply = |cancel| step.apply(&session, whole(&session), Some(print.clone()), &AtomicBool::new(cancel));
        if apply(false).is_err() {
            continue;
        }
        let e = apply(true).err().expect("stopped");
        assert_eq!(e.kind(), io::ErrorKind::Interrupted, "{:?}", step.kind);
        runnable.push(step.kind);
    }
    for kind in [EffectKind::Normalize, EffectKind::Dc, EffectKind::Reverse, EffectKind::NoiseReduction, EffectKind::Hum] {
        assert!(runnable.contains(&kind), "{kind:?} ran");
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
fn dereverb_settings_hold_amount_gain_auto_gain_and_focus() {
    let fresh = EffectSettings::of(EffectKind::DeReverb);
    let mut dad = fresh.clone();
    dad.values = vec![15.41, -3.0, 1.0];
    dad.choice = 1;

    let (default, read) = (fresh.dereverb(), dad.dereverb());

    assert_eq!((fresh.values.clone(), fresh.choice), (vec![40.0, 0.0, 1.0], 0));
    assert_eq!((default.amount, default.gain_db, default.auto_gain, default.focus), (40.0, 0.0, true, DeReverbFocus::None));
    assert_eq!((read.amount, read.gain_db, read.auto_gain, read.focus), (15.41, -3.0, true, DeReverbFocus::Low));
}

#[test]
fn defaults_match_audition_2020() {
    let of = |kind| EffectSettings::of(kind);
    assert_eq!(of(EffectKind::Compressor).values, vec![0.0, 1.0, 10.0, 100.0, 0.0]);
    assert_eq!(of(EffectKind::Limiter).values, vec![-0.1, 0.0, 7.0, 100.0, 1.0]);
    assert_eq!(of(EffectKind::Delay).values, vec![120.0, 0.0, 75.0, 180.0, 0.0, 65.0]);
    assert_eq!((of(EffectKind::Hum).choice, of(EffectKind::Hum).values[0]), (1, 8.0));
    let presets = crate::factory_presets(EffectKind::DeReverb, 48_000);
    assert!(!presets.is_empty() && presets.iter().all(|p| p.settings.values[2] == 1.0), "{presets:?}");
}

#[test]
fn a_value_missing_from_a_short_list_reads_as_the_effects_default() {
    let full = EffectSettings::of(EffectKind::Limiter);
    let mut short = full.clone();
    short.values.truncate(4);

    assert!(full.limiter().link);
    assert!(short.limiter().link);
    assert_eq!(short.value(4), full.value(4));
    assert_eq!(short.value(full.values.len()), 0.0);
}

fn two_tones() -> Session {
    let wave = |hz: f32, amp: f32| (0..48_000).map(move |i| amp * (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin());
    let mixed: Vec<f32> = wave(1_000.0, 0.5).zip(wave(5_000.0, 0.05)).map(|(a, b)| a + b).collect();
    Session::single(Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![mixed])))), "Two tones")
}

#[test]
fn normalize_in_a_band_measures_the_peak_of_that_band_alone() {
    let session = two_tones();
    let span = Span::between(12_000, 36_000);
    let band = Band { low_hz: 4_000.0, high_hz: 6_000.0 };
    let mut step = EffectSettings::of(EffectKind::Normalize);
    step.values[0] = -6.0;
    let band_peak = |s: &Session| peak_db(&crate::spectral_extract(s, span, band).expect("extract"), span);

    let (in_band, _) = step.apply_in(&session, span, band, None, &AtomicBool::new(false)).expect("normalize");
    let (whole_band, _) = step.apply(&session, span, None, &AtomicBool::new(false)).expect("normalize");

    println!("band peak before {:.2}, after {:.2} dBFS", band_peak(&session), band_peak(&in_band));
    assert!((band_peak(&in_band) + 6.0).abs() < 0.2, "{}", band_peak(&in_band));
    assert!((peak_db(&whole_band, span) + 6.0).abs() < 0.05);
}

#[test]
fn a_chain_in_a_band_measures_its_normalize_steps_in_that_band() {
    let session = two_tones();
    let span = Span::between(12_000, 36_000);
    let band = Band { low_hz: 4_000.0, high_hz: 6_000.0 };
    let mut step = EffectSettings::of(EffectKind::Normalize);
    step.values[0] = -6.0;
    let chain = Chain { steps: vec![step.clone()] };

    let (chained, _) = chain.apply_in(session.clone(), span, band, None, &AtomicBool::new(false)).expect("chain");
    let (single, _) = step.apply_in(&session, span, band, None, &AtomicBool::new(false)).expect("step");

    assert!((peak_db(&chained, span) - peak_db(&single, span)).abs() < 1e-6);
}
