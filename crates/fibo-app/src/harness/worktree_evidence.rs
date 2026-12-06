use super::*;

// #600: a space in a git repository offers 「在新 worktree 里」 on its empty tab; turned on,
// two new terminals each start in their own new worktree on their own `fibo/` branch, beside
// the repository. The repository is made here under the scene's HOME.
pub(super) fn start(
    handle: Option<WindowHandle<workbench::Workbench>>,
    evidence: Option<PathBuf>,
    cx: &mut App,
) -> bool {
    let (Some(handle), Some(directory)) = (handle, evidence) else {
        return false;
    };
    if std::env::var_os("MOORING_WORKTREE_EVIDENCE").is_none() {
        return false;
    }
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let repo = home.join("code/app");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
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
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README"), "app\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    let repo = std::fs::canonicalize(&repo).unwrap();
    cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        let wait = move |s: u64| executor.timer(Duration::from_millis(s));
        wait(2000).await;
        std::fs::create_dir_all(&directory).unwrap();
        let shot = |name: &str, cx: &mut gpui::AsyncApp| {
            cx.update_window(handle.into(), |_, w, a| {
                w.refresh();
                w.draw(a).clear(a);
                w.render_to_image()
                    .unwrap()
                    .save(directory.join(format!("{name}.png")))
                    .unwrap();
            })
            .unwrap();
        };
        let dir = repo.to_string_lossy().into_owned();
        handle
            .update(cx, |v, _, cx| v.visual_add_space("app", &dir, cx))
            .unwrap();
        wait(800).await;
        handle
            .update(cx, |v, _, cx| v.visual_pick_space("app", cx))
            .unwrap();
        // A fresh install opens on the welcome page; the empty tab is behind it.
        handle
            .update(cx, |v, _, cx| v.visual_close_first_run(cx))
            .unwrap();
        // The branch is read in the background before the switch shows.
        let mut offered = false;
        for _ in 0..20 {
            wait(250).await;
            offered = handle
                .update(cx, |v, _, a| v.visual_worktree_offered(a))
                .unwrap();
            if offered {
                break;
            }
        }
        shot("0-switch-off", cx);
        assert!(offered, "a space in a git repository offers the switch");
        handle
            .update(cx, |v, _, cx| v.visual_worktree_toggle(cx))
            .unwrap();
        wait(300).await;
        shot("1-switch-on", cx);
        let mut made = Vec::new();
        for n in 0..2 {
            if n > 0 {
                handle.update(cx, |v, _, cx| v.visual_new_tab(cx)).unwrap();
                wait(800).await;
            }
            handle
                .update(cx, |v, _, cx| v.visual_start_from_empty_tab(cx))
                .unwrap();
            let mut cwd = String::new();
            for _ in 0..60 {
                wait(250).await;
                let (shown, error) = handle.update(cx, |v, _, _| v.visual_started_in()).unwrap();
                if let Some(error) = error {
                    eprintln!("worktree {n}: window error: {error}");
                }
                cwd = shown.unwrap_or_default();
                if cwd.contains("app-worktrees") {
                    break;
                }
            }
            shot(&format!("{}-terminal-{n}", n + 2), cx);
            let branch = std::process::Command::new("git")
                .args(["-C", &cwd, "branch", "--show-current"])
                .output()
                .unwrap();
            let branch = String::from_utf8_lossy(&branch.stdout).trim().to_owned();
            eprintln!("worktree {n}: cwd={cwd} branch={branch}");
            assert!(
                Path::new(&cwd).starts_with(repo.with_file_name("app-worktrees")),
                "terminal {n} starts beside the repository, not in it: {cwd}"
            );
            assert!(
                branch.starts_with("fibo/"),
                "on its own fibo/ branch: {branch}"
            );
            made.push((cwd, branch));
        }
        assert_ne!(made[0], made[1], "two sessions, two worktrees and branches");
        eprintln!("worktree evidence PASS: {made:?}");
        cx.update(|cx| cx.quit());
    })
    .detach();
    true
}
