//! Proof that a branch reached the default branch without its commits being there: a squash
//! or rebase merge. Only a pull request GitHub says is merged into that branch, from the same
//! repository, whose head is exactly this worktree's HEAD, counts. Everything else, `gh`
//! missing or failing included, is not known, and what is not known is never offered.
use super::*;
use fibo_core::pr_status::{merged_heads, MERGED_FIELDS};
use std::collections::HashMap;

/// For one repository. A thousand pull requests took 9 seconds (2026-12-23).
const GH_WAIT: Duration = Duration::from_secs(30);
/// For one scan, over all its repositories.
const GH_WAIT_ALL: Duration = Duration::from_secs(90);
/// The newest ones; a branch merged longer ago than that stays unknown.
const LISTED: &str = "1000";

/// What a scan proved while this host runs. A merged pull request stays merged, and its head
/// stays what it was, so a deletion looks here and never asks GitHub itself.
static PROVEN: Mutex<Option<HashSet<(Upstream, String)>>> = Mutex::new(None);

/// Where a worktree's repository merges to.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Upstream {
    /// `github.com/owner/name`, from `origin`: the remote the ancestry check trusts too.
    repo: String,
    branch: String,
}

impl Upstream {
    fn of(stream: &local::Stream, dir: &Path) -> Option<Self> {
        let url = git(stream, dir, ["remote", "get-url", "origin"]).ok()?;
        let head = git(stream, dir, ["symbolic-ref", "refs/remotes/origin/HEAD"]).ok()?;
        Some(Self {
            repo: github(url.trim())?,
            branch: (head.trim().strip_prefix("refs/remotes/origin/")?).to_owned(),
        })
    }
}

/// `github.com/owner/name` out of a remote's address. Other servers answer None: only
/// GitHub's own is asked, so no other one hears of it.
fn github(url: &str) -> Option<String> {
    let path = (url.strip_prefix("git@github.com:"))
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .or_else(|| {
            let (login, path) = url.strip_prefix("https://")?.split_once('/')?;
            let host = login.rsplit_once('@').map_or(login, |(_, host)| host);
            (host == "github.com").then_some(path)
        })?;
    let path = path.trim_end_matches('/');
    let (owner, name) = path.strip_suffix(".git").unwrap_or(path).split_once('/')?;
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('-')
            && (part.chars()).all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (plain(owner) && plain(name)).then(|| format!("github.com/{owner}/{name}"))
}

/// Whether a scan of this host proved `w` merged, as its repository is set up now.
pub(super) fn proven(stream: &local::Stream, w: &Worktree) -> bool {
    Upstream::of(stream, &w.path).is_some_and(|up| known(&up, &w.head))
}

fn known(up: &Upstream, head: &str) -> bool {
    lock(&PROVEN).is_ok_and(|all| {
        (all.as_ref()).is_some_and(|all| all.contains(&(up.clone(), head.to_owned())))
    })
}

/// One scan's questions: each repository is asked about once.
#[derive(Default)]
pub(super) struct Lookup {
    heads: HashMap<Upstream, HashSet<String>>,
    spent: Duration,
}

impl Lookup {
    pub(super) fn merged(&mut self, stream: &local::Stream, w: &Worktree) -> bool {
        let Some(up) = Upstream::of(stream, &w.path) else {
            return false;
        };
        if known(&up, &w.head) {
            return true;
        }
        if !self.heads.contains_key(&up) {
            let started = Instant::now();
            let left = GH_WAIT_ALL.saturating_sub(self.spent).min(GH_WAIT);
            let heads = ask(stream, &w.path, &up, left).unwrap_or_else(|e| {
                log::info!("merged pull requests not read, squash merges stay unknown: {e}");
                HashSet::new()
            });
            self.spent += started.elapsed();
            self.heads.insert(up.clone(), heads);
        }
        let merged = self.heads[&up].contains(&w.head);
        if merged {
            if let Ok(mut all) = lock(&PROVEN) {
                all.get_or_insert_default().insert((up, w.head.clone()));
            }
        }
        merged
    }
}

fn ask(
    stream: &local::Stream,
    dir: &Path,
    up: &Upstream,
    wait: Duration,
) -> io::Result<HashSet<String>> {
    if wait.is_zero() {
        return Err(io::Error::other("this scan's time for gh is used up"));
    }
    let gh = crate::programs::find("gh").ok_or_else(|| io::Error::other("no gh"))?;
    let mut command = super::super::pr_status::gh_command(&gh, dir);
    command
        .args(["pr", "list", "--repo", &up.repo, "--state", "merged"])
        .args(["--base", &up.branch, "--limit", LISTED])
        .args(["--json", MERGED_FIELDS]);
    let answer = command_output(&mut command, stream, Some(wait))?;
    merged_heads(&String::from_utf8_lossy(&answer), &up.branch)
        .ok_or_else(|| io::Error::other("gh's answer is not a list of pull requests"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_an_address_on_github_names_a_repository_to_ask_about() {
        for url in [
            "git@github.com:example/project.git",
            "ssh://git@github.com/example/project.git",
            "https://github.com/example/project",
            "https://user:token@github.com/example/project.git/",
        ] {
            assert_eq!(
                super::github(url).as_deref(),
                Some("github.com/example/project"),
                "{url}"
            );
        }
        for url in [
            "",
            "/srv/project.git",
            "git@example.com:example/project.git",
            "https://github.com@example.com/example/project",
            "https://github.com.example.com/example/project",
            "https://github.com/example",
            "https://github.com/example/project/more",
            "https://github.com/-x/project",
        ] {
            assert_eq!(super::github(url), None, "{url}");
        }
    }
}
