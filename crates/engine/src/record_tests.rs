use super::*;
use std::collections::HashSet;

const RATE: u32 = 48_000;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }
}

fn noise(seed: u64, samples: usize) -> Vec<f32> {
    let mut lcg = Lcg(seed);
    (0..samples).map(|_| lcg.next()).collect()
}

fn planar(interleaved: &[f32], channels: usize) -> Vec<Vec<f32>> {
    (0..channels).map(|c| interleaved.iter().skip(c).step_by(channels).copied().collect()).collect()
}

fn channels_of(take: &Peaks) -> Vec<Vec<f32>> {
    take.data().channels.iter().map(|c| c.to_vec()).collect()
}

fn await_recorded(recorder: &Recorder, frames: u64) {
    await_frames(&recorder.shared.recorded, frames, "recorded");
}

fn await_backed_up(recorder: &Recorder, frames: u64) -> u64 {
    await_frames(&recorder.shared.backed_up, frames, "backed up")
}

fn await_frames(counter: &AtomicU64, frames: u64, what: &str) -> u64 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let now = counter.load(Ordering::Acquire);
        if now >= frames {
            return now;
        }
        assert!(Instant::now() < deadline, "{what} {now} of {frames} frames");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn sine(rate: u32, frames: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let t = i as f64 / f64::from(rate);
            [(TAU * 1_000.0 * t).sin() as f32 * 0.5, (TAU * 440.0 * t).sin() as f32 * 0.25]
        })
        .collect()
}

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("fm-studio-record-{}-{name}", std::process::id()))
}

fn wav_frames(path: &std::path::Path) -> (hound::WavSpec, Vec<Vec<f32>>) {
    let mut reader = hound::WavReader::open(path).unwrap();
    let spec = reader.spec();
    let samples: Vec<f32> = reader.samples::<f32>().map(Result::unwrap).collect();
    (spec, planar(&samples, usize::from(spec.channels)))
}

#[test]
fn input_listing_marks_at_most_one_default_device() {
    assert!(input_devices(AudioHost::System).iter().filter(|d| d.is_default).count() <= 1);
}

#[test]
fn record_errors_read_as_sentences() {
    assert_eq!(RecordError::NoConfig(96_000).to_string(), "the input device cannot record at 96000 Hz");
    assert_eq!(RecordError::NoDevice.to_string(), "no audio input device");
}

#[test]
fn ten_minutes_of_stereo_stream_to_disk_without_a_dropped_frame() {
    const BLOCK: usize = 480;
    const SPEED: u32 = 20;
    const MAX_LAG: Duration = Duration::from_millis(100);
    const FRAMES: u64 = 10 * 60 * RATE as u64;
    let (mut recorder, mut push) = Recorder::manual(RATE, 2);
    recorder.start(None).unwrap();
    let began = Instant::now();
    let feeder = std::thread::spawn(move || {
        let period = Duration::from_secs_f64(BLOCK as f64 / f64::from(RATE * SPEED));
        let mut lcg = Lcg(7);
        let mut block = vec![0.0f32; BLOCK * 2];
        let mut next = Instant::now();
        let mut lag = Duration::ZERO;
        for _ in 0..FRAMES / BLOCK as u64 {
            block.iter_mut().for_each(|s| *s = lcg.next());
            push.push(&block);
            next += period;
            let now = Instant::now();
            lag = lag.max(now.saturating_duration_since(next));
            if let Some(floor) = now.checked_sub(MAX_LAG) {
                next = next.max(floor);
            }
            if next > now {
                std::thread::sleep(next - now);
            }
        }
        lag
    });
    let lag = feeder.join().unwrap();
    let take = recorder.stop().unwrap().unwrap();
    let wall = began.elapsed().as_secs_f64();

    eprintln!(
        "10 min take: {wall:.2} s wall, {:.1}x real time (feeder-paced at {SPEED}x, a lower bound on the writer), {} dropped, feeder lag up to {lag:?}",
        600.0 / wall,
        recorder.dropped()
    );
    assert_eq!(recorder.dropped(), 0);
    assert_eq!(recorder.recorded(), FRAMES);
    let data = take.data();
    assert_eq!(data.frames() as u64, FRAMES);
    let mut lcg = Lcg(7);
    let (left, right) = (&data.channels[0], &data.channels[1]);
    let mismatch = left.iter().zip(right.iter()).position(|(l, r)| {
        let expected = (lcg.next(), lcg.next());
        l.to_bits() != expected.0.to_bits() || r.to_bits() != expected.1.to_bits()
    });
    assert_eq!(mismatch, None);
}

#[test]
fn the_meter_holds_the_peak_until_read_then_resets() {
    let (recorder, mut push) = Recorder::manual(RATE, 2);
    push.push(&[0.2, -0.5, -0.9, 0.1]);
    push.push(&[0.3, 0.05]);

    assert_eq!(recorder.meter(), [0.9, 0.5]);
    assert_eq!(recorder.meter(), [0.0, 0.0]);
}

#[test]
fn mono_input_meters_the_same_peak_on_both_sides() {
    let (recorder, mut push) = Recorder::manual(RATE, 1);
    push.push(&[0.1, -0.7, 0.3]);

    assert_eq!(recorder.meter(), [0.7, 0.7]);
}

#[test]
fn integer_device_samples_convert_to_float_on_the_way_in() {
    let (mut recorder, mut push) = Recorder::manual(RATE, 2);
    recorder.start(None).unwrap();
    push.feed(&[i16::MIN, 0, 16_384, -16_384]);
    let take = recorder.stop().unwrap().unwrap();

    assert_eq!(channels_of(&take), vec![vec![-1.0, 0.5], vec![0.0, -0.5]]);
    assert_eq!(recorder.meter(), [1.0, 0.5]);
}

#[test]
fn live_peaks_add_up_to_the_peak_builder_over_the_same_audio() {
    let audio = noise(3, 2 * 10_001);
    let (mut recorder, mut push) = Recorder::manual(RATE, 2);
    recorder.start(None).unwrap();
    push.push(&audio[..2 * 6_000]);
    await_recorded(&recorder, 6_000);
    let mut live = Vec::new();
    recorder.take_peaks(&mut live);
    let early = live[0].len();
    push.push(&audio[2 * 6_000..]);
    let take = recorder.stop().unwrap().unwrap();
    recorder.take_peaks(&mut live);

    let mut builder = PeakBuilder::new(2);
    builder.push_interleaved(&audio);
    assert!(early > 0 && early < builder.base()[0].len());
    assert_eq!(live, builder.base());
    assert_eq!(channels_of(&take), planar(&audio, 2));
}

#[test]
fn a_full_ring_drops_whole_pushes_instead_of_blocking() {
    let (recorder, mut push) = Recorder::manual(RATE, 2);
    recorder.shared.recording.store(true, Ordering::SeqCst);
    let capacity = push.ring.buffer().capacity();
    let block = vec![0.25f32; 2 * 1_001];
    let fits = capacity / block.len();
    assert_ne!(capacity % block.len(), 0);

    for _ in 0..fits + 3 {
        push.push(&block);
    }

    assert_eq!(recorder.dropped(), 3 * 1_001);
    assert_eq!(capacity - push.ring.slots(), fits * block.len());
}

#[test]
fn two_takes_from_one_recorder_each_keep_their_own_audio() {
    let first = noise(11, 2 * 3_000);
    let second = noise(12, 2 * 4_500);
    let (mut recorder, mut push) = Recorder::manual(RATE, 2);

    recorder.start(None).unwrap();
    push.push(&first);
    let a = recorder.stop().unwrap().unwrap();
    push.push(&[0.9; 64]);
    recorder.start(None).unwrap();
    push.push(&second);
    let b = recorder.stop().unwrap().unwrap();

    assert_eq!(channels_of(&a), planar(&first, 2));
    assert_eq!(channels_of(&b), planar(&second, 2));
    assert_eq!(recorder.recorded(), 4_500);
}

#[test]
fn stopping_an_empty_take_returns_nothing() {
    let (mut recorder, _push) = Recorder::manual(RATE, 2);
    recorder.start(None).unwrap();

    assert!(recorder.stop().unwrap().is_none());
    assert!(!recorder.is_recording());
}

#[test]
fn simulated_input_records_a_metered_signal() {
    let mut recorder = Recorder::open(AudioHost::System, Input::Simulated, None).unwrap();
    assert_eq!((recorder.name(), recorder.rate(), recorder.channels()), ("Simulated input", 48_000, 2));
    recorder.start(None).unwrap();
    await_recorded(&recorder, 4_800);
    let take = recorder.stop().unwrap().unwrap();

    assert!(recorder.meter().iter().all(|&m| m > 0.1));
    assert!(take.data().frames() >= 4_800);
    assert!(channels_of(&take).iter().all(|c| c.iter().any(|v| v.abs() > 0.1)));
}

fn cache_files() -> HashSet<PathBuf> {
    std::fs::read_dir(crate::store::process_dir().unwrap()).map_or_else(|_| HashSet::new(), |d| d.flatten().map(|e| e.path()).collect())
}

#[test]
fn a_take_removes_its_cache_files_when_dropped() {
    const FRAMES: usize = 12_347;
    let before = cache_files();
    let (mut recorder, mut push) = Recorder::manual(RATE, 2);
    recorder.start(None).unwrap();
    push.push(&noise(5, 2 * FRAMES));
    let take = recorder.stop().unwrap().unwrap();
    let size = (FRAMES * size_of::<f32>()) as u64;
    let ours: Vec<PathBuf> = cache_files()
        .difference(&before)
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() == size))
        .cloned()
        .collect();
    assert_eq!(ours.len(), 2);

    drop(take);

    assert!(ours.iter().all(|p| !p.exists()));
}

#[test]
fn a_fresh_recorder_reports_no_failure() {
    let (recorder, _push) = Recorder::manual(RATE, 2);

    assert_eq!(recorder.failure(), None);
}

#[test]
fn a_device_error_keeps_the_audio_before_it_and_reports_the_failure() {
    let first = noise(21, 2 * 2_000);
    let (mut recorder, mut push) = Recorder::manual(RATE, 2);
    recorder.start(None).unwrap();
    push.push(&first);

    device_failed(&push.shared);
    push.push(&noise(22, 2 * 1_000));
    let take = recorder.stop().unwrap().unwrap();

    assert_eq!(channels_of(&take), planar(&first, 2));
    assert_eq!(recorder.failure().as_deref(), Some("the input device stopped working"));
    assert!(recorder.start(None).is_err());
}

#[test]
fn a_disk_write_error_keeps_the_take_up_to_the_last_good_write() {
    let first = noise(31, 2 * 1_000);
    let (mut recorder, mut push) = Recorder::manual(RATE, 2);
    let ring = recorder.ring.take().unwrap();
    let mut writer = Writer::new(ring, SampleWriter::new(RATE, 2).unwrap(), 2, recorder.shared.clone(), None, None);
    recorder.shared.recording.store(true, Ordering::SeqCst);
    push.push(&first);
    assert!(writer.step());
    writer.out.break_channel(1);
    push.push(&noise(32, 2 * 500));
    assert!(writer.step());

    push.push(&noise(33, 2 * 500));
    recorder.shared.ending.store(true, Ordering::Release);
    let (_, take) = writer.run();

    assert_eq!(channels_of(&take.unwrap().unwrap()), planar(&first, 2));
    assert!(recorder.failure().is_some_and(|f| f.starts_with("could not write the recording to disk")));
    assert!(!recorder.shared.recording.load(Ordering::SeqCst));
}

#[test]
fn a_glitch_or_a_rerouted_default_device_keeps_recording() {
    assert!(!is_fatal(cpal::ErrorKind::Xrun));
    assert!(!is_fatal(cpal::ErrorKind::DeviceChanged));
    assert!(!is_fatal(cpal::ErrorKind::RealtimeDenied));
}

#[test]
fn a_lost_or_invalidated_device_stops_the_take() {
    assert!(is_fatal(cpal::ErrorKind::DeviceNotAvailable));
    assert!(is_fatal(cpal::ErrorKind::StreamInvalidated));
}

#[test]
fn a_take_at_another_rate_than_the_device_is_resampled_on_the_writer_thread() {
    const FROM: u32 = 48_000;
    const TO: u32 = 44_100;
    const BLOCK: usize = 480;
    const EDGE: usize = 64;
    let input = sine(FROM, FROM as usize);
    let (mut recorder, mut push) = Recorder::manual_at(FROM, TO, 2);
    assert_eq!((recorder.device_rate(), recorder.rate()), (FROM, TO));
    recorder.start(None).unwrap();
    for block in input.chunks(BLOCK * 2) {
        push.push(block);
    }
    let take = recorder.stop().unwrap().unwrap();

    let frames = Resampler::output_frames(FROM, TO, FROM.into());
    assert_eq!((take.data().rate, take.data().frames() as u64, recorder.recorded()), (TO, frames, frames));
    assert_eq!(recorder.dropped(), 0);
    let expected = planar(&sine(TO, frames as usize), 2);
    let worst = channels_of(&take)
        .iter()
        .zip(&expected)
        .flat_map(|(got, want)| got[EDGE..got.len() - EDGE].iter().zip(&want[EDGE..]).map(|(a, b)| (a - b).abs()))
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-4, "worst error {worst}");
}

#[test]
fn simulated_input_is_a_48_khz_device_resampled_to_the_asked_rate() {
    let mut recorder = Recorder::open(AudioHost::System, Input::Simulated, Some(44_100)).unwrap();
    assert_eq!((recorder.device_rate(), recorder.rate()), (48_000, 44_100));
    recorder.start(None).unwrap();
    await_recorded(&recorder, 4_410);
    let take = recorder.stop().unwrap().unwrap();

    assert_eq!(take.data().rate, 44_100);
    assert!(channels_of(&take).iter().all(|c| c.iter().any(|v| v.abs() > 0.1)));
}

#[test]
fn the_backup_is_a_playable_wav_while_the_take_is_still_recording() {
    let path = temp("live.wav");
    let copy = temp("live-copy.wav");
    let audio = noise(41, 2 * 60_000);
    let (mut recorder, mut push) = Recorder::manual(RATE, 2);
    recorder.start(Some(path.clone())).unwrap();
    push.push(&audio);
    let flushed = await_backed_up(&recorder, u64::from(RATE));
    std::fs::copy(&path, &copy).unwrap();

    let (spec, channels) = wav_frames(&copy);
    assert_eq!((spec.sample_rate, spec.channels, spec.sample_format), (RATE, 2, hound::SampleFormat::Float));
    assert!(channels[0].len() as u64 >= flushed);
    let expected = planar(&audio, 2);
    assert!(channels.iter().zip(&expected).all(|(c, e)| c[..] == e[..c.len()]));
    let decoded = crate::load(&copy).unwrap();
    assert_eq!(decoded.data().rate, RATE);
    assert!(decoded.data().frames() as u64 >= flushed);

    recorder.stop().unwrap();
    for p in [path, copy] {
        std::fs::remove_file(p).unwrap();
    }
}

#[test]
fn the_backup_is_finalized_after_stop_and_holds_the_whole_take() {
    let path = temp("final.wav");
    let (mut recorder, mut push) = Recorder::manual_at(48_000, 44_100, 2);
    recorder.start(Some(path.clone())).unwrap();
    push.push(&noise(51, 2 * 30_001));
    let take = recorder.stop().unwrap().unwrap();

    let (spec, channels) = wav_frames(&path);
    assert_eq!(spec.sample_rate, 44_100);
    let bits = |c: &[Vec<f32>]| c.iter().map(|x| x.iter().map(|v| v.to_bits()).collect::<Vec<_>>()).collect::<Vec<_>>();
    assert_eq!(bits(&channels), bits(&channels_of(&take)));
    assert_eq!(take.data().frames() as u64, Resampler::output_frames(48_000, 44_100, 30_001));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_backup_that_cannot_be_created_leaves_the_take_recording() {
    let path = temp("missing-dir").join("take.wav");
    let audio = noise(61, 2 * 1_000);
    let (mut recorder, mut push) = Recorder::manual(RATE, 2);
    recorder.start(Some(path.clone())).unwrap();
    push.push(&audio);
    let take = recorder.stop().unwrap().unwrap();

    assert_eq!(channels_of(&take), planar(&audio, 2));
    assert!(!path.exists());
    assert_eq!(recorder.failure(), None);
}

#[test]
fn lost_frames_count_at_the_device_rate_when_resampling() {
    let (recorder, mut push) = Recorder::manual_at(48_000, 44_100, 2);
    recorder.shared.recording.store(true, Ordering::SeqCst);
    let capacity = push.ring.buffer().capacity();
    let block = vec![0.25f32; 2 * 1_000];
    assert_eq!(capacity, 48_000 * RING_SECONDS * 2);

    for _ in 0..capacity / block.len() + 4 {
        push.push(&block);
    }

    assert_eq!(recorder.dropped(), 4_000);
    assert_eq!(recorder.dropped() * 1_000 / u64::from(recorder.device_rate()), 83);
}

#[test]
fn input_latency_is_the_gap_from_capture_to_callback() {
    let (recorder, _push) = Recorder::manual(RATE, 2);
    assert_eq!(recorder.input_latency(), None);

    recorder.shared.latency.note(StreamInstant::from_micros(15_250), StreamInstant::from_micros(10_000));
    assert_eq!(recorder.input_latency(), Some(Duration::from_micros(5_250)));

    recorder.shared.latency.note(StreamInstant::from_micros(1_000), StreamInstant::from_micros(2_000));
    assert_eq!(recorder.input_latency(), Some(Duration::from_micros(5_250)));
}
