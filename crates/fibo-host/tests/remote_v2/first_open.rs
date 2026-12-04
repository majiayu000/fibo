use super::common::{scratch, Host, Remote};
use fibo_core::protocol::{read_frame, write_frame, Reply, Request};
use serde_json::json;
use std::fs;
use std::os::unix::{
    fs::PermissionsExt,
    net::{UnixListener, UnixStream},
};
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::Duration;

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
    use fibo_core::model::{Edit, Space};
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
