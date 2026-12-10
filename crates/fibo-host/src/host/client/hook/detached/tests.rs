use super::*;
use fibo_core::{
    content::{now, Turn},
    model::{AgentSession, BackgroundJob, Outcome},
    status,
};
use std::{fs, path::PathBuf};

const CLI_ID: &str = "f75de1f1-844d-4559-a6c6-6f4c8d060f89";
const ROW_ID: &str = "detached-row";

struct Fixture(PathBuf);

impl Fixture {
    fn open() -> (Self, Index, Workspace, String) {
        let dir = std::env::temp_dir().join(format!("fibo-detached-hook-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("logs")).unwrap();
        let f = Self(dir.canonicalize().unwrap());
        let logs = f.0.join("logs");
        let path = logs.join(format!("{CLI_ID}.jsonl"));
        let prompt = serde_json::json!({
            "type": "user", "sessionId": CLI_ID, "cwd": "/work", "timestamp": now(),
            "entrypoint": "cli", "userType": "external",
            "message": { "content": "Review this draft" }
        });
        fs::write(&path, format!("{prompt}\n")).unwrap();
        let mut index = Index::open(&f.0, vec![(Agent::Claude, logs)]).unwrap();
        index.initialize().unwrap();
        let observed = index.update(Agent::Claude, &path, true).unwrap().unwrap();
        let path = observed.path;
        assert_eq!(observed.cli_id, CLI_ID);
        let mut workspace = Workspace::default();
        workspace.agent_sessions.push(
            AgentSession {
                id: ROW_ID.into(),
                runtime: Agent::Claude,
                cli_session_id: CLI_ID.into(),
                terminal: None,
                current: false,
                task: None,
                outcome: Outcome::Open,
                updated: now(),
                cwd: "/work".into(),
                transcript: path.clone(),
                name: String::new(),
                binding: None,
            }
            .into(),
        );
        workspace.background_jobs.push(BackgroundJob {
            runtime: Agent::Claude,
            cli_session_id: CLI_ID.into(),
            id: "f75de1f1".into(),
        });
        (f, index, workspace, path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn detached_background_question_and_approval_reach_the_existing_session() {
    let (_fixture, index, mut workspace, path) = Fixture::open();
    let question = HookFacts {
        question: Some(("Which draft?".into(), vec!["Short".into(), "Long".into()])),
        ..Default::default()
    };
    apply(
        &mut workspace,
        &index,
        Agent::Claude,
        CLI_ID,
        &path,
        "PermissionRequest",
        &question,
    )
    .unwrap();
    let session = &workspace.agent_sessions[0];
    assert_eq!(session.terminal, None);
    assert!(!session.current);
    assert!(status::asks_for_you(&workspace, session, now()));
    let card = workspace.content.get(ROW_ID).unwrap();
    assert_eq!(card.turn, Turn::Waiting);
    assert_eq!(card.waiting, "Which draft?");
    assert_eq!(card.choices, ["Short", "Long"]);
    assert!(workspace.resume_command(session).contains(" attach "));

    let report = |workspace: &mut Workspace, event| {
        apply(
            workspace,
            &index,
            Agent::Claude,
            CLI_ID,
            "",
            event,
            &HookFacts::default(),
        )
    };
    report(&mut workspace, "PostToolUse").unwrap();
    assert_eq!(workspace.content[ROW_ID].turn, Turn::Running);
    report(&mut workspace, "PermissionRequest").unwrap();
    assert_eq!(workspace.content[ROW_ID].turn, Turn::Waiting);
    assert!(workspace.content[ROW_ID].choices.is_empty());
}

#[test]
fn detached_hook_rejects_an_unlisted_job_or_different_transcript() {
    let (fixture, index, mut workspace, path) = Fixture::open();
    let report = |workspace: &mut Workspace, path| {
        apply(
            workspace,
            &index,
            Agent::Claude,
            CLI_ID,
            path,
            "PermissionRequest",
            &HookFacts::default(),
        )
    };
    let other = fixture.0.join("logs/other.jsonl");
    fs::write(&other, "{}\n").unwrap();
    assert!(report(&mut workspace, other.to_str().unwrap()).is_err());
    workspace.background_jobs.clear();
    assert!(report(&mut workspace, &path).is_err());
    assert!(!workspace.content.contains_key(ROW_ID));
    assert_ne!(
        index
            .card_for(Agent::Claude, CLI_ID, &path)
            .unwrap()
            .unwrap()
            .turn,
        Turn::Waiting
    );
}
