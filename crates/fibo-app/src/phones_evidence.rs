//! MOORING_PHONES_EVIDENCE: the title bar's phone button and its panel with a real relay
//! and a real phone client on it. MOORING_RELAY_BIN and MOORING_PHONE_BIN name the
//! `fibo-relay` binary and its `phone` example.
use super::*;
use gpui::WindowHandle;
use std::io::{BufRead, Write};
use std::time::Duration;

pub(super) fn start(
    handle: Option<WindowHandle<workbench::Workbench>>,
    evidence: Option<PathBuf>,
    cx: &mut App,
) -> bool {
    let (Some(handle), Some(directory)) = (handle, evidence) else {
        return false;
    };
    if std::env::var_os("MOORING_PHONES_EVIDENCE").is_none() {
        return false;
    }
    let relay_bin = std::env::var("MOORING_RELAY_BIN").expect("MOORING_RELAY_BIN");
    let phone_bin = std::env::var("MOORING_PHONE_BIN").expect("MOORING_PHONE_BIN");
    cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        let wait = move |ms| executor.timer(Duration::from_millis(ms));
        wait(1500).await;
        std::fs::create_dir_all(&directory).unwrap();
        let socket = handle.update(cx, |v, _, _| v.visual_socket()).unwrap();
        let call = |r: Request| rpc(&socket, &r).unwrap();
        let workspace = || match call(Request::Workspace) {
            Reply::Workspace(w) => w,
            x => panic!("{x:?}"),
        };
        let w = workspace();
        let space = match w.spaces.first() {
            Some(s) => s.id.clone(),
            None => {
                call(Request::Edit {
                    request: None,
                    edit: Edit::AddSpace(Space { id: "s".into(), name: "mooring".into(), cwd: "/tmp".into() }),
                });
                "s".into()
            }
        };
        let launch = |tid: &str, script: &str| {
            call(Request::Launch {
                id: tid.into(),
                space: space.clone(),
                argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
                cwd: "/tmp".into(),
                cols: 100,
                rows: 30,
                scheme: Default::default(), colors: None,
                start: None,
            });
            call(Request::Edit {
                request: None,
                edit: Edit::CreateTab {
                    tab: Tab { id: format!("tab-{tid}"), space: space.clone(), default_task: None, title: tid.into(), layout: Some(Layout::Leaf(tid.into())) },
                },
            });
        };
        launch("fibo-relay", "printf '$ cargo test -p fibo-relay\\nrunning 4 tests\\ntest a_phone_reaches_its_machine ... ok\\n'; stty raw -echo; exec cat");

        // A real relay on a free local port.
        let mut relay = std::process::Command::new(&relay_bin)
            .args(["--listen", "127.0.0.1:0"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(relay.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let addr = listening(&line);
        let base = format!("http://{addr}");
        call(Request::RemoteConfigure { enabled: true, relay: base.clone(), key: None, also: None });
        let pair = |name: &str, role: &str| match call(Request::RemotePair { name: name.into(), role: role.into() }) {
            Reply::Text(link) => link,
            x => panic!("{x:?}"),
        };
        let iphone = pair("iPhone", "full");
        let _ipad = pair("iPad", "view");
        let remote = |cx: &mut gpui::AsyncApp| handle.update(cx, |v, _, _| v.visual_remote()).unwrap();
        for _ in 0..100 {
            wait(100).await;
            if remote(cx).live.state == fibo_core::protocol::RemoteState::Connected { break; }
        }
        // The phone client watches the terminal and presses a key, as a phone would.
        let mut phone = std::process::Command::new(&phone_bin)
            .arg(&iphone)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut say = phone.stdin.take().unwrap();
        for line in [
            r#"{"id":1,"op":"hello","version":2}"#,
            r#"{"id":2,"op":"watch","terminal":"fibo-relay"}"#,
            r#"{"id":3,"op":"keys","terminal":"fibo-relay","keys":["up","enter"]}"#,
        ] {
            writeln!(say, "{line}").unwrap();
        }
        let mut seen = false;
        for _ in 0..100 {
            wait(100).await;
            let r = remote(cx);
            if r.live.online.first().is_some_and(|p| !p.watching.is_empty() && p.last.is_some()) {
                seen = true;
                break;
            }
        }
        assert!(seen, "the phone never showed: {:?}", remote(cx));
        let shot = |name: &str, cx: &mut gpui::AsyncApp| {
            cx.update_window(handle.into(), |_, w, a| {
                w.refresh();
                w.draw(a).clear(a);
                w.render_to_image().unwrap().save(directory.join(name)).unwrap();
            })
            .unwrap();
        };
        let both = async |name: &str, cx: &mut gpui::AsyncApp| {
            wait(300).await;
            shot(&format!("{name}-light.png"), cx);
            cx.update(|a| crate::ui::appearance::set_mode(crate::ui::appearance::Mode::Dark, a).unwrap());
            wait(300).await;
            shot(&format!("{name}-dark.png"), cx);
            cx.update(|a| crate::ui::appearance::set_mode(crate::ui::appearance::Mode::Light, a).unwrap());
        };
        shot("0-button.png", cx);
        handle.update(cx, |v, _, a| v.visual_phones(true, None, a)).unwrap();
        both("1-panel", cx).await;
        let ipad = remote(cx).devices.iter().find(|d| d.name == "iPad").unwrap().id.clone();
        handle.update(cx, |v, _, a| v.visual_phones(true, Some(ipad.clone()), a)).unwrap();
        both("2-more", cx).await;
        handle.update(cx, |v, w, a| v.visual_phones_pair("Pixel", "answer", w, a)).unwrap();
        for _ in 0..50 {
            wait(100).await;
            if handle.update(cx, |v, _, _| v.visual_phones_link()).unwrap().is_some() { break; }
        }
        both("3-qr", cx).await;
        // Its phone connects: the code is still a key, and the words under it say so.
        let pixel = handle.update(cx, |v, _, _| v.visual_phones_link()).unwrap().unwrap();
        let client = |link: &str| {
            std::process::Command::new(&phone_bin)
                .arg(link)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap()
        };
        let mut places = vec![client(&pixel)];
        let ping = |places: &mut Vec<std::process::Child>| {
            for p in places {
                writeln!(p.stdin.as_mut().unwrap(), r#"{{"id":1,"op":"ping"}}"#).unwrap();
            }
        };
        ping(&mut places);
        for _ in 0..100 {
            wait(100).await;
            if remote(cx).live.online.len() == 2 { break; }
        }
        both("3-qr-paired", cx).await;
        // The same link in a second place, both in use: one line, once it has lasted.
        places.push(client(&pixel));
        for s in 0..120 {
            wait(1000).await;
            if s % 5 == 0 { ping(&mut places); }
            if remote(cx).live.online.iter().any(|p| p.twice) { break; }
        }
        assert!(remote(cx).live.online.iter().any(|p| p.twice), "never told: {:?}", remote(cx));
        let device = remote(cx).live.online.iter().find(|p| p.twice).unwrap().device.clone();
        handle.update(cx, |v, _, a| v.visual_phones(true, Some(device), a)).unwrap();
        both("3-two-places", cx).await;
        for mut p in places {
            let _ = p.kill();
            let _ = p.wait();
        }
        handle.update(cx, |v, w, a| v.visual_phones_settings(w, a)).unwrap();
        both("4-settings", cx).await;
        // 断开 from the panel ends the phone's session; it stays paired.
        let id = remote(cx).live.online[0].device.clone();
        handle.update(cx, |v, _, a| v.visual_phones_kick(&id, a)).unwrap();
        let mut gone = false;
        for _ in 0..50 {
            wait(100).await;
            if remote(cx).live.online.is_empty() { gone = true; break; }
        }
        assert!(gone, "断开 did not end the session");
        assert_eq!(remote(cx).devices.len(), 3);
        handle.update(cx, |v, _, a| v.visual_phones(true, None, a)).unwrap();
        both("5-after-kick", cx).await;
        // A backup relay whose key is wrong: phones still get through, the app says which
        // relay is down and why, and offers 重新连接.
        let mut backup = std::process::Command::new(&relay_bin)
            .args(["--listen", "127.0.0.1:0", "--key", "right"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(backup.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let second = format!("http://{}", listening(&line));
        let wrong = fibo_core::protocol::RemoteRelay { relay: second, key: Some("wrong".into()) };
        call(Request::RemoteConfigure { enabled: true, relay: base.clone(), key: None, also: Some(vec![wrong]) });
        let mut half = false;
        for _ in 0..100 {
            wait(100).await;
            let r = remote(cx);
            let failed = r.live.relays.iter().any(|x| x.state == fibo_core::protocol::RemoteState::Failed);
            if r.live.state == fibo_core::protocol::RemoteState::Connected && failed { half = true; break; }
        }
        assert!(half, "the backup's refusal never showed: {:?}", remote(cx));
        handle.update(cx, |v, _, a| v.visual_phones(true, None, a)).unwrap();
        both("6-backup-refused-panel", cx).await;
        handle.update(cx, |v, w, a| v.visual_phones_settings(w, a)).unwrap();
        both("7-backup-refused-settings", cx).await;
        let _ = backup.kill();
        let _ = backup.wait();
        let _ = phone.kill();
        let _ = phone.wait();
        call(Request::RemoteConfigure { enabled: false, relay: base, key: None, also: None });
        let _ = relay.kill();
        let _ = relay.wait();
        eprintln!("phones evidence: ok");
        cx.update(|cx| cx.quit());
    })
    .detach();
    true
}

/// The address in the relay's first line, `fibo-relay <v> (protocol <n>) listening on <addr> (…)`.
fn listening(line: &str) -> String {
    let after = line.split(" on ").nth(1).expect("listening line");
    after.split_whitespace().next().unwrap().to_owned()
}
