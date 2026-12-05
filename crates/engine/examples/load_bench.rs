use std::time::Instant;
use fm_studio_engine::load;

fn main() {
    for path in std::env::args().skip(1) {
        let t = Instant::now();
        let peaks = load(path.as_ref()).expect("load");
        let total = t.elapsed();
        let data = peaks.data();
        let frames = data.frames();
        let bytes = frames * data.channels.len() * 4;
        let t = Instant::now();
        for i in 0..100 {
            peaks.columns(0, i as f64 * 1000.0, frames as f64 / 2560.0, 2560);
        }
        let per_view = t.elapsed() / 100;
        println!("{path}: decode + peaks {total:?}, samples {} MB on disk, columns(2560) {per_view:?}", bytes / 1_000_000);
    }
}
