//! `NewWorktree`: a session's own git worktree beside its repository (#600). Names and
//! places come from core (`fibo_core::new_worktree`); a failed attempt removes what it made.
use super::worktrees::git_command;
use super::*;
use fibo_core::new_worktree::{candidate, folder};
use fibo_platform::fs::canonical;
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

/// The current and main checkout roots and their shared Git metadata directory.
fn roots(from: &Path) -> io::Result<(PathBuf, PathBuf, PathBuf)> {
    let not_repo = || io::Error::other(t!("这里不是 git 仓库，开不了新 worktree"));
    let top =
        PathBuf::from(git(from, [os("rev-parse"), os("--show-toplevel")]).map_err(|_| not_repo())?);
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
    let main = match common.file_name() {
        Some(n) if n == ".git" => common.parent().map(Path::to_owned),
        _ => None,
    }
    .unwrap_or_else(|| top.clone());
    Ok((top, main, common))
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

fn sibling(root: &Path) -> io::Result<PathBuf> {
    folder(root).ok_or_else(|| io::Error::other(t!("这里不是 git 仓库，开不了新 worktree")))
}

pub(super) fn options(from: &Path) -> io::Result<Reply> {
    let (_, root, _) = roots(from)?;
    let refs = git(
        from,
        [
            os("for-each-ref"),
            os("--format=%(refname:strip=2)"),
            os("refs/heads/"),
        ],
    )
    .map_err(io::Error::other)?;
    Ok(Reply::WorktreeOptions {
        folder: sibling(&root)?.to_string_lossy().into_owned(),
        branches: refs.lines().map(str::to_owned).collect(),
    })
}

/// Makes it and returns its path; on failure leaves no folder, branch or registration.
pub(super) fn make(from: &str, name: &str, base: Option<&str>) -> io::Result<String> {
    make_checked(Path::new(from), name, base, None, || Ok(()))
}

/// The phone may choose a source only inside the named space. A linked checkout
/// or separate Git directory can put the repository it writes in another space.
pub(super) fn make_in_space(
    from: &str,
    name: &str,
    space: &str,
    authorize: impl FnOnce() -> io::Result<()>,
) -> io::Result<String> {
    let denied = || io::Error::other(t!("新 worktree 的 Git 仓库必须在所选空间内"));
    let from = Path::new(from);
    let space = Path::new(space);
    if !from.is_absolute() || !space.is_absolute() {
        return Err(denied());
    }
    let from = canonical(from).map_err(|_| denied())?;
    let space = canonical(space).map_err(|_| denied())?;
    if !from.is_dir() || !from.starts_with(&space) {
        return Err(denied());
    }
    make_checked(&from, name, None, Some(&space), authorize)
}

fn make_checked(
    from: &Path,
    name: &str,
    base: Option<&str>,
    space: Option<&Path>,
    authorize: impl FnOnce() -> io::Result<()>,
) -> io::Result<String> {
    let _one = lock(&ONE)?;
    let (top, root, common) = roots(from)?;
    let root = if let Some(space) = space {
        let inside = |path: &Path| canonical(path).is_ok_and(|path| path.starts_with(space));
        canonical(&root)
            .ok()
            .filter(|root| root.starts_with(space) && inside(&top) && inside(&common))
            .ok_or_else(|| io::Error::other(t!("新 worktree 的 Git 仓库必须在所选空间内")))?
    } else {
        root
    };
    let home = sibling(&root)?;
    // Resolve only an exact local ref. A branch removed while the dialog was open must fail.
    let start = match base {
        Some(branch) => git(
            from,
            [
                os("show-ref"),
                os("--verify"),
                os("--hash"),
                os(&format!("refs/heads/{branch}")),
            ],
        )
        .map_err(io::Error::other)?,
        None => "HEAD".to_owned(),
    };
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
    authorize()?;
    let added = git(
        from,
        [
            os("worktree"),
            os("add"),
            os("-b"),
            os(&branch),
            path.as_os_str(),
            os(&start),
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
        let made = PathBuf::from(make(repo.to_str().unwrap(), "Fix login", None).unwrap());
        assert_eq!(made, base.join("app.worktrees/fix-login"));
        assert_eq!(std::fs::read_to_string(made.join("a.txt")).unwrap(), "one");
        assert!(branch_exists(&repo, "fibo/fix-login"));
        // A second with the same name gets the next one; nothing is reused.
        let again = PathBuf::from(make(made.to_str().unwrap(), "Fix login", None).unwrap());
        assert_eq!(again, base.join("app.worktrees/fix-login-2"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn selected_branch_starts_at_its_own_commit() {
        let (base, repo) = repo("branch");
        run(&repo, &["branch", "release/one"]);
        std::fs::write(repo.join("a.txt"), "two").unwrap();
        run(&repo, &["commit", "-am", "two"]);
        let Reply::WorktreeOptions { folder, branches } = options(&repo).unwrap() else {
            panic!()
        };
        assert_eq!(Path::new(&folder), base.join("app.worktrees"));
        assert_eq!(branches, ["main", "release/one"]);
        let from = repo.to_str().unwrap();
        let made = make(from, "Fix Login", Some("release/one")).unwrap();
        assert_eq!(
            std::fs::read_to_string(Path::new(&made).join("a.txt")).unwrap(),
            "one"
        );
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "two");
        run(&repo, &["branch", "-d", "release/one"]);
        assert!(make(from, "gone", Some("release/one")).is_err());
        assert!(!branch_exists(&repo, "fibo/gone"));
        assert!(!base.join("app.worktrees/gone").exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn opening_from_an_older_checkout_keeps_it_in_place() {
        let (base, repo) = repo("sibling");
        let existing = base.join("app-worktrees/old");
        run(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "fibo/old",
                existing.to_str().unwrap(),
            ],
        );
        std::fs::write(existing.join("a.txt"), "pending").unwrap();
        let made = make(existing.to_str().unwrap(), "old", None).unwrap();
        assert_eq!(Path::new(&made), base.join("app.worktrees/old-2"));
        assert_eq!(
            std::fs::read_to_string(existing.join("a.txt")).unwrap(),
            "pending"
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_taken_branch_or_folder_is_skipped_not_overwritten() {
        let (base, repo) = repo("taken");
        run(&repo, &["branch", "fibo/x"]);
        std::fs::create_dir_all(base.join("app.worktrees/x-2")).unwrap();
        std::fs::write(base.join("app.worktrees/x-2/keep"), "mine").unwrap();
        let made = make(repo.to_str().unwrap(), "x", None).unwrap();
        assert!(made.ends_with("app.worktrees/x-3"));
        let kept = std::fs::read_to_string(base.join("app.worktrees/x-2/keep")).unwrap();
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
        assert!(make(repo.to_str().unwrap(), "broken", None).is_err());
        assert!(!base.join("app.worktrees").exists());
        assert!(!branch_exists(&repo, "fibo/broken"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn outside_a_repository_it_says_so() {
        let dir = std::env::temp_dir().join(format!("fibo-new-wt-none-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let error = make(dir.to_str().unwrap(), "x", None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("git"), "{error}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
