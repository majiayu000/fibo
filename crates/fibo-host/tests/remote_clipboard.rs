//! A program that copies in a terminal here reaches the window on another machine typing
//! into it (`Attach { clipboard }`), as text in a CLIPBOARD frame; a window that did not ask
//! (one before it, which would drop the connection on an unknown frame) never gets one.
//! macOS only: other hosts don't read their clipboard yet. Uses this Mac's real clipboard
//! and puts its text back after.
#![cfg(target_os = "macos")]
#[path = "support/tied.rs"]
mod tied;
use fibo_core::{model::*, protocol::*};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tied::SpawnTied;

fn rpc(socket: &Path, request: &Request) {
    let mut stream = UnixStream::connect(socket).unwrap();
    send(&mut stream, CONTROL, &Request::Hello { major: MAJOR }).unwrap();
    receive::<Reply>(&mut stream).unwrap();
    send(&mut stream, CONTROL, request).unwrap();
    receive::<Reply>(&mut stream).unwrap();
}

/// Starts `id` copying `text` once it reads a line, attaches as the writer and sends that
/// line; returns what the CLIPBOARD frames brought within a few seconds.
fn copied_through(socket: &Path, id: &str, text: &str, clipboard: bool) -> Vec<String> {
    let script = format!("read _; printf '%s' '{text}' | pbcopy; sleep 30");
    rpc(
        socket,
        &Request::Launch {
            id: id.into(),
            space: "s".into(),
            argv: vec!["/bin/sh".into(), "-c".into(), script],
            cwd: "/tmp".into(),
            cols: 80,
            rows: 24,
            scheme: Default::default(),
            colors: None,
            start: None,
        },
    );
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    send(&mut stream, CONTROL, &Request::Hello { major: MAJOR }).unwrap();
    receive::<Reply>(&mut stream).unwrap();
    let attach = Request::Attach {
        id: id.into(),
        takeover: true,
        watch: false,
        clipboard,
    };
    send(&mut stream, CONTROL, &attach).unwrap();
    assert!(matches!(
        receive::<Reply>(&mut stream).unwrap(),
        Reply::Attached { writable: true, .. }
    ));
    send_input(&mut stream, b"go\n", false).unwrap();
    let mut got = Vec::new();
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        match read_frame(&mut stream) {
            Ok((CLIPBOARD, bytes)) => got.push(String::from_utf8(bytes).unwrap()),
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => (),
            Err(e) => panic!("terminal stream: {e}"),
        }
        if !got.is_empty() {
            break;
        }
    }
    got
}

#[test]
fn a_copy_in_the_terminal_reaches_only_a_window_that_asked() {
    let before = Command::new("pbpaste").output().unwrap().stdout;
    let root = std::env::temp_dir().join(format!("kl-cb-{}", uuid::Uuid::new_v4().simple()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .unwrap();
    let _host = Command::new(env!("CARGO_BIN_EXE_fibo"))
        .args(["serve", "--runtime"])
        .arg(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn_tied()
        .unwrap();
    let socket = root.join("workbench.sock");
    let until = Instant::now() + Duration::from_secs(20);
    while !socket.exists() {
        assert!(Instant::now() < until, "host never listened");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(200));
    rpc(
        &socket,
        &Request::Edit {
            request: None,
            edit: Edit::AddSpace(Space {
                id: "s".into(),
                name: "Tests".into(),
                cwd: "/tmp".into(),
            }),
        },
    );

    let old = copied_through(&socket, "old", "fibo-clip-old", false);
    let asked = copied_through(&socket, "new", "fibo-clip-new", true);

    let mut restore = Command::new("pbcopy")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    restore.stdin.take().unwrap().write_all(&before).unwrap();
    restore.wait().unwrap();
    let _ = std::fs::remove_dir_all(&root);
    assert!(old.is_empty(), "a window that did not ask got {old:?}");
    assert_eq!(asked, ["fibo-clip-new"]);
}
