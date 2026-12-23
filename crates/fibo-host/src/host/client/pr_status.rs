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
    Ok(Reply::PrStatus(gh_pr_view(
        Path::new(&cwd),
        crate::programs::find,
    )))
}

/// `gh` in `dir`, never asking anything back.
pub(super) fn gh_command(gh: &Path, dir: &Path) -> Command {
    let mut command = Command::new(gh);
    fibo_platform::process::no_console(&mut command);
    command
        .current_dir(dir)
        // The folder owns the checkout, even if the host's launcher
        // had an explicit repository or worktree in its environment.
        .env_remove("GH_REPO")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env("PATH", crate::programs::path())
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null());
    command
}

fn gh_pr_view(
    dir: &Path,
    find: impl FnOnce(&str) -> Option<std::path::PathBuf>,
) -> Option<PrStatus> {
    if !dir.is_dir() || fibo_core::git_head::read_branch(dir).is_none() {
        return None;
    }
    let gh = find("gh")?;
    let mut child = gh_command(&gh, dir)
        .args(["pr", "view", "--json", GH_FIELDS])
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use fibo_core::pr_status::{Checks, PrState};
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn only_a_successful_gh_in_the_session_checkout_can_supply_a_pr() {
        let root = std::env::temp_dir().join(format!("fibo-pr-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let gh = root.join("gh");
        let calls = root.join("calls");
        fs::write(&gh, r#"#!/bin/sh
printf '%s\n' "$PWD" "$GH_PROMPT_DISABLED" "$NO_COLOR" "$@" >> ../calls
case "${PWD##*/}" in
  signed-out) echo 'login required' >&2; exit 4 ;;
  offline) echo 'connection failed' >&2; echo '{"number":73,"url":"u","state":"OPEN"}'; exit 1 ;;
  malformed) echo 'not JSON'; exit 0 ;;
esac
echo '{"number":91,"url":"https://github.com/example/repo/pull/91","state":"OPEN","statusCheckRollup":[]}'
"#).unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        let lookup = |name: &str| {
            assert_eq!(name, "gh");
            Some(gh.clone())
        };
        let repo = root.join("project");
        fs::create_dir(&repo).unwrap();
        assert_eq!(gh_pr_view(&repo, |_| panic!("non-Git folder")), None);
        let mut expected = String::new();
        for case in ["missing", "signed-out", "offline", "malformed", "no-checks"] {
            let dir = root.join(case);
            fs::create_dir_all(dir.join(".git")).unwrap();
            fs::write(dir.join(".git/HEAD"), "ref: refs/heads/feature\n").unwrap();
            if case == "missing" {
                assert_eq!(gh_pr_view(&dir, |_| None), None);
                assert_eq!(gh_pr_view(&dir, |_| Some(root.join("missing-gh"))), None);
                continue;
            }
            let pr = (case == "no-checks").then(|| PrStatus {
                number: 91,
                url: "https://github.com/example/repo/pull/91".into(),
                state: PrState::Open,
                checks: Checks::default(),
                failing: Vec::new(),
            });
            assert_eq!(gh_pr_view(&dir, lookup), pr, "{case}");
            expected.push_str(&format!("{}\n1\n1\npr\nview\n--json\nnumber,url,state,isDraft,reviewDecision,statusCheckRollup\n", dir.display()));
        }
        assert_eq!(fs::read_to_string(calls).unwrap(), expected);
        fs::remove_dir_all(root).unwrap();
    }
}
