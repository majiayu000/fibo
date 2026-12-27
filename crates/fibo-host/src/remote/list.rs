//! `list`: spaces, running terminals as cards, and the board's todos. Called often (every
//! burst of events), so everything here reads what the host already has, and a card's
//! branch comes from `.git/HEAD` through a short cache, never a git process.
use crate::control;
use fibo_core::{git_head, model::*, protocol::*, status};
use fibo_remote::{protocol as rp, role::Role};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How long a directory's branch is believed: a checkout shows within this.
const BRANCH_FOR: Duration = Duration::from_secs(3);
/// Directories kept; past this the cache starts over.
const BRANCHES: usize = 256;
/// Branches are optional. One filesystem prompt must not hold up the first
/// snapshot, or leave a new reader behind on every phone reconnect.
const BRANCH_WAIT: Duration = Duration::from_millis(150);
const BRANCH_READERS: usize = 4;
#[derive(Default)]
struct Branches {
    ready: HashMap<String, (Instant, Option<String>)>,
    reading: HashSet<String>,
}
static BRANCH: LazyLock<Mutex<Branches>> = LazyLock::new(Mutex::default);
static READ: Condvar = Condvar::new();

fn read_branch(cwd: String) {
    let branch = git_head::read_branch(Path::new(&cwd));
    if let Ok(mut cache) = BRANCH.lock() {
        cache.reading.remove(&cwd);
        cache.ready.insert(cwd, (Instant::now(), branch));
        READ.notify_all();
    }
}

fn branches(cards: &mut [rp::Card]) {
    let until = Instant::now() + BRANCH_WAIT;
    let Ok(mut cache) = BRANCH.lock() else { return };
    cache.ready.retain(|_, (at, _)| at.elapsed() < BRANCH_FOR);
    // Readers outlive the request that started them. Share their result with
    // simultaneous lists and spend at most one wait on the entire snapshot.
    let mut dirs = cards.iter().map(|c| &c.cwd).peekable();
    loop {
        while cache.reading.len() < BRANCH_READERS {
            let Some(cwd) = dirs.next() else { break };
            if cache.ready.contains_key(cwd) || !cache.reading.insert(cwd.clone()) {
                continue;
            }
            let path = cwd.clone();
            if std::thread::Builder::new()
                .spawn(move || read_branch(path))
                .is_err()
            {
                cache.reading.remove(cwd);
            }
        }
        if dirs.peek().is_none() && !cards.iter().any(|c| cache.reading.contains(&c.cwd)) {
            break;
        }
        let Some(left) = until.checked_duration_since(Instant::now()) else {
            break;
        };
        let Ok((next, timeout)) = READ.wait_timeout(cache, left) else {
            return;
        };
        cache = next;
        if timeout.timed_out() {
            break;
        }
    }
    for card in cards {
        card.branch = cache
            .ready
            .get(&card.cwd)
            .and_then(|(_, name)| name.clone());
    }
    if cache.ready.len() >= BRANCHES {
        cache.ready.clear();
    }
}

/// Spaces and running terminals as cards: what each Agent is doing and what it asks.
pub(super) fn list(
    w: &Workspace,
    seen: &RecognitionStatus,
    socket: &Path,
    role: Role,
) -> io::Result<Value> {
    let now = fibo_core::content::now();
    // The rules are core's (`remote_cards`); what only this host can tell is added here.
    let mut terminals: Vec<_> = (fibo_core::remote_cards::cards(w, seen, now).into_iter())
        .map(|mut card| {
            card.controls = fibo_core::remote_cards::agent(w, seen, &card.id).map(controls);
            if !role.allows("outcome") {
                card.outcome_seen = None;
                card.outcome_version = None;
            }
            card
        })
        .collect();
    branches(&mut terminals);
    let (spaces, mut quiet) = fibo_core::remote_cards::spaces(w);
    for space in &mut quiet {
        // The window's own count beside a space put aside; what waits in it stays unlisted.
        space.waiting = Some(status::quiet_space_waiting(w, &space.id, now) as u32);
    }
    let others = fibo_core::remote_others::others(w, now);
    let todos = (status::unfinished_todos(w, now).into_iter())
        .map(|t| todo(w, t, now, role.allows("todooutcome"), &others.rows))
        .collect();
    let others_more = others.more;
    let others = (others.rows.into_iter())
        .map(|mut other| {
            // Its log belongs to its folder: with that gone `open` can only refuse.
            other.resumable &= Path::new(&other.cwd).is_dir();
            if !role.allows("outcome") {
                other.outcome_seen = None;
                other.outcome_version = None;
            }
            other
        })
        .collect();
    Ok(json!(rp::List {
        machine: super::machine(socket)?,
        spaces,
        quiet,
        terminals,
        todos,
        others,
        others_more,
        warnings: seen.warnings(),
    }))
}

fn controls(agent: Agent) -> fibo_remote::cards::AgentControls {
    let adapter = fibo_host::agent_adapter(agent);
    let keys = adapter.turn_keys();
    fibo_remote::cards::AgentControls {
        steer: keys.is_some(),
        send_now: keys.as_ref().is_some_and(|keys| keys.send_now),
        effort: fibo_host::agent_modes_switch(agent),
        suggestion: adapter.input_suggestion().is_some(),
        busy_input: keys.and_then(|k| {
            if k.queue == b"\r" {
                Some("queue".into())
            } else if k.steer == b"\r" {
                Some("steer".into())
            } else {
                None
            }
        }),
        tools: Some(adapter.reads_tools()),
    }
}

/// A todo with what the phone shows of it: its state, your words, the progress so far, and
/// the terminal of a conversation working on it.
fn todo(w: &Workspace, t: &Task, now: u64, can_settle: bool, others: &[rp::Other]) -> rp::Todo {
    let state = status::task_state(w, t, now);
    let log = w.task_logs.get(&t.id);
    let waiting = status::todo_waiting(w, &t.id, now);
    let of = |s: &&AgentSession| s.task.as_ref() == Some(&t.id);
    let mut working = (w.agent_sessions.iter().map(|s| &**s)).filter(of);
    // Resolve both kinds of waiting target before falling back to ordinary work.
    let live =
        |s: &AgentSession| status::live_terminal(w, s).map(|term| (Some(term.id.clone()), None));
    let background = |s: &AgentSession| w.background_job(s).map(|_| (None, Some(s.id.clone())));
    let (terminal, session) = waiting
        .iter()
        .copied()
        .find_map(|s| {
            // A background question beyond the list cap cannot be opened here.
            live(s).or_else(|| {
                others
                    .iter()
                    .find(|o| o.session == s.id && o.kind == rp::OtherKind::Background)
                    .map(|o| (None, Some(o.session.clone())))
            })
        })
        .or_else(|| working.clone().find_map(live))
        .or_else(|| working.find_map(background))
        .unwrap_or_default();
    // A closed one keeps its day but is late for nothing, as `due_tasks`.
    let due = w.task_due(&t.id).filter(|_| !state.closed());
    let days = due.and_then(|day| days_until(day, now));
    rp::Todo {
        id: t.id.clone(),
        space: t.space.clone(),
        title: t.title.clone(),
        agent: control::agent_label(t.agent),
        agent_name: t.agent.name().to_owned(),
        state: Some(state.key().to_owned()),
        state_label: Some(state.label().to_owned()),
        outcome_seen: can_settle
            .then(|| json!(w.task_outcomes.get(&t.id).cloned().unwrap_or_default())),
        outcome_version: can_settle.then(|| w.task_outcome_version(&t.id)).flatten(),
        said: t.description.trim().to_owned(),
        acceptance: t.acceptance.iter().map(|c| c.description.clone()).collect(),
        notes: (log.map(|l| l.notes.as_slice()).unwrap_or_default().iter())
            .map(|n| rp::TodoNote {
                at: n.at,
                text: n.text.clone(),
            })
            .collect(),
        created: log.and_then(|l| l.created),
        terminal,
        session,
        due: due.map(str::to_owned),
        due_label: due.map(|day| due_label(day, now)),
        overdue: days.is_some_and(|d| d < 0),
        due_today: days == Some(0),
        waiting: Some(waiting.len() as u32),
        waiting_label: (!waiting.is_empty()).then(|| status::needs_you_count(waiting.len())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::modes::TerminalModes;
    use fibo_core::status_group;

    /// A space put aside stays off phones and other machines, its todos too.
    #[test]
    fn a_space_put_aside_is_not_listed_to_other_devices() {
        let mut w = fibo_core::sample::every_state();
        w.spaces.push(Space {
            id: "other".into(),
            name: "另一个".into(),
            cwd: "/other".into(),
        });
        let dir = std::env::temp_dir().join(format!("fibo-quiet-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let read = |w: &Workspace| -> rp::List {
            serde_json::from_value(
                list(w, &Default::default(), &dir.join("sock"), Role::Full).unwrap(),
            )
            .unwrap()
        };
        let all = read(&w);
        assert!(!all.terminals.is_empty());
        w.edit(Edit::SetSpaceQuiet {
            id: "space".into(),
            quiet: true,
        })
        .unwrap();
        let quiet = read(&w);
        assert!(quiet.terminals.is_empty());
        assert!(quiet.todos.is_empty());
        assert_eq!(quiet.spaces.len(), 1);
        assert_eq!(quiet.spaces[0].id, "other");
        // Named, so a phone can take it back; nothing of what runs in it.
        let aside: Vec<&str> = quiet.quiet.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(aside, ["space"]);
        let waits = quiet.quiet[0].waiting.unwrap();
        assert!(waits > 0, "only how many wait for you");
        assert!(quiet.spaces.iter().all(|s| s.waiting.is_none()));
        w.edit(Edit::SetSpaceQuiet {
            id: "space".into(),
            quiet: false,
        })
        .unwrap();
        assert_eq!(read(&w).terminals.len(), all.terminals.len());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_todo_says_its_day_and_which_conversation_waits() {
        let mut w = fibo_core::sample::every_state();
        let now = fibo_core::content::now();
        let task = |id: &str| Task {
            id: id.into(),
            space: "space".into(),
            title: id.into(),
            description: String::new(),
            acceptance: vec![],
            agent: Agent::Claude,
        };
        w.tasks.push(task("late"));
        let read = |w: &Workspace| {
            todo(
                w,
                w.tasks.last().unwrap(),
                now,
                true,
                &fibo_core::remote_others::others(w, now).rows,
            )
        };
        let plain = read(&w);
        assert_eq!(
            (plain.due, plain.due_label, plain.waiting),
            (None, None, Some(0))
        );
        let day = |shift: i64| {
            let at = fibo_platform::clock::local((now as i64 + shift * 86_400) as u64);
            format!("{:04}-{:02}-{:02}", at.year, at.month, at.day)
        };
        let due = |w: &mut Workspace, day: String| {
            w.edit(Edit::SetTaskDue {
                task: "late".into(),
                due: Some(day),
            })
            .unwrap()
        };
        due(&mut w, day(-2));
        let late = read(&w);
        assert_eq!(late.due, Some(day(-2)));
        assert_eq!(late.due_label.as_deref(), Some("已到期 2 天"));
        assert!(late.overdue && !late.due_today);
        due(&mut w, day(0));
        let today = read(&w);
        assert_eq!(today.due_label.as_deref(), Some("今天到期"));
        assert!(!today.overdue && today.due_today);

        // Two conversations on it: the one that asks is the one to go to, wherever it is listed.
        for id in ["running", "waiting"] {
            let s = (w.agent_sessions.iter_mut()).find(|s| s.id == id).unwrap();
            s.task = Some("late".into());
        }
        w.agent_sessions.sort_by_key(|s| s.id == "waiting");
        let asked = read(&w);
        assert_eq!(asked.waiting, Some(1));
        assert_eq!(asked.waiting_label.as_deref(), Some("1 个要你处理"));
        assert_eq!(asked.terminal.as_deref(), Some("pty-waiting"));

        // The ordinary terminal stays open when the question moves into the background.
        let s = w
            .agent_sessions
            .iter_mut()
            .find(|s| s.id == "waiting")
            .unwrap();
        s.current = false;
        s.terminal = None;
        w.background_jobs.push(BackgroundJob {
            id: "job".into(),
            runtime: s.runtime,
            cli_session_id: s.cli_session_id.clone(),
        });
        let behind = read(&w);
        assert_eq!(behind.waiting, Some(1));
        assert_eq!(
            (behind.terminal, behind.session.as_deref()),
            (None, Some("waiting"))
        );
    }

    #[test]
    fn todo_target_follows_priority() {
        let mut w = fibo_core::sample::every_state();
        let at = fibo_core::content::now();
        w.agent_sessions
            .retain(|s| matches!(s.id.as_str(), "review" | "waiting"));
        for s in &mut w.agent_sessions {
            s.task = Some("task".into());
            if s.id == "waiting" {
                s.current = false;
                s.terminal = None;
                w.background_jobs.push(BackgroundJob {
                    id: "job".into(),
                    runtime: s.runtime,
                    cli_session_id: s.cli_session_id.clone(),
                });
            }
        }
        // The order the sessions reached disk must not trump the question.
        w.agent_sessions.sort_by_key(|s| s.id == "waiting");
        for _ in 0..2 {
            let t = todo(
                &w,
                &w.tasks[0],
                at,
                true,
                &fibo_core::remote_others::others(&w, at).rows,
            );
            assert_eq!(t.waiting, Some(2));
            assert_eq!((t.terminal, t.session.as_deref()), (None, Some("waiting")));
            let capped = todo(&w, &w.tasks[0], at, true, &[]);
            assert_eq!(capped.terminal.as_deref(), Some("pty-review"));
            w.agent_sessions.reverse();
        }
    }

    /// 接着做 goes to the conversation working on a todo while its terminal is open.
    #[test]
    fn a_todo_names_the_open_terminal_working_on_it() {
        let mut w = fibo_core::sample::every_state();
        let session = (w.agent_sessions.iter())
            .position(|s| status::live_terminal(&w, s).is_some())
            .expect("a sample session in an open terminal");
        let space = w.spaces[0].id.clone();
        w.tasks.push(Task {
            id: "phone-todo".into(),
            space,
            title: "修键盘".into(),
            description: String::new(),
            acceptance: vec![],
            agent: Agent::Claude,
        });
        let now = fibo_core::content::now();
        assert_eq!(
            todo(&w, w.tasks.last().unwrap(), now, true, &[]).terminal,
            None
        );
        w.agent_sessions[session].task = Some("phone-todo".into());
        let live = status::live_terminal(&w, &w.agent_sessions[session]).map(|t| t.id.clone());
        let t = todo(&w, w.tasks.last().unwrap(), now, true, &[]);
        assert_eq!(t.terminal, live);
        assert_eq!(
            t.state_label.as_deref(),
            Some(status::task_state(&w, w.tasks.last().unwrap(), now).label())
        );
        assert_eq!(t.session, None);
        // In the background there is no terminal: its own id, so 开始 makes no second Agent.
        let s = w.agent_sessions[session].clone();
        for t in &mut w.terminals {
            t.state = ProcessState::Exited;
        }
        assert_eq!(
            todo(&w, w.tasks.last().unwrap(), now, true, &[]).session,
            None
        );
        w.background_jobs.push(BackgroundJob {
            id: "job".into(),
            runtime: s.runtime,
            cli_session_id: s.cli_session_id.clone(),
        });
        let t = todo(&w, w.tasks.last().unwrap(), now, true, &[]);
        assert_eq!((t.terminal, t.session), (None, Some(s.id.clone())));
    }

    /// The phone's cards say what the window says, on every sample case.
    #[test]
    fn cards_read_every_field_from_its_owner() {
        let w = fibo_core::sample::every_state();
        let dir = std::env::temp_dir().join(format!("fibo-cards-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list: rp::List = serde_json::from_value(
            list(&w, &Default::default(), &dir.join("sock"), Role::Full).unwrap(),
        )
        .unwrap();
        let at = fibo_core::content::now();
        assert!(!list.terminals.is_empty());
        for card in &list.terminals {
            let term = w.terminals.iter().find(|t| t.id == card.id).unwrap();
            assert_eq!(card.tab, w.terminal_tab_title(&card.id), "{}", card.id);
            assert_eq!(card.cwd, w.terminal_cwd(term), "{}", card.id);
            let Some(s) = w.current_agent(&card.id) else {
                assert_eq!(card.phase, rp::Phase::Shell);
                continue;
            };
            let st = status::of(&w, s, at);
            assert_eq!(card.title.as_deref(), Some(w.session_title(s).as_str()));
            assert_eq!(card.status.as_deref(), Some(st.key()), "{}", card.id);
            assert_eq!(
                card.status_label.as_deref(),
                Some(st.label()),
                "{}",
                card.id
            );
            assert_eq!(card.needs_you, w.needs_you(s, at), "{}", card.id);
            assert_eq!(card.space, w.session_space(s).unwrap_or(&term.space));
            assert_eq!(
                card.column.as_deref(),
                status_group::column(&w, s, at).map(|c| c.key()),
                "{}",
                card.id
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn controls_follow_the_adapters_and_old_cards_do_not_guess() {
        assert_eq!(controls(Agent::Claude).busy_input.as_deref(), Some("queue"));
        assert!(controls(Agent::Claude).send_now);
        assert!(controls(Agent::Claude).suggestion);
        assert!(controls(Agent::Codex).steer);
        assert!(!controls(Agent::Codex).send_now);
        assert!(!controls(Agent::Codex).suggestion);
        let unknown = controls(Agent::from_key("Future"));
        assert!(!unknown.steer && !unknown.send_now && !unknown.effort && !unknown.suggestion);
        let old: rp::Card = serde_json::from_value(json!({
            "id": "t", "space": "s", "tab": "tab", "cwd": "/work", "phase": "shell"
        }))
        .unwrap();
        assert_eq!(old.controls, None);
        assert!(old.agent_name.is_empty());
    }

    /// A Codex on the shared daemon has no conversation, yet it is no plain shell.
    /// The phone's row says what a finished turn left running, in the sidebar's words.
    #[test]
    fn a_card_says_what_its_finished_turn_left_running() {
        let mut w = fibo_core::sample::every_state();
        let session = (w.agent_sessions.iter())
            .find(|s| status::live_terminal(&w, s).is_some() && s.id == "review")
            .expect("the sample has a live finished turn")
            .id
            .clone();
        let c = w
            .content
            .get_mut(&session)
            .map(std::sync::Arc::make_mut)
            .unwrap();
        c.background = Some(fibo_core::content::Background {
            shells: 1,
            ..Default::default()
        });
        c.shells = vec![fibo_core::content::ShellTask {
            id: "server".into(),
            port: Some(5569),
            ..Default::default()
        }];
        let dir = std::env::temp_dir().join(format!("fibo-left-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list: rp::List = serde_json::from_value(
            list(&w, &Default::default(), &dir.join("sock"), Role::Full).unwrap(),
        )
        .unwrap();
        let card = (list.terminals.iter())
            .find(|c| c.session.as_deref() == Some(session.as_str()))
            .unwrap();
        assert_eq!(card.status.as_deref(), Some("review"));
        assert_eq!(card.doing.as_deref(), Some("后台留着 1 个服务 · 端口 5569"));
    }

    /// Another machine's window lists a session's subagents under its row from the card;
    /// a card from a host before 11-18 has none and reads as having none.
    #[test]
    fn a_card_carries_its_sessions_subagents() {
        let mut w = fibo_core::sample::every_state();
        let session = (w.agent_sessions.iter())
            .find(|s| status::live_terminal(&w, s).is_some())
            .expect("the sample has a live session")
            .id
            .clone();
        let sub = fibo_core::content::Subagent {
            id: "a1".into(),
            name: "找出慢的测试".into(),
            started: 100,
            ..Default::default()
        };
        w.content
            .get_mut(&session)
            .map(std::sync::Arc::make_mut)
            .unwrap()
            .subagents = vec![sub.clone()];
        let dir = std::env::temp_dir().join(format!("fibo-subs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut json = list(&w, &Default::default(), &dir.join("sock"), Role::Full).unwrap();
        let list: rp::List = serde_json::from_value(json.clone()).unwrap();
        let card = (list.terminals.iter())
            .find(|c| c.session.as_deref() == Some(session.as_str()))
            .unwrap();
        assert_eq!(card.subagents, vec![sub]);
        for card in json["terminals"].as_array_mut().unwrap() {
            card.as_object_mut().unwrap().remove("subagents");
        }
        let old: rp::List = serde_json::from_value(json).unwrap();
        assert!(old.terminals.iter().all(|c| c.subagents.is_empty()));
    }

    #[test]
    fn an_agent_without_a_conversation_lists_with_its_note() {
        let mut w = fibo_core::sample::every_state();
        let shell = w
            .terminals
            .iter()
            .find(|t| t.state == ProcessState::Running)
            .unwrap()
            .id
            .clone();
        w.agent_sessions
            .retain(|s| s.terminal.as_deref() != Some(shell.as_str()));
        assert!(w.current_agent(&shell).is_none());
        let mut seen = RecognitionStatus::default();
        seen.terminal_agents
            .insert(shell.clone(), fibo_core::agent::Agent::Codex);
        seen.terminal_notes.insert(
            shell.clone(),
            TerminalNote {
                note: "codex · 空闲 · 未关联对话".into(),
                why: "发出第一句后对上".into(),
            },
        );
        let dir = std::env::temp_dir().join(format!("fibo-unbound-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list: rp::List =
            serde_json::from_value(list(&w, &seen, &dir.join("sock"), Role::Full).unwrap())
                .unwrap();
        let card = list.terminals.iter().find(|c| c.id == shell).unwrap();
        assert_eq!(card.phase, rp::Phase::Shell);
        assert_eq!(card.agent.as_deref(), Some("codex"));
        assert_eq!(card.note.as_deref(), Some("codex · 空闲 · 未关联对话"));
        assert_eq!(card.title, card.note);
        assert_eq!(card.note_why.as_deref(), Some("发出第一句后对上"));
        assert_eq!(self::controls(Agent::Codex).tools, Some(true));
        assert_eq!(self::controls(Agent::Grok).tools, Some(false));
        assert_eq!(card.agent_name, Agent::Codex.name());
        assert_eq!(card.controls, Some(controls(Agent::Codex)));
        assert_eq!(
            list.machine.agent_names.get("dsh").map(String::as_str),
            Some(Agent::Dsh.name())
        );
        let controls = card.controls.as_ref().unwrap();
        assert!(controls.steer && !controls.send_now && controls.effort);
        assert_eq!(controls.busy_input.as_deref(), Some("steer"));
        assert!(list
            .terminals
            .iter()
            .filter(|c| c.id != shell)
            .all(|c| c.note.is_none()));
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn permission_semantics_follow_the_active_override_then_the_new_log() {
        let mut w = fibo_core::sample::every_state();
        let session = w
            .agent_sessions
            .iter()
            .find(|s| s.id == "review")
            .unwrap()
            .clone();
        let terminal = session.terminal.clone().unwrap();
        let c = w
            .content
            .get_mut(&session.id)
            .map(std::sync::Arc::make_mut)
            .unwrap();
        c.permission = "Fully allowed".into();
        c.permission_full = Some(true);
        let dir = std::env::temp_dir().join(format!("fibo-permission-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut seen = RecognitionStatus::default();
        let card = |w: &fibo_core::model::Workspace, seen: &RecognitionStatus| {
            let reply: rp::List =
                serde_json::from_value(list(w, seen, &dir.join("sock"), Role::Full).unwrap())
                    .unwrap();
            reply
                .terminals
                .into_iter()
                .find(|c| c.id == terminal)
                .unwrap()
        };
        assert_eq!(card(&w, &seen).permission_full, Some(true));
        seen.terminal_modes.insert(
            terminal.clone(),
            TerminalModes {
                session: Some(session.id.clone()),
                permission: Some(("逐个确认".into(), "Fully allowed".into())),
                permission_full: Some(false),
                ..Default::default()
            },
        );
        let overridden = card(&w, &seen);
        assert_eq!(overridden.permission.as_deref(), Some("逐个确认"));
        assert_eq!(overridden.permission_full, Some(false));
        w.content
            .get_mut(&session.id)
            .map(std::sync::Arc::make_mut)
            .unwrap()
            .permission = "New log mode".into();
        assert_eq!(card(&w, &seen).permission_full, Some(true));
        w.content
            .get_mut(&session.id)
            .map(std::sync::Arc::make_mut)
            .unwrap()
            .permission_full = None;
        assert_eq!(card(&w, &seen).permission_full, None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
