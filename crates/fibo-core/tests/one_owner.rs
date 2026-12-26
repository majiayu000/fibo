//! Each fact about a conversation has one owner in core; these check the owners agree
//! with each other on every sample case and after any sequence of edits. The surfaces
//! (window, menu bar, CLI, phone, plugins) have their own tests that they read these.
use fibo_core::content::now;
use fibo_core::model::*;
use fibo_core::sample::{CASES, every_state};
use fibo_core::status::{self, Status};

/// A tab holding one live conversation is called what that conversation is called.
fn names_agree(w: &Workspace) -> Result<(), String> {
    let none = std::collections::HashMap::new();
    for s in w.agent_sessions.iter().filter(|s| s.current) {
        let Some(tab) = w.sole_session_tab(s) else {
            continue;
        };
        let (tab_name, name) = (w.tab_title(tab, &none, None), w.session_title(s));
        if w.session_name(s).is_some() && tab_name != name {
            return Err(format!(
                "{}: tab says {tab_name:?}, sidebar says {name:?}",
                s.id
            ));
        }
        // A side tab keeps the default it was opened with for when it holds several.
        if !tab.title.is_empty() && !tab.is_side() {
            return Err(format!("{}: tab {} still keeps its own name", s.id, tab.id));
        }
    }
    Ok(())
}

#[test]
fn every_sample_reads_one_name_one_state() {
    let w = every_state();
    names_agree(&w).unwrap();
    let at = now();
    let by = |id: &str| w.agent_sessions.iter().find(|s| s.id == id).unwrap();
    assert_eq!(w.session_title(by("renamed")), "我起的名");
    // Its own first ask comes before the to-do's title; the tab is the one the to-do names.
    assert_eq!(w.session_title(by("tasked")), "第一句话 帮我看看登录");
    // A name pinned on the tab before names had one owner moved onto its conversation.
    assert_eq!(w.session_title(by("tab-named")), "部署");
    assert_eq!(w.terminal_tab_title("pty-tab-named"), "部署");
    // The phone and the CLI read the same folder the sidebar does.
    let sub = w.terminals.iter().find(|t| t.id == "pty-subdir").unwrap();
    assert_eq!(w.terminal_cwd(sub), "/project/web");
    // 要你处理 is every stopped turn that is yours (asking, failed, finished for you to
    // check), current in a tab, not put off, closed or hidden. One set to wake later goes
    // on by itself: it is in 在跑 (12-03).
    let needs: Vec<_> = CASES
        .iter()
        .filter(|c| w.needs_you(by(c), at))
        .copied()
        .collect();
    assert_eq!(
        needs,
        [
            "waiting",
            "error",
            "review",
            "renamed",
            "tasked",
            "tab-named",
            // Its terminal failed but sits in its tab: a failed turn still asks.
            "exited",
            "subdir"
        ]
    );
    for case in CASES {
        let s = by(case);
        let st = status::of(&w, s, at);
        let expected = match *case {
            "waiting" | "deferred" | "hidden" => "waiting",
            "running" | "split" | "split-two" => "working",
            _ => "idle",
        };
        assert_eq!(st.phase().key(), expected, "{case}");
        if w.needs_you(s, at) {
            assert!(
                st.needs_you(),
                "{case}: counted as needing you while {st:?}"
            );
        }
    }
    assert_eq!(status::of(&w, by("background"), at), Status::Background);
    assert!(Status::Background.moving() && !Status::Background.needs_you());
    assert_eq!(status::of(&w, by("closed"), at), Status::Closed);
}

/// The board's column, the `column` a host sends on a remote card (read back by the
/// other machine and the phone) and the sidebar's group and tier agree on every case.
#[test]
fn board_cards_and_sidebar_group_each_sample_alike() {
    use fibo_core::sidebar::Bucket;
    use fibo_core::status_group::{Column, bucket, column, rank};
    let w = every_state();
    let at = now();
    for case in CASES {
        let s = w.agent_sessions.iter().find(|s| s.id == *case).unwrap();
        let st = status::of(&w, s, at);
        let col = column(&w, s, at);
        assert_eq!(col.and_then(|c| Column::from_key(c.key())), col, "{case}");
        let b = bucket(st);
        match col {
            Some(Column::Needs) => {
                assert!(
                    w.needs_you(s, at) && b == Bucket::Attention,
                    "{case}: {b:?}"
                );
                // Every state 要你处理 holds has its own place ahead of a row outside
                // it; 等后台 once fell behind with the stopped ones.
                assert!(
                    rank(st, true) < rank(Status::Deferred, true),
                    "{case}: {st:?}"
                );
            }
            Some(Column::Running) => assert_eq!(b, Bucket::Running, "{case}"),
            Some(Column::Stale) => assert_eq!(b, Bucket::Stale, "{case}"),
            Some(Column::Review) => assert!(
                b == Bucket::Stopped || (b == Bucket::Attention && !w.needs_you(s, at)),
                "{case}: {b:?}"
            ),
            Some(Column::Done | Column::Todo) | None => {
                assert!(!w.needs_you(s, at), "{case}: needs you but off 要你处理")
            }
        }
    }
}

/// A tiny deterministic generator, so a failure names the seed that reproduces it.
struct Lcg(u64);
impl Lcg {
    fn pick(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n
    }
}

/// Renaming from the tab, renaming from the sidebar, a new conversation in the same
/// terminal, marking done or putting off: after every step the tab and the sidebar
/// still name each conversation the same, and nothing counts as needing you that is
/// not waiting or failed.
#[test]
fn any_sequence_of_edits_keeps_one_name() {
    for seed in 0..200u64 {
        let mut w = every_state();
        let mut rng = Lcg(seed);
        for step in 0..40 {
            let live: Vec<AgentSession> = w
                .agent_sessions
                .iter()
                .filter(|s| s.current)
                .map(|s| AgentSession::clone(s))
                .collect();
            let s = &live[rng.pick(live.len())];
            let name = ["", "甲", "乙 丙", "部署"][rng.pick(4)].to_owned();
            match rng.pick(5) {
                // The tab's rename field: a tab holding one conversation renames it.
                0 => match w.terminal_tab(s.terminal.as_deref().unwrap()).cloned() {
                    Some(_) if w.sole_session_tab(s).is_some() => w
                        .edit(Edit::RenameSession {
                            id: s.id.clone(),
                            name,
                        })
                        .unwrap(),
                    Some(tab) => w
                        .edit(Edit::RenameTab {
                            id: tab.id,
                            title: name,
                        })
                        .unwrap(),
                    None => (),
                },
                1 => w
                    .edit(Edit::RenameSession {
                        id: s.id.clone(),
                        name,
                    })
                    .unwrap(),
                // A new conversation starts in the same terminal.
                2 => {
                    let mut next = s.clone();
                    next.id = format!("{}-{step}", s.id);
                    next.cli_session_id = format!("cli-{}-{step}", s.id);
                    next.name = String::new();
                    next.outcome = Outcome::Open;
                    w.observe_agent(next).unwrap();
                }
                3 => w
                    .edit(Edit::SetOutcome {
                        seen: None,
                        id: s.id.clone(),
                        outcome: Outcome::Completed,
                    })
                    .unwrap_or(()),
                _ => (),
            }
            names_agree(&w).unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}"));
            let at = now();
            for s in &w.agent_sessions {
                if w.needs_you(s, at) {
                    assert!(status::of(&w, s, at).needs_you(), "seed {seed} step {step}");
                }
            }
        }
    }
}

/// A todo and its sessions: closing the todo stops its sessions asking for you and
/// stops it taking new conversations; sessions all marked done show on the todo.
#[test]
fn a_todo_and_its_sessions_move_together() {
    use fibo_core::status::{TaskState, task_state};
    let mut w = every_state();
    let at = now();
    let task = w.tasks[0].clone();
    // `waiting` asks for you; hang it on the todo.
    w.agent_sessions
        .iter_mut()
        .find(|s| s.id == "waiting")
        .unwrap()
        .task = Some(task.id.clone());
    let waiting = |w: &Workspace| {
        w.agent_sessions
            .iter()
            .find(|s| s.id == "waiting")
            .unwrap()
            .clone()
    };
    assert!(w.needs_you(&waiting(&w), at));
    assert_eq!(task_state(&w, &task, at), TaskState::Working);
    w.edit(Edit::SetTaskOutcome {
        seen: None,
        id: task.id.clone(),
        outcome: Outcome::Completed,
    })
    .unwrap();
    assert_eq!(task_state(&w, &task, at), TaskState::Completed);
    assert!(
        !w.needs_you(&waiting(&w), at),
        "a closed todo's session stops asking"
    );
    // A new conversation in the todo's tab does not join the closed todo.
    if let Some(tab) = w.tabs.iter_mut().find(|t| t.id == "tab-review") {
        tab.default_task = Some(task.id.clone());
    }
    let mut next = w
        .agent_sessions
        .iter()
        .find(|s| s.id == "review")
        .unwrap()
        .clone();
    next.id = "review-next".into();
    next.cli_session_id = "cli-review-next".into();
    next.task = None;
    w.observe_agent(next.into_inner()).unwrap();
    let next = w
        .agent_sessions
        .iter()
        .find(|s| s.id == "review-next")
        .unwrap();
    assert_eq!(next.task, None);
}

#[test]
fn a_started_todo_stays_unfinished_until_you_close_it() {
    let mut w = every_state();
    w.tasks.clear();
    w.task_outcomes.clear();
    w.tasks.push(Task {
        id: "t".into(),
        space: w.spaces[0].id.clone(),
        title: "事".into(),
        description: String::new(),
        acceptance: vec![],
        agent: Agent::default(),
    });
    w.agent_sessions[0].task = Some("t".into());
    assert!(status::open_todos(&w, now()).is_empty());
    assert_eq!(status::unfinished_todos(&w, now()).len(), 1);
    w.task_outcomes.insert("t".into(), Outcome::Completed);
    assert!(status::unfinished_todos(&w, now()).is_empty());
}

#[test]
fn the_newest_todo_comes_first() {
    let mut w = Workspace::default();
    for (id, at) in [("old", 10), ("new", 30), ("mid", 20), ("legacy", 0)] {
        w.tasks.push(Task {
            id: id.into(),
            space: "s".into(),
            title: id.into(),
            description: String::new(),
            acceptance: vec![],
            agent: Default::default(),
        });
        w.task_logs.insert(
            id.into(),
            fibo_core::model::TaskLog {
                created: Some(at).filter(|at| *at > 0),
                ..Default::default()
            },
        );
    }
    let order: Vec<_> = (status::unfinished_todos(&w, 100).iter())
        .map(|t| t.id.as_str())
        .collect();
    assert_eq!(order, ["new", "mid", "old", "legacy"]);
}

#[test]
fn move_tab_missing_target_leaves_tabs_unchanged() {
    let mut w = every_state();
    let before = w.tabs.clone();
    let id = w.tabs[0].id.clone();
    let err = w.edit(Edit::MoveTab {
        id,
        before: Some("missing-tab".into()),
    });
    assert!(err.is_err());
    assert_eq!(w.tabs, before);
}

#[test]
fn save_session_task_and_add_task_from_bump_revision_once() {
    let mut w = every_state();
    let space = w.spaces[0].id.clone();
    let session = w.agent_sessions[0].id.clone();
    let task = |id: &str| Task {
        id: id.into(),
        space: space.clone(),
        title: id.into(),
        description: String::new(),
        acceptance: vec![],
        agent: Agent::default(),
    };
    let rev0 = w.revision;
    w.edit(Edit::SaveSessionTask {
        session: session.clone(),
        task: task("tk-save"),
    })
    .unwrap();
    assert_eq!(w.revision, rev0 + 1);
    w.edit(Edit::AddTaskFrom {
        session: Some(session),
        task: task("tk-from"),
    })
    .unwrap();
    assert_eq!(w.revision, rev0 + 2);
}

#[test]
fn exhaustive_state_machine_invariants() {
    use fibo_core::content::{Background, Content, Quote, Turn};
    use fibo_core::layout::Layout;
    use fibo_core::sidebar::Bucket;
    use fibo_core::status::EXTERNAL_RUNNING_TTL_SECS;
    use fibo_core::status_group::{self, Column};
    const NOW: u64 = 30 * 86_400;
    let term_states = [
        None,
        Some((None, false)),
        Some((Some(ProcessState::Running), true)),
        Some((Some(ProcessState::Running), false)),
        Some((Some(ProcessState::Starting), true)),
        Some((Some(ProcessState::Exited), true)),
        Some((Some(ProcessState::Failed), true)),
    ];
    let outcomes = [
        Outcome::Open,
        Outcome::Completed,
        Outcome::Abandoned,
        Outcome::Deferred {
            until: NOW + 3600,
            reason: String::new(),
        },
        Outcome::Deferred {
            until: NOW - 3600,
            reason: String::new(),
        },
    ];
    let turns = [
        Turn::Unknown,
        Turn::Running,
        Turn::Waiting,
        Turn::Completed,
        Turn::Interrupted,
        Turn::Error,
    ];
    let bgs = [
        Background::default(),
        Background {
            jobs: 1,
            ..Default::default()
        },
        Background {
            monitors: 1,
            ..Default::default()
        },
    ];
    let ages = [10u64, EXTERNAL_RUNNING_TTL_SECS, 10 * 86_400];

    for &tstate in &term_states {
        for &current in &[false, true] {
            for s_out in &outcomes {
                for &task_closed in &[false, true] {
                    for &turn in &turns {
                        for &bg in &bgs {
                            for &age in &ages {
                                let mut w = Workspace::default();
                                w.spaces.push(Space {
                                    id: "sp".into(),
                                    name: "sp".into(),
                                    cwd: "/tmp".into(),
                                });
                                let mut tid = None;
                                if let Some((ps, in_tab)) = tstate {
                                    tid = Some("t1".to_owned());
                                    if let Some(state) = ps {
                                        w.terminals.push(Terminal {
                                            id: "t1".into(),
                                            space: "sp".into(),
                                            argv: vec!["zsh".into()],
                                            cwd: "/tmp".into(),
                                            pid: Some(1),
                                            state,
                                            exit_code: (state == ProcessState::Failed).then_some(1),
                                            error: None,
                                        });
                                        if in_tab {
                                            w.tabs.push(Tab {
                                                id: "tab1".into(),
                                                space: "sp".into(),
                                                default_task: None,
                                                title: String::new(),
                                                layout: Some(Layout::Leaf("t1".into())),
                                            });
                                        }
                                    }
                                }
                                let task_id = if task_closed {
                                    w.tasks.push(Task {
                                        id: "tk".into(),
                                        space: "sp".into(),
                                        title: "tk".into(),
                                        description: String::new(),
                                        acceptance: vec![],
                                        agent: Agent::default(),
                                    });
                                    w.task_outcomes.insert("tk".into(), Outcome::Completed);
                                    Some("tk".into())
                                } else {
                                    None
                                };
                                let updated = NOW - age;
                                let s = AgentSession {
                                    id: "s1".into(),
                                    runtime: Agent::Claude,
                                    cli_session_id: "c1".into(),
                                    transcript: "/tmp/c1.jsonl".into(),
                                    cwd: "/tmp".into(),
                                    terminal: tid,
                                    binding: Some(Binding::Hook),
                                    current,
                                    updated,
                                    outcome: s_out.clone(),
                                    task: task_id,
                                    name: String::new(),
                                };
                                if *s_out == Outcome::Completed {
                                    w.outcome_history.push(OutcomeChange {
                                        session: "s1".into(),
                                        at: NOW - 60,
                                        before: Outcome::Open,
                                        after: Outcome::Completed,
                                        reason: String::new(),
                                    });
                                }
                                w.content.insert(
                                    "s1".into(),
                                    std::sync::Arc::new(Content {
                                        interactive: true,
                                        turn,
                                        updated,
                                        turn_started: updated,
                                        asks: vec![Quote::default()],
                                        background: Some(bg),
                                        ..Default::default()
                                    }),
                                );
                                w.agent_sessions.push(s.clone().into());

                                let st = status::of(&w, &s, NOW);
                                let ny = status::needs_you(&w, &s, NOW);
                                let col = status_group::column(&w, &s, NOW);
                                let bkt = status_group::bucket(st);
                                let live = matches!(tstate, Some((Some(ProcessState::Running), _)))
                                    && current;

                                if st == Status::Closed {
                                    assert!(
                                        matches!(col, None | Some(Column::Done)),
                                        "Closed must never land in {col:?}"
                                    );
                                    assert!(status_group::unfinished_column(&w, &s, NOW).is_none());
                                }
                                if st == Status::Deferred {
                                    assert_eq!(col, None, "Deferred must never appear on board");
                                }
                                if st.moving() {
                                    assert_eq!(
                                        col,
                                        Some(Column::Running),
                                        "moving {st:?} landed in {col:?}"
                                    );
                                    assert_eq!(bkt, Bucket::Running);
                                }
                                assert_eq!(
                                    ny,
                                    col == Some(Column::Needs),
                                    "needs_you={ny} col={col:?} st={st:?}"
                                );
                                if !live && age >= EXTERNAL_RUNNING_TTL_SECS {
                                    assert_ne!(st, Status::Running, "dead terminal stuck Running");
                                }
                                if st == Status::Background {
                                    assert!(live && turn == Turn::Completed && bg.wakes());
                                }
                                if !live && w.next_deadline(NOW).is_none() {
                                    assert_eq!(
                                        status::of(&w, &s, NOW + 365 * 86_400),
                                        st,
                                        "missed deadline for {st:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A turn you cut off with Esc is not done: it waits in 要你处理 for you to pick it up,
/// not under 已完成 (12-15). Closed or marked done, it leaves as the others do.
#[test]
fn an_interrupted_turn_needs_you() {
    use fibo_core::content::Turn;
    use fibo_core::status_group::{Column, column};
    let mut w = every_state();
    let at = now();
    std::sync::Arc::make_mut(w.content.get_mut("review").unwrap()).turn = Turn::Interrupted;
    let s = w.agent_sessions.iter().find(|s| s.id == "review").unwrap();
    assert_eq!(status::of(&w, s, at), Status::Paused);
    assert!(w.needs_you(s, at));
    assert_eq!(column(&w, s, at), Some(Column::Needs));
    assert!(
        !Status::Paused.blocked(),
        "it does not sound or turn the chip red"
    );
}
