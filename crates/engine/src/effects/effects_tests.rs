use super::*;
use crate::render_all;
use crate::{AudioData, Document};

fn stereo(frames: usize) -> Session {
    let left: Vec<f32> = (0..frames).map(|i| ((i * 7919) % 2003) as f32 / 2003.0 - 0.5).collect();
    let right: Vec<f32> = (0..frames).map(|i| ((i * 104_729) % 997) as f32 / 997.0 - 0.5).collect();
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(48_000, vec![left, right]))));
    Session::single(source, "a")
}

fn rendered(session: &Session) -> Vec<f32> {
    let mut out = vec![0.0; session.frames() as usize * session.channels];
    render_all(session, 0, &mut out, session.channels);
    out
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

#[test]
fn invert_flips_only_the_selection() {
    let session = stereo(10_000);

    let (inverted, span) = apply(&session, Span::between(3_000, 7_500), &mut Invert).unwrap();

    let mut want = rendered(&session);
    want[6_000..15_000].iter_mut().for_each(|v| *v = -*v);
    assert_eq!(span, Span::between(3_000, 7_500));
    assert_eq!(rendered(&inverted), want);
    assert_eq!(inverted.frames(), 10_000);
}

#[test]
fn an_empty_span_inverts_the_whole_file() {
    let session = stereo(9_000);

    let (inverted, span) = apply(&session, Span::at(123), &mut Invert).unwrap();

    let want: Vec<f32> = rendered(&session).iter().map(|v| -v).collect();
    assert_eq!(span, Span::between(0, 9_000));
    assert_eq!(rendered(&inverted), want);
    assert_eq!(inverted.tracks[0].clips.len(), 1);
}

#[test]
fn undo_after_an_effect_restores_the_samples_bit_for_bit() {
    let mut doc = Document::new(stereo(10_000));
    let before = rendered(doc.session());
    let (next, span) = apply(doc.session(), Span::between(10, 9_990), &mut Invert).unwrap();

    doc.commit(span, next);
    assert_ne!(bits(&rendered(doc.session())), bits(&before));
    doc.undo(Span::at(0));

    assert_eq!(bits(&rendered(doc.session())), bits(&before));
}

#[test]
fn reverse_plays_the_selection_backwards() {
    let session = stereo(10_000);

    let (reversed, span) = reverse(&session, Span::between(1_000, 9_001)).unwrap();

    let mut want = rendered(&session);
    let frames: Vec<[f32; 2]> = want[2_000..18_002].as_chunks::<2>().0.iter().rev().copied().collect();
    want[2_000..18_002].copy_from_slice(frames.as_flattened());
    assert_eq!(span, Span::between(1_000, 9_001));
    assert_eq!(rendered(&reversed), want);
}

struct Delay {
    latency: usize,
    preroll: u64,
    lines: Vec<Vec<f32>>,
    at: usize,
}

impl Effect for Delay {
    fn name(&self) -> &str {
        "Delay"
    }

    fn prepare(&mut self, _rate: u32, channels: usize, _len: u64, _max_block: usize) {
        self.lines = vec![vec![0.0; self.latency]; channels];
        self.at = 0;
    }

    fn latency(&self) -> u64 {
        self.latency as u64
    }

    fn preroll(&self, _rate: u32) -> u64 {
        self.preroll
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        let start = self.at;
        for (c, line) in self.lines.iter_mut().enumerate() {
            let mut at = start;
            for v in block.channel_mut(c) {
                std::mem::swap(v, &mut line[at]);
                at = (at + 1) % line.len();
            }
            self.at = at;
        }
    }
}

#[test]
fn an_effect_with_latency_comes_out_time_aligned() {
    let session = stereo(12_000);

    for latency in [1, 100, 5_000] {
        let mut delay = Delay { latency, preroll: 0, lines: Vec::new(), at: 0 };
        let (delayed, _) = apply(&session, Span::between(500, 11_000), &mut delay).unwrap();

        assert_eq!(bits(&rendered(&delayed)), bits(&rendered(&session)), "latency {latency}");
    }
}

#[test]
fn an_effect_with_latency_and_a_pre_roll_comes_out_time_aligned() {
    let session = stereo(12_000);

    for (start, preroll) in [(6_000, 3_000), (2_000, 3_000)] {
        for latency in [100, 5_000] {
            let mut delay = Delay { latency, preroll, lines: Vec::new(), at: 0 };
            let (delayed, _) = apply(&session, Span::between(start, 11_000), &mut delay).unwrap();

            assert_eq!(bits(&rendered(&delayed)), bits(&rendered(&session)), "span from {start}, pre-roll {preroll}, latency {latency}");
        }
    }
}

#[test]
fn preview_renders_at_most_max_frames_from_the_span_start() {
    let session = stereo(10_000);

    let preview = preview(&session, Span::between(2_000, 9_000), &mut Invert, 3_000).unwrap();

    let want: Vec<f32> = rendered(&session)[4_000..10_000].iter().map(|v| -v).collect();
    assert_eq!(preview.frames(), 3_000);
    assert_eq!(rendered(&preview), want);
}

#[test]
fn planar_frames_never_exceed_the_capacity() {
    let mut block = Planar::new(2, 64);
    block.set_frames(10);
    assert_eq!((block.channels(), block.frames(), block.channel(1).len()), (2, 10, 10));

    block.set_frames(1_000);
    assert_eq!(block.frames(), 64);
}

#[derive(Default)]
struct Greedy {
    frames: u64,
}

impl Effect for Greedy {
    fn name(&self) -> &str {
        "Greedy"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {}

    fn preroll(&self, _rate: u32) -> u64 {
        u64::MAX
    }

    fn process(&mut self, _pos: u64, block: &mut Planar) {
        self.frames += block.frames() as u64;
    }
}

#[test]
fn preroll_is_capped_at_five_seconds() {
    let source = Arc::new(Peaks::build(Arc::new(AudioData::from_vecs(1_000, vec![vec![0.25; 12_000]]))));
    let session = Session::single(source, "a");

    for (start, preroll) in [(8_000, 5_000), (3_000, 3_000)] {
        let mut greedy = Greedy::default();
        apply(&session, Span::between(start, 12_000), &mut greedy).unwrap();

        assert_eq!(greedy.frames, preroll + 12_000 - start, "span from {start}");
    }
}

struct Tripwire {
    cancel: Arc<AtomicBool>,
    trip_at: usize,
    calls: usize,
    preroll: u64,
}

impl Effect for Tripwire {
    fn name(&self) -> &str {
        "Tripwire"
    }

    fn prepare(&mut self, _rate: u32, _channels: usize, _len: u64, _max_block: usize) {}

    fn preroll(&self, _rate: u32) -> u64 {
        self.preroll
    }

    fn process(&mut self, _pos: u64, _block: &mut Planar) {
        self.calls += 1;
        if self.calls == self.trip_at {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[test]
fn a_cancel_raised_inside_a_step_stops_it_before_the_next_block() {
    let session = stereo(10 * 48_000);
    let span = Span::between(5 * 48_000, 10 * 48_000);
    for (preroll, trip_at) in [(0, 40), (5 * 48_000, 20), (5 * 48_000, 80)] {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut effect = Tripwire { cancel: cancel.clone(), trip_at, calls: 0, preroll };

        let e = apply_cancellable(&session, span, &mut effect, &cancel).err().expect("stopped");

        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        assert_eq!(effect.calls, trip_at, "preroll {preroll}");
    }
}
