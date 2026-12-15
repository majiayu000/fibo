use super::common::{git, scratch, Host, Remote};
use fibo_core::model::{Edit, Space};
use fibo_core::protocol::{read_frame, write_frame, Reply, Request};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::{
    fs::PermissionsExt,
    net::{UnixListener, UnixStream},
};
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn await_worktree(remote: &mut Remote, request: &Value) -> Value {
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        let reply = remote.ask(request.clone());
        if reply["ok"]["pending"] != true {
            return reply;
        }
        assert!(Instant::now() < deadline, "worktree receipt did not settle");
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn concurrent_first_opens_share_one_space_and_replay_the_same_tab() {
    for (first, second) in [("first", "second"), ("replay", "replay")] {
        let h = Host::start_empty(|_| ());
        assert!(h.workspace().spaces.is_empty());
        let cwd = scratch(&h, "first-project");
        let runtime = scratch(&h, "p");
        let shell = runtime.join("fixture-shell");
        fs::write(&shell, "#!/bin/sh\nexec sleep 60\n").unwrap();
        fs::set_permissions(&shell, fs::Permissions::from_mode(0o700)).unwrap();
        let listener = UnixListener::bind(runtime.join("workbench.sock")).unwrap();
        listener.set_nonblocking(true).unwrap();
        let host = h.socket();
        let arrived = (Mutex::new(0), Condvar::new());

        let replies = thread::scope(|scope| {
            let (done, stop) = std::sync::mpsc::channel();
            let host = &host;
            let arrived = &arrived;
            let proxy = scope.spawn(move || {
                thread::scope(|connections| loop {
                    match listener.accept() {
                        Ok((client, _)) => {
                            connections.spawn(move || forward(client, host, arrived));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            if stop.recv_timeout(Duration::from_millis(5)).is_ok() {
                                break;
                            }
                        }
                        Err(e) => panic!("fixture accept: {e}"),
                    }
                });
            });
            let open = |client, request| {
                let mut peer = Remote::open_at(&runtime, client, None, &[("SHELL", &shell)]);
                peer.ask(json!({ "op": "open", "cwd": cwd, "request": request }))
            };
            let second_client = if first == second {
                "phone-1"
            } else {
                "phone-2"
            };
            let a = scope.spawn(move || open("phone-1", first));
            let b = scope.spawn(move || open(second_client, second));
            let (a, b) = (a.join(), b.join());
            done.send(()).unwrap();
            proxy.join().unwrap();
            [a.unwrap(), b.unwrap()]
        });

        let w = h.workspace();
        assert_eq!(w.spaces.len(), 1, "{replies:?}, spaces: {:?}", w.spaces);
        assert_eq!(w.spaces[0].cwd, cwd.to_string_lossy());
        assert_eq!(w.spaces[0].name, "first-project");
        for reply in &replies {
            let opened = &reply["ok"];
            assert_eq!(opened["space"], w.spaces[0].id, "{reply}");
            let terminal = opened["terminal"].as_str().unwrap();
            assert_eq!(w.terminal_tab(terminal).unwrap().id, opened["tab"]);
        }
        assert_eq!(replies[0]["ok"] == replies[1]["ok"], first == second);
        assert_eq!(w.tabs.len(), if first == second { 1 } else { 2 });
        eprintln!(
            "two empty snapshots: requests {first}, {second}; {} space, {} tabs; {replies:?}",
            w.spaces.len(),
            w.tabs.len()
        );
    }
}

#[test]
fn phone_worktree_open_replays_once_and_stays_in_the_selected_space() {
    let h = Host::start_empty(|_| ());
    let repo = scratch(&h, "repository");
    git(&repo, &["init", "-q"]);
    let hooks = scratch(&h, "empty-hooks");
    git(
        &repo,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    fs::write(repo.join("source.txt"), "initial checkout\n").unwrap();
    git(&repo, &["add", "source.txt"]);
    git(&repo, &["commit", "-q", "-m", "initial"]);
    let subdir = repo.join("subdir");
    fs::create_dir(&subdir).unwrap();
    let outside = scratch(&h, "outside");
    let linked = repo.join("linked");
    std::os::unix::fs::symlink(&outside, &linked).unwrap();
    let linked_space = scratch(&h, "linked-space");
    let linked_checkout = linked_space.join("checkout");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "review",
            linked_checkout.to_str().unwrap(),
        ],
    );
    let separate_checkout = scratch(&h, "separate-checkout");
    let separate_metadata = h.root.join("separate-metadata");
    git(
        &separate_checkout,
        &[
            "init",
            "-q",
            "--separate-git-dir",
            separate_metadata.to_str().unwrap(),
        ],
    );
    fs::write(separate_checkout.join("source.txt"), "separate metadata\n").unwrap();
    git(&separate_checkout, &["add", "source.txt"]);
    git(&separate_checkout, &["commit", "-q", "-m", "initial"]);
    for (id, dir) in [
        ("repo", &repo),
        ("too-narrow", &subdir),
        ("linked-space", &linked_space),
        ("separate-git", &separate_checkout),
    ] {
        h.call(Request::Edit {
            request: None,
            edit: Edit::AddSpace(Space {
                id: id.to_owned(),
                name: id.to_owned(),
                cwd: dir.to_string_lossy().into_owned(),
            }),
        })
        .unwrap();
    }
    let shell = h.root.join("fixture-shell");
    fs::write(
        &shell,
        "#!/bin/sh\nhere=$(pwd -P)\nprintf 'CWD %s\\n' \"${here##*/}\"\nexec sleep 60\n",
    )
    .unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o700)).unwrap();
    let env = [("SHELL", shell.as_path())];
    let mut full = Remote::open(&h, None, &env);
    let mut view = Remote::open(&h, Some("view"), &env);
    assert!(full.ops().iter().any(|op| op == "openworktree"));
    assert!(!view.ops().iter().any(|op| op == "openworktree"));
    let open = |space: &str, cwd: &std::path::Path, request: &str| {
        json!({
            "op": "open", "space": space, "cwd": cwd, "agent": "claude",
            "prompt": "Isolated task", "request": request, "worktree": true
        })
    };
    assert!(view
        .error(open("repo", &repo, "role"))
        .contains("不能 open"));
    assert!(full
        .error(open("deleted", &repo, "stale"))
        .contains("空间已经不在"));
    for (id, space, cwd) in [
        ("outside", "repo", &outside),
        ("symlink", "repo", &linked),
        ("ancestor", "too-narrow", &subdir),
        ("linked-checkout", "linked-space", &linked_checkout),
        ("separate-metadata", "separate-git", &separate_checkout),
    ] {
        assert!(full
            .error(open(space, cwd, id))
            .contains("必须在所选空间内"));
    }
    let siblings = fs::canonicalize(&h.root)
        .unwrap()
        .join("repository.worktrees");
    assert!(!siblings.exists());
    assert!(!repo.join(".git/refs/heads/fibo").exists());
    assert!(!h.root.join("separate-checkout.worktrees").exists());
    assert!(!separate_metadata.join("worktrees").exists());
    assert!(!separate_metadata.join("refs/heads/fibo").exists());
    assert!(h.workspace().terminals.is_empty());
    eprintln!("worktree open refused lower role, removed space and checkout or Git metadata outside the selected space before any new branch was written");

    let hook = hooks.join("post-checkout");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
    let attempted = open("repo", &repo, "git-failed-after-start");
    let interrupted = json!({ "interrupted": true });
    assert_eq!(await_worktree(&mut full, &attempted)["ok"], interrupted);

    fs::write(&hook, "#!/bin/sh\nsleep 11\n").unwrap();
    assert_eq!(full.ok(attempted), interrupted);
    assert!(!siblings.exists());
    assert!(!repo.join(".git/refs/heads/fibo/isolated-task").exists());
    assert!(h.workspace().terminals.is_empty());
    let request = open("repo", &repo, "once");
    let began = Instant::now();
    // The original command's IPC wait expires, then this bridge disconnects.
    // A new bridge must recover the same receipt once Git and the PTY are ready.
    let mut original = Remote::open(&h, None, &env);
    assert_eq!(original.ok(request.clone()), json!({ "pending": true }));
    assert!(began.elapsed() < Duration::from_secs(10));
    drop(original);
    let mut replay = Remote::open(&h, None, &env);
    let opened = thread::scope(|scope| {
        let a = scope.spawn(|| await_worktree(&mut full, &request)["ok"].clone());
        let b = scope.spawn(|| await_worktree(&mut replay, &request)["ok"].clone());
        let a = a.join().unwrap();
        assert_eq!(a, b.join().unwrap());
        a
    });
    assert!(began.elapsed() >= Duration::from_secs(10));
    fs::remove_file(hook).unwrap();
    let terminal = opened["terminal"].as_str().unwrap();
    let cwd = siblings.join("isolated-task");
    let workspace = h.workspace();
    let started = workspace
        .terminals
        .iter()
        .find(|t| t.id == terminal)
        .unwrap();
    assert_eq!(opened["space"], "repo");
    assert_eq!(started.cwd, cwd.to_string_lossy());
    assert_eq!(workspace.terminal_tab(terminal).unwrap().space, "repo");
    h.wait_screen(terminal, "CWD isolated-task");
    git(
        &cwd,
        &["show-ref", "--verify", "refs/heads/fibo/isolated-task"],
    );
    assert_eq!(fs::read_dir(&siblings).unwrap().count(), 1);
    eprintln!("a Git checkout beyond both former deadlines returned pending across bridge restart, then one Worktree and PTY receipt");

    let mut different = request;
    different["worktree"] = json!(false);
    assert!(full.error(different).contains("different arguments"));
    let ordinary = full.ok(json!({
        "op": "open", "space": "repo", "cwd": repo, "agent": "claude", "request": "ordinary"
    }));
    let ordinary_id = ordinary["terminal"].as_str().unwrap();
    assert!(h
        .workspace()
        .terminals
        .iter()
        .any(|t| t.id == ordinary_id && t.cwd == repo.to_string_lossy()));
    assert_eq!(fs::read_dir(&siblings).unwrap().count(), 1);
    let local = h
        .call(Request::NewWorktree {
            base: None,
            from: linked_checkout.to_string_lossy().into_owned(),
            name: "local continuation".into(),
        })
        .unwrap();
    let Reply::Text(path) = local else {
        panic!("{local:?}")
    };
    assert_eq!(
        fs::canonicalize(path).unwrap(),
        siblings.join("local-continuation")
    );
}

#[test]
fn a_slow_worktree_checkout_does_not_block_ordinary_launch_or_cleanup() {
    use fibo_core::model::shell_quote;
    use std::sync::mpsc;

    let h = Host::start_empty(|_| ());
    let fixture_repo = |id: &str| {
        let repo = fs::canonicalize(scratch(&h, id)).unwrap();
        git(&repo, &["init", "-q"]);
        fs::write(repo.join("source.txt"), "fixture\n").unwrap();
        git(&repo, &["add", "source.txt"]);
        git(&repo, &["commit", "-q", "-m", "initial"]);
        h.call(Request::Edit {
            request: None,
            edit: Edit::AddSpace(Space {
                id: id.into(),
                name: id.into(),
                cwd: repo.to_string_lossy().into_owned(),
            }),
        })
        .unwrap();
        repo
    };
    let repo = fixture_repo("slow");
    let clean_repo = fixture_repo("cleanup");
    git(
        &clean_repo,
        &["update-ref", "refs/remotes/origin/HEAD", "HEAD"],
    );
    let head = std::process::Command::new("git")
        .arg("-C")
        .arg(&clean_repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(head.status.success());
    let head = String::from_utf8(head.stdout).unwrap().trim().to_owned();
    let disposable = clean_repo.with_file_name("disposable");
    git(
        &clean_repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "disposable",
            disposable.to_str().unwrap(),
        ],
    );

    let hooks = scratch(&h, "slow-hooks");
    let (ready, release) = (
        h.root.join("git-hook-ready"),
        h.root.join("git-hook-release"),
    );
    let hook = hooks.join("post-checkout");
    fs::write(&hook, format!(
        "#!/bin/sh\n: > {ready}\ni=0\nwhile [ ! -f {release} ] && [ \"$i\" -lt 400 ]; do sleep 0.05; i=$((i + 1)); done\ntest -f {release}\n",
        ready = shell_quote(ready.to_str().unwrap()),
        release = shell_quote(release.to_str().unwrap()),
    )).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
    git(
        &repo,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    let shell = h.root.join("fixture-shell");
    fs::write(&shell, "#!/bin/sh\necho ORDINARY-PTY\nexec sleep 60\n").unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o700)).unwrap();
    let env = [("SHELL", shell.as_path())];
    let request = json!({
        "op": "open", "space": "slow", "cwd": repo, "agent": "claude",
        "request": "slow-git", "worktree": true, "prompt": "Slow checkout"
    });
    let interrupted = thread::scope(|scope| {
        let opening = scope.spawn(|| {
            let reply = await_worktree(&mut Remote::open(&h, None, &env), &request);
            assert_eq!(reply["ok"]["interrupted"], true, "{reply}");
            reply["ok"].clone()
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        while !ready.exists() {
            assert!(Instant::now() < deadline, "test Git hook did not start");
            thread::sleep(Duration::from_millis(10));
        }
        let (send, completed) = mpsc::channel();
        let disposable = &disposable;
        let h = &h;
        scope.spawn(move || {
            let tab = Remote::open(h, None, &env).ok(json!({
                "op": "open", "space": "cleanup", "cwd": clean_repo, "request": "plain-open"
            }));
            h.wait_screen(tab["terminal"].as_str().unwrap(), "ORDINARY-PTY");
            assert!(matches!(
                h.call(Request::ReclaimWorktree {
                    path: disposable.to_string_lossy().into_owned(),
                    head,
                    entire: true,
                }),
                Ok(Reply::Ok)
            ));
            h.call(Request::Edit {
                request: None,
                edit: Edit::RemoveSpace { id: "slow".into() },
            })
            .unwrap();
            send.send(()).unwrap();
        });
        let before_release = completed.recv_timeout(Duration::from_secs(8));
        fs::write(&release, "").unwrap();
        let interrupted = opening.join().unwrap();
        before_release.expect("ordinary launch or cleanup waited for the Git hook");
        interrupted
    });
    assert!(!disposable.exists());
    let retained = repo.with_file_name("slow.worktrees").join("slow-checkout");
    assert!(retained.is_dir());
    let error = interrupted["reason"].as_str().unwrap();
    assert!(
        error.contains(retained.to_str().unwrap()) && error.contains("这个空间已经不在了"),
        "{error}"
    );
    assert_eq!(h.workspace().terminals.len(), 1);
    let mut resumed = Remote::open(&h, None, &env);
    assert_eq!(resumed.ok(request.clone()), interrupted);
    let mut after_removal = request;
    after_removal["request"] = json!("after-removal");
    assert!(resumed.error(after_removal).contains("这个空间已经不在了"));
    assert_eq!(fs::read_dir(retained.parent().unwrap()).unwrap().count(), 1);
    assert_eq!(
        fs::read_dir(repo.join(".git/refs/heads/fibo"))
            .unwrap()
            .count(),
        1
    );
    eprintln!("ordinary PTY and separate worktree cleanup finished while Git waited; removed space blocked the new PTY, and a new bridge read the same retained path without another branch or worktree");
}

/// Hold both empty Workspace replies until the real Host has taken both snapshots.
fn forward(mut client: UnixStream, host: &std::path::Path, arrived: &(Mutex<usize>, Condvar)) {
    client.set_nonblocking(false).unwrap();
    let mut host = UnixStream::connect(host).unwrap();
    for stream in [&client, &host] {
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(15)))
            .unwrap();
    }
    for _ in 0..2 {
        let (kind, request) = read_frame(&mut client).unwrap();
        write_frame(&mut host, kind, &request).unwrap();
        let (kind, reply) = read_frame(&mut host).unwrap();
        if matches!(
            serde_json::from_slice(&request),
            Ok(Request::Workspace | Request::RemoteOpen { launch: None, .. })
        ) {
            let (count, ready) = arrived;
            let mut count = count.lock().unwrap();
            if *count < 2 {
                let Reply::Workspace(w) = serde_json::from_slice(&reply).unwrap() else {
                    panic!("expected a workspace reply");
                };
                assert!(w.spaces.is_empty());
                *count += 1;
                ready.notify_all();
                let (count, _) = ready
                    .wait_timeout_while(count, Duration::from_secs(8), |count| *count < 2)
                    .unwrap();
                assert_eq!(*count, 2, "only one bridge requested an empty snapshot");
            }
        }
        write_frame(&mut client, kind, &reply).unwrap();
    }
}

#[test]
fn remote_open_initializes_the_pty_with_the_destination_spaces_colors() {
    use fibo_core::scheme::{LaunchColors, Scheme, TermColors};

    let h = Host::start();
    let cwd = scratch(&h, "project");
    h.call(Request::Edit {
        request: None,
        edit: Edit::AddSpace(Space {
            id: "custom".into(),
            name: "Custom".into(),
            cwd: cwd.to_string_lossy().into_owned(),
        }),
    })
    .unwrap();
    let shell = h.root.join("palette-probe");
    fs::write(
        &shell,
        r#"#!/usr/bin/env python3
import os, select, tty

tty.setraw(0)
os.write(1, b"\x1b]11;?\x07")
answer = b""
while select.select([0], [], [], 0.3)[0]:
    answer += os.read(0, 1024)
os.write(1, b"\r\nPALETTE " + os.environ["COLORFGBG"].encode() + b" "
         + answer.hex().encode() + b" END\r\n")
"#,
    )
    .unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o700)).unwrap();
    let mut remote = Remote::open(&h, None, &[("SHELL", &shell)]);
    let mut open = |space: &str, request: &str, env: &str, osc: &[u8]| {
        let result = remote.ok(json!({
            "op": "open", "space": space, "cwd": cwd, "request": request
        }));
        let terminal = result["terminal"].as_str().unwrap();
        h.wait_screen(terminal, " END");
        let screen = h.screen(terminal);
        let hex: String = osc.iter().map(|byte| format!("{byte:02x}")).collect();
        let expected = format!("PALETTE {env} {hex} END");
        assert!(screen.contains(&expected), "{request}: {screen}");
        eprintln!("{request}: {expected}");
    };
    open(
        "s",
        "without-desktop",
        "15;0",
        b"\x1b]11;rgb:0e0e/0e0e/1111\x07",
    );

    let mut colors = LaunchColors {
        default: Scheme::Light.colors(),
        spaces: [(
            "custom".into(),
            TermColors::new(0xdfdfdf, 0x123456, None, [None; 16]),
        )]
        .into(),
    };
    colors.save(&h.root).unwrap();
    open("s", "light", "0;15", b"\x1b]11;rgb:ffff/ffff/ffff\x07");
    open(
        "custom",
        "custom-theme",
        "15;0",
        b"\x1b]11;rgb:1212/3434/5656\x07",
    );

    colors.default = Scheme::Slate.colors();
    colors.save(&h.root).unwrap();
    open(
        "s",
        "dark-after-switch",
        "15;0",
        b"\x1b]11;rgb:2121/2525/2c2c\x07",
    );
}
