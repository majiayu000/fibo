//! Bilingual user-facing messages in `fibo-remote` (Zh default, En via
//! `fibo_core_types::lang::set_english` or `MOORING_LANG=en` / `FIBO_LANG=en`).
use fibo_remote::client::Client;
use fibo_remote::link::Link;
use fibo_remote::protocol::Op;
use fibo_remote::role::Role;
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::process::Command;
use std::time::Duration;

fn cjk(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffef}')
    })
}

fn client_from_reply(raw: &'static [u8]) -> Client {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let ours = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut theirs, _) = listener.accept().unwrap();
    std::thread::spawn(move || {
        // Wait for the client's request line before replying so the reply cannot race
        // ahead of `Client::request` registering its pending slot (or close with RST on Windows).
        let mut req = String::new();
        let mut reader = BufReader::new(theirs.try_clone().unwrap());
        let _ = reader.read_line(&mut req);
        let _ = theirs.write_all(raw);
        let _ = theirs.flush();
        let _ = theirs.shutdown(Shutdown::Write);
        // Keep the socket open until the client drops its side so Windows does not turn EOF into reset.
        let _ = reader.read_line(&mut req);
    });
    Client::new(ours.try_clone().unwrap(), ours)
}

#[test]
fn remote_messages_follow_language_setting_and_env() {
    if let Ok(mode) = std::env::var("FIBO_REMOTE_I18N_CHILD") {
        let role = Role::View.label();
        let bad_url = Link::websocket_base("ftp://bad").unwrap_err();
        match mode.as_str() {
            "env-en" => {
                assert_eq!(role, "View only");
                assert_eq!(bad_url, "Unrecognized relay address ftp://bad");
            }
            "env-zh" => {
                assert_eq!(role, "只看");
                assert_eq!(bad_url, "看不懂的中继地址 ftp://bad");
            }
            other => panic!("unknown mode: {other}"),
        }
        return;
    }

    for (mode, envs) in [
        ("env-zh", vec![("MOORING_LANG", "zh")]),
        ("env-en", vec![("MOORING_LANG", "en")]),
        ("env-en", vec![("FIBO_LANG", "en")]),
    ] {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "remote_messages_follow_language_setting_and_env",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("FIBO_REMOTE_I18N_CHILD", mode)
        .env_remove("MOORING_LANG")
        .env_remove("FIBO_LANG");
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "mode={mode}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Chinese mode
    fibo_core_types::lang::set_english(false);
    assert_eq!(Role::View.label(), "只看");
    assert_eq!(Role::Answer.label(), "能答审批");
    assert_eq!(Role::Full.label(), "完全控制");
    assert_eq!(
        Link::websocket_base("ftp://bad").unwrap_err(),
        "看不懂的中继地址 ftp://bad"
    );
    let zh_eof = client_from_reply(b"")
        .request(Op::List, Duration::from_secs(2))
        .unwrap_err()
        .to_string();
    assert_eq!(zh_eof, "连接断开");
    let zh_proto = client_from_reply(b"not-json\n")
        .request(Op::List, Duration::from_secs(2))
        .unwrap_err()
        .to_string();
    assert!(zh_proto.starts_with("对方说的不是远程协议："), "{zh_proto}");

    // English mode
    fibo_core_types::lang::set_english(true);
    assert_eq!(Role::View.label(), "View only");
    assert_eq!(Role::Answer.label(), "Can approve");
    assert_eq!(Role::Full.label(), "Full control");
    assert_eq!(
        Link::websocket_base("ftp://bad").unwrap_err(),
        "Unrecognized relay address ftp://bad"
    );
    let en_eof = client_from_reply(b"")
        .request(Op::List, Duration::from_secs(2))
        .unwrap_err()
        .to_string();
    assert_eq!(en_eof, "Disconnected");
    let en_proto = client_from_reply(b"not-json\n")
        .request(Op::List, Duration::from_secs(2))
        .unwrap_err()
        .to_string();
    assert!(
        en_proto.starts_with("Remote peer did not speak the remote protocol:"),
        "{en_proto}"
    );
    assert!(!cjk(&en_proto), "{en_proto}");

    // Timeout in English
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let ours = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (_theirs, _) = listener.accept().unwrap();
    let c = Client::new(ours.try_clone().unwrap(), ours);
    let en_timeout = c
        .request(Op::List, Duration::from_millis(50))
        .unwrap_err()
        .to_string();
    assert_eq!(en_timeout, "Remote peer did not reply");

    fibo_core_types::lang::set_english(false);
}
