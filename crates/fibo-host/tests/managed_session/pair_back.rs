//! 「也配反方向」 (todo e86080e7): one host pairs another computer as `fibo remote pair
//! --computer` would, and the other host joins the link as `fibo remote join` would; then
//! that other computer reaches this one through the relay.
use super::*;

fn remote(h: &Host, args: &[&str], config: Option<&std::path::Path>) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fibo"));
    command
        .arg("remote")
        .args(args)
        .args(["--runtime", &h.root.to_string_lossy()]);
    if let Some(config) = config {
        command.env("XDG_CONFIG_HOME", config);
    }
    command.output().unwrap()
}

fn text(reply: io::Result<Reply>) -> Result<String, String> {
    match reply {
        Ok(Reply::Text(text)) => Ok(text),
        Ok(Reply::Error(e)) => Err(e),
        Ok(other) => panic!("{other:?}"),
        Err(e) => Err(e.to_string()),
    }
}

#[test]
fn a_computer_paired_back_reaches_this_one_through_the_relay() {
    use fibo_core::protocol::RemoteState;

    let here = Host::start_with_own_config();
    let there = Host::start_with_own_config();
    // Off the relay, this machine cannot be reached, so it pairs nothing.
    let off = text(here.call(Request::RemotePairComputer {
        name: "there".into(),
    }));
    assert!(off.is_err(), "{off:?}");

    let (relay, _stop, _server) = local_relay("127.0.0.1:0", Default::default());
    let on = remote(&here, &["--enable", "--relay", &relay], None);
    assert!(
        on.status.success(),
        "{}",
        String::from_utf8_lossy(&on.stderr)
    );
    let start = Instant::now();
    while recognition(&here).remote.live.state != RemoteState::Connected {
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "relay registered"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    let link = text(here.call(Request::RemotePairComputer {
        name: "there".into(),
    }))
    .unwrap();
    let devices = recognition(&here).remote.devices;
    assert!(
        devices.iter().any(|d| d.is_computer() && d.name == "there"),
        "{devices:?}"
    );

    let said = text(there.call(Request::RemoteJoin {
        link: link.clone(),
        name: Some("here".into()),
    }))
    .unwrap();
    assert!(!said.is_empty());
    let config = there.root.join("config");
    let machines: serde_json::Value =
        serde_json::from_slice(&fs::read(config.join("fibo/machines.json")).unwrap()).unwrap();
    // `ssh here` reaches no such machine, so only the relay is kept, and nothing is said of it.
    assert_eq!(
        machines,
        serde_json::json!([{ "host": "here", "via": "relay" }])
    );
    let kept = config.join("fibo/relay-links/here.link");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        fs::metadata(&kept).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // The other way now works: that computer reaches this one's host through the relay.
    let about = remote(
        &there,
        &["--dial", "--machine", "here", "--about"],
        Some(&config),
    );
    assert!(
        about.status.success(),
        "{}",
        String::from_utf8_lossy(&about.stderr)
    );
    let about: serde_json::Value = serde_json::from_slice(&about.stdout).unwrap();
    let id = fibo_remote::link::Link::parse(&link).unwrap().machine;
    assert_eq!(about["machine"], id);
    eprintln!("paired back: {said}");
}

/// The window takes its pairing back when no reply comes in time, so a machine whose ssh
/// connects and then hangs must not hold the join past that: it would be added over there
/// for a pairing already revoked here.
#[test]
fn a_join_whose_ssh_hangs_is_answered_before_the_window_gives_up() {
    use fibo_remote::{link::Link, secure::Code};

    let there = Host::start_with_own_config();
    let bin = there.root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let ssh = bin.join("ssh");
    let tried = there.root.join("ssh-tried");
    let script = format!("#!/bin/sh\n: > '{}'\nexec sleep 30\n", tried.display());
    fibo_platform::test_program::write(&ssh, script);

    let link = Link {
        relay: "http://127.0.0.1:1".into(),
        alts: vec![],
        code: Code::generate().unwrap(),
        device: "d".into(),
        key: Code::generate().unwrap(),
        machine: "m-1".into(),
        name: "here".into(),
    };
    // `call` waits as long as the window does (`ATTEMPT_TIMEOUT`).
    let said = text(there.call(Request::RemoteJoin {
        link: link.text(),
        name: None,
    }));
    assert!(tried.exists(), "the fake ssh was the one tried");
    assert!(said.is_ok(), "{said:?}");
    let machines = fs::read(there.root.join("config/fibo/machines.json")).unwrap();
    let machines: serde_json::Value = serde_json::from_slice(&machines).unwrap();
    assert_eq!(
        machines,
        serde_json::json!([{ "host": "here", "via": "relay" }])
    );
}

/// `here` on a relay, `there` holding its link: what lasts as long as the test does.
struct Paired {
    here: Host,
    there: Host,
    _relay: Box<dyn std::any::Any>,
}
fn paired() -> Paired {
    use fibo_core::protocol::RemoteState;
    let here = Host::start_with_own_config();
    let there = Host::start_with_own_config();
    let (relay, stop, server) = local_relay("127.0.0.1:0", Default::default());
    let on = remote(&here, &["--enable", "--relay", &relay], None);
    assert!(on.status.success(), "{on:?}");
    let start = Instant::now();
    while recognition(&here).remote.live.state != RemoteState::Connected {
        assert!(start.elapsed() < Duration::from_secs(15), "registered");
        std::thread::sleep(Duration::from_millis(20));
    }
    let link = text(here.call(Request::RemotePairComputer {
        name: "there".into(),
    }));
    text(there.call(Request::RemoteJoin {
        link: link.unwrap(),
        name: Some("here".into()),
    }))
    .unwrap();
    Paired {
        here,
        there,
        _relay: Box::new((stop, server)),
    }
}

/// A window following another machine through the relay connected and left it 10 to 40 times
/// a minute (12-24): every refresh was a session of its own there.
#[test]
fn reads_through_the_relay_share_one_session() {
    use fibo_core::delivery::{Links, Settled};
    let p = paired();
    let socket = p.there.root.join("far.sock");
    let mut dial = Command::new(env!("CARGO_BIN_EXE_fibo"))
        .args(["remote", "--dial", "--machine", "here", "--listen"])
        .arg(&socket)
        .args(["--runtime", &p.there.root.to_string_lossy()])
        .env("XDG_CONFIG_HOME", p.there.root.join("config"))
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !socket.exists() {
        assert!(start.elapsed() < Duration::from_secs(10), "listening");
        std::thread::sleep(Duration::from_millis(20));
    }
    // What that machine writes for each session: the count is there before the reply is.
    let sessions = || {
        fs::read_to_string(p.here.root.join("remote-log.jsonl"))
            .unwrap_or_default()
            .matches("\"connected\"")
            .count()
    };
    let read = Request::TerminalCwd { id: String::new() };
    let (before, start) = (sessions(), Instant::now());
    for _ in 0..10 {
        fibo_core::protocol::rpc(&socket, &read).ok();
    }
    let (each, took_each) = (sessions() - before, start.elapsed());

    let links = Links::new(&socket);
    let (before, start) = (sessions(), Instant::now());
    for _ in 0..10 {
        let settled = links.deliver(&Request::Workspace, Duration::ZERO, |_| &Request::Workspace);
        assert!(
            matches!(settled, Settled::Confirmed(Reply::Workspace(_))),
            "{settled:?}"
        );
    }
    let (kept, took_kept) = (sessions() - before, start.elapsed());
    dial.kill().unwrap();
    dial.wait().unwrap();
    eprintln!("10 reads: {each} sessions in {took_each:?}; kept: {kept} in {took_kept:?}");
    assert_eq!((each, kept), (10, 1));
}
