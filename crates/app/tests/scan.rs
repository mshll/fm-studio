#[path = "../../engine/src/plugin/test_plugin.rs"]
mod test_plugin;

use fm_studio_engine::{PluginInfo, scan_bundle};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-scan-{}-{name}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clear old test files");
    }
    std::fs::create_dir_all(&dir).expect("test folder");
    dir
}

fn scan(bundle: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fm-studio")).arg("--scan-plugin").arg(bundle).output().expect("run fm-studio")
}

fn answer(out: &Output) -> Result<Vec<PluginInfo>, String> {
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().skip_while(|l| l.trim() != "fm-studio-scan-answer").nth(1).expect("an answer after the marker");
    serde_json::from_str(line).expect("json answer")
}

#[test]
fn scanning_a_bundle_prints_its_classes_as_json_after_a_marker() {
    let bundle = test_plugin::install(&temp("good"));

    let out = scan(&bundle);

    assert_eq!(out.status.code(), Some(0));
    let classes = answer(&out).expect("classes");
    assert_eq!(classes, scan_bundle(&bundle).expect("scanned"));
    assert_eq!(classes.iter().map(|c| c.class_id.as_str()).collect::<Vec<_>>(), vec![test_plugin::CLASS_ID]);
}

#[test]
fn scanning_a_missing_bundle_prints_the_reason_and_fails() {
    let out = scan(&temp("missing").join("Gone.vst3"));

    assert_eq!(out.status.code(), Some(1));
    assert_eq!(answer(&out), Err("the plugin file is missing".to_string()));
}
