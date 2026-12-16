//! 设置 › 通用 › 详细日志: the window's side of `fibo_core::verbose_log`. The choice is this
//! machine's file; the window applies it to itself here and tells its host
//! (`SettingsAction::VerboseLog`).
use gpui::{App, Global};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VerboseLog(pub bool);
impl Global for VerboseLog {}

pub fn enabled(cx: &App) -> bool {
    cx.try_global::<VerboseLog>()
        .map_or_else(fibo_core::verbose_log::saved, |v| v.0)
}

pub fn choose(on: bool, cx: &mut App) -> Result<(), String> {
    fibo_core::verbose_log::save(on).map_err(|e| t!("无法保存详细日志设置：{e}", e))?;
    fibo_core::verbose_log::apply(on);
    cx.set_global(VerboseLog(on));
    Ok(())
}
