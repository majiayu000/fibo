//! The app's side of updating (`fibo_core::update` has the rules): whether this copy can
//! update itself, the daily check, and installing then starting the new bundle.
//!
//! After the swap this process quits and the new bundle starts with the same arguments, as
//! `lifecycle::restart_host` does. Its `ensure_host` finds the old host running other code and
//! has the new host take every terminal over (`spawn_host(root, Some(&stale))`), exactly as when a
//! bundle is swapped by hand and the app reopened. On Windows (`core::INSTALLER`) the
//! release's installer runs over the install once this process has quit, after stopping
//! the host (its terminals cannot pass on there), and starts the new window. On Linux
//! (`core::PAGE_ONLY`) dpkg owns the install: a newer release is only offered as its page.
use fibo_core::update::{self as core, Offer, Release, Tools, Version};
use gpui::{App, AppContext, Global};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Idle,
    Checking,
    Latest(Version),
    Available(Release),
    Installing(Release),
    /// The running process still has the old version, but the bundle was replaced.
    RestartPending {
        release: Release,
        message: String,
    },
    /// A check that failed; only a click on 检查更新 says so.
    CheckFailed(String),
    /// An install that did not happen. `page` is set when downloading by hand is the way on.
    Failed {
        release: Release,
        message: String,
        page: bool,
    },
    /// Homebrew installed this copy; `brew upgrade --cask fibo` updates it.
    Homebrew(Release),
    /// A newer release this copy cannot install itself (the Linux `.deb`); its page has the
    /// package.
    Page(Release),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Download,
    Restart,
    OpenPage,
}

impl Phase {
    fn action(&self) -> Option<Action> {
        match self {
            Self::Available(_) | Self::Failed { page: false, .. } => Some(Action::Download),
            Self::RestartPending { .. } => Some(Action::Restart),
            Self::Page(_) | Self::Failed { page: true, .. } => Some(Action::OpenPage),
            _ => None,
        }
    }

    fn can_check(&self) -> bool {
        !matches!(
            self,
            Self::Checking | Self::Installing(_) | Self::RestartPending { .. }
        )
    }
}

#[derive(Clone, Debug)]
pub struct Updates {
    /// The bundle this app runs from, or on Windows and Linux the folder it is installed in;
    /// none for a development build, which never updates.
    pub bundle: Option<PathBuf>,
    pub current: Version,
    pub auto: bool,
    pub phase: Phase,
}
impl Global for Updates {}

fn system() -> core::System {
    core::System {
        allow_http: !core::api_base().1,
    }
}

impl Updates {
    fn detect() -> Self {
        let built = Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version {
            major: 0,
            minor: 0,
            patch: 0,
            pre: None,
        });
        let exe = core::CHECKS.then(|| std::env::current_exe().ok()).flatten();
        let packaged = exe.and_then(|exe| {
            if core::PAGE_ONLY {
                // dpkg installed the version this program was built as.
                return core::deb_install_dir(&exe).map(|dir| (dir, built.to_string()));
            }
            if core::INSTALLER {
                // What the installer put there is the version this program was built as.
                return core::install_dir(&exe).map(|dir| (dir, built.to_string()));
            }
            let bundle = core::packaged_bundle(&exe)?;
            let info = system().bundle_info(&bundle).ok()?;
            [core::BUNDLE_ID, core::OLD_BUNDLE_ID]
                .contains(&info.id.as_str())
                .then_some((bundle, info.version))
        });
        let (bundle, current) = match packaged {
            Some((bundle, version)) => (Some(bundle), Version::parse(&version).unwrap_or(built)),
            None => (None, built),
        };
        Self {
            bundle,
            current,
            auto: core::auto_check_file().is_some_and(|f| core::auto_check(&f)),
            phase: Phase::Idle,
        }
    }
    /// The release shown in the status bar, including a new bundle awaiting restart.
    pub fn offered(&self) -> Option<&Release> {
        match &self.phase {
            Phase::Available(r) | Phase::Installing(r) | Phase::Homebrew(r) | Phase::Page(r) => {
                Some(r)
            }
            Phase::Failed { release, .. } | Phase::RestartPending { release, .. } => Some(release),
            _ => None,
        }
    }
}

pub fn updates(cx: &App) -> Option<&Updates> {
    cx.try_global::<Updates>()
}

fn set_phase(phase: Phase, cx: &mut App) {
    if let Some(u) = cx.try_global::<Updates>() {
        let mut u = u.clone();
        u.phase = phase;
        cx.set_global(u);
        cx.refresh_windows();
    }
}

/// Learns whether this copy can update itself and, when it can, checks once a day while the
/// switch is on. The first check waits a minute, so starting the app makes no request at once.
pub fn start(cx: &mut App) {
    cx.set_global(Updates::detect());
    if updates(cx).is_none_or(|u| u.bundle.is_none()) {
        return;
    }
    cx.spawn(async move |cx| {
        let mut wait = Duration::from_secs(60);
        loop {
            cx.background_executor().timer(wait).await;
            wait = Duration::from_secs(3600);
            cx.update(check_if_due);
        }
    })
    .detach();
}

fn check_if_due(cx: &mut App) {
    let Some(u) = updates(cx) else { return };
    if !u.auto
        || !matches!(
            u.phase,
            Phase::Idle | Phase::Latest(_) | Phase::CheckFailed(_)
        )
    {
        return;
    }
    let Some(cache) = core::cache_dir() else {
        return;
    };
    if core::due(core::last_check(&cache), fibo_core::time::now()) {
        check(false, cx);
    }
}

/// Asks GitHub for the latest release. `manual` is a click on 检查更新: only then is a failure
/// shown; the daily check fails quietly and tries again tomorrow.
pub fn check(manual: bool, cx: &mut App) {
    let Some(u) = updates(cx) else { return };
    if u.bundle.is_none() || !u.phase.can_check() {
        return;
    }
    let current = u.current.clone();
    let before = u.phase.clone();
    set_phase(Phase::Checking, cx);
    cx.spawn(async move |cx| {
        let found = cx
            .background_spawn(async move {
                let url = core::latest_url(&core::api_base().0);
                let found = core::check(&url, &current, core::arch(), &system());
                if let Some(cache) = core::cache_dir() {
                    core::record_check(&cache, fibo_core::time::now());
                }
                found
            })
            .await;
        cx.update(|cx| {
            let bundle = updates(cx).and_then(|u| u.bundle.clone());
            let homebrew =
                || bundle.is_some_and(|b| core::homebrew_managed(&b, &core::brew_prefixes()));
            let phase = match found.map(|f| core::offer(f, core::PAGE_ONLY, homebrew)) {
                Ok(Offer::Latest(v)) => Phase::Latest(v),
                Ok(Offer::Page(r)) => Phase::Page(r),
                Ok(Offer::Homebrew(r)) => Phase::Homebrew(r),
                Ok(Offer::Install(r)) => Phase::Available(r),
                Err(e) if manual => Phase::CheckFailed(e),
                Err(_) => match before {
                    Phase::Checking => Phase::Idle,
                    other => other,
                },
            };
            // Test only, beside a fake release server: install what the check found, for a
            // run with no one at the screen to click.
            let unattended =
                !core::api_base().1 && std::env::var_os(core::AUTO_INSTALL_ENV).is_some();
            let install_now = unattended && matches!(phase, Phase::Available(_));
            set_phase(phase, cx);
            if install_now {
                install(cx);
            }
        });
    })
    .detach();
}

/// Turns the daily check on or off.
pub fn set_auto(on: bool, cx: &mut App) -> Result<(), String> {
    let file = core::auto_check_file().ok_or(t!("找不到配置目录"))?;
    file.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| fibo_platform::fs::write_atomic(&file, if on { b"on" } else { b"off" }))
        .map_err(|e| t!("无法保存 {display}：{e}", display = file.display(), e))?;
    if let Some(u) = updates(cx) {
        let mut u = u.clone();
        u.auto = on;
        cx.set_global(u);
        cx.refresh_windows();
    }
    Ok(())
}

/// Install the offered release or open its release page. After a successful bundle swap,
/// only retry the restart.
pub fn install(cx: &mut App) {
    let Some(u) = updates(cx) else { return };
    let (Some(bundle), Some(release)) = (u.bundle.clone(), u.offered().cloned()) else {
        return;
    };
    match u.phase.action() {
        Some(Action::Download) => {}
        Some(Action::Restart) => return relaunch(&bundle, release, None, cx),
        Some(Action::OpenPage) => return cx.open_url(&release.page),
        None => return,
    }
    set_phase(Phase::Installing(release.clone()), cx);
    cx.spawn(async move |cx| {
        let job_release = release.clone();
        let job_bundle = bundle.clone();
        let result = cx
            .background_spawn(async move {
                let cache = core::cache_dir()
                    .ok_or(core::Failure::Download(t!("找不到缓存目录").into()))?;
                let report = |step| log::info!("update {}: {step:?}", job_release.version);
                if core::INSTALLER {
                    return core::download_installer(&job_release, &cache, &system(), &report)
                        .map(Some);
                }
                let real = core::api_base().1;
                let root = fibo_core::plugin_context::runtime();
                let job = core::Install {
                    local_runtime: root
                        .as_deref()
                        .filter(|r| !crate::attach::Host::of(r).attached()),
                    release: &job_release,
                    bundle: &job_bundle,
                    cache: &cache,
                    brew_prefixes: &core::brew_prefixes(),
                    allow_unnotarized: !real && std::env::var_os(core::UNNOTARIZED_ENV).is_some(),
                };
                core::install(&job, &system(), &report).map(|()| None)
            })
            .await;
        cx.update(|cx| match result {
            Ok(installer) => relaunch(&bundle, release, installer, cx),
            Err(core::Failure::Homebrew) => set_phase(Phase::Homebrew(release), cx),
            Err(failure) => {
                log::warn!("update {}: {}", release.version, failure.message());
                set_phase(
                    Phase::Failed {
                        page: failure.page_helps(),
                        message: failure.message(),
                        release,
                    },
                    cx,
                )
            }
        });
    })
    .detach();
}

/// Starts the new bundle once this process has gone, with the same arguments (`--runtime`),
/// and quits. The new app's host takes the terminals over from the one running now. With an
/// `installer` (Windows), that runs over the install first, then starts the window.
fn relaunch(bundle: &std::path::Path, release: Release, installer: Option<PathBuf>, cx: &mut App) {
    let pid = std::process::id();
    let args = std::env::args_os().skip(1);
    let started = match &installer {
        Some(setup) => fibo_platform::app_bundle::install_after_exit(pid, setup, bundle, args),
        None => fibo_platform::process::start_after_exit(
            pid,
            &bundle.join("Contents/MacOS/fibo-app"),
            args,
        ),
    };
    match started {
        Ok(()) => cx.quit(),
        Err(e) => set_phase(start_failed(release, installer.is_some(), e), cx),
    }
}

fn start_failed(release: Release, installer: bool, e: std::io::Error) -> Phase {
    if installer {
        Phase::Failed {
            release,
            message: t!("没能启动安装程序（{e}），请从发布页下载", e),
            page: true,
        }
    } else {
        Phase::RestartPending {
            message: t!(
                "已安装 {version}，但自动重启失败（{e}）。也可以退出后重新打开 Fibo。",
                version = release.version,
                e
            ),
            release,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release() -> Release {
        Release {
            version: Version::parse("0.1.9").unwrap(),
            page: String::new(),
            zip: None,
            sums: None,
            installer: None,
        }
    }

    #[test]
    fn a_swapped_bundle_only_needs_a_restart() {
        let updates = Updates {
            bundle: Some("Fibo.app".into()),
            current: Version::parse("0.1.8").unwrap(),
            auto: true,
            phase: start_failed(release(), false, std::io::Error::other("fixture")),
        };
        assert_eq!(updates.offered(), Some(&release()));
        assert_eq!(updates.phase.action(), Some(Action::Restart));
        assert!(!updates.phase.can_check());
        assert!(
            matches!(updates.phase, Phase::RestartPending { message, .. }
            if message.contains("fixture") && message.contains("0.1.9"))
        );
    }

    #[test]
    fn installer_launch_failure_still_opens_the_release_page() {
        let phase = start_failed(release(), true, std::io::Error::other("fixture"));
        assert!(matches!(phase, Phase::Failed { page: true, .. }));
        assert_eq!(phase.action(), Some(Action::OpenPage));
        assert_eq!(Phase::Page(release()).action(), Some(Action::OpenPage));
        assert_eq!(Phase::Homebrew(release()).action(), None);
        assert_eq!(Phase::Installing(release()).action(), None);
        let failed = Phase::Failed {
            release: release(),
            message: "download failed".into(),
            page: false,
        };
        assert_eq!(failed.action(), Some(Action::Download));
        assert!(failed.can_check());
    }
}
