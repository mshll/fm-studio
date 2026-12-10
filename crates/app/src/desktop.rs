use crate::settings::{data_home, write_atomic};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

const ENTRY: &str = "applications/fm-studio.desktop";
const TYPES: &str = "mime/packages/fm-studio.xml";
const ICON: &str = "icons/hicolor/512x512/apps/fm-studio.png";
const ICON_PNG: &[u8] = include_bytes!("../assets/fm-studio.png");
pub const SESSION_TYPE: &str = "application/x-fm-studio-session";
pub const SESX_TYPE: &str = "application/x-audition-session";
const AUDIO_TYPES: [&str; 13] = [
    "audio/wav",
    "audio/x-wav",
    "audio/vnd.wave",
    "audio/mpeg",
    "audio/flac",
    "audio/x-flac",
    "audio/ogg",
    "audio/x-vorbis+ogg",
    "audio/vorbis",
    "audio/mp4",
    "audio/x-m4a",
    "audio/aiff",
    "audio/x-aiff",
];
const MIME_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="application/x-fm-studio-session">
    <comment>FM Studio session</comment>
    <sub-class-of type="application/json"/>
    <glob pattern="*.fmsession"/>
  </mime-type>
  <mime-type type="application/x-audition-session">
    <comment>Audition session</comment>
    <sub-class-of type="application/xml"/>
    <glob pattern="*.sesx"/>
  </mime-type>
</mime-info>
"#;

pub fn integrate() {
    let Some(appimage) = std::env::var_os("APPIMAGE").filter(|v| !v.is_empty()).map(PathBuf::from) else { return };
    let Some(home) = data_home() else { return };
    match install(&home, &appimage) {
        Ok(true) => refresh(&home),
        Ok(false) => {}
        Err(e) => log::warn!("Adding FM Studio to the desktop's applications failed: {e}"),
    }
}

pub fn install(home: &Path, appimage: &Path) -> io::Result<bool> {
    let files = [(ENTRY, entry(appimage).into_bytes()), (TYPES, MIME_XML.as_bytes().to_vec()), (ICON, ICON_PNG.to_vec())];
    let mut changed = false;
    for (relative, bytes) in files {
        let path = home.join(relative);
        if std::fs::read(&path).is_ok_and(|old| old == bytes) {
            continue;
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_atomic(&path, &bytes)?;
        changed = true;
    }
    Ok(changed)
}

fn refresh(home: &Path) {
    for (tool, dir) in [("update-mime-database", "mime"), ("update-desktop-database", "applications")] {
        match Command::new(tool).arg(home.join(dir)).status() {
            Ok(status) if status.success() => {}
            Ok(status) => log::warn!("{tool} failed: {status}"),
            Err(e) => log::info!("{tool} did not run: {e}"),
        }
    }
}

pub fn entry(appimage: &Path) -> String {
    let types: Vec<&str> = AUDIO_TYPES.into_iter().chain([SESSION_TYPE, SESX_TYPE]).collect();
    format!(
        "[Desktop Entry]\nType=Application\nName=FM Studio\nGenericName=Audio Editor\nExec={} %f\nIcon=fm-studio\nTerminal=false\nCategories=AudioVideo;Audio;AudioVideoEditing;\nMimeType={};\n",
        exec_path(appimage),
        types.join(";")
    )
}

fn exec_path(path: &Path) -> String {
    let quoted: String = path
        .to_string_lossy()
        .chars()
        .flat_map(|c| match c {
            '"' | '`' | '$' | '\\' => vec!['\\', c],
            _ => vec![c],
        })
        .collect();
    format!("\"{quoted}\"").replace('\\', "\\\\").replace('%', "%%")
}

#[cfg(test)]
#[path = "desktop_tests.rs"]
mod tests;
