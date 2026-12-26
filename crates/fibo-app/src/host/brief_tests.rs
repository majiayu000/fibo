use super::{Held, Understood};
use fibo_core::delivery::Settled;
use fibo_core::protocol::{CONTROL, MAJOR, Reply, Request, receive, send};
use fibo_core::workspace_delta::{Index, diff};
use std::os::unix::net::UnixListener;
use std::sync::{Arc, Mutex};

/// A host that answers every `Brief` with `now` against what it was asked for; `stale`
/// answers one against the last it sent instead, as a reply that crossed another does.
struct Fake {
    now: Mutex<fibo_core::model::Workspace>,
    sent: Mutex<Vec<Index>>,
    asked: Mutex<Vec<Option<u64>>>,
    stale: Mutex<bool>,
    edits: Mutex<usize>,
    refuse_reads: Mutex<bool>,
}
fn serve(name: &str) -> (std::path::PathBuf, Arc<Fake>) {
    let dir = std::env::temp_dir().join(format!("fibo-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("workbench.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let fake = Arc::new(Fake {
        now: Mutex::new(fibo_core::sample::every_state()),
        sent: Mutex::default(),
        asked: Mutex::default(),
        stale: Mutex::default(),
        edits: Mutex::default(),
        refuse_reads: Mutex::default(),
    });
    let host = Arc::clone(&fake);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let _: Request = receive(&mut stream).unwrap();
            let hello = Reply::Hello {
                major: MAJOR,
                instance: "fake".into(),
                build: Default::default(),
            };
            send(&mut stream, CONTROL, &hello).unwrap();
            let (since, fields, request) = match receive(&mut stream).unwrap() {
                Request::Brief(since, request) => (since, false, request),
                Request::BriefAll(since, request) => (since, true, request),
                other => panic!("not brief: {other:?}"),
            };
            if matches!(
                *request,
                Request::Edit { .. } | Request::LaunchTaskSplit { .. }
            ) {
                *host.edits.lock().unwrap() += 1;
            } else if *host.refuse_reads.lock().unwrap() {
                send(&mut stream, CONTROL, &Reply::Error("refresh failed".into())).unwrap();
                continue;
            }
            host.asked.lock().unwrap().push(since);
            let mut sent = host.sent.lock().unwrap();
            let stale = std::mem::take(&mut *host.stale.lock().unwrap());
            let base = match stale {
                true => sent.last(),
                false => sent.iter().find(|i| Some(i.stamp) == since),
            };
            let (delta, index) = diff(host.now.lock().unwrap().clone(), base, fields).unwrap();
            sent.push(index);
            send(
                &mut stream,
                CONTROL,
                &Reply::WorkspaceDelta(Box::new(delta)),
            )
            .unwrap();
        }
    });
    (socket, fake)
}
const ALL: Understood = Understood {
    brief: true,
    all: true,
};
fn workspace(settled: Settled) -> fibo_core::model::Workspace {
    match settled {
        Settled::Confirmed(Reply::Workspace(w)) => w,
        other => panic!("{other:?}"),
    }
}

/// Over a slow link to another machine, a whole workspace on every change kept the link
/// full and typing there seconds behind. The second refresh names the first's workspace
/// and the window still gets the whole one back.
#[test]
fn a_refresh_asks_for_what_changed_since_the_last_and_gets_the_whole() {
    let (socket, fake) = serve("brief-refresh");
    let held = Held::default();
    let first = workspace(
        held.deliver(&socket, Request::Workspace, ALL, Some("fake"))
            .1,
    );
    let session = first.agent_sessions[0].id.clone();
    fake.now
        .lock()
        .unwrap()
        .content
        .get_mut(&session)
        .map(std::sync::Arc::make_mut)
        .unwrap()
        .title = "新标题".into();
    let second = workspace(
        held.deliver(&socket, Request::Workspace, ALL, Some("fake"))
            .1,
    );
    let asked = fake.asked.lock().unwrap().clone();
    assert_eq!(asked[0], None);
    assert_eq!(asked[1], Some(fake.sent.lock().unwrap()[0].stamp));
    assert_eq!(second.content[&session].title, "新标题");
    assert_eq!(second.agent_sessions.len(), first.agent_sessions.len());
}

/// A delta against a workspace this window no longer holds is asked for again whole.
#[test]
fn a_delta_whose_base_is_gone_here_is_asked_for_whole() {
    let (socket, fake) = serve("brief-gone");
    let held = Held::default();
    workspace(
        held.deliver(&socket, Request::Workspace, ALL, Some("fake"))
            .1,
    );
    held.0.lock().unwrap().clear();
    *fake.stale.lock().unwrap() = true;
    let w = workspace(
        held.deliver(&socket, Request::Workspace, ALL, Some("fake"))
            .1,
    );
    assert_eq!(fake.asked.lock().unwrap().len(), 3, "asked again");
    assert_eq!(fake.asked.lock().unwrap()[2], None);
    assert_eq!(
        w.agent_sessions.len(),
        fake.now.lock().unwrap().agent_sessions.len()
    );
}

#[test]
fn a_confirmed_edit_never_repeats_when_its_view_is_gone() {
    use fibo_core::{model::Edit, protocol::RequestId};

    let (socket, fake) = serve("brief-edit-gone");
    let held = Held::default();
    let w = workspace(
        held.deliver(&socket, Request::Workspace, ALL, Some("fake"))
            .1,
    );
    for failed in [false, true] {
        held.0.lock().unwrap().clear();
        *fake.stale.lock().unwrap() = true;
        *fake.refuse_reads.lock().unwrap() = failed;
        let edit = Request::Edit {
            request: Some(RequestId::fresh()),
            edit: Edit::AddTask(w.tasks[0].clone()),
        };
        let (_, settled, sync_error) = held.deliver(&socket, edit, ALL, Some("fake"));
        assert_eq!(*fake.edits.lock().unwrap(), 1 + usize::from(failed));
        if failed {
            assert!(matches!(settled, Settled::Confirmed(Reply::Ok)));
            assert_eq!(sync_error.as_deref(), Some("refresh failed"));
        } else {
            assert_eq!(sync_error, None);
            workspace(settled);
        }
    }
}

#[test]
fn an_opening_read_cannot_cache_a_different_hosts_delta() {
    let (socket, _) = serve("brief-crossed");
    let held = Held::default();
    let (instance, reply, _) = held.deliver(&socket, Request::Workspace, ALL, Some("previous"));
    assert_eq!(instance.as_deref(), Some("fake"));
    assert_eq!(
        reply.into_result().unwrap_err().kind(),
        std::io::ErrorKind::Interrupted
    );
    assert!(held.newest(0).is_none());
}

/// A stable attachment may outlive its host process. The second host gets the same write
/// id, without a delta base that only the previous process understands.
#[test]
fn an_edit_retries_across_an_ordinary_host_restart_without_its_old_delta_base() {
    use fibo_core::model::{Edit, Workspace};
    use fibo_core::protocol::RequestId;

    let dir = std::env::temp_dir().join(format!("fibo-retry-instance-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let socket = dir.join("s");
    let listener = UnixListener::bind(&socket).unwrap();
    let held = Held::default();
    let (base, _) = diff(Workspace::default(), None, true).unwrap();
    let stamp = base.stamp;
    held.take(base).unwrap();
    let id = RequestId::fresh();
    let host = std::thread::spawn({
        let id = id.clone();
        move || {
            for instance in ["before", "after"] {
                let (mut stream, _) = listener.accept().unwrap();
                assert!(matches!(
                    receive(&mut stream).unwrap(),
                    Request::Hello { .. }
                ));
                send(
                    &mut stream,
                    CONTROL,
                    &Reply::Hello {
                        major: MAJOR,
                        instance: instance.into(),
                        build: Default::default(),
                    },
                )
                .unwrap();
                let ask = receive::<Request>(&mut stream).unwrap();
                let edit = if instance == "before" {
                    let Request::BriefAll(Some(since), edit) = ask else {
                        panic!("{ask:?}")
                    };
                    assert_eq!(since, stamp);
                    *edit
                } else {
                    ask
                };
                assert!(matches!(edit, Request::Edit { request: Some(got), .. } if got == id));
                if instance == "after" {
                    send(
                        &mut stream,
                        CONTROL,
                        &Reply::Workspace(Workspace {
                            revision: 2,
                            ..Workspace::default()
                        }),
                    )
                    .unwrap();
                }
            }
        }
    });
    let (instance, reply, _) = held.deliver(
        &socket,
        Request::Edit {
            request: Some(id),
            edit: Edit::CloseTab {
                id: "tab".into(),
                expect: None,
            },
        },
        ALL,
        Some("before"),
    );
    host.join().unwrap();
    assert_eq!(instance.as_deref(), Some("after"));
    assert_eq!(workspace(reply).revision, 2);
    assert!(
        held.newest(1).is_none(),
        "the preceding instance's cache remains separate"
    );
    std::fs::remove_file(socket).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn task_split_launch_uses_the_last_workspace_as_its_base() {
    use fibo_core::layout::Axis;
    let (socket, fake) = serve("brief-task-split");
    let held = Held::default();
    let first = workspace(
        held.deliver(&socket, Request::Workspace, ALL, Some("fake"))
            .1,
    );
    let split = Request::LaunchTaskSplit {
        tab: "tab".into(),
        target: "original".into(),
        axis: Axis::Right,
        task: "todo".into(),
        launch: Box::new(Request::Launch {
            id: "new".into(),
            space: "s".into(),
            argv: vec!["/bin/sh".into()],
            cwd: "/tmp".into(),
            cols: 80,
            rows: 24,
            scheme: Default::default(),
            colors: None,
            start: None,
        }),
    };
    let stamp = held.latest().unwrap();
    fake.now.lock().unwrap().revision += 1;
    let after = workspace(held.deliver(&socket, split, ALL, Some("fake")).1);
    assert_eq!(after.revision, first.revision + 1);
    assert_eq!(*fake.asked.lock().unwrap(), [None, Some(stamp)]);
    assert_eq!(*fake.edits.lock().unwrap(), 1);
}
