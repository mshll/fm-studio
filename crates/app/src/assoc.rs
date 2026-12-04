use std::io;
use std::path::Path;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS};

pub const EXTENSIONS: [&str; 7] = ["wav", "mp3", "flac", "ogg", "m4a", "aif", "aiff"];
pub const PROG_ID: &str = "FMStudio.Audio";
const APPLICATIONS: &str = "Applications";
const APP_KEY: &str = r"Applications\fm-studio.exe";
const CLASSES: &str = r"Software\Classes";

pub fn register(exe: &Path) -> io::Result<()> {
    let (classes, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(CLASSES)?;
    register_in(&classes, exe)
}

pub fn unregister() -> io::Result<()> {
    let classes = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(CLASSES, KEY_ALL_ACCESS)?;
    unregister_in(&classes)
}

pub fn register_in(classes: &RegKey, exe: &Path) -> io::Result<()> {
    let exe = exe.display();
    let command = format!("\"{exe}\" \"%1\"");
    let (prog, _) = classes.create_subkey(PROG_ID)?;
    prog.set_value("", &"Audio file")?;
    prog.create_subkey("DefaultIcon")?.0.set_value("", &format!("\"{exe}\",0"))?;
    prog.create_subkey(r"shell\open\command")?.0.set_value("", &command)?;
    let (app, _) = classes.create_subkey(APP_KEY)?;
    app.set_value("FriendlyAppName", &"FM Studio")?;
    app.create_subkey(r"shell\open\command")?.0.set_value("", &command)?;
    let (types, _) = app.create_subkey("SupportedTypes")?;
    for ext in EXTENSIONS {
        types.set_value(format!(".{ext}"), &"")?;
        classes.create_subkey(format!(r".{ext}\OpenWithProgids"))?.0.set_value(PROG_ID, &"")?;
    }
    Ok(())
}

pub fn unregister_in(classes: &RegKey) -> io::Result<()> {
    missing_ok(classes.delete_subkey_all(PROG_ID))?;
    missing_ok(classes.delete_subkey_all(APP_KEY))?;
    prune(classes, APPLICATIONS)?;
    for ext in EXTENSIONS {
        let ext = format!(".{ext}");
        let with = format!(r"{ext}\OpenWithProgids");
        match classes.open_subkey_with_flags(&with, KEY_ALL_ACCESS) {
            Ok(key) => missing_ok(key.delete_value(PROG_ID))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        }
        prune(classes, &with)?;
        prune(classes, &ext)?;
    }
    Ok(())
}

fn prune(parent: &RegKey, path: &str) -> io::Result<()> {
    let info = match parent.open_subkey(path) {
        Ok(key) => key.query_info()?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if info.values == 0 && info.sub_keys == 0 {
        missing_ok(parent.delete_subkey(path))?;
    }
    Ok(())
}

fn missing_ok(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
#[path = "assoc_tests.rs"]
mod tests;
