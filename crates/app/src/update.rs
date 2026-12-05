use std::path::{Path, PathBuf};
use velopack::sources::{AutoSource, GithubSource, UpdateSource};
use velopack::locator::{LocationContext, auto_locate_app_manifest};
use velopack::logging::{default_logfile_path, init_logging};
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
    start_logging();
    with_hooks(VelopackApp::build().set_auto_apply_on_startup(false)).run();
}

fn start_logging() {
    match log_path() {
        Some(path) => init_logging("fm-studio", Some(&path), false, false, None),
        None => init_logging("fm-studio", None, cfg!(debug_assertions), false, None),
    }
}

pub fn log_path() -> Option<PathBuf> {
    auto_locate_app_manifest(LocationContext::FromCurrentExe).ok().map(default_logfile_path)
}

#[cfg(windows)]
fn with_hooks(app: VelopackApp<'static>) -> VelopackApp<'static> {
    app.on_after_install_fast_callback(|_| register_types())
        .on_after_update_fast_callback(|_| register_types())
        .on_before_uninstall_fast_callback(|_| {
            if let Err(e) = crate::assoc::unregister() {
                log::error!("Removing the file types failed: {e}");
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
        log::error!("Registering the file types failed: {e}");
    }
}

pub fn find() -> Option<Update> {
    let manager = UpdateManager::new_boxed(source(), None, None).ok()?;
    let asset = download_newest(&manager).or_else(|| manager.get_update_pending_restart())?;
    Some(Update { manager, asset })
}

fn download_newest(manager: &UpdateManager) -> Option<VelopackAsset> {
    let info = match manager.check_for_updates() {
        Ok(UpdateCheck::UpdateAvailable(info)) => info,
        Ok(UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty) => return None,
        Err(e) => {
            log::warn!("The update check failed: {e}");
            return None;
        }
    };
    match manager.download_updates(&info, None) {
        Ok(()) => Some(info.TargetFullRelease),
        Err(e) => {
            log::warn!("The update download failed: {e}");
            None
        }
    }
}

fn source() -> Box<dyn UpdateSource> {
    match std::env::var(SOURCE_OVERRIDE) {
        Ok(place) if !place.is_empty() => Box::new(AutoSource::new(&place)),
        _ => Box::new(GithubSource::new(REPO, None, false)),
    }
}
