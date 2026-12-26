use super::*;
use crate::workbench::tests::fixture;
use fibo_core::content::{Content, Turn};

#[test]
fn pane_agent_uses_process_identity_before_a_transcript_and_before_history() {
    let mut w = fixture();
    let mut recognized = HashMap::from([("t0".into(), Agent::Codex)]);
    let facts = |w: &Workspace| FrameFacts::work_out(w, inputs(w, &HashMap::new(), 100));
    assert_eq!(
        facts(&w).pane_agent(&w, &recognized, "t0"),
        Some(Agent::Codex)
    );
    assert!(
        w.current_agent("t0").is_none(),
        "a mark is not a conversation"
    );
    assert_eq!(facts(&w).pane_agent(&w, &recognized, "t3"), None);
    recognized.clear();
    assert_eq!(
        facts(&w).pane_agent(&w, &recognized, "t0"),
        None,
        "exit clears an unbound mark"
    );
    // A new CLI must not inherit the mark of an older conversation on this pane.
    recognized.insert("t1".into(), Agent::Claude);
    assert_eq!(
        facts(&w).pane_agent(&w, &recognized, "t1"),
        Some(Agent::Claude)
    );
    // Once bound, the conversation supplies its identity. Historical display is retained.
    w.agent_sessions[0].current = true;
    assert_eq!(
        facts(&w).pane_agent(&w, &recognized, "t1"),
        Some(Agent::Codex)
    );
    w.agent_sessions[0].current = false;
    recognized.clear();
    assert_eq!(
        facts(&w).pane_agent(&w, &recognized, "t1"),
        Some(Agent::Codex)
    );
}

/// What the window worked out by walking every session before these were remembered:
/// the facts must give the same answer for any workspace.
fn assert_same_as_walking(w: &Workspace, resumed: &HashMap<String, String>, now: u64) {
    let facts = FrameFacts::work_out(w, inputs(w, resumed, now));
    let id = |s: Option<&AgentSession>| s.map(|s| s.id.clone());
    let mut terminals: Vec<String> = w.terminals.iter().map(|t| t.id.clone()).collect();
    terminals.extend(w.agent_sessions.iter().filter_map(|s| s.terminal.clone()));
    terminals.push("no-such-terminal".into());
    for t in &terminals {
        assert_eq!(
            id(facts.current_agent(w, t)),
            id(w.current_agent(t)),
            "current {t}"
        );
        let walked = w
            .agent_sessions
            .iter()
            .filter(|s| s.terminal.as_deref() == Some(t))
            .max_by_key(|s| w.session_updated(s));
        assert_eq!(
            id(facts.latest(w, t)),
            id(walked.map(|s| &**s)),
            "latest {t}"
        );
    }
    for tab in &w.tabs {
        let ids = w.tab_terminals(&tab.id);
        let walked: Vec<_> = w
            .agent_sessions
            .iter()
            .filter(|s| s.current && s.terminal.as_ref().is_some_and(|id| ids.contains(id)))
            .map(|s| s.id.clone())
            .collect();
        let got: Vec<_> = facts
            .current_on(w, &ids)
            .iter()
            .map(|s| s.id.clone())
            .collect();
        assert_eq!(got, walked, "tab {}", tab.id);
    }
    let walked: Vec<_> = w
        .agent_sessions
        .iter()
        .filter(|s| w.needs_you(s, now))
        .map(|s| s.id.clone())
        .collect();
    let got: Vec<_> = facts.needs_you(w).iter().map(|s| s.id.clone()).collect();
    assert_eq!(got, walked, "needs you");
    let shown = |s: &&AgentSession| sessions::session_hidden_in(w, s).is_none();
    let unfinished = w
        .agent_sessions
        .iter()
        .filter(|s| fibo_core::status_group::unfinished(w, s, now))
        .count();
    assert_eq!(facts.unfinished, unfinished, "unfinished");
    for (group, count) in facts.glyph_counts(w, &Default::default()) {
        let walked = w
            .agent_sessions
            .iter()
            .map(|s| &**s)
            .filter(|s| {
                let status = fibo_core::status::of(w, s, now);
                if group == Status::Running {
                    shown(s)
                        && (s.managed() || w.background_job(s).is_some())
                        && s.outcome.needs_review(now)
                        && status.moving()
                } else {
                    w.needs_you(s, now) && status == group
                }
            })
            .count();
        assert_eq!(count, walked, "{group:?}");
    }

    for space in &w.spaces {
        let listed: Vec<_> = w
            .agent_sessions
            .iter()
            .map(|s| &**s)
            .filter(|s| sessions::session_open_in(w, resumed, s))
            .filter(|s| w.session_space(s) == Some(&space.id) && shown(s))
            .collect();
        let states = || {
            listed
                .iter()
                .filter(|s| s.outcome.needs_review(now))
                .map(|s| (s.managed(), fibo_core::status::of(w, s, now)))
        };
        let waiting = states().filter(|s| *s == (true, Status::Waiting)).count();
        let errors = states().filter(|s| *s == (true, Status::Error)).count();
        let group = if errors > 0 {
            Status::Error
        } else if waiting > 0 {
            Status::Waiting
        } else {
            states()
                .map(|(_, state)| state)
                .find(|state| !matches!(state, Status::Waiting | Status::Error))
                .unwrap_or(Status::Stale)
        };
        let counts = facts.space_counts(&space.id);
        assert_eq!(
            (counts.count, counts.waiting, counts.errors, counts.group()),
            (listed.len(), waiting, errors, group),
            "space {}",
            space.id
        );
        if w.space_quiet(&space.id) {
            let mut rows: Vec<_> = w
                .agent_sessions
                .iter()
                .map(|s| &**s)
                .filter(|s| {
                    (sessions::session_open_in(w, resumed, s)
                        || w.lost_agents.values().flatten().any(|id| *id == s.id))
                        && w.session_home(s) == Some(&space.id)
                        && sessions::automation_hidden_in(w, s).is_none()
                })
                .collect();
            rows.sort_by_key(|s| {
                (
                    !status::asks_for_you(w, s, now),
                    std::cmp::Reverse(w.session_updated(s)),
                )
            });
            assert_eq!(facts.quiet_space_sessions(w, &space.id), rows);
            // A phone's count beside the space is this one; only this window knows `resumed`.
            if resumed.is_empty() {
                let waiting = rows.iter().filter(|s| status::asks_for_you(w, s, now));
                assert_eq!(
                    status::quiet_space_waiting(w, &space.id, now),
                    waiting.count()
                );
            }
        }
    }
}

fn session(id: &str, terminal: Option<&str>, current: bool, updated: u64) -> AgentSession {
    AgentSession {
        id: id.into(),
        cli_session_id: id.into(),
        terminal: terminal.map(str::to_owned),
        current,
        updated,
        outcome: Outcome::Open,
        ..fixture().agent_sessions[0].clone().into_inner()
    }
}

fn shown_as(w: &mut Workspace, id: &str, turn: Turn) {
    let content = Content {
        interactive: true,
        turn,
        ..Default::default()
    };
    w.content.insert(id.into(), std::sync::Arc::new(content));
}

#[test]
fn facts_answer_as_walking_every_session_does() {
    let mut w = fixture();
    w.agent_sessions.extend(
        [
            // Current on the tab's last pane, yet first in workspace order; and asking.
            session("asking", Some("t3"), true, 1),
            // Two current on one terminal: the first in workspace order is the current one.
            session("first", Some("t0"), true, 5),
            session("second", Some("t0"), true, 9),
            // Running, but hidden: no count may include it.
            session("hidden", Some("t0"), true, 6),
            // A later record loses to content that was updated later.
            session("record-newer", Some("t1"), false, 7),
            session("content-newer", Some("t1"), false, 3),
            // Equal times: the last of them is the latest, as `max_by_key` picks.
            session("tie-a", Some("t2"), false, 7),
            session("tie-b", Some("t2"), false, 7),
            // On a terminal outside any tab, on none, and being resumed in a free one.
            session("outside", Some("gone"), true, 2),
            session("scanned", None, false, 4),
            session("resuming", None, false, 4),
        ]
        .map(Into::into),
    );
    shown_as(&mut w, "first", Turn::Running);
    shown_as(&mut w, "hidden", Turn::Running);
    w.content
        .get_mut("hidden")
        .map(std::sync::Arc::make_mut)
        .unwrap()
        .interactive = false;
    shown_as(&mut w, "second", Turn::Completed);
    shown_as(&mut w, "asking", Turn::Waiting);
    shown_as(&mut w, "resuming", Turn::Completed);
    shown_as(&mut w, "scanned", Turn::Completed);
    let newer = Content {
        updated: 100,
        ..Default::default()
    };
    w.content
        .insert("content-newer".into(), std::sync::Arc::new(newer));
    // Nothing is current on t2 in this workspace: a resume can take it.
    let resumed = HashMap::from([("resuming".to_owned(), "t2".to_owned())]);
    assert_same_as_walking(&w, &resumed, 1000);
    assert_same_as_walking(&w, &HashMap::new(), 1000);
    assert_same_as_walking(&Workspace::default(), &HashMap::new(), 1000);

    // The walk above is only worth something if these cases reach every count.
    let facts = FrameFacts::work_out(&w, inputs(&w, &resumed, 1000));
    let idle = FrameFacts::work_out(&w, inputs(&w, &HashMap::new(), 1000));
    assert_eq!(
        facts.space_counts("space").count,
        idle.space_counts("space").count + 1,
        "a resume is listed"
    );
    assert!(
        !facts.working.is_empty() && facts.needs_you.iter().any(|(_, g)| *g == Status::Review),
        "{facts:?}"
    );
    let on_tab = facts.current_on(&w, &w.tab_terminals("tab"));
    assert_eq!(on_tab[0].id, "asking", "workspace order, not pane order");
    assert_eq!(facts.latest(&w, "t2").unwrap().id, "tie-b");
    assert_eq!(facts.latest(&w, "t1").unwrap().id, "content-newer");
    assert_eq!(facts.current_agent(&w, "t0").unwrap().id, "first");
    assert_eq!(facts.space_counts("space").waiting, 1);
    assert_eq!(facts.space_counts("space").group(), Status::Waiting);

    w.spaces.push(Space {
        id: "nested".into(),
        name: "Nested".into(),
        cwd: "/tmp/nested".into(),
    });
    w.agent_sessions
        .push(session("failed", Some("t3"), true, 11).into());
    w.agent_sessions.last_mut().unwrap().cwd = "/tmp/nested".into();
    shown_as(&mut w, "failed", Turn::Error);
    assert_same_as_walking(&w, &resumed, 1000);
    let counts = FrameFacts::work_out(&w, inputs(&w, &resumed, 1000));
    // Counted where its tab is, not in the project space its folder sits in.
    assert_eq!(counts.space_counts("space").errors, 1);
    assert_eq!(counts.space_counts("nested").errors, 0);

    w.lost_agents
        .insert("t1".into(), Some("record-newer".into()));
    shown_as(&mut w, "record-newer", Turn::Interrupted);
    w.quiet_spaces.insert("space".into());
    assert_same_as_walking(&w, &resumed, 1000);
    let quiet = FrameFacts::work_out(&w, inputs(&w, &resumed, 1000));
    let rows = quiet.quiet_space_sessions(&w, "space");
    assert!(rows.iter().any(|s| s.id == "record-newer"));
    assert!(
        rows.iter().any(|s| s.id == "failed"),
        "quiet follows the tab"
    );
    assert_eq!(quiet.space_counts("nested").count, 0);
}

/// 「鸟瞰写 37 个没收尾，侧栏底部 3 个会话，状态栏 3 个会话」(#520): the board's heading,
/// the status bar and the sidebar's foot say one number for this machine, core's
/// `status_group::unfinished`. A turn stopped in a tab you closed (停下了) is in it; one
/// gone quiet past the stale days (很久没动, counted beside the heading), a finished
/// conversation and a just-opened one are not. The board's list page and the ⌘P
/// palette's counts say the same number too: the palette split by the board's columns.
#[test]
fn the_board_the_status_bar_and_the_sidebar_count_the_same_unfinished() {
    use super::super::board::heading::{
        board_sessions_in, list_words, palette_counts, unfinished_on,
    };
    use fibo_core::status_group::{self, Column};
    let at = fibo_core::content::now();
    let mut w = fibo_core::sample::every_state();
    let like = |w: &Workspace, id: &str, case: &str| AgentSession {
        id: id.into(),
        cli_session_id: id.into(),
        ..w.agent_sessions
            .iter()
            .find(|s| s.id == case)
            .unwrap()
            .clone()
            .into_inner()
    };
    // Its tab closed after a finished turn: 停下了, not open anywhere.
    let mut closed = like(&w, "closed-tab", "review");
    closed.terminal = Some("pty-closed-tab".into());
    closed.current = false;
    // Closed too, and untouched for longer than the stale days.
    let mut quiet = like(&w, "long-quiet", "review");
    quiet.terminal = Some("pty-long-quiet".into());
    quiet.current = false;
    // Same finished turn as the closed tab, but only found by scanning its CLI log.
    let mut external = like(&w, "external-history", "review");
    external.terminal = None;
    external.current = false;
    external.binding = None;
    for (s, started) in [
        (&closed, at - 60),
        (&quiet, at - 30 * 86_400),
        (&external, at - 60),
    ] {
        let mut c = (**w.content.get("review").unwrap()).clone();
        c.turn_started = started;
        c.updated = started;
        w.content.insert(s.id.clone(), std::sync::Arc::new(c));
    }
    assert!(sessions::automation_hidden_in(&w, &external).is_none());
    assert_eq!(fibo_core::status::of(&w, &external, at), Status::Review);
    w.agent_sessions
        .extend([closed, quiet, external].map(Into::into));

    let column = |id: &str| {
        let s = w.agent_sessions.iter().find(|s| s.id == id).unwrap();
        status_group::column(&w, s, at)
    };
    assert_eq!(column("closed-tab"), Some(Column::Review));
    assert_eq!(column("long-quiet"), Some(Column::Stale));
    assert_eq!(column("external-history"), None);
    let core: Vec<_> = (w.agent_sessions.iter())
        .filter(|s| status_group::unfinished(&w, s, at))
        .map(|s| s.id.as_str())
        .collect();
    assert!(core.contains(&"closed-tab"), "{core:?}");
    for left_out in ["long-quiet", "closed", "fresh", "hidden"] {
        assert!(!core.contains(&left_out), "{left_out}: {core:?}");
    }

    // The status bar and the sidebar's foot read this.
    let facts = FrameFacts::work_out(&w, inputs(&w, &HashMap::new(), at));
    assert_eq!(facts.unfinished, core.len());
    // The board's heading counts its own cards, with no filter on.
    let board = board_sessions_in(&w, at, |_| true);
    assert_eq!(unfinished_on(&board, &[]).here, core.len());
    // The palette's counts are the board's columns, and add up to it.
    let counts = palette_counts(&w, at);
    assert_eq!(
        counts.iter().map(|(c, ..)| *c).collect::<Vec<_>>(),
        [Column::Running, Column::Needs, Column::Review]
    );
    for (c, _, n) in &counts {
        assert_eq!(*n, board.iter().filter(|(b, _)| b == c).count(), "{c:?}");
    }
    assert_eq!(counts.iter().map(|(.., n)| n).sum::<usize>(), core.len());
    // The list page lists 很久没动 and 刚开 too, but says the same number.
    let listed: Vec<&AgentSession> = (w.agent_sessions.iter())
        .filter(|s| s.outcome.needs_review(at) && sessions::session_hidden_in(&w, s).is_none())
        .map(|s| &**s)
        .collect();
    assert!(listed.len() > core.len());
    assert!(
        list_words(&w, &listed, at).starts_with(&format!("{} 个没收尾 ·", core.len())),
        "{}",
        list_words(&w, &listed, at)
    );

    // And each of them shows that number, not a count of its own.
    let source = |rel: &str| {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap()
    };
    let statusbar = source("src/workbench/statusbar.rs");
    assert!(statusbar.contains("let unfinished = self.facts().unfinished;"));
    assert!(statusbar.contains("\"{name} · {unfinished} 个没收尾\""));
    let foot = source("src/workbench/sidebar_machine_views.rs");
    assert!(foot.contains("let unfinished = self.facts().unfinished;"));
    assert!(foot.contains("\"{len} 个空间 · {unfinished} 个没收尾\""));
    // 按机器's heading for this machine, in the same column as the foot.
    assert!(
        foot.contains("let unfinished = self.facts().unfinished;\n        self.section_heading(")
    );
    let board = source("src/workbench/board.rs");
    assert!(board.contains("let open = heading::unfinished_on(&sessions, &remote);"));
    assert!(board.contains("heading::heading_words(open)"));
    let palette = source("src/workbench/palette/search.rs");
    assert!(palette.contains("heading::palette_counts(&self.workspace, now())"));
    let list = source("src/workbench/overview.rs");
    assert!(list.contains("heading::list_words(&self.workspace, &listed, at_now)"));

    // An explicit decision brings the same external conversation into the queue.
    w.change_outcome("external-history", Outcome::Completed, at, "test")
        .unwrap();
    w.change_outcome("external-history", Outcome::Open, at, "test")
        .unwrap();
    let external = w.agent_sessions.last().unwrap();
    assert_eq!(
        status_group::unfinished_column(&w, external, at),
        Some(Column::Review)
    );
}

#[test]
fn facts_notice_each_input() {
    let w = fixture();
    let none = HashMap::new();
    let base = inputs(&w, &none, 10);
    assert_eq!(base, inputs(&w, &none, 10));
    assert_ne!(base, inputs(&w, &none, 11), "the second");
    let mut changed = w.clone();
    changed.revision += 1;
    assert_ne!(base, inputs(&changed, &none, 10), "the revision");
    let mut changed = w.clone();
    changed.agent_sessions.clear();
    assert_ne!(base, inputs(&changed, &none, 10), "the sessions");
    let resumed = HashMap::from([("s".to_owned(), "t".to_owned())]);
    assert_ne!(base, inputs(&w, &resumed, 10), "a resume");
}

#[test]
fn a_phone_counts_what_waits_in_a_quiet_space_as_the_window_does() {
    let mut w = fibo_core::sample::every_state();
    let now = fibo_core::content::now();
    w.quiet_spaces.insert("space".into());
    // Cut off with the host: the window's line still lists it, open nowhere.
    let t = (w.terminals.iter_mut())
        .find(|t| t.id == "pty-waiting")
        .unwrap();
    t.state = fibo_core::model::ProcessState::Exited;
    let open = status::quiet_space_waiting(&w, "space", now);
    assert!(open > 0);
    assert_same_as_walking(&w, &HashMap::new(), now);
    w.lost_agents
        .insert("pty-waiting".into(), Some("waiting".into()));
    assert_same_as_walking(&w, &HashMap::new(), now);
}

#[test]
fn review_is_not_error() {
    let mut w = fibo_core::sample::every_state();
    w.agent_sessions.retain(|s| s.id == "review");
    let facts = FrameFacts::work_out(&w, inputs(&w, &HashMap::new(), fibo_core::content::now()));
    let mut seen = fibo_core::protocol::RecognitionStatus::default();
    let glyphs = |seen: &fibo_core::protocol::RecognitionStatus| {
        facts
            .glyph_counts(&w, seen)
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .collect::<Vec<_>>()
    };
    assert_eq!(glyphs(&seen), [(Status::Review, 1)]);
    seen.terminal_hooks.insert(
        "pty-review".into(),
        fibo_core::protocol::HooksPrompt {
            instance: "test".into(),
            agent: Agent::Claude,
            question: "Review hooks?".into(),
        },
    );
    assert_eq!(glyphs(&seen), [(Status::Waiting, 1)]);
}
