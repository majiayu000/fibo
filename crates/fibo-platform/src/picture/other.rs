use std::path::Path;
use std::process::Command;

pub fn jpeg_command(_: &Path, _: &Path, _: Option<u32>) -> Option<Command> {
    None
}
