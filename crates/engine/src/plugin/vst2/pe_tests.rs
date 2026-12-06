use super::*;
use std::fs;
use std::path::PathBuf;

const PE32: u16 = 0x010B;
const PE32_PLUS: u16 = 0x020B;
const X64: u16 = 0x8664;
const ARM64: u16 = 0xAA64;
const HEADER: usize = 0x40;
const SECTION_FILE: usize = 0x200;
const SECTION_RVA: usize = 0x1000;

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

fn put32(bytes: &mut [u8], at: usize, value: usize) {
    put(bytes, at, &u32::try_from(value).unwrap().to_le_bytes());
}

fn image(machine: u16, magic: u16, exports: &[&str]) -> Vec<u8> {
    let optional_size: u16 = if magic == PE32_PLUS { 240 } else { 224 };
    let optional = HEADER + 24;
    let directories = optional + if magic == PE32_PLUS { 112 } else { 96 };
    let table = optional + usize::from(optional_size);
    let mut bytes = vec![0u8; SECTION_FILE];
    put(&mut bytes, 0, b"MZ");
    put32(&mut bytes, 0x3C, HEADER);
    put(&mut bytes, HEADER, b"PE\0\0");
    put(&mut bytes, HEADER + 4, &machine.to_le_bytes());
    put(&mut bytes, HEADER + 6, &1u16.to_le_bytes());
    put(&mut bytes, HEADER + 20, &optional_size.to_le_bytes());
    put(&mut bytes, optional, &magic.to_le_bytes());
    put32(&mut bytes, directories - 4, 16);

    let names = 40;
    let mut data = vec![0u8; names + 4 * exports.len()];
    put32(&mut data, 24, exports.len());
    put32(&mut data, 32, SECTION_RVA + names);
    for (i, export) in exports.iter().enumerate() {
        let at = data.len();
        put32(&mut data, names + 4 * i, SECTION_RVA + at);
        data.extend(export.bytes().chain([0]));
    }
    if !exports.is_empty() {
        put32(&mut bytes, directories, SECTION_RVA);
        put32(&mut bytes, directories + 4, data.len());
    }
    put32(&mut bytes, table + 8, data.len());
    put32(&mut bytes, table + 12, SECTION_RVA);
    put32(&mut bytes, table + 16, data.len());
    put32(&mut bytes, table + 20, SECTION_FILE);
    bytes.extend(data);
    bytes
}

struct File(PathBuf);

impl File {
    fn new(name: &str, bytes: &[u8]) -> File {
        let path = std::env::temp_dir().join(format!("fm-studio-pe-{name}-{}.dll", std::process::id()));
        fs::write(&path, bytes).expect("file written");
        File(path)
    }

    fn precheck(&self) -> Precheck {
        precheck(&self.0)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_file(&self.0) {
            eprintln!("could not remove {}: {e}", self.0.display());
        }
    }
}

#[test]
fn a_file_that_is_not_an_image_is_skipped() {
    assert_eq!(File::new("text", b"just some text").precheck(), Precheck::Skip);
    assert_eq!(File::new("empty", b"").precheck(), Precheck::Skip);
}

#[test]
fn a_64_bit_library_without_a_plugin_entry_is_skipped() {
    let file = File::new("helper", &image(X64, PE32_PLUS, &["DllMain", "mainly", "Init"]));

    assert_eq!(file.precheck(), Precheck::Skip);
}

#[test]
fn a_64_bit_library_with_a_plugin_entry_is_scanned() {
    assert_eq!(File::new("entry", &image(X64, PE32_PLUS, &["Other", "VSTPluginMain"])).precheck(), Precheck::Scan);
    assert_eq!(File::new("main", &image(X64, PE32_PLUS, &["main"])).precheck(), Precheck::Scan);
}

#[test]
fn a_32_bit_plugin_is_unusable() {
    let file = File::new("x86", &image(X86, PE32, &["VSTPluginMain"]));

    assert_eq!(
        file.precheck(),
        Precheck::Unusable(PluginError::Unsupported(
            "it is a 32-bit plugin, and FM Studio runs 64-bit plugins only".into()
        ))
    );
}

#[test]
fn a_32_bit_library_without_a_plugin_entry_is_skipped() {
    assert_eq!(File::new("x86-helper", &image(X86, PE32, &["DllMain"])).precheck(), Precheck::Skip);
}

#[test]
fn a_plugin_for_another_processor_is_unusable() {
    let file = File::new("arm", &image(ARM64, PE32_PLUS, &["VSTPluginMain"]));

    assert!(matches!(file.precheck(), Precheck::Unusable(PluginError::Unsupported(_))));
}

#[test]
fn a_cut_short_image_is_skipped() {
    let whole = image(X64, PE32_PLUS, &["VSTPluginMain"]);

    for len in [1, 0x3E, HEADER + 10, SECTION_FILE + 20, whole.len() - 3] {
        assert_eq!(File::new(&format!("cut-{len}"), &whole[..len]).precheck(), Precheck::Skip, "cut at {len}");
    }
}
