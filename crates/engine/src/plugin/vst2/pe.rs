use super::super::{PluginError, Precheck};
use memmap2::Mmap;
use std::fs::File;
use std::path::Path;

const X86: u16 = 0x014C;
const NATIVE: u16 = if cfg!(target_arch = "aarch64") {
    0xAA64
} else if cfg!(target_arch = "x86") {
    X86
} else {
    0x8664
};
const ENTRIES: [&[u8]; 2] = [b"VSTPluginMain", b"main"];

struct Image {
    machine: u16,
    entry: bool,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    let value = u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?);
    usize::try_from(value).ok()
}

struct Sections<'a> {
    bytes: &'a [u8],
    table: usize,
    count: usize,
}

impl Sections<'_> {
    fn offset(&self, rva: usize) -> Option<usize> {
        (0..self.count).find_map(|i| {
            let section = self.table.checked_add(i.checked_mul(40)?)?;
            let size = u32_at(self.bytes, section + 8)?.max(u32_at(self.bytes, section + 16)?);
            let start = u32_at(self.bytes, section + 12)?;
            let raw = u32_at(self.bytes, section + 20)?;
            (start..start.checked_add(size)?).contains(&rva).then(|| raw.checked_add(rva - start)).flatten()
        })
    }
}

pub(in super::super) fn precheck(path: &Path) -> Precheck {
    let Ok(file) = File::open(path) else { return Precheck::Skip };
    // SAFETY: Windows refuses to truncate a mapped file, so every bounds-checked read stays inside the map.
    let Ok(map) = (unsafe { Mmap::map(&file) }) else { return Precheck::Skip };
    match read(&map) {
        Some(Image { machine: NATIVE, entry: true }) => Precheck::Scan,
        Some(Image { machine: X86, entry: true }) => {
            Precheck::Unusable(PluginError::Unsupported("it is a 32-bit plugin, and FM Studio runs 64-bit plugins only".into()))
        }
        Some(Image { entry: true, .. }) => {
            Precheck::Unusable(PluginError::Unsupported("it is built for a different kind of processor than this computer".into()))
        }
        _ => Precheck::Skip,
    }
}

fn read(bytes: &[u8]) -> Option<Image> {
    if bytes.get(..2)? != b"MZ" {
        return None;
    }
    let header = u32_at(bytes, 0x3C)?;
    if bytes.get(header..header.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let coff = header + 4;
    let machine = u16_at(bytes, coff)?;
    let count = usize::from(u16_at(bytes, coff + 2)?);
    let optional = coff + 20;
    let directories = match u16_at(bytes, optional)? {
        0x010B => optional + 96,
        0x020B => optional + 112,
        _ => return None,
    };
    let table = optional + usize::from(u16_at(bytes, coff + 16)?);
    let sections = Sections { bytes, table, count };
    let exports = u32_at(bytes, directories - 4)? > 0 && u32_at(bytes, directories)? > 0;
    let entry = exports && exports_entry(&sections, u32_at(bytes, directories)?).unwrap_or(false);
    Some(Image { machine, entry })
}

fn exports_entry(sections: &Sections, rva: usize) -> Option<bool> {
    let bytes = sections.bytes;
    let directory = sections.offset(rva)?;
    let names = u32_at(bytes, directory + 24)?;
    let table = sections.offset(u32_at(bytes, directory + 32)?)?;
    for i in 0..names {
        let name = sections.offset(u32_at(bytes, table.checked_add(i.checked_mul(4)?)?)?)?;
        let text = bytes.get(name..)?;
        let text = &text[..text.iter().position(|&b| b == 0)?];
        if ENTRIES.contains(&text) {
            return Some(true);
        }
    }
    Some(false)
}

#[cfg(test)]
#[path = "pe_tests.rs"]
mod tests;
