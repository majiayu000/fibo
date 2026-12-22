use super::*;
use std::os::unix::{fs::PermissionsExt, net::UnixListener};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};

#[test]
fn simultaneous_runs_fill_the_same_side_tab_without_losing_a_task() {
    run_race(false);
}

#[test]
fn simultaneous_runs_keep_agent_room_in_an_existing_side_tab() {
    run_race(true);
}

fn run_race(existing_side: bool) {
    let host = Host::start();
    host.setup();
    host.call(host.launch("parent", "exec /bin/sh -i")).unwrap();
    host.call(Request::Edit {
        request: None,
        edit: Edit::CreateTab {
            tab: Tab {
                id: "main".into(),
                space: "s".into(),
                default_task: None,
                title: String::new(),
                layout: Some(Layout::Leaf("parent".into())),
            },
        },
    })
    .unwrap();

    let shell = host.root.join("fake-codex");
    fs::write(
        &shell,
        r#"#!/bin/sh
printf '› Ask Codex to do anything\n'
log="$(dirname "$0")/got-$MOORING_TERMINAL"
while IFS= read -r task; do
    printf '%s\n' "$task" >> "$log"
    stty size > "$log.size"
done
"#,
    )
    .unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();

    let run = |runtime: &Path, task: &str| {
        Command::new(env!("CARGO_BIN_EXE_fibo"))
            .args(["run", "--runtime"])
            .arg(runtime)
            .args([
                "codex",
                task,
                "--from",
                "parent",
                "--no-report",
                "--json",
                "--timeout",
                "20",
            ])
            .env("SHELL", &shell)
            .output()
    };
    let seed = existing_side.then(|| {
        let out = run(&host.root, "serial seed").unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(reply["tab"], "side~parent");
        reply["id"].as_str().unwrap().to_owned()
    });

    // Hold both first placement attempts before passing them to the real host.
    // Each client plans against the same layout even if the machine is slow.
    let proxy = host.root.join("p");
    fs::create_dir(&proxy).unwrap();
    let listener = UnixListener::bind(proxy.join("workbench.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let backend = host.socket();
    let gate = (Mutex::new(0), Condvar::new());
    let done = AtomicBool::new(false);
    let results = std::thread::scope(|scope| {
        let serving = scope.spawn(|| {
            std::thread::scope(|connections| {
                while !done.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((client, _)) => {
                            let backend = &backend;
                            let gate = &gate;
                            let seed = seed.as_deref();
                            connections
                                .spawn(move || forward(client, backend, gate, seed).unwrap());
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(e) => panic!("accept CLI connection: {e}"),
                    }
                }
            });
        });
        let left = scope.spawn(|| run(&proxy, "task from A"));
        let right = run(&proxy, "task from C");
        let left = left.join();
        done.store(true, Ordering::Release);
        serving.join().unwrap();
        [
            ("task from A", left.unwrap().unwrap()),
            ("task from C", right.unwrap()),
        ]
    });
    assert_eq!(*gate.0.lock().unwrap(), 2);

    let mut ids = Vec::new();
    let mut tabs = Vec::new();
    for (task, out) in results {
        assert!(
            out.status.success(),
            "{task}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        tabs.push(reply["tab"].as_str().unwrap().to_owned());
        let id = reply["id"].as_str().unwrap();
        let log = host.root.join(format!("got-{id}"));
        let size_log = log.with_extension("size");
        wait_for(&host, "the child PTY received its task", |_| {
            fs::read_to_string(&log).is_ok_and(|text| text == format!("{task}\n"))
                && fs::read_to_string(&size_log).is_ok_and(|size| !size.trim().is_empty())
        });
        let dimensions = fs::read_to_string(&size_log).unwrap();
        let size: Vec<u16> = dimensions
            .split_whitespace()
            .map(|s| s.parse().unwrap())
            .collect();
        assert!(size[0] >= 20 && size[1] >= 40, "{task}: {dimensions}");
        eprintln!("{task} arrived in {id} at {}x{}", size[1], size[0]);
        ids.push(id.to_owned());
    }
    ids.sort();
    assert_ne!(ids[0], ids[1]);
    let workspace = host.workspace();
    assert_eq!(workspace.tab_terminals("main"), ["parent"]);
    assert_eq!(
        workspace.terminals.len(),
        3 + usize::from(existing_side),
        "a launch left an extra terminal"
    );
    tabs.sort();
    if existing_side {
        assert_eq!(tabs, ["side~parent", "side~parent~2"]);
        assert_eq!(workspace.tab_terminals("side~parent")[0], seed.unwrap());
    } else {
        assert_eq!(tabs, ["side~parent", "side~parent"]);
        let mut placed = workspace.tab_terminals("side~parent");
        placed.sort();
        assert_eq!(placed, ids);
    }
}

fn cli_request(client: &mut UnixStream) -> io::Result<Request> {
    client.set_nonblocking(false)?;
    client.set_read_timeout(Some(Duration::from_secs(10)))?;
    let hello = receive::<Request>(client)?;
    if !matches!(hello, Request::Hello { major: MAJOR }) {
        return Err(io::Error::other("expected CLI hello"));
    }
    send(
        client,
        CONTROL,
        &Reply::Hello {
            major: MAJOR,
            instance: String::new(),
            build: Default::default(),
        },
    )?;
    receive(client)
}

fn forward(
    mut client: UnixStream,
    backend: &Path,
    gate: &(Mutex<usize>, Condvar),
    seed: Option<&str>,
) -> io::Result<()> {
    let request = cli_request(&mut client)?;
    let competing = match (&request, seed) {
        (
            Request::Edit {
                edit: Edit::CreateTab { tab },
                ..
            },
            None,
        ) => tab.id == "side~parent",
        (
            Request::Edit {
                edit: Edit::SplitPane { target, .. },
                ..
            },
            Some(seed),
        ) => target == seed,
        _ => false,
    };
    if competing {
        let mut arrived = gate.0.lock().unwrap();
        *arrived += 1;
        gate.1.notify_all();
        let (_arrived, result) = gate
            .1
            .wait_timeout_while(arrived, Duration::from_secs(10), |arrived| *arrived < 2)
            .unwrap();
        assert!(
            !result.timed_out(),
            "the second CLI did not choose the same placement"
        );
    }
    let reply = rpc(backend, &request).unwrap_or_else(|e| Reply::Error(e.to_string()));
    send(&mut client, CONTROL, &reply)
}

// Hold one reply back or refuse a later step without stopping a real terminal.
fn run_cli(
    args: &[&str],
    mut answer: impl FnMut(Request) -> Option<Reply>,
) -> Result<String, String> {
    let _fixture = FIXTURES.read().unwrap_or_else(|e| e.into_inner());
    let root = std::env::temp_dir().join(format!("kl-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir(&root).unwrap();
    let listener = UnixListener::bind(root.join("workbench.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let separator = args.iter().position(|&a| a == "--").unwrap_or(args.len());
    let mut child = Command::new(env!("CARGO_BIN_EXE_fibo"))
        .args(&args[..separator])
        .arg("--runtime")
        .arg(&root)
        .args(&args[separator..])
        .env("MOORING_TERMINAL", "pty-running")
        .env("FIBO_TERMINAL", "pty-running")
        .env_remove("CLAUDE_CODE_SESSION_KIND")
        .env("MOORING_LANG", "zh")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    while child.try_wait().unwrap().is_none() {
        match listener.accept() {
            Ok((mut client, _)) => {
                if let Some(reply) = answer(cli_request(&mut client).unwrap()) {
                    send(&mut client, CONTROL, &reply).unwrap();
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("accept CLI connection: {e}"),
        }
    }
    fs::remove_dir_all(root).unwrap();
    let out = child.wait_with_output().unwrap();
    if out.status.success() {
        Ok(String::from_utf8(out.stdout).unwrap())
    } else {
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        Err(String::from_utf8(out.stderr).unwrap())
    }
}

#[test]
fn todo_work_reports_the_created_id_when_assignment_fails() {
    let mut w = fibo_core::sample::every_state();
    let mut created = None;
    let err = run_cli(&["todo", "add", "Export", "--work", "--json"], |request| {
        Some(match request {
            Request::Workspace => Reply::Workspace(w.clone()),
            Request::Edit {
                edit: Edit::AssignTask { task, .. },
                ..
            } => {
                assert_eq!(created, task);
                Reply::Error("session disappeared".into())
            }
            Request::Edit { edit, .. } => {
                w.edit(edit).unwrap();
                created = Some(w.tasks.last().unwrap().id.clone());
                Reply::Workspace(w.clone())
            }
            other => panic!("unexpected request: {other:?}"),
        })
    })
    .unwrap_err();
    assert!(
        err.contains(&created.unwrap())
            && err.contains("--work")
            && err.contains("session disappeared"),
        "{err}"
    );
}

#[test]
fn todo_add_uses_its_receipt_for_the_short_id() {
    let mut w = fibo_core::sample::every_state();
    let initial = w.tasks.len();
    let shown = run_cli(&["todo", "add", "Export"], |request| {
        Some(match request {
            Request::Workspace if w.tasks.len() == initial => Reply::Workspace(w.clone()),
            Request::Workspace => Reply::Error("offline after add".into()),
            Request::Edit { edit, .. } => {
                w.edit(edit).unwrap();
                Reply::Workspace(w.clone())
            }
            other => panic!("unexpected request: {other:?}"),
        })
    })
    .unwrap();
    assert_eq!(shown.trim(), short_id(&w, &w.tasks[initial].id));
}

const SPLIT: &[&str] = &["split", "pty-running", "--tab", "--cwd", "/tmp"];

#[test]
fn split_preserves_a_direct_codex_task_even_when_its_prompt_scrolls_off_screen() {
    let prompt = "phone-walk 438 run touch in the test folder once";
    for (command, want) in [
        (
            vec![
                "/opt/bin/codex",
                "-a",
                "on-request",
                "-s",
                "read-only",
                prompt,
            ],
            Some(prompt),
        ),
        (vec!["codex", "--", prompt], Some(prompt)),
        (vec!["codex", "resume", "thread-id"], None),
        (vec!["codex", "-c", "key=private-value"], None),
        (vec!["echo", "codex", prompt], None),
        (vec!["codex -a on-request -- echo"], None),
    ] {
        let mut args = SPLIT.to_vec();
        args.push("--");
        args.extend(command);
        let mut sent = None;
        let result = run_cli(&args, |request| match request {
            Request::Workspace => Some(Reply::Workspace(fibo_core::sample::every_state())),
            Request::Launch { start, .. } => {
                sent = Some(start.map(|s| (s.agent, s.prompt)));
                None
            }
            other => panic!("unexpected request: {other:?}"),
        });
        assert_eq!(
            sent.unwrap_or_else(|| panic!("no launch {args:?}: {result:?}")),
            want.map(|p| (fibo_core::model::Agent::Codex, Some(p.to_owned()))),
            "{args:?}"
        );
    }
}

#[test]
fn lost_launch_reports_the_terminal_to_check() {
    let mut launched = None;
    let err = run_cli(SPLIT, |request| match request {
        Request::Workspace => Some(Reply::Workspace(fibo_core::sample::every_state())),
        Request::Launch { id, .. } => {
            launched = Some(id);
            None
        }
        other => panic!("unexpected request: {other:?}"),
    })
    .unwrap_err();
    assert!(
        err.contains(&launched.unwrap()) && err.contains("RPC receive reply"),
        "{err}"
    );
}

#[test]
fn lost_placement_and_failed_lookup_never_stop_the_new_terminal() {
    let w = fibo_core::sample::every_state();
    let mut launched = None;
    let mut placed = None;
    let err = run_cli(SPLIT, |request| {
        Some(match request {
            Request::Workspace if placed.is_none() => Reply::Workspace(w.clone()),
            Request::Launch { id, .. } => {
                launched = Some(id);
                Reply::Workspace(w.clone())
            }
            Request::Edit {
                request: Some(receipt),
                ..
            } => {
                assert_eq!(placed.get_or_insert(receipt.clone()), &receipt);
                return None;
            }
            Request::Workspace => Reply::Error("layout unavailable".into()),
            other => panic!("a placed terminal may still be live: {other:?}"),
        })
    })
    .unwrap_err();
    assert!(
        err.contains(&launched.unwrap())
            && err.contains("RPC receive reply")
            && err.contains("layout unavailable"),
        "{err}"
    );
}

#[test]
fn refused_placement_still_cleans_up_and_reports_any_stop_error() {
    let w = fibo_core::sample::every_state();
    let mut launched = None;
    let err = run_cli(SPLIT, |request| {
        Some(match request {
            Request::Workspace => Reply::Workspace(w.clone()),
            Request::Launch { id, .. } => {
                launched = Some(id);
                Reply::Workspace(w.clone())
            }
            Request::Edit { .. } => Reply::Error("placement denied".into()),
            Request::Stop { id } => {
                assert_eq!(Some(id), launched);
                Reply::Error("could not stop".into())
            }
            other => panic!("unexpected request: {other:?}"),
        })
    })
    .unwrap_err();
    assert!(
        err.contains(&launched.unwrap())
            && err.contains("placement denied")
            && err.contains("could not stop"),
        "{err}"
    );
}

// An older host can have placed the terminal before the next host refuses
// to replay its unverified receipt. Neither a new tab nor a stop is safe.
#[test]
fn a_refused_replay_never_moves_or_stops_a_placed_terminal() {
    for readable in [true, false] {
        let mut w = fibo_core::sample::every_state();
        let mut launched = None;
        let mut placed = false;
        let err = run_cli(SPLIT, |request| {
            Some(match request {
                Request::Workspace if placed && !readable => {
                    Reply::Error("layout unavailable".into())
                }
                Request::Workspace => Reply::Workspace(w.clone()),
                Request::Launch { id, .. } => {
                    let mut terminal = w.terminals[0].clone();
                    terminal.id = id.clone();
                    w.terminals.push(terminal);
                    launched = Some(id);
                    Reply::Workspace(w.clone())
                }
                Request::Edit { edit, .. } if !placed => {
                    w.edit(edit).unwrap();
                    placed = true;
                    Reply::Error("unverified receipt".into())
                }
                Request::SplitRoom { .. } => Reply::Size {
                    cols: 100,
                    rows: 30,
                },
                other => panic!("a placed terminal may still be live: {other:?}"),
            })
        })
        .unwrap_err();
        assert!(
            err.contains(&launched.unwrap()) && err.contains("unverified receipt"),
            "{err}"
        );
        assert!(readable || err.contains("layout unavailable"), "{err}");
    }
}
