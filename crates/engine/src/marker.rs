use std::fs;
use std::path::Path;

pub(crate) fn marked<T>(marker: Option<&Path>, text: &str, run: impl FnOnce() -> T) -> T {
    let written = marker.filter(|m| match fs::write(m, format!("{text}\n")) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("could not write the marker {}: {e}", m.display());
            false
        }
    });
    let result = run();
    if let Some(m) = written
        && let Err(e) = fs::remove_file(m)
    {
        log::warn!("could not remove the marker {}: {e}", m.display());
    }
    result
}
