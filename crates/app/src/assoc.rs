use std::io;
use std::path::Path;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS, RegDisposition};

pub const EXTENSIONS: [&str; 8] = ["wav", "mp3", "flac", "ogg", "m4a", "aif", "aiff", "sesx"];
pub const PROG_ID: &str = "FMStudio.Audio";
const APPLICATIONS: &str = "Applications";
const APP_KEY: &str = r"Applications\fm-studio.exe";
const CREATED: &str = "CreatedKeys";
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
    let mut created = recorded(classes);
    let (prog, _) = classes.create_subkey(PROG_ID)?;
    prog.set_value("", &"Audio file")?;
    prog.create_subkey("DefaultIcon")?.0.set_value("", &format!("\"{exe}\",0"))?;
    prog.create_subkey(r"shell\open\command")?.0.set_value("", &command)?;
    create_noted(classes, APPLICATIONS, &mut created)?;
    let (app, _) = classes.create_subkey(APP_KEY)?;
    app.set_value("FriendlyAppName", &"FM Studio")?;
    app.create_subkey(r"shell\open\command")?.0.set_value("", &command)?;
    let (types, _) = app.create_subkey("SupportedTypes")?;
    for ext in EXTENSIONS {
        types.set_value(format!(".{ext}"), &"")?;
        create_noted(classes, &format!(".{ext}"), &mut created)?;
        create_noted(classes, &format!(r".{ext}\OpenWithProgids"), &mut created)?.set_value(PROG_ID, &"")?;
    }
    prog.set_value(CREATED, &created)
}

pub fn unregister_in(classes: &RegKey) -> io::Result<()> {
    let mut created = recorded(classes);
    missing_ok(classes.delete_subkey_all(PROG_ID))?;
    missing_ok(classes.delete_subkey_all(APP_KEY))?;
    for ext in EXTENSIONS {
        match classes.open_subkey_with_flags(format!(r".{ext}\OpenWithProgids"), KEY_ALL_ACCESS) {
            Ok(key) => missing_ok(key.delete_value(PROG_ID))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    created.sort_by_key(|path| std::cmp::Reverse(path.matches('\\').count()));
    for path in created {
        remove_if_empty(classes, &path)?;
    }
    Ok(())
}

fn recorded(classes: &RegKey) -> Vec<String> {
    match classes.open_subkey(PROG_ID).and_then(|prog| prog.get_value::<Vec<String>, _>(CREATED)) {
        Ok(paths) => paths.into_iter().filter(|p| !p.is_empty()).collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            log::warn!("Reading the created file-type keys failed: {e}");
            Vec::new()
        }
    }
}

fn create_noted(classes: &RegKey, path: &str, created: &mut Vec<String>) -> io::Result<RegKey> {
    let (key, disposition) = classes.create_subkey(path)?;
    if matches!(disposition, RegDisposition::REG_CREATED_NEW_KEY) && !created.iter().any(|p| p == path) {
        created.push(path.to_string());
    }
    Ok(key)
}

fn remove_if_empty(classes: &RegKey, path: &str) -> io::Result<()> {
    let info = match classes.open_subkey(path) {
        Ok(key) => key.query_info()?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if info.values == 0 && info.sub_keys == 0 {
        missing_ok(classes.delete_subkey(path))?;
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
