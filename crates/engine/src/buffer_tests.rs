use super::*;

fn temp(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(&format!("fm-studio-origin-{name}-")).tempdir().expect("temp dir")
}

#[test]
fn origin_is_current_only_while_the_file_is_unchanged() {
    let dir = temp("unchanged");
    let path = dir.path().join("unchanged.bin");
    std::fs::write(&path, b"abcd").unwrap();
    let origin = Origin::at(path.clone());
    assert_eq!(origin.current(), Some(path.clone()));
    std::fs::write(&path, b"abcdef").unwrap();
    assert_eq!(origin.current(), None);
    assert_eq!(origin.path(), Some(path.clone()));
    origin.set(path.clone());
    assert_eq!(origin.current(), Some(path.clone()));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(origin.current(), None);
}

#[test]
fn origin_of_a_missing_file_is_never_current() {
    let dir = temp("missing");
    assert_eq!(Origin::at(dir.path().join("missing.bin")).current(), None);
    assert_eq!(Origin::default().path(), None);
}

#[test]
fn a_cleared_origin_has_no_path() {
    let dir = temp("cleared");
    let path = dir.path().join("cleared.bin");
    std::fs::write(&path, b"abcd").unwrap();
    let origin = Origin::at(path.clone());
    origin.clear();
    assert_eq!((origin.path(), origin.current()), (None, None));
}
