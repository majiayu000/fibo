//! Plugins on the host's own machine, for a window attached from another one: what is
//! installed there, and installing or changing one there.
use crate::plugin::{self, Kind, Plugin};
use serde::{Deserialize, Serialize};

/// [`super::Request::InstallPlugin`]'s answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginInstall {
    /// Not confirmed and it must be: what it will do on that machine, one line each, as
    /// `fibo plugins install` there prints them. Nothing changed.
    Ask {
        lines: Vec<String>,
        confirmation: String,
    },
    /// The files were installed. The switch and reload are separate results.
    Done {
        enabled: bool,
        reload_error: Option<String>,
    },
}

/// Only public manifest fields. Paths, option values and run logs stay on the host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub description: Option<String>,
    #[serde(default)]
    pub provides: Vec<Kind>,
    #[serde(default)]
    pub touches: Vec<String>,
    pub network: Option<bool>,
}

impl From<&Plugin> for InstalledPlugin {
    fn from(p: &Plugin) -> Self {
        Self {
            id: p.id.clone(),
            name: p.name.clone(),
            version: p.version.clone().unwrap_or_default(),
            enabled: p.enabled,
            description: p.description.clone(),
            provides: p.provides.clone(),
            touches: p.touches.clone(),
            network: p.network,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginChange {
    SetEnabled(bool),
    Uninstall,
}

impl PluginChange {
    /// Run on the owning machine, under the same install lock as the CLI.
    pub fn apply(self, id: &str, force: bool) -> Result<Option<String>, String> {
        match self {
            Self::SetEnabled(on) => plugin::set_enabled(id, on, force),
            Self::Uninstall => plugin::uninstall(id, force),
        }
    }
}

#[test]
fn an_old_boolean_cannot_confirm_a_different_plugin_package() {
    let old = serde_json::json!({"InstallPlugin":{"id":"x","version":"1","confirmed":true}});
    assert!(serde_json::from_value::<super::Request>(old).is_err());

    // The former host required this boolean. It must never see a new request as a yes.
    #[derive(Deserialize)]
    enum OldRequest {
        InstallPlugin {
            #[serde(rename = "confirmed")]
            _confirmed: bool,
        },
    }
    for confirmation in [None, Some("seen".to_owned())] {
        let new = serde_json::to_value(super::Request::InstallPlugin {
            id: "x".into(),
            version: "1".into(),
            package: "package".into(),
            confirmation,
        })
        .unwrap();
        assert!(serde_json::from_value::<OldRequest>(new).is_err());
    }
}
