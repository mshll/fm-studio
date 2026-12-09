use super::*;

const CLASS_ID: &str = "464D53747564696F5465737446696C74";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("fm-studio-preset-folders-{}-{name}", std::process::id()));
        if dir.exists() {
            fs::remove_dir_all(&dir).expect("clear old test files");
        }
        fs::create_dir_all(&dir).expect("test folder");
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.0) {
            eprintln!("could not remove {}: {e}", self.0.display());
        }
    }
}

fn info(bundle: &Path, vendor: &str, name: &str) -> PluginInfo {
    PluginInfo { path: bundle.to_path_buf(), class_id: CLASS_ID.into(), name: name.into(), vendor: vendor.into(), version: "1.0".into() }
}

fn preset(path: &Path) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("preset folder");
    fs::write(path, b"x").expect("preset written");
}

fn names(found: &[Shelved]) -> Vec<&str> {
    found.iter().map(|p| p.name.as_str()).collect()
}

#[test]
fn the_standard_roots_follow_the_sdk_for_this_system() {
    let env = |key: &str| Some(PathBuf::from(format!("/{key}")));

    let expected: Vec<PathBuf> = if cfg!(target_os = "windows") {
        vec!["/docs/VST3 Presets".into(), "/APPDATA/VST3 Presets".into(), "/PROGRAMDATA/VST3 Presets".into()]
    } else if cfg!(target_os = "macos") {
        vec!["/HOME/Library/Audio/Presets".into(), "/Library/Audio/Presets".into(), "/Network/Library/Audio/Presets".into()]
    } else {
        vec!["/HOME/.vst3/presets".into(), "/usr/share/vst3/presets".into(), "/usr/local/share/vst3/presets".into()]
    };

    assert_eq!(roots(Some("/docs".into()), env), expected);
}

#[cfg(target_os = "windows")]
#[test]
fn without_a_known_documents_folder_the_profile_documents_folder_is_used() {
    let env = |key: &str| (key == "USERPROFILE").then(|| PathBuf::from("/me"));

    assert_eq!(roots(None, env), vec![PathBuf::from("/me/Documents/VST3 Presets")]);
}

#[test]
fn each_root_gets_the_vendor_and_plugin_folder_with_unsafe_characters_replaced_then_the_bundle_folder() {
    let roots = [PathBuf::from("/a"), PathBuf::from("/b")];

    let folders = folders_in(&roots, &info(Path::new("/x/Echo.vst3"), "Acme: Audio", "Echo <Pro>?"));

    assert_eq!(
        folders,
        vec![
            PathBuf::from("/a/Acme_ Audio/Echo _Pro__"),
            PathBuf::from("/b/Acme_ Audio/Echo _Pro__"),
            Path::new("/x/Echo.vst3").join("Contents").join("Resources").join("Presets"),
        ]
    );
}

#[test]
fn without_a_vendor_or_name_only_the_bundle_folder_is_searched() {
    let roots = [PathBuf::from("/a")];
    let bundle = Path::new("/x/Echo.vst3").join("Contents").join("Resources").join("Presets");

    assert_eq!(folders_in(&roots, &info(Path::new("/x/Echo.vst3"), "", "Echo")), vec![bundle.clone()]);
    assert_eq!(folders_in(&roots, &info(Path::new("/x/Echo.vst3"), "Acme", " ")), vec![bundle]);
}

#[test]
fn presets_of_this_plugin_are_found_in_every_folder_with_subfolders_as_categories() {
    let dir = Dir::new("found");
    let (user, shared) = (dir.0.join("user"), dir.0.join("shared"));
    preset(&user.join("Warm.vstpreset"));
    preset(&shared.join("Pads").join("Soft.VSTPRESET"));
    preset(&shared.join("Pads").join("Deep").join("Low.vstpreset"));

    let found = find(&[user.clone(), shared.clone()]);

    assert_eq!(names(&found), ["Pads / Deep / Low", "Pads / Soft", "Warm"]);
    assert_eq!(found[2].path, user.join("Warm.vstpreset"));
}

#[test]
fn only_preset_files_are_listed() {
    let dir = Dir::new("other-files");
    preset(&dir.0.join("Mine.vstpreset"));
    fs::write(dir.0.join("Notes.txt"), b"x").expect("written");
    fs::create_dir_all(dir.0.join("Empty.vstpreset")).expect("folder");

    assert_eq!(names(&find(std::slice::from_ref(&dir.0))), ["Mine"]);
}

#[test]
fn a_name_found_twice_keeps_the_copy_from_the_earlier_folder() {
    let dir = Dir::new("twice");
    let (first, second) = (dir.0.join("first"), dir.0.join("second"));
    preset(&first.join("Warm.vstpreset"));
    preset(&second.join("warm.vstpreset"));

    let found = find(&[first.clone(), second]);

    assert_eq!(found, vec![Shelved { name: "Warm".into(), path: first.join("Warm.vstpreset") }]);
}

#[test]
fn missing_folders_give_no_presets() {
    let dir = Dir::new("missing");

    assert!(find(&[dir.0.join("nowhere")]).is_empty());
}
