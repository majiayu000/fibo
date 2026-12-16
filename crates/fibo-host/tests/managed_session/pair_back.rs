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
