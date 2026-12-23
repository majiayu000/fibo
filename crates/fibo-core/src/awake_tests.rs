use super::*;
use crate::content::{Content, Turn};
use crate::model::*;

const NOW: u64 = 10 * 86_400;
const HOUR: u64 = 3600;

/// One conversation in a tab whose turn became `turn` at `at`.
fn workspace(turn: Turn, at: u64) -> Workspace {
    let mut w = Workspace::default();
    w.terminals.push(Terminal {
        id: "t".into(),
        space: "sp".into(),
        argv: vec![],
        cwd: "/tmp".into(),
        pid: None,
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
    w.tabs.push(Tab {
        id: "tab".into(),
        space: "sp".into(),
        default_task: None,
        title: String::new(),
        layout: Some(crate::layout::Layout::Leaf("t".into())),
    });
    w.agent_sessions.push(
        AgentSession {
            id: "s".into(),
            runtime: Agent::Codex,
            cli_session_id: "c".into(),
            terminal: Some("t".into()),
            current: true,
            task: None,
            outcome: Outcome::Open,
            updated: at,
            cwd: "/tmp".into(),
            transcript: "f".into(),
            binding: None,
            name: String::new(),
        }
        .into(),
    );
    w.content.insert(
        "s".into(),
        std::sync::Arc::new(Content {
            updated: at,
            turn_started: at,
            turn_key: "turn1".into(),
            turn,
            interactive: true,
            asks: vec![crate::content::Quote::default()],
            ..Default::default()
        }),
    );
    w
}
fn look(w: &Workspace, seen: &mut Seen, now: u64) -> Option<Kept> {
    wanted(w, &BTreeSet::new(), seen, now)
}

#[test]
fn a_session_waiting_for_you_counts_for_two_hours_and_a_working_one_does_not() {
    for turn in [Turn::Waiting, Turn::Completed, Turn::Error] {
        let w = workspace(turn, NOW);
        let mut seen = Seen::new();
        let kept = look(&w, &mut seen, NOW + 60).unwrap();
        assert_eq!((kept.waiting, kept.scheduled), (1, 0));
        assert_eq!(kept.until, NOW + WAIT_FOR);
        assert!(look(&w, &mut seen, NOW + WAIT_FOR - 1).is_some());
        assert_eq!(look(&w, &mut seen, NOW + WAIT_FOR), None);
        // The host started again long after: the wait is as old as it was.
        assert_eq!(look(&w, &mut Seen::new(), NOW + 5 * HOUR), None);
    }
    let working = workspace(Turn::Running, NOW);
    assert_eq!(look(&working, &mut Seen::new(), NOW + 60), None);
    let mut quiet = workspace(Turn::Waiting, NOW);
    quiet.quiet_spaces.insert("sp".into());
    assert_eq!(look(&quiet, &mut Seen::new(), NOW + 60), None);
}

#[test]
fn a_forgotten_wait_whose_log_keeps_moving_still_ends_and_a_new_turn_starts_over() {
    let mut w = workspace(Turn::Waiting, NOW);
    let mut seen = Seen::new();
    assert!(look(&w, &mut seen, NOW).is_some());
    let touch = |w: &mut Workspace, at, key: &str| {
        let c = std::sync::Arc::make_mut(w.content.get_mut("s").unwrap());
        c.updated = at;
        c.turn_key = key.into();
    };
    touch(&mut w, NOW + WAIT_FOR, "turn1");
    assert_eq!(look(&w, &mut seen, NOW + WAIT_FOR), None);
    touch(&mut w, NOW + WAIT_FOR, "turn2");
    assert!(look(&w, &mut seen, NOW + WAIT_FOR).is_some());
}

#[test]
fn an_agent_asking_before_any_conversation_counts_too() {
    let mut w = workspace(Turn::Waiting, NOW);
    w.agent_sessions.clear();
    w.content.clear();
    let mut seen = Seen::new();
    let asks = BTreeSet::from(["t"]);
    assert_eq!(wanted(&w, &asks, &mut seen, NOW).unwrap().waiting, 1);
    assert_eq!(wanted(&w, &asks, &mut seen, NOW + WAIT_FOR), None);
}

#[test]
fn only_what_was_ticked_and_is_soon_due_counts() {
    let due = NOW + 9 * HOUR;
    let mut w = Workspace::default();
    w.tasks.push(Task {
        id: "todo".into(),
        space: "sp".into(),
        title: "t".into(),
        description: String::new(),
        acceptance: vec![],
        agent: Agent::Claude,
    });
    let mut seen = Seen::new();
    assert_eq!(look(&w, &mut seen, due), None, "nothing ticked");
    let start = |hold| Scheduled {
        work: Work::Start {
            task: "todo".into(),
            with: TaskStart {
                agent: Agent::Claude,
                cwd: "/tmp".into(),
            },
        },
        armed: NOW,
        due,
        step: Step::Waiting {
            hold,
            again: 0,
            tried: None,
        },
    };
    w.scheduled = Some([("todo".to_owned(), start(None))].into());
    assert_eq!(look(&w, &mut seen, due - SOON - 1), None);
    let kept = look(&w, &mut seen, due - SOON).unwrap();
    assert_eq!((kept.waiting, kept.scheduled), (0, 1));
    assert_eq!(kept.until, due + LATE);
    assert!(look(&w, &mut seen, due + LATE - 1).is_some());
    assert_eq!(look(&w, &mut seen, due + LATE), None);

    let set = |w: &mut Workspace, e| w.scheduled = Some([("todo".to_owned(), e)].into());
    set(&mut w, start(Some(Hold::Missed)));
    assert_eq!(look(&w, &mut seen, due), None, "it waits for your yes");
    set(&mut w, start(None));
    w.task_outcomes.insert("todo".into(), Outcome::Completed);
    assert_eq!(look(&w, &mut seen, due), None, "it will not start");
}
