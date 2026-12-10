use super::*;
use crate::host::tests::{fixture, session};
use std::sync::mpsc::channel;

#[test]
fn a_delayed_report_never_writes_into_the_next_conversation() {
    let (mut host, root) = fixture();
    let id = "report-writer";
    let (child, master) = pty::spawn(
        &[
            "/bin/sh".into(),
            "-c".into(),
            "stty -echo; printf 'ready\\n'; IFS= read -r line; printf 'read:%s\\n' \"$line\""
                .into(),
        ],
        &root,
        80,
        24,
        id,
        "15;0",
    )
    .unwrap();
    struct Child(term::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let child = Child(child);
    let mut reader = master.reader().unwrap();
    let input = Input::start(&master, id).unwrap();
    let terminal = Arc::new(Mutex::new(Live {
        vt: Vt::new(80, 24).unwrap(),
        input: input.clone(),
        master,
        cols: 80,
        rows: 24,
        pid: child.0.id(),
        owner: None,
        subscribers: Default::default(),
        watchers: Default::default(),
        exited: false,
        drained: false,
        status: None,
        exit_code: None,
        hung_up: false,
        title: String::new(),
        cell: CellPixels::default(),
        input_at: None,
        marks: Default::default(),
        reports: Default::default(),
        pwd: String::new(),
    }));
    let mut output = Vec::new();
    let mut read_through = |marker: &[u8]| {
        let until = Instant::now() + Duration::from_secs(5);
        while !output.windows(marker.len()).any(|chunk| chunk == marker) && Instant::now() < until {
            let mut bytes = [0; 512];
            if let term::Read::Data(n) = reader
                .next(&mut bytes, Some(Duration::from_millis(100)))
                .unwrap()
            {
                output.extend_from_slice(&bytes[..n]);
            }
        }
        String::from_utf8_lossy(&output).into_owned()
    };
    assert!(read_through(b"ready").contains("ready"));
    host.terminals.insert(id.into(), terminal.clone());
    let now = fibo_core::content::now();
    host.workspace
        .agent_sessions
        .push(session("old", now, Some(id), true).into());
    let shared = Arc::new(Mutex::new(host));
    let (stalled, reached) = channel();
    let (release, continue_writing) = channel();
    let blocker = thread::spawn(move || {
        input.write_checked(Vec::<u8>::new(), move || {
            stalled.send(()).unwrap();
            let _ = continue_writing.recv();
            Ok(())
        })
    });
    reached.recv_timeout(Duration::from_secs(5)).unwrap();
    let stale = {
        let terminal = terminal.clone();
        let shared = shared.clone();
        thread::spawn(move || {
            write_report(
                &shared,
                &terminal,
                id,
                &ControlTarget {
                    session: "old".into(),
                    turn: String::new(),
                },
                b"stale\n".to_vec(),
                true,
            )
        })
    };
    lock(&shared).unwrap().workspace.agent_sessions[0] =
        session("replacement", now, Some(id), true).into();
    release.send(()).unwrap();
    blocker.join().unwrap().unwrap();
    let refused = stale.join().unwrap().unwrap_err();
    assert!(not_typed_error(&refused));
    write_report(
        &shared,
        &terminal,
        id,
        &ControlTarget {
            session: "replacement".into(),
            turn: String::new(),
        },
        b"current\n".to_vec(),
        true,
    )
    .unwrap();
    let typed = read_through(b"read:current");
    eprintln!("stale write refused before typing: {refused}; actual PTY output {typed:?}");
    assert!(
        typed.contains("read:current") && !typed.contains("stale"),
        "{typed}"
    );
    drop((child, shared, terminal));
    fs::remove_dir_all(root).unwrap();
}
