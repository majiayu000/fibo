//! `PrStatus`: the pull request of the branch a session's folder is on, read with this
//! computer's `gh` when the window asks (someone is looking), never on a timer. Run on this
//! connection's thread without the host's lock. No `gh`, not signed in, not a GitHub folder,
//! offline, too slow or no pull request all answer `None`: the window then shows nothing.
use super::*;
use fibo_core::pr_status::{parse, PrStatus, GH_FIELDS};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Past this `gh` is stopped and the answer is none.
const GH_FOR: Duration = Duration::from_secs(10);

pub(super) fn read(shared: &Shared, session: &str) -> io::Result<Reply> {
    let cwd = {
        let host = lock(shared)?;
        (host.workspace.agent_sessions.iter())
            .find(|s| s.id == session)
            .map(|s| s.cwd.clone())
            .ok_or_else(|| io::Error::other(t!("会话不存在")))?
    };
    Ok(Reply::PrStatus(gh_pr_view(Path::new(&cwd))))
}

fn gh_pr_view(dir: &Path) -> Option<PrStatus> {
    if !dir.is_dir() {
        return None;
    }
    let gh = crate::programs::find("gh")?;
    eprintln!("pr status: gh pr view in {}", dir.display());
    let mut command = Command::new(gh);
    fibo_platform::process::no_console(&mut command);
    let mut child = command
        .args(["pr", "view", "--json", GH_FIELDS])
        .current_dir(dir)
        .env("PATH", crate::programs::path())
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Read while it runs: a PR with many checks prints more than a pipe holds.
    let mut out = child.stdout.take()?;
    let reading = std::thread::spawn(move || {
        let mut text = String::new();
        out.read_to_string(&mut text).map(|_| text)
    });
    let started = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() < GH_FOR => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let text = reading.join().ok()?.ok()?;
    ok.then(|| parse(&text)).flatten()
}
