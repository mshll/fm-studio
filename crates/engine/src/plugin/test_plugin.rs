use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub(crate) const CLASS_ID: &str = "464D53747564696F5465737446696C74";
const NAME: &str = "FMStudioTestFilter";

fn library() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let target = root.join("target").join("test-plugin");
        let release = !cfg!(debug_assertions);
        let mut cargo = Command::new(env!("CARGO"));
        cargo.current_dir(root).args(["build", "-p", "fm-studio-test-plugin", "--target-dir"]).arg(&target);
        if release {
            cargo.arg("--release");
        }
        let status = cargo.status().expect("cargo starts");
        assert!(status.success(), "the test plugin builds");
        let file = if cfg!(target_os = "windows") {
            "fm_studio_test_plugin.dll"
        } else if cfg!(target_os = "macos") {
            "libfm_studio_test_plugin.dylib"
        } else {
            "libfm_studio_test_plugin.so"
        };
        target.join(if release { "release" } else { "debug" }).join(file)
    })
}

pub(crate) fn install(dir: &Path) -> PathBuf {
    install_as(dir, NAME)
}

pub(crate) fn install_as(dir: &Path, name: &str) -> PathBuf {
    let bundle = dir.join(format!("{name}.vst3"));
    let contents = bundle.join("Contents");
    let binary = if cfg!(target_os = "windows") {
        let arch = if cfg!(target_arch = "aarch64") { "arm64-win" } else { "x86_64-win" };
        contents.join(arch).join(format!("{name}.vst3"))
    } else if cfg!(target_os = "macos") {
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
             <key>CFBundleExecutable</key><string>{name}</string>\
             <key>CFBundleIdentifier</key><string>studio.fm.testfilter</string>\
             <key>CFBundlePackageType</key><string>BNDL</string>\
             </dict></plist>\n"
        );
        fs::create_dir_all(&contents).expect("bundle folder");
        fs::write(contents.join("Info.plist"), plist).expect("Info.plist");
        contents.join("MacOS").join(name)
    } else {
        contents.join(format!("{}-linux", std::env::consts::ARCH)).join(format!("{name}.so"))
    };
    fs::create_dir_all(binary.parent().expect("binary folder")).expect("bundle folder");
    fs::copy(library(), &binary).expect("plugin copied");
    bundle
}
