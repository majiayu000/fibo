//! The plugin command API shared by the host and the window. The platform owns
//! child processes and the login shell. Core presents their results to the user.
use fibo_platform::process::plugin;
pub use plugin::{Failed, Leftovers, Run};
use std::process::ExitStatus;

/// A path as a test writes it into a declared command, where a backslash means something
/// else both to JSON and to `sh`.
#[cfg(test)]
pub(crate) fn sh_path(path: &std::path::Path) -> String {
    path.display().to_string().replace('\\', "/")
}

#[derive(Debug)]
pub struct Finished {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}
impl Finished {
    /// The shell could not run or find what it was told to: a broken command, whatever a
    /// kind makes of other non-zero exits.
    pub fn not_runnable(&self) -> bool {
        matches!(self.status.code(), Some(126 | 127))
    }
    /// The last of what it said on stderr, for a report.
    pub fn said(&self) -> String {
        let text = String::from_utf8_lossy(&self.stderr);
        crate::content::short(text.trim(), 300)
    }
    /// How it ended, for a report: the exit code or the signal.
    pub fn how(&self) -> String {
        self.status
            .code()
            .map_or_else(|| t!("被信号停止").into(), |c| t!("退出码 {c}", c))
    }
}

/// Unit tests must never read or run the account's own shell profile.
pub fn path() -> &'static str {
    plugin::path(!cfg!(test))
}

/// Waits for the command or its time limit. Do not call on the UI thread.
pub fn run(spec: Run) -> Result<Finished, Failed> {
    let out = plugin::run(spec, path())?;
    Ok(Finished {
        status: out.status,
        stdout: out.stdout,
        stderr: out.stderr,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use fibo_platform::process;
    use std::time::{Duration, Instant};

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn a_background_child_cannot_hold_the_caller() {
        let at = Instant::now();
        let done = run(Run::shell("echo hi; sleep 6 &", secs(5), Leftovers::Keep)).unwrap();
        assert!(at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
        assert!(done.status.success());
        assert_eq!(String::from_utf8_lossy(&done.stdout).trim(), "hi");
    }

    /// At the limit the whole group ends, not only the shell.
    #[test]
    fn the_time_limit_ends_what_it_started() {
        let f = std::env::temp_dir().join(format!("kl-pc-child-{}", std::process::id()));
        let _ = std::fs::remove_file(&f);
        let at = Instant::now();
        let got = run(Run::shell(
            &format!("sleep 30 & echo $! > {}; wait", f.display()),
            Duration::from_millis(300),
            Leftovers::Keep,
        ));
        assert_eq!(got.unwrap_err(), Failed::TimedOut);
        assert!(at.elapsed() < secs(2));
        let pid: i32 = std::fs::read_to_string(&f).unwrap().trim().parse().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let alive = process::exists(pid);
        if alive {
            process::kill(pid);
        }
        let _ = std::fs::remove_file(&f);
        assert!(!alive, "child {pid} outlived the limit");
    }

    #[test]
    fn leftovers_end_only_when_asked() {
        let f = std::env::temp_dir().join(format!("kl-pc-left-{}", std::process::id()));
        for (leftovers, should_live) in [(Leftovers::End, false), (Leftovers::Keep, true)] {
            let _ = std::fs::remove_file(&f);
            run(Run::shell(
                &format!("sleep 30 >/dev/null 2>&1 & echo $! > {}", f.display()),
                secs(5),
                leftovers,
            ))
            .unwrap();
            let pid: i32 = std::fs::read_to_string(&f).unwrap().trim().parse().unwrap();
            std::thread::sleep(Duration::from_millis(100));
            let alive = process::exists(pid);
            if alive {
                process::kill(pid);
            }
            assert_eq!(alive, should_live, "{leftovers:?}");
        }
        let _ = std::fs::remove_file(&f);
    }

    /// A chatty command is cut in what is kept, not by a closed pipe.
    #[test]
    fn output_past_the_limit_is_dropped_without_breaking_the_command() {
        let mut spec = Run::shell(
            "yes | head -c 300000; echo end >&2; exit 4",
            secs(5),
            Leftovers::Keep,
        );
        spec.keep = 1000;
        let done = run(spec).unwrap();
        assert_eq!(done.status.code(), Some(4));
        assert_eq!(done.stdout.len(), 1000);
        assert_eq!(done.said(), "end");
    }

    #[test]
    fn a_command_it_cannot_find_is_told_apart() {
        let done = run(Run::shell("no-such-tool-xyz -v", secs(5), Leftovers::End)).unwrap();
        assert!(done.not_runnable());
        assert!(done.said().contains("not found"), "{}", done.said());
        let fine = run(Run::shell("exit 1", secs(5), Leftovers::End)).unwrap();
        assert!(!fine.not_runnable());
    }

    #[test]
    fn input_reaches_it_and_ignoring_it_is_fine() {
        let mut spec = Run::shell("cat", secs(5), Leftovers::End);
        spec.stdin = Some(b"payload".to_vec());
        assert_eq!(run(spec).unwrap().stdout, b"payload");
        let mut spec = Run::shell("exit 0", secs(5), Leftovers::End);
        spec.stdin = Some(vec![b'x'; 1 << 20]);
        assert!(run(spec).unwrap().status.success());
    }
}
