use super::super::{PluginError, PluginInfo, ProcessMode, instrument, setup};
use super::callback::Shared;
use super::control::Control;
use super::effect::{Effect, parse_class_id};
use super::processor::{Instance, Method, Processor};
use std::path::Path;
use std::sync::Arc;

const SCAN_RATE: f64 = 48_000.0;
const SCAN_BLOCK: usize = 512;

fn scan_effect(path: &Path, shell_id: i32) -> Result<Effect, PluginError> {
    Effect::open(path, Shared::new(SCAN_RATE, SCAN_BLOCK, ProcessMode::Offline, shell_id))
}

fn usable(effect: &Effect) -> Result<Method, PluginError> {
    if effect.outputs() == 0 {
        return Err(setup("the effect has no audio output"));
    }
    Method::of(effect).ok_or_else(|| setup("the effect cannot process audio"))
}

pub(in super::super) fn scan(path: &Path) -> Result<Vec<PluginInfo>, PluginError> {
    let effect = scan_effect(path, 0)?;
    if !effect.is_shell() {
        if effect.is_instrument() {
            return Err(instrument());
        }
        usable(&effect)?;
        return Ok(vec![effect.info(path, "")]);
    }
    let mut instruments = false;
    let found: Vec<PluginInfo> = effect
        .shell_plugins()
        .into_iter()
        .filter_map(|(id, name)| match scan_effect(path, id) {
            Ok(sub) if sub.unique_id() != id => {
                log::warn!("{}: the plugin did not open its effect {name}", path.display());
                None
            }
            Ok(sub) if sub.is_instrument() => {
                instruments = true;
                None
            }
            Ok(sub) => match usable(&sub) {
                Ok(_) => Some(sub.info(path, &name)),
                Err(e) => {
                    log::warn!("{}: the effect {name} is unusable: {e}", path.display());
                    None
                }
            },
            Err(e) => {
                log::warn!("{}: the effect {name} could not be opened: {e}", path.display());
                None
            }
        })
        .collect();
    if found.is_empty() && instruments {
        return Err(instrument());
    }
    Ok(found)
}

pub(in super::super) fn load(
    path: &Path,
    class_id: &str,
    mode: ProcessMode,
    rate: u32,
    channels: usize,
    max_block: usize,
) -> Result<(Processor, Control), PluginError> {
    let id = parse_class_id(class_id).ok_or_else(|| PluginError::NoClass(class_id.into()))?;
    let mut effect = Effect::open(path, Shared::new(f64::from(rate), max_block, mode, id))?;
    if effect.unique_id() != id {
        return Err(PluginError::NoClass(class_id.into()));
    }
    let method = usable(&effect)?;
    effect.start(rate, max_block, method.precision());
    let info = effect.info(path, "");
    let instance = Arc::new(Instance::new(effect, info));
    Ok((Processor::new(instance.clone(), method, channels, max_block), Control::new(instance)))
}
