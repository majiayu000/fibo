//! Pass the same list replies a phone receives to its actual grouping functions.
//! Linux CI runs this after installing Bun. No saved snapshots or user data.
use super::*;
use fibo_core::{
    content::{now, Turn},
    sample::every_state,
    status::{self, Status, TaskState::*},
    status_group,
};
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
#[ignore = "requires Bun and the mobile dependencies"]
fn host_and_phone() {
    let dir = std::env::temp_dir().join(format!("fibo-compare-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let read =
        |w: &Workspace| list::list(w, &Default::default(), &dir.join("sock"), Role::Full).unwrap();
    let mut sessions = vec![];
    let mut todos = vec![];
    let at = now();
    for g in Status::ALL {
        let mut w = every_state();
        let id = match g {
            Status::Paused | Status::Closed => "review",
            Status::Stale => "exited",
            _ => g.key(),
        };
        w.agent_sessions.retain(|s| s.id == id);
        let s = &mut w.agent_sessions[0];
        let c = w.content.get_mut(id).map(std::sync::Arc::make_mut);
        match g {
            Status::Paused => c.unwrap().turn = Turn::Interrupted,
            Status::Deferred => c.unwrap().turn = Turn::Completed,
            Status::Closed => w
                .change_outcome(id, Outcome::Completed, at, "grid")
                .unwrap(),
            Status::Stale => {
                s.current = false;
                s.updated = at - 4 * 86400;
                let c = c.unwrap();
                c.updated = s.updated;
                c.turn_started = c.updated;
            }
            _ => (),
        }
        let s = &w.agent_sessions[0];

        let actual = status::of(&w, s, at);
        assert_eq!(actual, g);
        sessions.push(json!({
          "state":g.key(), "label":g.label(), "session":id, "needs":w.needs_you(s,at),
          "phase":actual.phase().key(),"column":status_group::column(&w,s,at).map(|c|c.key()),
          "list":read(&w)
        }));
    }
    for t in [
        NotStarted, Noted, Claimed, Idle, Working, Settled, Proven, Completed, Deferred, Abandoned,
    ] {
        use fibo_core::model::{AcceptanceCriterion, CriterionEvidence, TaskNote};
        let mut w = every_state();
        w.agent_sessions
            .retain(|s| s.id == "tasked" && matches!(t, Working | Settled));
        let log = w.task_logs.entry("task".into()).or_default();
        match t {
            Settled => w
                .change_outcome("tasked", Outcome::Completed, at, "grid")
                .unwrap(),
            Completed | Abandoned | Deferred => {
                w.task_outcomes.insert(
                    "task".into(),
                    match t {
                        Completed => Outcome::Completed,
                        Abandoned => Outcome::Abandoned,
                        _ => Outcome::Deferred {
                            until: at + 600,
                            reason: "grid".into(),
                        },
                    },
                );
            }
            Idle => log.created = Some(at - 15 * 86400),
            Noted | Claimed => log.notes.push(TaskNote {
                at,
                session: None,
                text: "grid".into(),
                done: t == Claimed,
            }),
            Proven => w.tasks[0].acceptance.push(AcceptanceCriterion {
                id: "c".into(),
                description: "grid".into(),
                evidence: vec![CriterionEvidence {
                    session: "s".into(),
                    record: fibo_core::content::Evidence {
                        kind: "test".into(),
                        summary: "grid".into(),
                        exit_code: Some(0),
                        at,
                        source: Default::default(),
                    },
                }],
            }),
            _ => (),
        }
        assert_eq!(status::task_state(&w, &w.tasks[0], at), t);

        todos.push(
            json!({"state":t.key(), "label":t.label(), "rank":t.rank(), "todos":read(&w)["todos"]}),
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
    let mut child = Command::new("bun")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mobile"))
        .arg("test/consistency.ts")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input
        .write_all(
            json!({"sessions":sessions,"todos":todos})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    drop(input);
    assert!(child.wait().unwrap().success());
}
