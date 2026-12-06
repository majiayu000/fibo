//! `NewWorktree`: a session's own git worktree beside its repository (#600). Names and
//! places come from core (`fibo_core::new_worktree`); a failed attempt removes what it made.
use super::worktrees::git_command;
use super::*;
use fibo_core::new_worktree::{candidate, folder};
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// One at a time: a failed attempt removes its branch and folder, which must be its own.
static ONE: Mutex<()> = Mutex::new(());
const TRIES: usize = 100;

/// What git said, or why git didn't run; stdout trimmed.
fn git<const N: usize>(dir: &Path, args: [&std::ffi::OsStr; N]) -> Result<String, String> {
    let output = git_command(dir)
        .args(args)
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        let said = String::from_utf8_lossy(&output.stderr);
        Err(said.trim().lines().last().unwrap_or_default().to_owned())
    }
}

fn os(s: &str) -> &std::ffi::OsStr {
    s.as_ref()
}

/// The main worktree's folder of the repository `from` is in.
fn main_root(from: &Path) -> io::Result<PathBuf> {
    let not_repo = || io::Error::other(t!("这里不是 git 仓库，开不了新 worktree"));
    let top = git(from, [os("rev-parse"), os("--show-toplevel")]).map_err(|_| not_repo())?;
    let common = git(
        from,
        [
            os("rev-parse"),
            os("--path-format=absolute"),
            os("--git-common-dir"),
        ],
    )
    .map_err(|_| not_repo())?;
    let common = PathBuf::from(common);
    // From inside a linked worktree the new one still goes beside the main repository.
    Ok(match common.file_name() {
        Some(n) if n == ".git" => common.parent().map(Path::to_owned),
        _ => None,
    }
    .unwrap_or_else(|| PathBuf::from(top)))
}

fn branch_exists(dir: &Path, branch: &str) -> bool {
    let reference = format!("refs/heads/{branch}");
    git(
        dir,
        [
            os("show-ref"),
            os("--verify"),
            os("--quiet"),
            os(&reference),
        ],
    )
    .is_ok()
}

/// Makes it and returns its path; on failure leaves no folder, branch or registration.
pub(super) fn make(from: &str, name: &str) -> io::Result<String> {
    let _one = lock(&ONE)?;
    let from = Path::new(from);
    let root = main_root(from)?;
    let home = folder(&root)
        .ok_or_else(|| io::Error::other(t!("这里不是 git 仓库，开不了新 worktree")))?;
    let name = fibo_core::new_worktree::name(name);
    let Some((path, branch)) = (0..TRIES)
        .map(|n| candidate(&home, &name, n))
        .find(|(path, branch)| !path.exists() && !branch_exists(from, branch))
    else {
        return Err(io::Error::other(t!(
            "{name} 的名字都被占了，换个名字再试",
            name
        )));
    };
    let home_was_there = home.exists();
    let added = git(
        from,
        [
            os("worktree"),
            os("add"),
            os("-b"),
            os(&branch),
            path.as_os_str(),
            os("HEAD"),
        ],
    );
    match added {
        Ok(_) => Ok(path.to_string_lossy().into_owned()),
        Err(why) => {
            undo(from, &path, &branch, &home, home_was_there);
            Err(io::Error::other(t!("没能建 worktree：{why}", why)))
        }
    }
}

/// Both the path and the branch were free before this attempt, so they are its own.
fn undo(from: &Path, path: &Path, branch: &str, home: &Path, home_was_there: bool) {
    let _ = git(
        from,
        [
            os("worktree"),
            os("remove"),
            os("--force"),
            path.as_os_str(),
        ],
    );
    if path.exists() {
        let _ = std::fs::remove_dir_all(path);
    }
    let _ = git(from, [os("worktree"), os("prune")]);
    if branch_exists(from, branch) {
        let _ = git(from, [os("branch"), os("-D"), os(branch)]);
    }
    if !home_was_there {
        let _ = std::fs::remove_dir(home);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        let ok = git_command(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(ok.status.success(), "{args:?}: {ok:?}");
    }

    fn repo(tag: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("fibo-new-wt-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("app")).unwrap();
        // git answers with the real path (/private/var on macOS).
        let base = std::fs::canonicalize(base).unwrap();
        let repo = base.join("app");
        run(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "one").unwrap();
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "-q", "-m", "one"]);
        (base, repo)
    }

    #[test]
    fn makes_a_branch_from_head_beside_the_repository() {
        let (base, repo) = repo("make");
        let made = PathBuf::from(make(repo.to_str().unwrap(), "Fix login").unwrap());
        assert_eq!(made, base.join("app-worktrees/fix-login"));
        assert_eq!(std::fs::read_to_string(made.join("a.txt")).unwrap(), "one");
        assert!(branch_exists(&repo, "fibo/fix-login"));
        // A second with the same name gets the next one; nothing is reused.
        let again = PathBuf::from(make(made.to_str().unwrap(), "Fix login").unwrap());
        assert_eq!(again, base.join("app-worktrees/fix-login-2"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_taken_branch_or_folder_is_skipped_not_overwritten() {
        let (base, repo) = repo("taken");
        run(&repo, &["branch", "fibo/x"]);
        std::fs::create_dir_all(base.join("app-worktrees/x-2")).unwrap();
        std::fs::write(base.join("app-worktrees/x-2/keep"), "mine").unwrap();
        let made = make(repo.to_str().unwrap(), "x").unwrap();
        assert!(made.ends_with("app-worktrees/x-3"));
        let kept = std::fs::read_to_string(base.join("app-worktrees/x-2/keep")).unwrap();
        assert_eq!(kept, "mine");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_failed_attempt_leaves_nothing_behind() {
        let (base, repo) = repo("fail");
        // A post-checkout hook that fails makes `worktree add` fail after it has made both.
        let hook = repo.join(".git/hooks/post-checkout");
        std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(make(repo.to_str().unwrap(), "broken").is_err());
        assert!(!base.join("app-worktrees").exists());
        assert!(!branch_exists(&repo, "fibo/broken"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn outside_a_repository_it_says_so() {
        let dir = std::env::temp_dir().join(format!("fibo-new-wt-none-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let error = make(dir.to_str().unwrap(), "x").unwrap_err().to_string();
        assert!(error.contains("git"), "{error}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
