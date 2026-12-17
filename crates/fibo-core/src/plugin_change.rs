//! Settings acts on the copy it showed. The CLI can still explicitly name an id,
//! including one that isn't installed yet.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
pub enum PluginChange {
    SetEnabled(bool),
    Uninstall,
}

/// Paths and file ids stay local. An unreadable identity cannot authorize a change.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct PluginTarget {
    pub id: String,
    pub revision: Option<String>,
}

impl PluginTarget {
    pub(super) fn read(dir: &Path, result: &Result<Plugin, String>) -> Self {
        let id = match result {
            Ok(p) => p.id.clone(),
            Err(_) => dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        };
        let revision = revision(dir, result).ok();
        Self { id, revision }
    }

    pub(crate) fn check(shown: Option<&Self>, current: Option<&Self>) -> Result<(), String> {
        if shown.is_some_and(|s| s.revision.is_none())
            || current.is_some_and(|s| s.revision.is_none())
        {
            return Err(
                t!("无法核对这份插件，请检查插件目录和两端的 Fibo 版本，再重新读取").into(),
            );
        }
        if shown != current {
            return Err(t!("插件已更换、移除或开关已变化，请重新读取后再操作").into());
        }
        Ok(())
    }
}

fn revision(dir: &Path, result: &Result<Plugin, String>) -> std::io::Result<String> {
    let file = fibo_platform::fs::file_id(dir, &std::fs::metadata(dir)?)?;
    let details = if let Ok(p) = result {
        // Setup and teardown may change in place, even without a version bump.
        let setup = if p.provides.contains(&Kind::Setup) {
            Some(crate::market::sha256(&std::fs::read(
                dir.join("setup.json"),
            )?))
        } else {
            None
        };
        Some((
            &p.id,
            &p.name,
            &p.version,
            p.enabled,
            &p.provides,
            &p.touches,
            p.network,
            setup,
        ))
    } else {
        None
    };
    Ok(crate::market::digest(&(
        dir.as_os_str().as_encoded_bytes(),
        file.device,
        file.inode,
        details,
    )))
}

impl PluginChange {
    /// A stale row is refused before any action. Only an attempted action can
    /// produce a teardown failure that the user might choose to overrule.
    pub fn apply(
        self,
        target: &PluginTarget,
        force: bool,
    ) -> Result<Result<Option<String>, String>, String> {
        let plugins = dir(config().ok_or(t!("找不到配置目录"))?);
        self.apply_in(&plugins, &target.id, Some(target), force)
    }

    pub(super) fn apply_in(
        self,
        plugins: &Path,
        id: &str,
        shown: Option<&PluginTarget>,
        force: bool,
    ) -> Result<Result<Option<String>, String>, String> {
        let _held = lock(plugins)?;
        let off = disabled(plugins).map_err(|e| e.to_string())?;
        let found = discover_with_switches(plugins, Some(&off));
        let selected = found
            .iter()
            .find(|f| f.result.as_ref().is_ok_and(|p| p.id == id))
            .or_else(|| {
                // A broken plugin can be removed by the exact directory name only.
                if self == Self::Uninstall && crate::market::safe_path(id) {
                    found
                        .iter()
                        .find(|f| f.dir == plugins.join(id) && f.result.is_err())
                } else {
                    None
                }
            });
        if shown.is_some() {
            PluginTarget::check(shown, selected.map(|f| &f.target))?;
        }
        Ok(match self {
            Self::SetEnabled(on) => set_enabled_locked(plugins, id, on, force, off, selected),
            Self::Uninstall => uninstall_locked(plugins, id, force, off, selected),
        })
    }
}
