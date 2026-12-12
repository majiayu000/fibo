//! Whether the window asks for a branch's pull request and checks (#602). The host reads
//! them with that computer's `gh`, which goes to GitHub: off until chosen, so the App's own
//! network use stays the daily update check unless you turn this on. Kept in
//! `~/.config/fibo/pr-status` as `on` or `off`.
use gpui::{App, Global};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrChecks(pub bool);
impl Global for PrChecks {}
impl PrChecks {
    pub fn load() -> Self {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map_or_else(Self::default, |text| Self(text.trim() == "on"))
    }
}
pub fn enabled(cx: &App) -> bool {
    cx.try_global::<PrChecks>().is_some_and(|p| p.0)
}
pub fn choose(on: bool, cx: &mut App) -> Result<(), String> {
    let path = path().ok_or(t!("找不到配置目录"))?;
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            fibo_platform::fs::write_atomic(&path, (if on { "on" } else { "off" }).as_bytes())
        })
        .map_err(|e| t!("无法保存 {path}：{e}", path = path.display(), e))?;
    cx.set_global(PrChecks(on));
    // A board and its sidebar rows can both be cached in another window.
    cx.refresh_windows();
    Ok(())
}
fn path() -> Option<std::path::PathBuf> {
    super::status_colors::config_dir().map(|dir| dir.join("pr-status"))
}
