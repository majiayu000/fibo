//! Pictures from the phone through `fibo remote --stdio`: `image` keeps one on this
//! machine, and `send` pastes each kept path on its own before the words, as a dropped file
//! is pasted, so the Agent CLIs take it as an attachment and not as text.
#[path = "remote_v2/common.rs"]
mod common;
use common::*;
use serde_json::json;
use std::fs;
use std::time::{Duration, Instant};

/// The 8 bytes every PNG starts with, as base64.
const PNG: &str = "iVBORw0KGgo=";

#[test]
fn each_picture_goes_in_alone_before_the_words_and_once_when_sent_again() {
    let h = Host::start();
    let dir = scratch(&h, "proj");
    let typed = dir.join("typed.txt");
    h.launch(
        "t",
        &dir,
        &format!("stty -echo; cat >> '{}'", typed.display()),
    );
    std::thread::sleep(Duration::from_millis(300));
    let mut r = Remote::open(&h, None, &[]);
    assert!(r.ops().contains(&"image".to_owned()));
    let a = r.ok(json!({ "op": "image", "data": PNG }))["path"]
        .as_str()
        .unwrap()
        .to_owned();
    let b = r.ok(json!({ "op": "image", "data": PNG }))["path"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(a, b);
    assert!(a.starts_with(&*h.root.join("phone-images").to_string_lossy()));
    let send = json!({
        "op": "send", "terminal": "t", "text": " 看这两张", "enter": true,
        "images": [a, b], "request": "r1",
    });
    r.ok(send.clone());
    // The reply was lost; the phone sends the same line again.
    r.ok(send);
    let until = Instant::now() + Duration::from_secs(10);
    let line = loop {
        let text = fs::read_to_string(&typed).unwrap_or_default();
        if text.contains('\n') || Instant::now() > until {
            break text;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(line, format!("{a}{b} 看这两张\n"));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(fs::read_to_string(&typed).unwrap(), line, "typed twice");
}

/// Only what `image` kept may be named, refused before anything is typed; only full control
/// may keep one; and a file that is no picture is refused.
#[test]
fn a_send_names_only_kept_pictures_and_only_full_control_uploads() {
    let h = Host::start();
    let dir = scratch(&h, "proj");
    let typed = dir.join("typed.txt");
    h.launch(
        "t",
        &dir,
        &format!("stty -echo; cat >> '{}'", typed.display()),
    );
    let mut r = Remote::open(&h, None, &[]);
    let refused = r.error(json!({
        "op": "send", "terminal": "t", "text": "x", "enter": true, "images": ["/etc/hosts"],
    }));
    assert!(refused.contains("images"), "{refused}");
    assert!(r
        .error(json!({ "op": "image", "data": "IyEvYmluL3NoCg==" }))
        .contains("PNG"));
    let mut view = Remote::open(&h, Some("answer"), &[]);
    view.error(json!({ "op": "image", "data": PNG }));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(fs::read_to_string(&typed).unwrap_or_default(), "");
}

/// An Agent that reads a pasted picture off the disk before showing it, as Claude Code does:
/// the words and Enter wait for its `[Image #1]`, or Enter submits the words alone and the
/// picture lands in the next prompt (11-19, one send in two at load 90).
const SLOW_CLI: &str = r#"
import os, sys, threading, time
log = open(sys.argv[1], "a", buffering=1)
seen = b""
started = False
def show():
    time.sleep(1.0)
    os.write(1, b"\r\n> [Image #1] ")
    log.write("picture\n")
while True:
    got = os.read(0, 4096)
    if not got:
        break
    seen += got
    if b".png" in seen and not started:
        started = True
        threading.Thread(target=show).start()
    if b"\r" in got or b"\n" in got:
        log.write("enter\n")
        break
"#;

#[test]
fn the_words_wait_until_the_cli_shows_the_picture() {
    let h = Host::start();
    let dir = scratch(&h, "proj");
    let order = dir.join("order.txt");
    let cli = dir.join("slow_cli.py");
    fs::write(&cli, SLOW_CLI).unwrap();
    h.launch(
        "t",
        &dir,
        &format!(
            "stty raw -echo; python3 '{}' '{}'",
            cli.display(),
            order.display()
        ),
    );
    std::thread::sleep(Duration::from_millis(500));
    let mut r = Remote::open(&h, None, &[]);
    let picture = r.ok(json!({ "op": "image", "data": PNG }))["path"]
        .as_str()
        .unwrap()
        .to_owned();
    r.ok(json!({
        "op": "send", "terminal": "t", "text": " what is it", "enter": true,
        "images": [picture], "request": "slow1",
    }));
    let until = Instant::now() + Duration::from_secs(10);
    let seen = loop {
        let text = fs::read_to_string(&order).unwrap_or_default();
        if text.contains("enter") || Instant::now() > until {
            break text;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(
        seen, "picture\nenter\n",
        "Enter came before the picture showed"
    );
}

// The first path becomes an attachment, even if there are further paths still pending.
// A wire log counts every input byte, including a premature paste without submit.
const BOUND_CLI: &str = r#"
import os, sys, threading, time
wire = open(sys.argv[1], "ab", buffering=0)
seen = b""
started = False
os.write(1, b"READY")
def show():
    time.sleep(1.0)
    os.write(1, b"\r\n> [Image #17] ")
while True:
    got = os.read(0, 4096)
    if not got:
        break
    wire.write(got)
    seen += got
    if b".png" in seen and not started:
        started = True
        threading.Thread(target=show).start()
"#;

fn bound(h: &Host) -> (String, std::path::PathBuf) {
    use fibo_core::model::shell_quote;
    let dir = scratch(h, "bound-images");
    let wire = dir.join("wire");
    let cli = dir.join("bound_cli.py");
    fs::write(&cli, BOUND_CLI).unwrap();
    let body = format!(
        "stty raw -echo; python3 {} {}",
        shell_quote(&cli.to_string_lossy()),
        shell_quote(&wire.to_string_lossy()),
    );
    h.claude(
        "bound",
        &dir,
        &[json!({
            "type":"user","uuid":"u","cwd":dir,"entrypoint":"cli",
            "userType":"external","message":{"content":"image fixture"},
        })],
        &body,
    );
    h.wait_screen("bound", "READY");
    (
        h.workspace().current_agent("bound").unwrap().id.clone(),
        wire,
    )
}

fn uploaded(r: &mut Remote) -> String {
    r.ok(json!({ "op": "image", "data": PNG }))["path"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn assert_wire(wire: &std::path::Path, expected: &str) {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let actual = fs::read(wire).unwrap_or_default();
        if actual == expected.as_bytes() {
            break;
        }
        assert!(Instant::now() < until, "{actual:?} != {expected:?}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn a_bound_send_waits_for_all_pictures_and_replays_its_first_result() {
    let h = Host::start();
    let (session, wire) = bound(&h);
    let mut r = Remote::open(&h, None, &[]);
    let a = uploaded(&mut r);
    let b = uploaded(&mut r);
    let send = json!({
        "op":"send", "terminal":"bound", "session":session, "images":[a,b],
        "text":" inspect these", "enter":true, "request":"bound-partial",
    });
    let refusal = r.error(send.clone());
    // The first image was visible. The second was never confirmed, so neither the
    // message text nor the submit key was written, even by another bridge's replay.
    assert!(h.screen("bound").contains("[Image #17]"));
    assert!(
        refusal.contains("未提交") || refusal.contains("not submitted"),
        "{refusal}"
    );
    assert_wire(&wire, &format!("{a}{b}"));
    drop(r);
    let mut another = Remote::open(&h, None, &[]);
    assert_eq!(another.error(send), refusal);
    assert_eq!(fs::read(wire).unwrap(), format!("{a}{b}").as_bytes());
}

#[test]
fn a_confirmed_bound_send_returns_success_once_after_a_bridge_reconnects() {
    let h = Host::start();
    let (session, wire) = bound(&h);
    let mut r = Remote::open(&h, None, &[]);
    let a = uploaded(&mut r);
    let send = json!({
        "op":"send", "terminal":"bound", "session":session, "images":[a],
        "text":" inspect this", "enter":true, "request":"bound-complete",
    });
    r.ok(send.clone());
    assert!(h.screen("bound").contains("[Image #17]"));
    assert_wire(&wire, &format!("{a} inspect this\r"));
    fs::remove_file(&a).unwrap();
    drop(r);
    let mut another = Remote::open(&h, None, &[]);
    another.ok(send);
    assert_eq!(
        fs::read(wire).unwrap(),
        format!("{a} inspect this\r").as_bytes()
    );
}

#[test]
fn an_old_inflight_attachment_receipt_does_not_paste_the_path_again() {
    use fibo_core::protocol::{Reply, Request, RequestId};
    let h = Host::start();
    let (session, wire) = bound(&h);
    let mut r = Remote::open(&h, None, &[]);
    let a = uploaded(&mut r);
    // The previous bridge crashed after its separately named image paste.
    let previous = h.call(Request::Once {
        request: RequestId {
            client: "remote:phone-1".into(),
            id: "old-inflight#image0".into(),
        },
        inner: Box::new(Request::SendText {
            id: "bound".into(),
            session: Some(session.clone()),
            text: a.clone(),
            submit: false,
        }),
    });
    assert!(matches!(previous, Ok(Reply::Ok)), "{previous:?}");
    assert_wire(&wire, &a);
    let refusal = r.error(json!({
        "op":"send", "terminal":"bound", "session":session, "images":[a],
        "text":" inspect this", "enter":true, "request":"old-inflight",
    }));
    assert!(
        refusal.contains("附件输入记录") || refusal.contains("attachment paste"),
        "{refusal}"
    );
    assert_eq!(fs::read(wire).unwrap(), a.as_bytes());
}

/// Another computer's window has no clipboard or files there: its picture is kept here like
/// a phone's, and the path it gets back is one a phone's `send` may name too.
#[test]
fn a_picture_from_another_computers_window_is_kept_here() {
    use fibo_core::protocol::{rpc, Reply, Request};
    let h = Host::start();
    let saved = rpc(&h.socket(), &Request::SaveImage { data: PNG.into() }).unwrap();
    let Reply::Text(path) = saved else {
        panic!("{saved:?}")
    };
    assert!(path.starts_with(&*h.root.join("phone-images").to_string_lossy()));
    assert!(path.ends_with(".png"));
    assert_eq!(fs::read(&path).unwrap(), b"\x89PNG\r\n\x1a\n");
    let script = rpc(
        &h.socket(),
        &Request::SaveImage {
            data: "IyEvYmluL3No".into(),
        },
    );
    assert!(script.is_err(), "{script:?}");
}

#[test]
fn desktop_files_are_private_unique_and_separate_from_phone_images() {
    use fibo_core::protocol::{Reply, Request};
    let host = Host::start();
    let save = |name: &str| {
        host.call(Request::SaveFile {
            name: name.into(),
            data: "AAH/".into(),
        })
    };
    let mut paths = Vec::new();
    for _ in 0..2 {
        let Reply::Text(path) = save("a draft (1).pdf").unwrap() else {
            panic!("missing path")
        };
        let path = std::path::PathBuf::from(path);
        assert_eq!(
            path.parent(),
            Some(host.root.join("dropped-files").as_path())
        );
        assert!(path.to_string_lossy().ends_with("-a draft (1).pdf"));
        assert_eq!(fs::read(&path).unwrap(), [0, 1, 255]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
        paths.push(path);
    }
    assert_ne!(paths[0], paths[1]);
    for bad in [
        "",
        ".",
        "..",
        "/outside",
        "../outside",
        "a\\b",
        "a:b",
        "x\ncmd",
        "x\x1b",
    ] {
        assert!(save(bad).is_err(), "{bad:?}");
    }
    assert_eq!(
        host.root.join("dropped-files").read_dir().unwrap().count(),
        2
    );
}
