use std::path::Path;
use velopack::sources::{AutoSource, GithubSource, UpdateSource};
use velopack::{UpdateCheck, UpdateManager, VelopackApp, VelopackAsset};

pub const REPO: &str = "https://github.com/mshll/fm-studio";
const SOURCE_OVERRIDE: &str = "FM_STUDIO_UPDATE_SOURCE";

pub struct Update {
    manager: UpdateManager,
    asset: VelopackAsset,
}

impl Update {
    pub fn version(&self) -> &str {
        &self.asset.Version
    }

    pub fn restart(&self, file: Option<&Path>) -> Result<(), velopack::Error> {
        match file {
            Some(path) => self.manager.apply_updates_and_restart_with_args(&self.asset, [path]),
            None => self.manager.apply_updates_and_restart(&self.asset),
        }
    }
}

pub fn startup() {
    with_hooks(VelopackApp::build().set_auto_apply_on_startup(false)).run();
}

#[cfg(windows)]
fn with_hooks(app: VelopackApp<'static>) -> VelopackApp<'static> {
    app.on_after_install_fast_callback(|_| register_types())
        .on_after_update_fast_callback(|_| register_types())
        .on_before_uninstall_fast_callback(|_| {
            if let Err(e) = crate::assoc::unregister() {
                eprintln!("Removing the file types failed: {e}");
            }
        })
}

#[cfg(not(windows))]
fn with_hooks(app: VelopackApp<'static>) -> VelopackApp<'static> {
    app
}

#[cfg(windows)]
fn register_types() {
    if let Err(e) = std::env::current_exe().and_then(|exe| crate::assoc::register(&exe)) {
        eprintln!("Registering the file types failed: {e}");
    }
}

pub fn find() -> Option<Update> {
    let manager = UpdateManager::new_boxed(source(), None, None).ok()?;
    if let Some(asset) = manager.get_update_pending_restart() {
        return Some(Update { manager, asset });
    }
    let info = match manager.check_for_updates() {
        Ok(UpdateCheck::UpdateAvailable(info)) => info,
        Ok(UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty) => return None,
        Err(e) => {
            eprintln!("The update check failed: {e}");
            return None;
        }
    };
    if let Err(e) = manager.download_updates(&info, None) {
        eprintln!("The update download failed: {e}");
        return None;
    }
    Some(Update { manager, asset: info.TargetFullRelease })
}

fn source() -> Box<dyn UpdateSource> {
    match std::env::var(SOURCE_OVERRIDE) {
        Ok(place) if !place.is_empty() => Box::new(AutoSource::new(&place)),
        _ => Box::new(GithubSource::new(REPO, None, false)),
    }
}
