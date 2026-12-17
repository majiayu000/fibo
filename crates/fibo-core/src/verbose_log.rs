//! 设置 › 通用 › 详细日志 (docs/decisions/2026-12-16-logging.md §4): this machine's window
//! and host log debug records too. Kept in `~/.config/fibo/verbose-log` as "on"; off until
//! chosen. The host reads it when it starts and is told when it changes
//! (`Request::VerboseLog`); `MOORING_LOG` overrides both, for a developer's run.
use std::path::PathBuf;

pub fn path() -> Option<PathBuf> {
    crate::agent::config_dir().map(|dir| dir.join("verbose-log"))
}

pub fn saved() -> bool {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|text| text.trim() == "on")
}

pub fn save(on: bool) -> std::io::Result<()> {
    let path = path().ok_or_else(|| std::io::Error::other("no config directory"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    fibo_platform::fs::write_atomic(&path, if on { b"on" } else { b"off" })
}

/// The level for `on`, unless `MOORING_LOG` names one.
pub fn level(on: bool) -> log::LevelFilter {
    std::env::var(fibo_platform::log_file::LEVEL_ENV)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(if on {
            log::LevelFilter::Debug
        } else {
            log::LevelFilter::Info
        })
}

/// Applies `on` to this process's logger.
pub fn apply(on: bool) {
    log::set_max_level(level(on));
}
