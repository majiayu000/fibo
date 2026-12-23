//! `sips`, which every Mac has.
use std::path::Path;
use std::process::{Command, Stdio};

pub fn jpeg_command(from: &Path, to: &Path, longest: Option<u32>) -> Option<Command> {
    let mut c = Command::new("/usr/bin/sips");
    c.args(["-s", "format", "jpeg", "-s", "formatOptions", "75"]);
    if let Some(longest) = longest {
        c.args(["-Z", &longest.to_string()]);
    }
    c.arg(from).arg("--out").arg(to);
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Some(c)
}
