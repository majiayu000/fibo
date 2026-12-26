//! What a session is doing and whether it needs you, derived from the workspace alone.
use super::time::now;
use fibo_core::model::*;
use std::collections::{HashMap, HashSet};

pub use fibo_core::status::Phase;
pub use fibo_core::status::{Status, live_terminal};
/// A terminal with no live conversation whose program reports its own status (OSC 7501):
/// the dot and the line its pane and sidebar row show.
pub fn report_view(
    r: &fibo_core::protocol::ProgramReport,
) -> (Status, fibo_core::protocol::TerminalNote) {
    let group = fibo_core::status::of_program(&r.state);
    let word = group.label();
    let who = [&r.app, &r.title]
        .into_iter()
        .find(|s| !s.is_empty())
        .map_or(t!("程序"), String::as_str);
    let progress = r.progress.map(|p| format!(" {p}%")).unwrap_or_default();
    let note = if r.msg.is_empty() {
        format!("{who} · {word}{progress}")
    } else {
        t!(
            "{who} · {word}{progress}：{msg}",
            who,
            word,
            progress,
            msg = &r.msg
        )
    };
    let mut why = t!("终端里的程序自己报告的状态（OSC 7501）").to_owned();
    if !r.title.is_empty() && r.title != who {
        why = format!("{}\n{why}", r.title);
    }
    (group, fibo_core::protocol::TerminalNote { note, why })
}
/// A terminal no conversation is tied to, as its pane and sidebar row show it: the state
/// core gives it (`status::of_terminal`: an Agent asking to trust its folder or to update
/// itself waits on you) and its line. `None` when nothing is known of it.
pub fn unlinked_view(
    r: &fibo_core::protocol::RecognitionStatus,
    w: &Workspace,
    terminal: &str,
) -> Option<(Option<Status>, fibo_core::protocol::TerminalNote)> {
    let trust = r.terminal_trust.get(terminal);
    let report = r.terminal_reports.get(terminal);
    let hooks = r.terminal_hooks.get(terminal);
    let note = match (trust, r.terminal_update.get(terminal), hooks) {
        (Some(p), ..) => fibo_core::protocol::TerminalNote {
            note: t!(
                "{agent} · {state} · 要不要信任这个文件夹",
                agent = p.agent.executable(),
                state = Status::Waiting.label()
            ),
            why: format!("{}\n{}", p.question, p.folder),
        },
        (None, Some(p), _) => fibo_core::protocol::TerminalNote {
            note: p.note(),
            why: p.question.clone(),
        },
        (None, None, Some(p)) => fibo_core::protocol::TerminalNote {
            note: p.note(),
            why: p.question.clone(),
        },
        (None, None, None) => (r.terminal_notes.get(terminal).cloned())
            .or_else(|| report.map(|r| report_view(r).1))?,
    };
    // Most live shells have no note. Avoid looking through every session for each one.
    let group = fibo_core::status::of_terminal(w, terminal, r.asks_first(terminal), report, now());
    Some((group, note))
}
/// Which terminals ask to trust their folder, to update first or to review hooks. The window shows that, so
/// it redraws when the set changes; the words of one prompt stay the phone's, and redraw
/// nothing (0516f477).
pub fn trust_asked(r: &fibo_core::protocol::RecognitionStatus) -> std::collections::BTreeSet<&str> {
    r.first_asks()
}
/// How many sessions 要你处理 counts (`status::needs_you`) in each space, in one pass:
/// asked per space, every render walked all sessions once per space.
pub fn needs_by_space(w: &Workspace) -> HashMap<&str, usize> {
    let now = now();
    let mut out = HashMap::new();
    for s in w.agent_sessions.iter().filter(|s| w.needs_you(s, now)) {
        if let Some(space) = w.session_space(s) {
            *out.entry(space).or_default() += 1;
        }
    }
    out
}
/// A resume that has not taken yet, or failed and left its shell, still owns a running
/// terminal in a tab; clicking the session returns there instead of stacking tabs.
pub fn resume_terminal<'a>(
    w: &'a Workspace,
    resumed: &HashMap<String, String>,
    s: &AgentSession,
) -> Option<&'a Terminal> {
    let id = resumed.get(&s.id)?;
    w.terminals
        .iter()
        .find(|t| &t.id == id && t.state == ProcessState::Running)
        .filter(|t| w.terminal_tab(&t.id).is_some())
        // The host's binding wins over this note: once another conversation is current
        // in that terminal, it is not this one's any more.
        .filter(|t| w.current_agent(&t.id).is_none_or(|c| c.id == s.id))
}
/// What a live agent in a Fibo terminal is doing, for tracking turns that end out
/// of view and warning before closing one that works; `None` outside a running Fibo
/// terminal. A projection of [`status_of`], never a second judgment.
pub fn live_phase(w: &Workspace, s: &AgentSession) -> Option<Phase> {
    live_terminal(w, s)?;
    Some(status_of(w, s).phase())
}
/// "Done" versus "idle": a turn that ends out of view stays unseen until its
/// pane is shown; one that ends in view, or any other phase, is seen. Each item is
/// (session, phase, shown, turn key): only a turn other than the last one looked at
/// counts, so a few seconds of "working" a program reports between turns (Codex does,
/// unprompted) or a screen read for a moment as running leave a seen turn seen.
pub fn track_unseen(
    phases: &mut HashMap<String, Phase>,
    seen: &mut HashMap<String, String>,
    unseen: &mut HashSet<String>,
    live: impl IntoIterator<Item = (String, Phase, bool, String)>,
) {
    let before = std::mem::take(phases);
    for (id, phase, shown, key) in live {
        let was = before.get(&id);
        // Over when first met (a restart, a pane just opened) or idle in view: looked at.
        if phase == Phase::Idle && (shown || was.is_none()) {
            seen.insert(id.clone(), key.clone());
        }
        if phase != Phase::Idle || shown {
            unseen.remove(&id);
        } else if was.is_some_and(|p| *p != Phase::Idle)
            && (key.is_empty() || seen.get(&id) != Some(&key))
        {
            unseen.insert(id.clone());
        }
        phases.insert(id, phase);
    }
    unseen.retain(|id| phases.contains_key(id));
    seen.retain(|id, _| phases.contains_key(id));
}
/// Whether the conversation's own content moved after `since` (the "欢迎回来" badge and
/// `changed_only` filter). Deliberately prefers parsed `c.updated` over `session_updated`:
/// log-index mtime (`s.updated`) must not mark an old conversation new once content is read.
pub fn changed_since(w: &Workspace, s: &AgentSession, since: u64) -> bool {
    since > 0 && w.content.get(&s.id).map_or(s.updated, |c| c.updated) > since
}
pub fn show_on_return(left: u64, at: u64, minutes: u32) -> bool {
    left > 0 && at.saturating_sub(left) > u64::from(minutes) * 60
}
pub fn interrupted(workspace: &Workspace, id: &str) -> bool {
    workspace
        .terminals
        .iter()
        .any(|t| t.id == id && t.state == ProcessState::Interrupted)
}
/// The conversation to pick up again in a terminal the host lost: the one it was running
/// then, as the host recorded. A terminal lost before that record was kept falls back to
/// the latest one it ran that has no outcome yet, which may have been quit already.
pub fn interrupted_session<'a>(w: &'a Workspace, terminal: &str) -> Option<&'a AgentSession> {
    match w.lost_agents.get(terminal) {
        Some(id) => id
            .as_ref()
            .and_then(|id| w.agent_sessions.iter().find(|s| &s.id == id))
            .map(|s| &**s),
        None => w
            .agent_sessions
            .iter()
            .map(|s| &**s)
            .filter(|s| s.terminal.as_deref() == Some(terminal) && s.outcome == Outcome::Open)
            .max_by_key(|s| w.session_updated(s)),
    }
}
/// The lost pane still holding this conversation, if a tab shows one: picking it up
/// belongs there, or the old tab stays behind as a nameless shell.
pub fn interrupted_pane<'a>(w: &'a Workspace, session: &str) -> Option<&'a Terminal> {
    w.terminals
        .iter()
        .filter(|t| t.state == ProcessState::Interrupted && w.terminal_tab(&t.id).is_some())
        .find(|t| interrupted_session(w, &t.id).is_some_and(|s| s.id == session))
}
/// Where the conversation a lost pane was running already runs again, or is being resumed.
/// Reopening the pane too would run it twice over one transcript.
pub fn lost_session_runs_in<'a>(
    w: &'a Workspace,
    resumed: &HashMap<String, String>,
    lost: &str,
) -> Option<&'a Terminal> {
    let s = interrupted_session(w, lost)?;
    live_terminal(w, s).or_else(|| resume_terminal(w, resumed, s))
}
/// Whether you already closed the conversation a lost pane was running (completed,
/// abandoned, or its todo closed): nothing may start it again unless you ask.
pub fn lost_session_settled(w: &Workspace, lost: &str, at: u64) -> bool {
    interrupted_session(w, lost).is_some_and(|s| fibo_core::status::of(w, s, at) == Status::Closed)
}
pub fn attachable_ids(workspace: &Workspace, ids: Vec<String>) -> Vec<String> {
    ids.into_iter()
        .filter(|id| !interrupted(workspace, id))
        .collect()
}
/// Why a pane shows the state it does, line by line, for the pane menu's 「为什么是这个状态」:
/// which signal set it and when, the record, event or screen rule it carried, and what it
/// is waiting on, or why the screen showed no prompt. `hint` is the recognition note
/// for a terminal whose Agent was seen but not tied to a conversation.
pub fn state_reasons(w: &Workspace, terminal: &str, hint: Option<&str>, now: u64) -> Vec<String> {
    let Some(s) = w.current_agent(terminal) else {
        let mut lines = vec![t!("这个画面里没有认出 Agent 对话，只按普通终端显示。").to_owned()];
        if let Some(hint) = hint {
            lines.push(t!("识别提示：{hint}", hint));
        }
        return lines;
    };
    let short_id: String = s.cli_session_id.chars().take(8).collect();
    let mut lines = vec![t!(
        "{runtime} 对话 {id}",
        runtime = s.runtime.name(),
        id = short_id
    )];
    let Some(c) = w.content.get(&s.id) else {
        lines.push(t!("还没读到这段对话的记录：还没开始第一轮，按「新开的」显示。").into());
        return lines;
    };
    let status = status_of(w, s);
    let phase = match status {
        Status::Fresh => t!("新开的 / 还没开始第一轮"),
        Status::Review => t!("等你验收 / 这一轮停了，做没做完由你定"),
        Status::Background => t!("等后台 / 这一轮停了，监视任务或定时唤醒会让它接着做"),
        Status::Closed => t!("做完了 / 你标记过完成"),
        Status::Paused => t!("停下了 / 这一轮被打断，或 Agent 没做完就退出了"),
        Status::Deferred => t!("稍后再看 / 你推迟到了以后"),
        other => other.label(),
    };
    lines.push(t!("现在：{phase}", phase));
    let why = match c.signal.as_str() {
        not_ui!("日志") => t!("Agent 写进对话记录的最后一条"),
        "Hook" => t!("Agent 通过 hook 报来的事件"),
        not_ui!("画面") => t!("画面底部认出了提问框；对话记录里没有这一条"),
        not_ui!("官方状态") => t!("Agent 自己报告的运行状态"),
        not_ui!("标题") => t!("终端标题里的转圈，Agent 正在跑这一轮"),
        not_ui!("画面在跑") => t!("画面上 Agent 每秒在走的计时行，正在跑这一轮"),
        not_ui!("程序上报") => t!("终端里的程序自己报告的状态（OSC 7501）"),
        _ => t!("对话记录"),
    };
    let at = if c.signal_at > 0 {
        c.signal_at
    } else {
        c.updated
    };
    lines.push(t!(
        "依据：{why}（{ago}）",
        why,
        ago = super::time::ago(at, now)
    ));
    // The record, hook event or screen rule behind it, as the daemon wrote it down.
    lines.extend(c.signal_detail.lines().map(str::to_owned));
    // Nothing on screen is waiting on you: say the rules looked and found no prompt.
    if !matches!(status, Status::Running | Status::Waiting) && !c.screen_check.is_empty() {
        lines.push(t!(
            "画面：{check}，所以按「{phase}」显示。",
            check = &c.screen_check,
            phase
        ));
    }
    if !c.waiting.is_empty() {
        lines.push(t!("在等：{waiting}", waiting = &c.waiting));
    }
    if !c.error.is_empty() {
        lines.push(t!("出错：{error}", error = &c.error));
    }
    if let Some(b) = (c.left_behind().filter(|_| status != Status::Background))
        .or_else(|| c.background.and_then(|b| b.describe()))
    {
        lines.push(b);
    }
    lines.extend(shared_files(w, s, now));
    lines
}
/// 「和 X 都改了 a.rs」 for each file another live agent in this checkout also changed lately.
fn shared_files(w: &Workspace, s: &AgentSession, now: u64) -> Vec<String> {
    let Some(found) = super::collisions::collisions(w, now).remove(&s.id) else {
        return Vec::new();
    };
    let name = |id: &String| {
        w.agent_sessions
            .iter()
            .find(|o| &o.id == id)
            .and_then(|o| w.session_name(o))
            .map(|n| t!("「{n}」", n))
            .unwrap_or_else(|| t!("另一个 Agent").into())
    };
    let mut lines: Vec<String> = found
        .iter()
        .take(3)
        .map(|c| {
            let path = std::path::Path::new(&c.path);
            let shown = path.strip_prefix(&s.cwd).unwrap_or(path).display();
            let others: Vec<_> = c.others.iter().map(name).collect();
            t!(
                "和{others}都改了 {shown}",
                others = others.join(t!("、")),
                shown
            )
        })
        .collect();
    if found.len() > 3 {
        lines.push(t!(
            "另有 {count} 个文件也被别的 Agent 改过",
            count = found.len() - 3
        ));
    }
    lines
}
/// The session's state now: [`fibo_core::status::of`], the only judgment.
pub fn status_of(w: &Workspace, s: &AgentSession) -> Status {
    fibo_core::status::of(w, s, now())
}
/// The overview's sections, in their order: one per state. 等后台 sits beside 等你验收,
/// as on the board: both wait for you to look.
pub const SECTIONS: [Status; 10] = [
    Status::Waiting,
    Status::Error,
    Status::Review,
    Status::Background,
    Status::Paused,
    Status::Running,
    Status::Fresh,
    Status::Stale,
    Status::Deferred,
    Status::Closed,
];
/// The state with whether it asks for you: waiting or failed in a Fibo terminal and
/// not yet handled, or a turn that ended out of view (`unseen`) and was not looked at,
/// here or in any other window on its machine (`Workspace::turn_seen`).
pub fn session_status(w: &Workspace, unseen: &HashSet<String>, s: &AgentSession) -> (Status, bool) {
    let status = status_of(w, s);
    let reachable = s.managed() || w.background_job(s).is_some();
    let attention = (status.blocked() && reachable && s.outcome.needs_review(now()))
        || (unseen.contains(&s.id)
            && !w.turn_seen(&s.id)
            && matches!(status, Status::Review | Status::Background | Status::Paused));
    (status, attention)
}

#[cfg(test)]
mod report_view_tests {
    use super::*;
    use fibo_core::protocol::ProgramReport;

    #[test]
    fn a_report_reads_as_its_dot_and_one_line() {
        let report = |state: &str, app: &str, msg: &str, progress| ProgramReport {
            child_pending: false,
            state: state.into(),
            kind: None,
            progress,
            app: app.into(),
            title: String::new(),
            msg: msg.into(),
            since: 0,
        };
        let (g, n) = report_view(&report("working", "deploy", "", Some(30)));
        assert!(g == Status::Running);
        assert_eq!(n.note, "deploy · 在跑 30%");
        let (g, n) = report_view(&report("blocked", "", "要部署吗？", None));
        assert!(g == Status::Waiting);
        assert_eq!(n.note, "程序 · 等你回答：要部署吗？");
        assert!(report_view(&report("done", "x", "", None)).0 == Status::Review);
        assert!(report_view(&report("error", "x", "", None)).0 == Status::Error);
        assert!(report_view(&report("idle", "x", "", None)).0 == Status::Paused);
    }
}
#[cfg(test)]
mod resume_tests {
    use super::*;
    /// A resumed conversation that exited, with a new one started in its terminal, no
    /// longer claims that terminal (the host says who is current there).
    #[test]
    fn a_resume_note_gives_way_to_the_current_conversation() {
        let mut w = fibo_core::sample::every_state();
        let old = w
            .agent_sessions
            .iter()
            .find(|s| s.id == "review")
            .unwrap()
            .clone();
        let mut resumed = HashMap::new();
        resumed.insert("gone".to_owned(), "pty-review".to_owned());
        let mut gone = old.clone();
        gone.id = "gone".into();
        gone.current = false;
        assert!(resume_terminal(&w, &resumed, &gone).is_none());
        w.agent_sessions.retain(|s| s.id != "review");
        assert_eq!(
            resume_terminal(&w, &resumed, &gone).map(|t| t.id.as_str()),
            Some("pty-review")
        );
    }
}
#[cfg(test)]
mod section_tests {
    use super::*;
    /// Every state has its one section on 鸟瞰, so no open session is left off it.
    #[test]
    fn every_state_has_one_overview_section() {
        for status in Status::ALL {
            let n = SECTIONS.iter().filter(|g| **g == status).count();
            assert_eq!(n, 1, "{status:?}");
        }
    }
}
#[cfg(test)]
mod needs_tests {
    use super::*;
    /// A Codex at its trust prompt with no conversation: its row and pane say it waits,
    /// whatever its title made the host note (Windows walk 11-24 showed 空闲).
    #[test]
    fn an_unlinked_trust_prompt_reads_as_waiting() {
        let w = Workspace::default();
        let mut r = fibo_core::protocol::RecognitionStatus::default();
        assert!(unlinked_view(&r, &w, "t").is_none());
        r.terminal_notes.insert(
            "t".into(),
            fibo_core::protocol::TerminalNote {
                note: "codex · 空闲 · 未关联对话".into(),
                why: String::new(),
            },
        );
        assert_eq!(unlinked_view(&r, &w, "t").unwrap().0, None);
        r.terminal_trust.insert(
            "t".into(),
            fibo_core::protocol::TrustPrompt {
                instance: String::new(),
                agent: Agent::Codex,
                question: "Trust this folder?".into(),
                folder: "C:\\x".into(),
            },
        );
        let (group, note) = unlinked_view(&r, &w, "t").unwrap();
        assert_eq!(group, Some(Status::Waiting));
        assert!(note.note.starts_with("codex · "), "{}", note.note);
        assert!(note.note.contains(Status::Waiting.label()), "{}", note.note);
        assert!(trust_asked(&r).contains("t"));
    }
    /// Codex's 「Update available」 picker at start waits on you the same way, with its
    /// own line (walk 11-24: it read 空闲 · 未关联对话).
    #[test]
    fn an_unlinked_update_picker_reads_as_waiting() {
        let w = Workspace::default();
        let mut r = fibo_core::protocol::RecognitionStatus::default();
        r.terminal_update.insert(
            "t".into(),
            fibo_core::protocol::UpdatePrompt {
                instance: String::new(),
                agent: Agent::Codex,
                question: "Update available · 0.169.0 → 0.172.0".into(),
            },
        );
        let (group, note) = unlinked_view(&r, &w, "t").unwrap();
        assert_eq!(group, Some(Status::Waiting));
        assert!(note.note.starts_with("codex · "), "{}", note.note);
        assert!(note.note.contains(Status::Waiting.label()), "{}", note.note);
        assert!(note.note.contains("Codex"), "{}", note.note);
        assert_eq!(note.why, "Update available · 0.169.0 → 0.172.0");
        assert!(trust_asked(&r).contains("t"));
    }
    /// Codex stopped at 「Hooks need review」 after a plugin update (12-24): the row said nothing
    /// of what it waits for.
    #[test]
    fn unlinked_hooks_to_review_read_as_waiting() {
        let w = Workspace::default();
        let mut r = fibo_core::protocol::RecognitionStatus::default();
        r.terminal_hooks.insert(
            "t".into(),
            fibo_core::protocol::HooksPrompt {
                instance: String::new(),
                agent: Agent::Codex,
                question: "4 hooks are new or changed.".into(),
            },
        );
        let (group, note) = unlinked_view(&r, &w, "t").unwrap();
        assert_eq!(group, Some(Status::Waiting));
        assert!(note.note.contains("hook"), "{}", note.note);
        assert_eq!(note.why, "4 hooks are new or changed.");
        assert!(trust_asked(&r).contains("t"));
    }
    /// The one-pass count matches asking each space on its own.
    #[test]
    fn needs_by_space_matches_counting_each_space() {
        let w = fibo_core::sample::every_state();
        let counts = needs_by_space(&w);
        assert!(counts.values().sum::<usize>() > 0);
        for space in &w.spaces {
            let each = w
                .agent_sessions
                .iter()
                .filter(|s| w.session_space(s) == Some(space.id.as_str()) && w.needs_you(s, now()))
                .count();
            assert_eq!(
                counts.get(space.id.as_str()).copied().unwrap_or(0),
                each,
                "{}",
                space.id
            );
        }
    }
}

#[cfg(test)]
mod unseen_tests {
    use super::*;

    /// One snapshot of session "s": its phase, whether its pane is shown, its turn key.
    fn step(
        state: &mut (
            HashMap<String, Phase>,
            HashMap<String, String>,
            HashSet<String>,
        ),
        phase: Phase,
        shown: bool,
        key: &str,
    ) -> bool {
        let (phases, seen, unseen) = state;
        track_unseen(
            phases,
            seen,
            unseen,
            [("s".into(), phase, shown, key.into())],
        );
        unseen.contains("s")
    }

    #[test]
    fn working_reported_without_a_new_turn_leaves_a_seen_turn_seen() {
        let mut st = Default::default();
        // Turn t1 ends out of view, then its pane is shown: seen.
        step(&mut st, Phase::Working, false, "t1");
        assert!(step(&mut st, Phase::Idle, false, "t1"));
        assert!(!step(&mut st, Phase::Idle, true, "t1"));
        // Out of view, Codex says "working" for a few seconds with no turn behind it.
        step(&mut st, Phase::Working, false, "t1");
        assert!(
            !step(&mut st, Phase::Idle, false, "t1"),
            "nothing new to look at"
        );
        // A real turn ends out of view: unseen again.
        step(&mut st, Phase::Working, false, "t2");
        assert!(step(&mut st, Phase::Idle, false, "t2"));
        // Looked at while it ran, then it ended out of view: still a turn not seen over.
        assert!(!step(&mut st, Phase::Idle, true, "t2"));
        step(&mut st, Phase::Working, true, "t3");
        step(&mut st, Phase::Working, false, "t3");
        assert!(step(&mut st, Phase::Idle, false, "t3"));
    }

    #[test]
    fn a_session_first_met_idle_counts_as_seen() {
        let mut st = Default::default();
        // After a restart the last turn is over: a flicker does not make it unseen.
        assert!(!step(&mut st, Phase::Idle, false, "t1"));
        step(&mut st, Phase::Working, false, "t1");
        assert!(!step(&mut st, Phase::Idle, false, "t1"));
        // Without a key (no content read yet) every end still counts, as before.
        let mut st = Default::default();
        step(&mut st, Phase::Idle, false, "");
        step(&mut st, Phase::Working, false, "");
        assert!(step(&mut st, Phase::Idle, false, ""));
    }

    #[test]
    fn a_turn_looked_at_in_another_window_is_not_waiting_to_be_read() {
        let mut w = fibo_core::sample::every_state();
        let id = (w.agent_sessions.iter())
            .find(|s| matches!(status_of(&w, s), Status::Review | Status::Background))
            .expect("a finished session")
            .id
            .clone();
        let mut c = (*w.content.get(&id).cloned().unwrap_or_default()).clone();
        c.turn_key = "t1".into();
        w.content.insert(id.clone(), std::sync::Arc::new(c));
        // It ended out of view here.
        let unseen: HashSet<String> = [id.clone()].into();
        let s = |w: &Workspace| {
            w.agent_sessions
                .iter()
                .find(|s| s.id == id)
                .unwrap()
                .clone()
        };
        assert!(
            session_status(&w, &unseen, &s(&w)).1,
            "nobody looked at it yet"
        );
        // Looked at in that machine's own window: its host says so.
        w.seen_turns = [(id.clone(), "t1".to_string())].into();
        assert!(!session_status(&w, &unseen, &s(&w)).1);
        // The next turn is new again.
        w.seen_turns = [(id.clone(), "t0".to_string())].into();
        assert!(session_status(&w, &unseen, &s(&w)).1);
    }

    #[test]
    fn state_reasons_handles_multibyte_utf8_cli_session_id() {
        let mut w = fibo_core::sample::every_state();
        for (raw, expected) in [
            ("中文会话🚀测试ID超过八个字", "中文会话🚀测试I"),
            ("🚀🎉🔥💡", "🚀🎉🔥💡"),
            ("", ""),
        ] {
            let s = w
                .agent_sessions
                .iter_mut()
                .find(|s| s.id == "review")
                .unwrap();
            s.cli_session_id = raw.into();
            let lines = state_reasons(&w, "pty-review", None, now());
            assert!(
                lines[0].ends_with(expected),
                "expected {:?} to end with {:?} for {:?}",
                lines[0],
                expected,
                raw
            );
        }
    }
}
