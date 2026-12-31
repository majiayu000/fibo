use super::*;

#[test]
fn a_resume_waits_for_its_own_directory_instead_of_running_in_the_space() {
    let h = Host::start();
    h.setup();
    let root = h.root.canonicalize().unwrap();
    let folder = root.join("old worktree");
    let marker = root.join("actual-cwd");
    let script = format!(
        "pwd -P > {}; exec /bin/sleep 60",
        fibo_platform::shell::quote(marker.to_str().unwrap())
    );
    let mut request = h.launch("resume", &script);
    let Request::Launch { cwd, start, .. } = &mut request else {
        unreachable!()
    };
    *cwd = folder.to_str().unwrap().into();
    *start = Some(AgentStart::resuming(Agent::Claude, &ids::<1>()[0]));
    let ran_in = || {
        wait_for(&h, "the resume printed its working directory", |_| {
            fs::metadata(&marker).is_ok_and(|m| m.len() > 0)
        });
        PathBuf::from(fs::read_to_string(&marker).unwrap().trim_end())
    };

    match h.call(request.clone()) {
        Ok(_) => panic!("resume ran in {:?} while {folder:?} was gone", ran_in()),
        Err(e) => assert!(e.to_string().contains("这段对话的目录已经不在了"), "{e}"),
    }
    assert!(h.workspace().terminals.is_empty());
    fs::create_dir(&folder).unwrap();
    h.call(request.clone()).unwrap();
    assert_eq!(ran_in(), folder);
    // Retrying this same launch must still return its receipt after a move.
    fs::rename(folder, root.join("moved")).unwrap();
    h.call(request).unwrap();
    assert_eq!(h.workspace().terminals.len(), 1);
    h.call(Request::Stop {
        id: "resume".into(),
    })
    .unwrap();
}

#[test]
fn worktree_cleanup_rechecks_merge_dirty_in_use_ignored_data_and_space_folders() {
    use std::path::Path;

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = fibo_core::git::command(dir)
            .args(args)
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim_end().into()
    }

    let h = Host::start();
    h.setup();
    let repo = h.root.canonicalize().unwrap().join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    fs::write(repo.join(".gitignore"), "/target/\n/.private/\n").unwrap();
    git(&repo, &["add", ".gitignore"]);
    git(
        &repo,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--no-gpg-sign",
            "-m",
            "fixture",
        ],
    );
    let merged = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["update-ref", "refs/remotes/origin/main", &merged]);
    git(
        &repo,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    let tree = |name: &str| {
        let path = repo.with_file_name(name);
        git(
            &repo,
            &["worktree", "add", "-b", name, path.to_str().unwrap()],
        );
        path
    };
    let cache = tree("cache");
    let spaced = repo.with_file_name("cache with spaces");
    git(
        &repo,
        &[
            "worktree",
            "move",
            cache.to_str().unwrap(),
            spaced.to_str().unwrap(),
        ],
    );
    let cache = spaced;
    let whole = tree("whole");
    let dirty = tree("dirty");
    let active = tree("active");
    let external = tree("external-process");
    let ignored = tree("ignored");
    let named = tree("named");
    let unmerged = tree("unmerged");
    let cache_target = cache.join("target");
    fs::create_dir(&cache_target).unwrap();
    fs::write(
        cache_target.join("CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )
    .unwrap();
    fs::write(cache_target.join("build"), vec![5; 65_536]).unwrap();
    fs::write(dirty.join("untracked"), "keep").unwrap();
    fs::create_dir(ignored.join(".private")).unwrap();
    fs::write(ignored.join(".private/key"), "keep").unwrap();
    git(
        &unmerged,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--no-gpg-sign",
            "--allow-empty",
            "-m",
            "not merged",
        ],
    );

    for (id, path) in [("repo", &repo), ("named", &named)] {
        h.call(Request::Edit {
            request: None,
            edit: Edit::AddSpace(Space {
                id: id.into(),
                name: id.into(),
                cwd: path.to_str().unwrap().into(),
            }),
        })
        .unwrap();
    }
    let mut launch = h.launch("active", "exec /bin/sleep 60");
    if let Request::Launch { cwd, .. } = &mut launch {
        *cwd = active.to_str().unwrap().into();
    }
    h.call(launch).unwrap();

    let outside = Command::new("/bin/sleep")
        .arg("60")
        .current_dir(&external)
        .spawn_tied()
        .unwrap();

    let Reply::ReclaimableWorktrees(rows) = h.call(Request::ScanWorktrees).unwrap() else {
        panic!("missing worktree list")
    };
    let row = |path: &Path| rows.iter().find(|w| Path::new(&w.path) == path);
    assert!(
        row(&active).is_none()
            && row(&external).is_none()
            && row(&dirty).is_none()
            && row(&unmerged).is_none()
    );
    let cache_row = row(&cache).unwrap();
    let du = Command::new("/usr/bin/du")
        .args(["-skx"])
        .arg(&cache_target)
        .output()
        .unwrap();
    let kib = String::from_utf8(du.stdout)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    assert_eq!(cache_row.target_bytes, Some(kib * 1024));
    assert!(cache_row.total_bytes >= kib * 1024);
    assert_eq!(row(&named).unwrap().space.as_deref(), Some("named"));
    assert!(!row(&named).unwrap().can_remove);
    assert!(!row(&ignored).unwrap().can_remove);

    let reclaim = |path: &Path, entire| {
        h.call(Request::ReclaimWorktree {
            path: path.to_str().unwrap().into(),
            head: merged.clone(),
            entire,
        })
    };
    fs::write(cache.join("new work"), "keep").unwrap();
    assert!(reclaim(&cache, false).is_err() && cache_target.exists());
    fs::remove_file(cache.join("new work")).unwrap();
    assert!(reclaim(&ignored, true).is_err() && ignored.join(".private/key").exists());
    assert!(reclaim(&named, true).is_err() && named.exists());
    assert!(reclaim(&active, true).is_err() && active.exists());
    assert!(matches!(reclaim(&cache, false).unwrap(), Reply::Ok));
    assert!(cache.join(".git").is_file() && !cache_target.exists());
    assert!(matches!(reclaim(&whole, true).unwrap(), Reply::Ok));
    assert!(!whole.exists());
    assert!(!git(&repo, &["worktree", "list", "--porcelain"]).contains(whole.to_str().unwrap()));
    // A plain shell can still start in the space after its old working directory is gone.
    let mut resume = h.launch("old-cwd", "exec /bin/sleep 60");
    if let Request::Launch { cwd, space, .. } = &mut resume {
        *cwd = whole.to_str().unwrap().into();
        *space = "repo".into();
    }
    let Reply::Workspace(resumed) = h.call(resume).unwrap() else {
        panic!("missing resumed workspace")
    };
    let terminal = resumed
        .terminals
        .iter()
        .find(|t| t.id == "old-cwd")
        .unwrap();
    assert_eq!(resumed.terminal_cwd(terminal), repo.to_str().unwrap());
    h.call(Request::Stop {
        id: "old-cwd".into(),
    })
    .unwrap();
    drop(outside);
    h.call(Request::Stop {
        id: "active".into(),
    })
    .unwrap();
}

/// A bare main repository (`git clone --bare` plus worktrees): git refuses to run inside
/// it under `safe.bareRepository=explicit`, so removal must run from the worktree.
#[test]
fn worktree_cleanup_removes_a_worktree_of_a_bare_repository() {
    use std::path::Path;

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = fibo_core::git::command(dir)
            .args(args)
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim_end().into()
    }

    let h = Host::start();
    h.setup();
    let root = h.root.canonicalize().unwrap();
    let source = root.join("source");
    fs::create_dir(&source).unwrap();
    git(&source, &["init", "-b", "main"]);
    git(
        &source,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--no-gpg-sign",
            "--allow-empty",
            "-m",
            "fixture",
        ],
    );
    let merged = git(&source, &["rev-parse", "HEAD"]);
    let bare = root.join("bare.git");
    git(
        &root,
        &[
            "clone",
            "--bare",
            "-q",
            source.to_str().unwrap(),
            "bare.git",
        ],
    );
    let in_bare = |args: &[&str]| {
        let mut all = vec!["--git-dir", bare.to_str().unwrap()];
        all.extend_from_slice(args);
        git(&root, &all)
    };
    in_bare(&["update-ref", "refs/remotes/origin/main", &merged]);
    in_bare(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ]);
    let tree = root.join("feature");
    in_bare(&["worktree", "add", "-b", "feature", tree.to_str().unwrap()]);
    // The scan finds the repository through a space on another of its worktrees.
    let anchor = root.join("anchor");
    in_bare(&["worktree", "add", "-b", "anchor", anchor.to_str().unwrap()]);
    h.call(Request::Edit {
        request: None,
        edit: Edit::AddSpace(Space {
            id: "anchor".into(),
            name: "anchor".into(),
            cwd: anchor.to_str().unwrap().into(),
        }),
    })
    .unwrap();

    let Reply::ReclaimableWorktrees(rows) = h.call(Request::ScanWorktrees).unwrap() else {
        panic!("missing worktree list")
    };
    let row = rows
        .iter()
        .find(|w| Path::new(&w.path) == tree)
        .unwrap_or_else(|| panic!("bare repository's worktree not listed: {rows:?}"));
    assert!(row.can_remove);
    let reply = h.call(Request::ReclaimWorktree {
        path: tree.to_str().unwrap().into(),
        head: merged.clone(),
        entire: true,
    });
    assert!(matches!(reply, Ok(Reply::Ok)), "{reply:?}");
    assert!(!tree.exists());
    assert!(!in_bare(&["worktree", "list", "--porcelain"]).contains(tree.to_str().unwrap()));
}

/// A squash merge leaves no ancestry: only a merged pull request whose head is exactly this
/// worktree's HEAD proves it, and only a scan asks for one. The `gh` here is a script.
#[test]
fn worktree_cleanup_takes_a_squash_merge_only_from_a_pull_request_with_this_very_head() {
    use std::path::Path;

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = fibo_core::git::command(dir)
            .args(["-c", "user.name=Fixture"])
            .args(["-c", "user.email=fixture@example.invalid"])
            .args(args)
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim_end().into()
    }
    fn commit(dir: &Path, name: &str) -> String {
        fs::write(dir.join(name), name).unwrap();
        git(dir, &["add", "--", name]);
        git(dir, &["commit", "--no-gpg-sign", "-m", name]);
        git(dir, &["rev-parse", "HEAD"])
    }

    let h = Host::start_with_own_config();
    h.setup();
    let root = h.root.canonicalize().unwrap();
    let repo = root.join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    let base = commit(&repo, "base");
    git(&repo, &["update-ref", "refs/remotes/origin/main", &base]);
    git(
        &repo,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    let url = "git@github.com:example/project.git";
    git(&repo, &["remote", "add", "origin", url]);
    let tree = |name: &str| {
        let path = root.join(name);
        git(
            &repo,
            &["worktree", "add", "-b", name, path.to_str().unwrap()],
        );
        let head = commit(&path, name);
        (path, head)
    };
    let (squashed, squashed_head) = tree("squashed");
    let (later, later_head) = tree("moves-later");
    let (ahead, ahead_pr) = tree("ahead-of-its-pr");
    commit(&ahead, "one more");
    let (forked, forked_head) = tree("from-a-fork");
    let (stacked, stacked_head) = tree("into-another-branch");
    let (dirty, dirty_head) = tree("dirty");
    fs::write(dirty.join("untracked"), "keep").unwrap();
    let (open, _) = tree("not-merged");
    h.call(Request::Edit {
        request: None,
        edit: Edit::AddSpace(Space {
            id: "repo".into(),
            name: "repo".into(),
            cwd: repo.to_str().unwrap().into(),
        }),
    })
    .unwrap();

    let pr = |head: &str, into: &str, fork: bool| {
        serde_json::json!({
            "state": "MERGED", "headRefOid": head, "baseRefName": into, "isCrossRepository": fork
        })
    };
    let answer = root.join("answer.json");
    let merged = serde_json::json!([
        pr(&squashed_head, "main", false),
        pr(&later_head, "main", false),
        pr(&ahead_pr, "main", false),
        pr(&forked_head, "main", true),
        pr(&stacked_head, "feature", false),
        pr(&dirty_head, "main", false),
    ]);
    fs::write(&answer, merged.to_string()).unwrap();
    let (calls, mode) = (root.join("calls"), root.join("mode"));
    fs::create_dir(root.join("bin")).unwrap();
    let gh = root.join("bin/gh");
    fibo_platform::test_program::write(
        &gh,
        format!(
            r#"#!/bin/sh
echo "$@" >> '{root}/calls'
case "$(cat '{root}/mode')" in
  signed-out) cat '{root}/answer.json'; echo 'gh auth login' >&2; exit 4 ;;
  malformed) echo 'not JSON'; exit 0 ;;
  hangs) echo $$ > '{root}/pid'; exec /bin/sleep 60 ;;
esac
cat '{root}/answer.json'
"#,
            root = root.display()
        ),
    );
    let scan = || {
        let Reply::ReclaimableWorktrees(rows) = h.call(Request::ScanWorktrees).unwrap() else {
            panic!("missing worktree list")
        };
        let mut found: Vec<_> = (rows.iter())
            .map(|w| (PathBuf::from(&w.path), w.can_remove))
            .collect();
        found.sort();
        found
    };
    let asked = || fs::read_to_string(&calls).map_or(0, |s| s.lines().count());
    let reclaim = |path: &Path, head: &str| {
        h.call(Request::ReclaimWorktree {
            path: path.to_str().unwrap().into(),
            head: head.into(),
            entire: true,
        })
    };

    // No scan proved it, and a deletion never asks GitHub itself.
    fs::write(&mode, "answers").unwrap();
    assert!(reclaim(&squashed, &squashed_head).is_err() && squashed.exists());
    assert_eq!(asked(), 0);
    // An answer that is not one is not a merge.
    for (n, broken) in ["signed-out", "malformed"].into_iter().enumerate() {
        fs::write(&mode, broken).unwrap();
        assert_eq!(scan(), [], "{broken}");
        assert_eq!(asked(), n + 1, "one question for a repository");
        assert!(reclaim(&squashed, &squashed_head).is_err() && squashed.exists());
    }
    // Closing the panel stops the `gh` it is waiting for.
    fs::write(&mode, "hangs").unwrap();
    let mut stream = UnixStream::connect(h.socket()).unwrap();
    send(&mut stream, CONTROL, &Request::Hello { major: MAJOR }).unwrap();
    receive::<Reply>(&mut stream).unwrap();
    send(&mut stream, CONTROL, &Request::ScanWorktrees).unwrap();
    let pid: u32 = wait_file(&root.join("pid")).trim().parse().unwrap();
    drop(stream);
    let until = Instant::now() + Duration::from_secs(5);
    while fibo_platform::inspect::name(pid).is_some_and(|n| n.contains("sleep")) {
        assert!(Instant::now() < until, "gh outlived the scan");
        std::thread::sleep(Duration::from_millis(20));
    }

    fs::write(&mode, "answers").unwrap();
    fs::remove_file(&calls).unwrap();
    assert_eq!(scan(), [(later.clone(), true), (squashed.clone(), true)]);
    let asked_for = fs::read_to_string(&calls).unwrap();
    assert_eq!(asked_for.lines().count(), 1, "{asked_for}");
    assert!(asked_for.contains("--repo github.com/example/project --state merged --base main"));

    // Work added after the scan: neither the head it showed nor the new one is removed.
    let newer = commit(&later, "after the scan");
    assert!(reclaim(&later, &later_head).is_err() && reclaim(&later, &newer).is_err());
    fs::write(squashed.join("new work"), "keep").unwrap();
    assert!(reclaim(&squashed, &squashed_head).is_err());
    fs::remove_file(squashed.join("new work")).unwrap();
    // The same commit in what is now another repository is not proven there.
    git(
        &repo,
        &[
            "remote",
            "set-url",
            "origin",
            "git@github.com:example/other.git",
        ],
    );
    assert!(reclaim(&squashed, &squashed_head).is_err() && squashed.exists());
    git(&repo, &["remote", "set-url", "origin", url]);
    let reply = reclaim(&squashed, &squashed_head);
    assert!(matches!(reply, Ok(Reply::Ok)), "{reply:?}");
    assert!(!squashed.exists());
    for kept in [&later, &ahead, &forked, &stacked, &dirty, &open] {
        assert!(kept.exists(), "{}", kept.display());
    }
    assert_eq!(asked(), 1, "deleting asked GitHub");
}
