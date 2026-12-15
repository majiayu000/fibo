//! This machine's plugins for a window attached from another one: the plugin page there
//! lists them and installs here, as `fibo plugins install <id>@<version>` run in one of
//! this machine's terminals would.
use super::*;
use fibo_core::market::{self, Offer};
use fibo_core::plugin;
use fibo_core::protocol::{InstalledPlugin, PluginChange, PluginInstall};
use std::path::PathBuf;

fn plugins_dir() -> io::Result<PathBuf> {
    plugin::config()
        .map(plugin::dir)
        .ok_or_else(|| io::Error::other(t!("找不到配置目录：HOME 没有设置")))
}

pub(super) fn installed() -> io::Result<Reply> {
    let list = plugin::discover_for_trial(&plugins_dir()?)?
        .into_iter()
        .filter_map(|f| f.result.ok())
        .map(|p| InstalledPlugin::from(&p))
        .collect();
    Ok(Reply::Plugins(list))
}

pub(super) fn change(
    shared: &Shared,
    id: &str,
    change: PluginChange,
    force: bool,
) -> io::Result<Reply> {
    // The CLI can pre-disable a plugin by id. The window only manages installed rows.
    if matches!(change, PluginChange::SetEnabled(_)) && plugin::installed(id).is_none() {
        return Err(io::Error::other(t!("没有装叫 {id} 的插件", id)));
    }
    let result = change.apply(id, force);
    reload(shared)?;
    Ok(Reply::PluginChanged(result))
}

/// `id` at `version` from the catalog this build ships, else the fetched one: the window
/// may offer a version newer than the one shipped here.
fn offer(id: &str, version: &str) -> io::Result<Offer> {
    let pick = |offers: Vec<Offer>| {
        offers
            .into_iter()
            .find(|o| o.entry.id == id)
            .and_then(|o| o.pick(version))
    };
    let bundled = market::bundled().map_err(io::Error::other)?;
    if let Some(offer) = pick(bundled.clone()) {
        return Ok(offer);
    }
    let fetched = market::fetch_remote(&market::remote_url()).map_err(io::Error::other)?;
    pick(market::merge(bundled, fetched))
        .ok_or_else(|| io::Error::other(t!("目录里 {id} 没有 {v} 这个版本", id, v = version)))
}

pub(super) fn install(
    shared: &Shared,
    id: &str,
    version: &str,
    confirmed: bool,
) -> io::Result<Reply> {
    let prepared = offer(id, version)?
        .prepare(&plugins_dir()?)
        .map_err(io::Error::other)?;
    if prepared.must_ask && !confirmed {
        return Ok(Reply::PluginInstall(PluginInstall::Ask(prepared.lines())));
    }
    let result = prepared.commit().map_err(io::Error::other);
    // Even a failed one may have changed what is installed.
    reload(shared)?;
    result.map(|_| Reply::PluginInstall(PluginInstall::Done))
}

/// Reads this machine's plugins again: `Request::ReloadPlugins`.
pub(super) fn reload(shared: &Shared) -> io::Result<()> {
    plugin::reload();
    let home = fibo_platform::dirs::home().unwrap_or_default();
    crate::agents::mirror::sync(&home);
    let mut host = lock(shared)?;
    // A CLI that arrived or left changes which directories are read. The subscription
    // restarts from its checkpoint with the new roots, and walks the new one once.
    let roots = crate::agents::roots_after_reload(&host.index.roots, &home);
    if roots != host.index.roots {
        host.index.roots = roots.clone();
        host.new_roots = Some(roots);
        if let Some(events) = &host.log_events {
            events.file(std::path::PathBuf::new());
        }
    }
    host.recognition.plugins_revision += 1;
    host.publish_status()
}
