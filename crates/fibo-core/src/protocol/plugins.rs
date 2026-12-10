//! Plugins on the host's own machine, for a window attached from another one: what is
//! installed there, and installing one there (`Request::Plugins`, `Request::InstallPlugin`).
use serde::{Deserialize, Serialize};

/// [`super::Request::InstallPlugin`]'s answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginInstall {
    /// Not confirmed and it must be: what it will do on that machine, one line each, as
    /// `fibo plugins install` there prints them. Nothing changed.
    Ask(Vec<String>),
    /// Installed and loaded there.
    Done,
}

/// One plugin installed on the host's machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
}
