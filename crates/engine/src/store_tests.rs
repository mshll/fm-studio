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

fn sweep_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-sweep-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn folder(cache: &Path, name: &str) -> (PathBuf, File) {
    let dir = cache.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("0.f32"), [0u8; 8]).unwrap();
    let lock = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join(LOCK)).unwrap();
    (dir, lock)
}

#[test]
fn sweep_removes_a_folder_whose_lock_is_free() {
    let cache = sweep_dir("orphan");
    let (orphan, lock) = folder(&cache, "1-1");
    drop(lock);

    sweep(&cache);

    assert!(!orphan.exists());
    std::fs::remove_dir_all(&cache).unwrap();
}

#[test]
fn sweep_keeps_a_folder_whose_lock_another_owner_holds() {
    let cache = sweep_dir("live");
    let (live, lock) = folder(&cache, "2-2");
    lock.lock().unwrap();

    sweep(&cache);

    assert!(live.join("0.f32").exists());
    drop(lock);
    std::fs::remove_dir_all(&cache).unwrap();
}

#[test]
fn sweep_keeps_the_folder_this_process_claimed() {
    let cache = sweep_dir("own");
    let owned = claim(&cache).unwrap();
    std::fs::write(owned.dir.join("0.f32"), [0u8; 8]).unwrap();

    sweep(&cache);

    assert!(owned.dir.join("0.f32").exists());
    drop(owned);
    std::fs::remove_dir_all(&cache).unwrap();
}

#[test]
fn claiming_a_folder_sweeps_folders_left_by_dead_processes() {
    let cache = sweep_dir("claim");
    let (orphan, lock) = folder(&cache, "3-3");
    drop(lock);

    let (owned, sweeping) = claim_and_sweep(cache.clone()).unwrap();
    sweeping.join().unwrap();

    assert!(!orphan.exists());
    assert!(owned.dir.join(LOCK).exists());
    drop(owned);
    std::fs::remove_dir_all(&cache).unwrap();
}

#[test]
fn cache_files_live_in_this_process_folder() {
    let writer = SampleWriter::new(48_000, 1).unwrap();

    assert_eq!(writer.files[0].path.parent(), Some(process_dir().unwrap().as_path()));
    assert!(process_dir().unwrap().join(LOCK).exists());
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
