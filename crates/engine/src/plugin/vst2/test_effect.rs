use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub(crate) const GAIN_ID: &str = "464D7347";
pub(super) const WIDE_ID: &str = "464D7357";
pub(super) const LEGACY_ID: &str = "464D734C";
pub(super) const WINDOWED_ID: &str = "464D7345";
pub(super) const TAIL_ID: &str = "464D7354";

fn library() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let target = root.join("target").join("test-vst2");
        let release = !cfg!(debug_assertions);
        let mut cargo = Command::new(env!("CARGO"));
        cargo.current_dir(root).args(["build", "-p", "fm-studio-test-vst2", "--target-dir"]).arg(&target);
        if release {
            cargo.arg("--release");
        }
        let status = cargo.status().expect("cargo starts");
        assert!(status.success(), "the test effect builds");
        target.join(if release { "release" } else { "debug" }).join("fm_studio_test_vst2.dll")
    })
}

pub(crate) fn install(dir: &Path, name: &str) -> PathBuf {
    let file = dir.join(format!("{name}.dll"));
    fs::copy(library(), &file).expect("effect copied");
    file
}
