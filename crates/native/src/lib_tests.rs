use super::*;
use std::process::Command;

const CHILD_REPORT: &str = "FM_STUDIO_NATIVE_TEST_REPORT";
const CHILD_CULPRIT: &str = "FM_STUDIO_NATIVE_TEST_CULPRIT";

fn blame(write: &mut dyn FnMut(&[u8])) {
    write(b"Crashy.vst3\n");
}

#[test]
fn text_stops_at_its_capacity_on_a_char_boundary() {
    let mut text = Text::new();
    let _ = text.write_str(&"a".repeat(1023));
    let _ = text.write_str("é");
    assert_eq!(text.as_bytes().len(), 1023);
    assert_eq!(text.as_str(), "a".repeat(1023));
}

#[test]
fn header_names_the_version_and_platform() {
    let mut text = Text::new();
    text.header(format_args!("signal {}", 11));
    let expected =
        format!("Crash: signal 11\n\nVersion: {}\nOS: {} {}\n", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);
    assert_eq!(text.as_str(), expected);
}

#[test]
fn crash_child() {
    let Some(report) = std::env::var_os(CHILD_REPORT) else { return };
    install_crash_handler(PathBuf::from(report));
    if let Some(culprit) = std::env::var_os(CHILD_CULPRIT) {
        set_crash_culprit(PathBuf::from(culprit), blame);
    }
    #[cfg(windows)]
    // SAFETY: SetErrorMode only changes this process's error UI.
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode(windows_sys::Win32::System::Diagnostics::Debug::SEM_NOGPFAULTERRORBOX);
    }
    // SAFETY: none; this child process exists to fault here.
    unsafe { std::ptr::write_volatile(std::ptr::without_provenance_mut::<u8>(16), 1) };
}

#[test]
fn a_crash_writes_the_report() {
    let dir = tempfile::Builder::new().prefix("fm-studio-native-crash-").tempdir().expect("temp dir");
    let report = dir.path().join("native.txt");
    let exe = std::env::current_exe().expect("test binary");
    let output = Command::new(exe)
        .args(["tests::crash_child", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD_REPORT, &report)
        .output()
        .expect("child runs");
    assert!(!output.status.success(), "the child should crash: {output:?}");
    let text = std::fs::read_to_string(&report).expect("report written");
    assert!(text.starts_with("Crash: "), "{text}");
    assert!(text.contains(&format!("Version: {}\n", env!("CARGO_PKG_VERSION"))), "{text}");
    #[cfg(windows)]
    {
        assert_eq!(output.status.code(), Some(i32::from_ne_bytes(0xC000_0005u32.to_ne_bytes())));
        assert!(text.contains("Exception: 0xC0000005\n"), "{text}");
        assert!(text.contains("\nModule: fm_studio_native-"), "{text}");
        assert!(text.lines().next().is_some_and(|l| l.starts_with("Crash: exception 0xC0000005 in fm_studio_native-")), "{text}");
    }
    #[cfg(unix)]
    {
        assert!(text.contains(&format!("Signal: {} (SIGSEGV)\n", libc::SIGSEGV)) || text.contains("(SIGBUS)"), "{text}");
        assert!(text.contains("Fault address: 0x10\n"), "{text}");
    }
}

#[test]
fn a_crash_writes_what_the_culprit_names() {
    let dir = std::env::temp_dir().join(format!("fm-studio-native-culprit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let (report, culprit) = (dir.join("native.txt"), dir.join("culprit.txt"));
    let exe = std::env::current_exe().expect("test binary");

    let output = Command::new(exe)
        .args(["tests::crash_child", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD_REPORT, &report)
        .env(CHILD_CULPRIT, &culprit)
        .output()
        .expect("child runs");

    let named = std::fs::read_to_string(&culprit);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!output.status.success(), "the child should crash: {output:?}");
    assert_eq!(named.expect("culprit written"), "Crashy.vst3\n");
}

#[test]
fn free_space_reads_the_volume_of_a_folder_and_fails_for_a_missing_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    assert!(free_space(dir.path()).expect("free space") > 0);
    assert!(free_space(&dir.path().join("missing")).is_err());
}
