use super::*;
use crate::plugin::test_plugin::install;
use std::fs;

fn users(bundle: &Path) -> Option<usize> {
    open_modules().get(bundle).map(|(_, users)| *users)
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fm-studio-module-{name}-{}", std::process::id()));
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("stale folder removed");
    }
    fs::create_dir_all(&dir).expect("folder created");
    dir
}

fn fake_bundle(dir: &Path, name: &str, binaries: &[(&str, &str)]) -> PathBuf {
    let bundle = dir.join(format!("{name}.vst3"));
    for (folder, file) in binaries {
        let folder = bundle.join("Contents").join(folder);
        fs::create_dir_all(&folder).expect("bundle folder");
        fs::write(folder.join(file), b"").expect("binary written");
    }
    fs::create_dir_all(&bundle).expect("bundle folder");
    bundle
}

fn native(stem: &str) -> String {
    binary_name(stem.as_ref()).to_string_lossy().into_owned()
}

#[test]
fn opens_of_one_bundle_share_one_module_until_the_last_closes() {
    let dir = folder("share");
    let bundle = install(&dir);

    let first = Module::open(&bundle).expect("opens");
    let second = Module::open(&bundle).expect("opens again");

    assert!(Arc::ptr_eq(&first.loaded, &second.loaded));
    assert_eq!(users(&bundle), Some(2));
    drop(first);
    assert_eq!(users(&bundle), Some(1));
    drop(second);
    assert_eq!(users(&bundle), None);
    fs::remove_dir_all(&dir).expect("folder removed");
}

#[test]
fn a_renamed_bundle_uses_the_only_binary_in_its_folder() {
    let dir = folder("renamed");
    let bundle = fake_bundle(&dir, "Renamed", &[(&native_folder(), &native("Original"))]);

    let found = binary(&bundle);

    assert_eq!(found, Some(bundle.join("Contents").join(native_folder()).join(native("Original"))));
    assert_eq!(precheck(&bundle), Precheck::Scan);
    fs::remove_dir_all(&dir).expect("folder removed");
}

#[test]
fn a_bundle_with_several_unnamed_binaries_has_none_for_this_computer() {
    let dir = folder("ambiguous");
    let folder = native_folder();
    let bundle = fake_bundle(&dir, "Effect", &[(&folder, &native("One")), (&folder, &native("Two"))]);

    let checked = precheck(&bundle);

    assert_eq!(binary(&bundle), None);
    assert_eq!(checked, Precheck::Unusable(PluginError::Unsupported("the plugin has no version for this computer".into())));
    fs::remove_dir_all(&dir).expect("folder removed");
}

#[cfg(target_os = "windows")]
#[test]
fn a_bundle_with_only_a_32_bit_binary_says_so() {
    let dir = folder("32-bit");
    let bundle = fake_bundle(&dir, "Old", &[("x86-win", "Old.vst3")]);

    let checked = precheck(&bundle);

    assert_eq!(checked, Precheck::Unusable(PluginError::Unsupported("the plugin has only a 32-bit version".into())));
    fs::remove_dir_all(&dir).expect("folder removed");
}

#[cfg(target_os = "windows")]
#[test]
fn a_single_file_bundle_is_worth_a_scan() {
    let dir = folder("single");
    let bundle = dir.join("Legacy.vst3");
    fs::write(&bundle, b"").expect("binary written");

    assert_eq!(precheck(&bundle), Precheck::Scan);
    fs::remove_dir_all(&dir).expect("folder removed");
}
