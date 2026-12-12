//! Read-only repository inspection, including git run by plugin shell commands.
use std::{
    path::Path,
    process::{Command, Stdio},
};

/// Command-scope config wins over repository config and inherited config parameters.
/// Apply after a plugin's environment, so the caller cannot accidentally undo it.
pub fn configure(command: &mut Command) {
    command
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env("GIT_CONFIG_COUNT", "3")
        .env("GIT_CONFIG_KEY_0", "core.fsmonitor")
        .env("GIT_CONFIG_VALUE_0", "false")
        .env("GIT_CONFIG_KEY_1", "safe.bareRepository")
        .env("GIT_CONFIG_VALUE_1", "explicit")
        .env("GIT_CONFIG_KEY_2", "core.quotepath")
        .env("GIT_CONFIG_VALUE_2", "false")
        .env("GIT_OPTIONAL_LOCKS", "0");
}

pub fn command(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    configure(&mut command);
    super::no_console(&mut command);
    command
}
