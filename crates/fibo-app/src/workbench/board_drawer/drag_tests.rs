use super::*;
use crate::machines::{Remote, Spec};
use fibo_core::content::{Content, Turn};

pub(super) fn card() -> (Workspace, SessionTarget) {
    let now = now();
    let workspace = Workspace {
        outcome_versions: OutcomeVersions::begin("original".into()),
        terminals: vec![Terminal {
            id: "terminal".into(),
            space: "space".into(),
            argv: vec![],
            cwd: "/".into(),
            pid: None,
            state: ProcessState::Running,
            exit_code: None,
            error: None,
        }],
        agent_sessions: vec![
            AgentSession {
                id: "session".into(),
                runtime: Agent::Codex,
                cli_session_id: "cli-session".into(),
                terminal: Some("terminal".into()),
                current: true,
                task: None,
                outcome: Outcome::Open,
                updated: now,
                cwd: "/".into(),
                transcript: String::new(),
                name: String::new(),
                binding: None,
            }
            .into(),
        ],
        content: [(
            "session".into(),
            Arc::new(Content {
                interactive: true,
                turn: Turn::Completed,
                turn_key: "first".into(),
                updated: now,
                ..Content::default()
            }),
        )]
        .into_iter()
        .collect(),
        ..Workspace::default()
    };
    let target = SessionTarget {
        remote: None,
        id: "session".into(),
        version: workspace.session_outcome_version("session"),
        seen: SeenSession {
            turn: "first".into(),
            outcome: Outcome::Open,
        },
        terminal: Some("terminal".into()),
        instance: Some("original".into()),
    };
    (workspace, target)
}

fn column(workspace: &Workspace) -> Column {
    super::super::board::column_of(workspace, &workspace.agent_sessions[0], now()).unwrap()
}

#[test]
fn a_displayed_completion_does_not_take_a_later_decision_on_the_same_turn() {
    let (mut workspace, target) = card();
    let from = column(&workspace);
    workspace.edit(target.edit(Outcome::Completed)).unwrap();
    let seen = workspace.seen_session(&workspace.agent_sessions[0]);
    workspace
        .edit(Edit::SetOutcome {
            id: target.id.clone(),
            seen: Some(seen),
            outcome: Outcome::Open,
        })
        .unwrap();
    assert_eq!(column(&workspace), from);
    assert!(!target.current(&workspace, Some("original"), from));
}

#[test]
fn local_drop_reuses_the_displayed_turn_even_if_the_host_advances_after_validation() {
    let (mut workspace, target) = card();
    let from = column(&workspace);
    assert!(target.current(&workspace, Some("original"), from));
    let edit = target.edit(Outcome::Completed);
    Arc::make_mut(workspace.content.get_mut("session").unwrap()).turn_key = "second".into();
    assert_eq!(column(&workspace), from);
    assert!(!target.current(&workspace, Some("original"), from));
    assert!(workspace.edit(edit).is_err());
    assert_eq!(workspace.agent_sessions[0].outcome, Outcome::Open);
    assert_eq!(workspace.current_turn("session"), Some("second"));
    assert!(workspace.outcome_history.last("session").is_none());
}

#[test]
fn local_drop_rejects_a_rebound_terminal_or_a_changed_outcome() {
    let (mut workspace, target) = card();
    let from = column(&workspace);
    workspace.agent_sessions[0].current = false;
    workspace.agent_sessions.push(
        AgentSession {
            id: "replacement".into(),
            cli_session_id: "replacement".into(),
            current: true,
            ..workspace.agent_sessions[0].clone().into_inner()
        }
        .into(),
    );
    assert!(!target.current(&workspace, Some("original"), from));
    assert!(
        workspace
            .agent_sessions
            .iter()
            .all(|s| s.outcome == Outcome::Open)
    );

    let (mut workspace, target) = card();
    let from = column(&workspace);
    workspace.edit(target.edit(Outcome::Completed)).unwrap();
    assert!(!target.current(&workspace, Some("original"), from));
    assert_eq!(workspace.agent_sessions[0].outcome, Outcome::Completed);
    assert_eq!(column(&workspace), Column::Done);
}

#[test]
fn remote_drop_follows_the_original_attachment_after_reorder_and_rejects_replacement() {
    let (original, target) = card();
    let (other, _) = card(); // The same session and terminal IDs on another host.
    let from = column(&original);
    let mut machines = [
        Remote::new(Spec::new("host".into())),
        Remote::new(Spec::new("other".into())),
    ];
    let attachment = Arc::downgrade(&machines[0].view);
    assert_eq!(attached_index(&machines, &attachment), Some(0));
    machines.swap(0, 1);
    let mut workspaces = [other, original];
    let index = attached_index(&machines, &attachment).unwrap();
    assert_eq!(index, 1);
    assert!(!target.current(&workspaces[index], Some("restarted"), from));
    assert!(target.current(&workspaces[index], Some("original"), from));
    workspaces[index]
        .edit(target.edit(Outcome::Completed))
        .unwrap();
    assert_eq!(workspaces[0].agent_sessions[0].outcome, Outcome::Open);
    assert_eq!(workspaces[1].agent_sessions[0].outcome, Outcome::Completed);

    machines[index] = Remote::new(Spec::new("host".into()));
    assert_eq!(attached_index(&machines, &attachment), None);
}
