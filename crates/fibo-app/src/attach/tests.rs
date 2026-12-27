use super::paths::{dir_name, standalone_root};
use super::supervisor::{accept_identity, probe_identity, ready, relay_argv};
use super::*;

#[test]
fn a_host_is_one_short_folder_of_its_own() {
    let alias = dir_name("alice-server");
    assert_ne!(
        dir_name("alice@server"),
        alias,
        "two destinations, one socket"
    );
    assert_eq!(alias, dir_name("alice-server"), "the same name every run");
    assert!(!dir_name("../x").contains(['/', '.']));
    // The longest path under it, the window's lock socket, stays under macOS's 104
    // bytes for a long host under a usual home.
    let root = Path::new("/Users/someone-long/.local/share/mooring-workbench/m")
        .join(dir_name(
            "alice@mac-mini.tailnet123.ts.net.example.internal",
        ))
        .join("client/client.sock");
    assert!(root.as_os_str().len() < 104, "{}", root.display());
}
#[test]
fn local_logs_follow_a_custom_runtime_but_never_a_forward() {
    let here = root("agentos").unwrap();
    let runtime = here.parent().unwrap().parent().unwrap();
    let custom = runtime.join("custom/workbench.sock");
    assert_eq!(
        Host::default().local_runtime(&custom).unwrap(),
        runtime.join("custom")
    );
    for root in [here.clone(), EmbeddedPath::default().root().unwrap()] {
        let socket = root.join("workbench.sock");
        let host = Host(Some(Arc::new(Forward::new(
            Spec::new("agentos".into()),
            socket.clone(),
            false,
        ))));
        assert_eq!(host.local_runtime(&socket).unwrap(), runtime);
    }
}
#[test]
fn the_socket_is_asked_for_then_found_as_an_older_fibo_finds_it() {
    let spec = Spec {
        host: "far".into(),
        path: Some("/opt/fibo".into()),
        quiet: false,
        via: Via::Ssh,
        auto: false,
    };
    let argv = spec.ssh(&format!("{}; \"$p\" socket", spec.find_program()));
    assert_eq!(argv[0], "ssh");
    assert!(argv.contains(&"BatchMode=yes".to_owned()));
    assert!(argv.last().unwrap().starts_with("p='/opt/fibo'"));
}

fn answer(id: &str) -> Answer {
    (
        format!("/{id}/workbench.sock"),
        format!("/{id}"),
        "/bin/sh".into(),
        (id.into(), id.into()),
        None,
    )
}

#[test]
fn a_restarted_ssh_child_only_admits_the_runtime_the_view_was_opened_for() {
    let f = Forward::new(
        Spec::new("same-alias".into()),
        "/workbench.sock".into(),
        false,
    );
    f.learn(Via::Ssh, answer("")).unwrap();
    accept_identity(&f, Some("first-runtime".into()), false).unwrap();
    accept_identity(&f, Some("first-runtime".into()), true).unwrap();
    assert!(accept_identity(&f, Some("other-runtime".into()), true).is_err());
    assert!(accept_identity(&f, None, true).is_err());
    assert_eq!(f.info().as_ref().unwrap().machine.0, "first-runtime");
}

#[test]
fn an_unproven_first_ssh_child_does_not_admit_a_replacement() {
    let f = Forward::new(
        Spec::new("same-alias".into()),
        "/workbench.sock".into(),
        false,
    );
    f.learn(Via::Ssh, answer("seen-in-discovery")).unwrap();
    accept_identity(&f, None, false).unwrap();
    assert!(f.info().as_ref().unwrap().machine.0.is_empty());
    assert!(pinned_command(&f, &["hooks"]).is_err());
    assert!(accept_identity(&f, Some("seen-in-discovery".into()), true).is_err());
    assert!(accept_identity(&f, None, true).is_err());
}

fn identity_host<'scope, 'env: 'scope, const N: usize>(
    scope: &'scope std::thread::Scope<'scope, 'env>,
    instance: &'static str,
    exchanges: [(
        fibo_core::protocol::Request,
        Option<fibo_core::protocol::Reply>,
    ); N],
) -> local::Stream {
    use fibo_core::protocol::{CONTROL, MAJOR, Reply, Request, receive, send};
    let (client, mut host) = local::Stream::pair().unwrap();
    scope.spawn(move || {
        host.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        assert!(matches!(
            receive::<Request>(&mut host).unwrap(),
            Request::Hello { major: MAJOR }
        ));
        send(
            &mut host,
            CONTROL,
            &Reply::Hello {
                major: MAJOR,
                instance: instance.into(),
                build: Default::default(),
            },
        )
        .unwrap();
        if N == 0 {
            // A different process must not receive even the read-only check.
            let error = receive::<Request>(&mut host).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        }
        for (request, reply) in exchanges {
            assert_eq!(
                std::mem::discriminant(&receive::<Request>(&mut host).unwrap()),
                std::mem::discriminant(&request),
            );
            if let Some(reply) = reply {
                send(&mut host, CONTROL, &reply).unwrap();
            }
        }
    });
    client
}

#[test]
fn old_ssh_eof_requires_the_same_instance_and_a_real_reply_before_first_view() {
    use fibo_core::protocol::{Reply, Request};
    std::thread::scope(|scope| {
        let first = || identity_host(scope, "old-process", [(Request::MachineId, None)]);
        let status = || Some(Reply::Recognition(Default::default()));
        assert_eq!(
            probe_identity(first(), true, || Ok(identity_host(
                scope,
                "old-process",
                [
                    (Request::RecognitionStatus, status()),
                    (Request::MachineId, None),
                ],
            )))
            .unwrap(),
            None
        );
        assert!(
            probe_identity(first(), true, || Ok(identity_host(
                scope,
                "replacement",
                []
            )))
            .is_err()
        );
        assert!(
            probe_identity(first(), true, || Ok(identity_host(
                scope,
                "old-process",
                [(Request::RecognitionStatus, Some(Reply::Ok))],
            )))
            .is_err()
        );
        assert!(
            probe_identity(first(), true, || Ok(identity_host(
                scope,
                "old-process",
                [(Request::RecognitionStatus, None)],
            )))
            .is_err()
        );
    });
}

#[test]
fn old_ssh_eof_never_reconnects_for_an_open_or_two_way_forward() {
    use fibo_core::protocol::Request;
    std::thread::scope(|scope| {
        let initial = identity_host(scope, "old-process", [(Request::MachineId, None)]);
        assert!(probe_identity(initial, false, || panic!("no reconnect")).is_err());
        let empty = identity_host(scope, "", [(Request::MachineId, None)]);
        assert!(probe_identity(empty, true, || panic!("no instance")).is_err());
    });
    let both = Forward::new(
        Spec::new("same-alias".into()),
        "/workbench.sock".into(),
        true,
    );
    assert!(accept_identity(&both, None, false).is_err());
}

#[test]
fn explicit_machine_id_and_older_error_keep_their_existing_handling() {
    use fibo_core::protocol::{Reply, Request};
    std::thread::scope(|scope| {
        let stable_id = "the-stable-machine-id";
        let probe = |reply| {
            let initial = identity_host(scope, "current-host", [(Request::MachineId, Some(reply))]);
            probe_identity(initial, true, || panic!("explicit reply"))
        };
        assert_eq!(
            probe(Reply::Text(stable_id.into())).unwrap(),
            Some(stable_id.into())
        );
        assert_eq!(probe(Reply::Error("Unknown request".into())).unwrap(), None);

        let initial = identity_host(scope, "current-host", [(Request::MachineId, None)]);
        let actual = probe_identity(initial, true, || {
            Ok(identity_host(
                scope,
                "current-host",
                [
                    (
                        Request::RecognitionStatus,
                        Some(Reply::Recognition(Default::default())),
                    ),
                    (Request::MachineId, Some(Reply::Text(stable_id.into()))),
                ],
            ))
        })
        .unwrap();
        let f = Forward::new(
            Spec::new("same-alias".into()),
            "/workbench.sock".into(),
            false,
        );
        f.learn(Via::Ssh, answer("different-machine")).unwrap();
        assert_eq!(actual.as_deref(), Some(stable_id));
        assert!(accept_identity(&f, actual, false).is_err());
    });
}

#[test]
#[cfg(unix)]
fn the_same_remote_hook_command_checks_its_machine_before_writing() {
    let dir = std::env::temp_dir().join(format!("fibo-hook-route-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let identity = dir.join("machine-id");
    let marker = dir.join("called");
    let mut spec = Spec::new("same-alias".into());
    spec.path = Some("/bin/sh".into());
    let f = Forward::new(spec, "/workbench.sock".into(), false);
    let mut about = answer("right-machine");
    about.0 = dir.join("workbench.sock").display().to_string();
    f.learn(Via::Ssh, about).unwrap();
    let run = |identity_text| {
        std::fs::write(&identity, identity_text).unwrap();
        let action = format!(
            "touch {}",
            fibo_platform::shell::quote_posix(&marker.to_string_lossy())
        );
        let script = pinned_command(&f, &["-c", &action]).unwrap();
        Command::new("/bin/sh")
            .args(["-c", &script])
            .output()
            .unwrap()
    };
    assert!(!run("replacement").status.success());
    assert!(
        !marker.exists(),
        "the hook on the replacement was never called"
    );
    assert!(run("right-machine").status.success());
    assert!(
        marker.exists(),
        "the original runtime can still run the hook"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mismatched_relay_does_not_reject_ssh_or_change_its_identity() {
    let forward = Forward::new(
        Spec::new("dummy".into()),
        PathBuf::from("/unused/workbench.sock"),
        true,
    );
    forward.learn(Via::Ssh, answer("ssh-id")).unwrap();
    forward.learn(Via::Relay, answer("different")).unwrap();
    let ways = forward.ways.as_ref().unwrap();
    assert!(ways.relay_rejected());
    assert!(!ways.is_stopped());
    assert!(ready(&forward, Via::Ssh).is_ok());
    assert!(ready(&forward, Via::Ssh).is_ok(), "SSH can still restart");
    assert_eq!(forward.info().as_ref().unwrap().machine.0, "ssh-id");
}

#[test]
fn ssh_takes_over_a_mismatched_relay_that_never_served_a_workspace() {
    let forward = Forward::new(
        Spec::new("dummy".into()),
        PathBuf::from("/unused/workbench.sock"),
        true,
    );
    forward
        .learn(Via::Relay, answer("paired-before-ssh"))
        .unwrap();
    forward.learn(Via::Ssh, answer("different-ssh")).unwrap();
    let ways = forward.ways.as_ref().unwrap();
    assert!(ways.relay_rejected());
    assert!(!ways.is_stopped());
    assert_eq!(forward.info().as_ref().unwrap().machine.0, "different-ssh");
}

#[test]
fn a_cancelled_discovery_does_not_bind_or_reuse_its_replacement() {
    let root = std::env::temp_dir().join(format!("fibo-stale-forward-{}", std::process::id()));
    assert!(!root.exists());
    let socket = root.join("workbench.sock");
    let old = Arc::new(Forward::new(
        Spec::new("dummy".into()),
        socket.clone(),
        false,
    ));
    let attempt = Attempt::default();
    attempt.cancel();
    assert!(
        matches!(register(&old, &root, &attempt, None), Err(e) if e.kind() == io::ErrorKind::Interrupted)
    );
    assert!(!root.exists(), "no path created by a stale discovery");
    let replacement = Arc::new(Forward::new(Spec::new("dummy".into()), socket, false));
    FORWARDS.lock().unwrap().push(replacement.clone());
    assert!(
        matches!(register(&old, &root, &attempt, None), Err(e) if e.kind() == io::ErrorKind::Interrupted)
    );
    assert!(
        matches!(Host(Some(old)).workspace_connection(&Attempt::default()), Err(e) if e.kind() == io::ErrorKind::Interrupted)
    );
    let found = Host::of(&root).0.unwrap();
    assert!(Arc::ptr_eq(&found, &replacement));
    FORWARDS
        .lock()
        .unwrap()
        .retain(|f| !Arc::ptr_eq(f, &replacement));
}

#[test]
fn embedded_and_standalone_socket_names_do_not_overlap() {
    let runtime = Path::new("/Users/someone-long/.local/share/mooring-workbench");
    let host = "alice@mac-mini.tailnet123.ts.net.example.internal";
    let standalone = standalone_root(runtime, host);
    assert_eq!(standalone, runtime.join("m").join(dir_name(host)));
    let generation = EmbeddedPath::default();
    let embedded = generation.at(runtime, u32::MAX).unwrap();
    assert_ne!(standalone, embedded);
    assert_ne!(embedded, generation.at(runtime, u32::MAX - 1).unwrap());
    assert_ne!(
        embedded,
        EmbeddedPath::default().at(runtime, u32::MAX).unwrap()
    );
    let runtime = PathBuf::from(format!("/{}/fibo-workbench", "x".repeat(54)));
    assert_eq!(runtime.as_os_str().len(), 70);
    for alias in ["x", "名", host] {
        let old = standalone_root(&runtime, alias).join("workbench.sock");
        let new = generation
            .at(&runtime, u32::MAX)
            .unwrap()
            .join("workbench.sock");
        assert!(new.as_os_str().len() <= old.as_os_str().len());
        assert!(new.as_os_str().len() < 104, "{}", new.display());
    }
}

#[test]
fn a_write_waiting_for_its_receipt_cannot_reach_the_new_attachment() {
    use crate::machines::Remote;
    use fibo_core::delivery::{Settled, deliver};
    use fibo_core::model::Edit;
    use fibo_core::protocol::{CONTROL, MAJOR, Reply, Request, RequestId, receive, send};

    let runtime = std::env::temp_dir().join(format!("fb-{}", std::process::id()));
    let first = Remote::new(Spec::new("same-alias".into()));
    let second = Remote::new(Spec::new("same-alias".into()));
    let old = first.forward_path.at(&runtime, std::process::id()).unwrap();
    let new = second
        .forward_path
        .at(&runtime, std::process::id())
        .unwrap();
    std::fs::create_dir_all(&old).unwrap();
    let old_socket = old.join("workbench.sock");
    let previous = local::Listener::bind(&old_socket).unwrap();
    let new_socket = new.join("workbench.sock");

    let server = std::thread::spawn({
        let old_socket = old_socket.clone();
        let new_socket = new_socket.clone();
        move || {
            let mut stream = previous.accept().unwrap();
            assert!(matches!(
                receive::<Request>(&mut stream).unwrap(),
                Request::Hello { .. }
            ));
            send(
                &mut stream,
                CONTROL,
                &Reply::Hello {
                    major: MAJOR,
                    instance: "first".into(),
                    build: Default::default(),
                },
            )
            .unwrap();
            assert!(matches!(
                receive::<Request>(&mut stream).unwrap(),
                Request::Edit {
                    request: Some(_),
                    ..
                }
            ));
            drop(previous);
            paths::clear_embedded(&old_socket, false);
            std::fs::create_dir_all(new).unwrap();
            let replacement = local::Listener::bind(&new_socket).unwrap();
            replacement.set_nonblocking(true).unwrap();
            // The first machine read the write, but its reply was lost after replacement.
            drop(stream);
            replacement
        }
    });
    let request = Request::Edit {
        request: Some(RequestId::fresh()),
        edit: Edit::CloseTab {
            id: "t".into(),
            expect: None,
        },
    };
    let settled = deliver(&old_socket, &request, Duration::from_millis(400));
    let replacement = server.join().unwrap();
    assert!(
        matches!(settled, Settled::Unknown { sent: true, error } if fibo_core::delivery::host_absent(&error))
    );
    assert!(matches!(replacement.accept(), Err(e) if e.kind() == io::ErrorKind::WouldBlock));
    drop(replacement);
    paths::clear_embedded(&new_socket, false);
    std::fs::remove_dir(runtime).unwrap();
}

#[test]
fn the_relay_sidecar_keeps_the_machine_id_discovered_for_its_route() {
    let forward = Forward::new(
        Spec::new("alias".into()),
        PathBuf::from("/unused/workbench.sock"),
        true,
    );
    let program = Path::new("fibo");
    assert!(relay_argv(&forward, program).is_err());
    forward.learn(Via::Ssh, answer("machine-a")).unwrap();
    let (path, home, shell, machine, _) = answer("machine-a");
    forward
        .learn(Via::Relay, (path, home, shell, machine, Some(27)))
        .unwrap();
    for _ in 0..2 {
        let args = relay_argv(&forward, program).unwrap();
        assert!(args.windows(2).any(|kv| kv == ["--machine", "alias"]));
        assert!(args.windows(2).any(|kv| kv == ["--prefer-relay", "27"]));
        assert!(
            args.windows(2)
                .any(|kv| kv == ["--expect-machine-id", "machine-a"])
        );
    }
}

#[test]
fn automatic_relay_requires_an_identity_without_disabling_ssh() {
    let forward = Forward::new(
        Spec::new("alias".into()),
        PathBuf::from("/unused/workbench.sock"),
        true,
    );
    assert!(forward.learn(Via::Relay, answer("")).is_err());
    assert!(
        forward.info().is_none(),
        "never publish an unidentified relay"
    );
    let ways = forward.ways.as_ref().unwrap();
    assert!(ways.relay_rejected());
    assert!(!ways.is_stopped());
    forward.learn(Via::Ssh, answer("ssh-id")).unwrap();
    assert!(ready(&forward, Via::Ssh).is_ok());
    assert_eq!(forward.info().as_ref().unwrap().machine.0, "ssh-id");
    assert!(relay_argv(&forward, Path::new("fibo")).is_err());
}

#[test]
fn explicit_relay_can_still_use_a_pairing_without_a_machine_id() {
    let spec = Spec {
        via: Via::Relay,
        ..Spec::new("alias".into())
    };
    let forward = Forward::new(spec, PathBuf::from("/unused/workbench.sock"), false);
    forward.learn(Via::Relay, answer("")).unwrap();
    assert!(ready(&forward, Via::Relay).is_ok());
    let args = relay_argv(&forward, Path::new("fibo")).unwrap();
    assert!(!args.iter().any(|arg| arg == "--expect-machine-id"));
}

#[test]
fn relay_discovery_can_finish_after_the_ssh_deadline() {
    let forward = Forward::new(
        Spec::new("alias".into()),
        PathBuf::from("/unused/workbench.sock"),
        true,
    );
    let (_ssh_tx, ssh) = std::sync::mpsc::channel();
    let (relay_tx, relay) = std::sync::mpsc::channel();
    let ssh_until = Instant::now();
    let standby = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(25));
        let _ = relay_tx.send(Ok(answer("standby-machine")));
    });
    let pending = prepare_from_answers(&forward, &Attempt::default(), ssh, relay, ssh_until)
        .expect("the relay owns its standby deadline");
    assert!(
        pending.is_none(),
        "relay already answered when SSH was unavailable"
    );
    assert_eq!(
        forward.info().as_ref().unwrap().machine.0,
        "standby-machine"
    );
    standby.join().unwrap();
}

#[test]
fn a_known_ssh_identity_does_not_wait_for_relay_discovery() {
    let forward = Forward::new(
        Spec::new("alias".into()),
        PathBuf::from("/unused/workbench.sock"),
        true,
    );
    let (ssh_tx, ssh) = std::sync::mpsc::channel();
    ssh_tx.send(Ok(answer("ssh-machine"))).unwrap();
    let (relay_tx, relay) = std::sync::mpsc::channel();
    let pending = prepare_from_answers(&forward, &Attempt::default(), ssh, relay, Instant::now())
        .unwrap()
        .expect("SSH can proceed with the relay answer still pending");
    assert_eq!(forward.info().as_ref().unwrap().machine.0, "ssh-machine");
    relay_tx.send(Ok(answer("relay-finished"))).unwrap();
    assert_eq!(pending.recv().unwrap().unwrap().3.0, "relay-finished");
}

#[test]
fn cancelling_an_attempt_ends_a_pending_relay_discovery() {
    let attempt = Arc::new(Attempt::default());
    let (_relay_tx, relay) = std::sync::mpsc::channel();
    let (done, result) = std::sync::mpsc::channel();
    let waiting = attempt.clone();
    let worker = std::thread::spawn(move || {
        let _ = done.send(receive_about(relay, &waiting, None));
    });
    attempt.cancel();
    let error = result
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    worker.join().unwrap();
}

/// Hold Hello back until the opening request arrives. This tests a round trip,
/// not how fast the test machine happened to schedule a terminal reader.
#[test]
fn an_admitted_forward_opens_each_stream_in_one_round_trip() {
    use crate::connection::{Connection, RecognitionConnection};
    use crate::host::brief::{Held, Understood};
    use fibo_core::protocol::*;
    let root = std::env::temp_dir().join(format!("fb-open-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("workbench.sock");
    let _ = std::fs::remove_file(&path);
    let listener = local::Listener::bind(&path).unwrap();
    let f = Arc::new(Forward::new(Spec::new("far".into()), path.clone(), false));
    FORWARDS.lock().unwrap().push(f.clone());
    let opening = || {
        let mut s = listener.accept().unwrap();
        s.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        assert!(matches!(
            receive(&mut s).unwrap(),
            Request::Hello { major: MAJOR }
        ));
        let req = receive::<Request>(&mut s).expect("request waited for Hello");
        send(
            &mut s,
            CONTROL,
            &Reply::Hello {
                major: MAJOR,
                instance: "host".into(),
                build: Default::default(),
            },
        )
        .unwrap();
        (s, req)
    };
    let host = Host(Some(f.clone()));
    let loading =
        std::thread::spawn(move || crate::load_attached_workspace(&host, &Attempt::default()));
    let (mut s, req) = opening();
    assert!(matches!(req, Request::Workspace));
    send(
        &mut s,
        CONTROL,
        &Reply::Workspace(fibo_core::sample::every_state()),
    )
    .unwrap();
    loading.join().unwrap().unwrap();
    let socket = path.clone();
    let refresh = std::thread::spawn(move || {
        let status = RecognitionStatus {
            brief: true,
            brief_all: true,
            ..Default::default()
        };
        Held::default()
            .deliver(
                &socket,
                Request::Workspace,
                Understood::of(&status),
                Some("host"),
            )
            .1
            .into_result()
    });
    let (mut s, req) = opening();
    assert!(matches!(req, Request::BriefAll(None, inner) if matches!(*inner, Request::Workspace)));
    send(&mut s, CONTROL, &Reply::Workspace(Default::default())).unwrap();
    refresh.join().unwrap().unwrap();
    let (tx, _status) = futures::channel::mpsc::unbounded();
    let subscription = RecognitionConnection::new(&path, tx);
    let (_s, req) = opening();
    assert!(matches!(req, Request::WatchRecognition));
    drop(subscription);
    for take in [false, true] {
        let (tx, _wake) = futures::channel::mpsc::unbounded();
        let c = Connection::new(&path, "far", take, tx);
        let (mut s, req) = opening();
        if take {
            assert!(
                matches!(req,Request::Attach { id, takeover:true,watch:false,clipboard:true } if id=="far")
            );
        } else {
            assert!(matches!(req,Request::WatchPane { id, clipboard:true } if id=="far"));
        }
        assert!(
            c.send(Request::Input {
                bytes: b"held".to_vec(),
                lossy: false
            })
            .is_err()
        );
        s.set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        assert!(
            matches!(read_frame(&mut s),Err(e) if matches!(e.kind(),io::ErrorKind::TimedOut|io::ErrorKind::WouldBlock)),
            "input left before confirmation"
        );
        drop(c);
    }
    // An older host can reject the new view at open. A current one may
    // refuse a claim later. Neither ever sees the keys, even a key typed
    // before the initial Attach response arrived.
    use futures::StreamExt;
    for old_host in [true, false] {
        let (tx, mut wake) = futures::channel::mpsc::unbounded();
        let c = Connection::new(&path, "far", false, tx);
        let (mut s, req) = opening();
        assert!(matches!(req, Request::WatchPane { .. }));
        c.claim_input(b"secret".to_vec()).unwrap();
        if old_host {
            send(
                &mut s,
                CONTROL,
                &Reply::Error("unsupported or invalid request: unknown variant `WatchPane`, expected one of `Hello`, `Handoff`".into()),
            ).unwrap();
        } else {
            send(
                &mut s,
                CONTROL,
                &Reply::Attached {
                    writable: false,
                    cols: 80,
                    rows: 24,
                },
            )
            .unwrap();
            assert!(matches!(receive(&mut s).unwrap(), Request::ClaimInput));
            send(&mut s, ACK, &Reply::Error("denied".into())).unwrap();
        }
        futures::executor::block_on(wake.next()).unwrap();
        let state = crate::sync::lock(&c.state);
        assert!(!state.writable && state.claim.is_none());
        assert_eq!(
            state.error.as_deref(),
            old_host.then_some("请先在那台电脑上更新 Fibo，再打开远程终端")
        );
        assert_eq!(state.request_error.is_some(), !old_host);
        drop(state);
        drop(c);
        assert!(
            read_frame(&mut s).is_err(),
            "a refused claim forwarded input"
        );
    }
    FORWARDS
        .lock()
        .unwrap()
        .retain(|registered| !Arc::ptr_eq(registered, &f));
    drop(listener);
    std::fs::remove_dir_all(root).unwrap();
}
