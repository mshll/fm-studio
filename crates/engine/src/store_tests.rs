use super::*;

impl SampleWriter {
    pub(crate) fn break_channel(&mut self, channel: usize) {
        let pending = &mut self.files[channel];
        drop(pending.out.take());
        let read_only = File::open(&pending.path).unwrap();
        pending.out = Some(BufWriter::with_capacity(0, read_only));
    }
}

fn path_of(samples: &Samples) -> PathBuf {
    match &samples.0 {
        Repr::Mapped(m) => m.path.clone(),
        Repr::Memory(_) => panic!("expected a mapped cache file"),
    }
}

fn ramp(n: usize, scale: f32) -> Vec<f32> {
    (0..n).map(|i| i as f32 * scale).collect()
}

#[test]
fn interleaved_writes_read_back_exactly_and_the_files_go_with_the_data() {
    let left = ramp(10_000, 0.001);
    let right = ramp(10_000, -0.002);
    let interleaved: Vec<f32> = left.iter().zip(&right).flat_map(|(l, r)| [*l, *r]).collect();
    let mut writer = SampleWriter::new(44_100, 2).unwrap();
    for chunk in interleaved.chunks(2 * 777) {
        writer.write_interleaved(chunk).unwrap();
    }
    assert_eq!(writer.frames(), 10_000);

    let data = writer.finish().unwrap();

    assert_eq!(data.rate, 44_100);
    assert_eq!(&data.channels[0][..], &left[..]);
    assert_eq!(&data.channels[1][..], &right[..]);
    let paths: Vec<PathBuf> = data.channels.iter().map(path_of).collect();
    assert!(paths.iter().all(|p| p.exists()));
    assert_ne!(paths[0], paths[1]);
    drop(data);
    assert!(paths.iter().all(|p| !p.exists()));
}

#[test]
fn planar_writes_read_back_exactly() {
    let a = ramp(300, 0.5);
    let b = ramp(300, 0.25);
    let mut writer = SampleWriter::new(48_000, 2).unwrap();
    writer.write_planar(&[&a[..100], &b[..100]]).unwrap();
    writer.write_planar(&[&a[100..], &b[100..]]).unwrap();

    let data = writer.finish().unwrap();

    assert_eq!(&data.channels[0][..], &a[..]);
    assert_eq!(&data.channels[1][..], &b[..]);
}

#[test]
fn mismatched_planar_lengths_are_refused() {
    let mut writer = SampleWriter::new(48_000, 2).unwrap();

    assert!(writer.write_planar(&[&[1.0, 2.0], &[1.0]]).is_err());
    assert!(writer.write_planar(&[&[1.0]]).is_err());
    assert_eq!(writer.frames(), 0);
}

#[test]
fn an_empty_writer_finishes_to_empty_audio_and_leaves_no_files() {
    let writer = SampleWriter::new(48_000, 1).unwrap();
    let paths: Vec<PathBuf> = writer.files.iter().map(|f| f.path.clone()).collect();

    let data = writer.finish().unwrap();

    assert_eq!(data.frames(), 0);
    assert!(paths.iter().all(|p| !p.exists()));
}

#[test]
fn an_abandoned_writer_removes_its_files() {
    let mut writer = SampleWriter::new(48_000, 2).unwrap();
    writer.write_interleaved(&[0.5; 64]).unwrap();
    let paths: Vec<PathBuf> = writer.files.iter().map(|f| f.path.clone()).collect();
    assert!(paths.iter().all(|p| p.exists()));

    drop(writer);

    assert!(paths.iter().all(|p| !p.exists()));
}

#[test]
fn sweep_removes_other_processes_files_and_keeps_this_ones() {
    let dir = std::env::temp_dir().join(format!("fm-studio-sweep-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let orphan = dir.join(format!("{}-1.f32", u32::MAX));
    let own = dir.join(format!("{}7.f32", owner_prefix()));
    std::fs::write(&orphan, [0u8; 8]).unwrap();
    std::fs::write(&own, [0u8; 8]).unwrap();

    sweep(&dir);

    assert!(!orphan.exists());
    assert!(own.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn salvage_after_a_failed_write_keeps_the_frames_every_channel_holds() {
    let mut writer = SampleWriter::new(48_000, 2).unwrap();
    writer.write_planar(&[&ramp(300, 0.5), &ramp(300, 0.25)]).unwrap();
    writer.break_channel(1);

    assert!(writer.write_planar(&[&ramp(200, 1.0), &ramp(200, 1.0)]).is_err());
    let data = writer.salvage().unwrap();

    assert_eq!(data.frames(), 300);
    assert_eq!(&data.channels[0][..], &ramp(300, 0.5)[..]);
    assert_eq!(&data.channels[1][..], &ramp(300, 0.25)[..]);
}
