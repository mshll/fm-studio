use super::*;
use crate::plugin::test_plugin::install;
use std::fs;

fn users(bundle: &Path) -> Option<usize> {
    open_modules().get(bundle).map(|(_, users)| *users)
}

#[test]
fn opens_of_one_bundle_share_one_module_until_the_last_closes() {
    let dir = std::env::temp_dir().join(format!("fm-studio-module-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("folder created");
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
