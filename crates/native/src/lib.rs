use std::fmt::{self, Write};
use std::path::PathBuf;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::free_space;
#[cfg(windows)]
pub use windows::free_space;

pub type Culprit = fn(&mut dyn FnMut(&[u8]));

pub fn install_crash_handler(report: PathBuf) {
    #[cfg(windows)]
    windows::install(report);
    #[cfg(unix)]
    unix::install(report);
}

pub fn set_crash_culprit(path: PathBuf, culprit: Culprit) {
    #[cfg(windows)]
    windows::set_culprit(path, culprit);
    #[cfg(unix)]
    unix::set_culprit(path, culprit);
}

#[cfg(windows)]
pub fn set_caption_colors(window: isize, caption: [u8; 3], text: [u8; 3]) -> bool {
    windows::caption_colors(window, caption, text)
}

#[cfg(not(windows))]
pub fn set_caption_colors(_window: isize, _caption: [u8; 3], _text: [u8; 3]) -> bool {
    true
}

struct Text {
    bytes: [u8; 1024],
    len: usize,
}

impl Text {
    const fn new() -> Self {
        Text { bytes: [0; 1024], len: 0 }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    #[cfg(any(windows, test))]
    fn as_str(&self) -> &str {
        std::str::from_utf8(self.as_bytes()).unwrap_or_default()
    }

    fn header(&mut self, title: fmt::Arguments) {
        let (version, os, arch) = (env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);
        let _ = write!(self, "Crash: {title}\n\nVersion: {version}\nOS: {os} {arch}\n");
    }
}

impl Write for Text {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut take = s.len().min(self.bytes.len() - self.len);
        while !s.is_char_boundary(take) {
            take -= 1;
        }
        self.bytes[self.len..self.len + take].copy_from_slice(&s.as_bytes()[..take]);
        self.len += take;
        Ok(())
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
