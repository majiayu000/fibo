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

fn forward(
    mut client: UnixStream,
    backend: &Path,
    gate: &(Mutex<usize>, Condvar),
    seed: Option<&str>,
) -> io::Result<()> {
    client.set_nonblocking(false)?;

    client.set_read_timeout(Some(Duration::from_secs(10)))?;
    let hello = receive::<Request>(&mut client)?;
    if !matches!(hello, Request::Hello { major: MAJOR }) {
        return Err(io::Error::other("expected CLI hello"));
    }
    send(
        &mut client,
        CONTROL,
        &Reply::Hello {
            major: MAJOR,
            instance: String::new(),
            build: Default::default(),
        },
    )?;
    let request = receive::<Request>(&mut client)?;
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
