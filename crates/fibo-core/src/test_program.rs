//! A program a test writes and then runs, for every crate's tests.
use std::path::Path;
use std::process::Command;

/// Writes `text` (its `#!` line included) to `path`, ready to run.
///
/// A child does the writing. Linux refuses to run a file somebody has open for writing
/// (ETXTBSY, 「Text file busy」), and while this process has it open, so does every child
/// another test's thread forks in that moment, until it execs.
pub fn write(path: impl AsRef<Path>, text: impl AsRef<str>) {
    let path = path.as_ref();
    let done = Command::new("sh")
        .args(["-c", r#"printf %s "$1" > "$0" && chmod 755 "$0""#])
        .arg(path)
        .arg(text.as_ref())
        .status()
        .unwrap();
    assert!(done.success(), "{}: {done}", path.display());
}

/// A copy of the program `from` at `to`, by a child for the same reason.
pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) {
    let (from, to) = (from.as_ref(), to.as_ref());
    let done = Command::new("cp").arg(from).arg(to).status().unwrap();
    assert!(done.success(), "{}: {done}", to.display());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    /// With `fs::write` here instead, about one in thirty was busy on a Linux runner.
    #[test]
    #[cfg(unix)]
    fn a_program_runs_at_once_while_other_tests_start_theirs() {
        let dir = std::env::temp_dir().join(format!("fibo-program-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Only Linux refuses; macOS checks each new file for a third of a second.
        let programs = if cfg!(target_os = "linux") { 500 } else { 3 };
        let stop = AtomicBool::new(false);
        let failed: Vec<String> = std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    while !stop.load(Relaxed) {
                        let _ = Command::new("sh").args(["-c", ":"]).status();
                    }
                });
            }
            let run = |i: usize| {
                let path = dir.join(i.to_string());
                write(&path, "#!/bin/sh\nprintf '%s' \"it's 会话 $1 \\\\ %d\"\n");
                match Command::new(&path).arg("one").output() {
                    Ok(out) if out.stdout == "it's 会话 one \\ %d".as_bytes() => None,
                    other => Some(format!("{i}: {other:?}")),
                }
            };
            let failed = (0..programs).filter_map(run).collect();
            stop.store(true, Relaxed);
            failed
        });
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            failed.is_empty(),
            "{} of {programs}: {failed:?}",
            failed.len()
        );
    }
}
