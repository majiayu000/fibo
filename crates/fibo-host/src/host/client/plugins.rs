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
        .filter_map(|f| InstalledPlugin::from_found(&f))
        .collect();
    Ok(Reply::Plugins(list))
}

pub(super) fn change(
    shared: &Shared,
    target: &plugin::PluginTarget,
    change: PluginChange,
    force: bool,
) -> io::Result<Reply> {
    let result = change.apply(target, force).map_err(io::Error::other)?;
    Ok(Reply::PluginChanged(with_reload(result, reload(shared))))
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
    package: &str,
    replacing: Option<&plugin::PluginTarget>,
    confirmation: Option<&str>,
) -> io::Result<Reply> {
    let offer = offer(id, version)?;
    if offer.fingerprint() != package {
        return Err(io::Error::other(t!(
            "插件包、来源或权限与所选版本不一致，请重新读取目录再安装"
        )));
    }
    let prepared = offer
        .prepare_for(&plugins_dir()?, replacing)
        .map_err(io::Error::other)?;
    match confirmation {
        Some(shown) if shown != prepared.confirmation() => {
            return Err(io::Error::other(t!(
                "插件版本、开关或确认内容已变化，请重新检查后再安装"
            )));
        }
        None if prepared.must_ask => {
            return Ok(Reply::PluginInstall(PluginInstall::Ask {
                lines: prepared.lines(),
                confirmation: prepared.confirmation().to_owned(),
            }));
        }
        _ => {}
    }
    let enabled = prepared.enabled();
    let result = prepared.commit().map(|_| None);
    let reload_error = with_reload(result, reload(shared)).map_err(io::Error::other)?;
    Ok(Reply::PluginInstall(PluginInstall::Done {
        enabled,
        reload_error,
    }))
}

/// Even a failed operation can change the files. Preserve the operation's own
/// outcome (including a teardown warning) when the subsequent reload also fails.
fn with_reload(
    result: Result<Option<String>, String>,
    reload: io::Result<()>,
) -> Result<Option<String>, String> {
    let Err(e) = reload else {
        return result;
    };
    let warning = t!("未能确认后台重新读取插件，请点「重新读取」重试：{e}", e);
    match result {
        Ok(None) => Ok(Some(warning)),
        Ok(Some(note)) => Ok(Some(t!("{note}。{warning}", note, warning))),
        Err(note) => Err(t!("{note}。{warning}", note, warning)),
    }
}

/// Reads this machine's plugins again: `Request::ReloadPlugins`.
pub(super) fn reload(shared: &Shared) -> io::Result<()> {
    // Each connection can reload. Keep discovery through publication in order
    // without holding the workspace lock over file reads or mirror startup.
    static RELOAD: Mutex<()> = Mutex::new(());
    let _reload = lock(&RELOAD)?;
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

#[test]
fn a_reload_failure_keeps_the_original_outcome() {
    let fail = || Err(io::Error::other("reload failed"));
    let installed = with_reload(Ok(None), fail()).unwrap().unwrap();
    assert!(installed.contains("reload failed"));
    let forced = with_reload(Ok(Some("teardown warning".into())), fail())
        .unwrap()
        .unwrap();
    assert!(forced.contains("teardown warning") && forced.contains("reload failed"));
    let both = with_reload(Err("setup failed".into()), fail()).unwrap_err();
    assert!(both.contains("setup failed") && both.contains("reload failed"));
}
