//! Running terminals as cards, the way a phone and another machine's window list them:
//! one owner for both, the host's `list` and a window reading that host's own workspace.
//! What only the host can tell (its Agents' input controls, a folder's git branch) is left
//! for it to fill.
use crate::content::short;
use crate::model::*;
use crate::modes::TerminalModes;
use crate::protocol::RecognitionStatus;
use crate::subagents::WorkflowRun;
use crate::{status, status_group};
use fibo_core_types as rp;

/// A phone refreshes its cards every few seconds: an error's stack or HTML page is cut here.
const ERROR_CHARS: usize = 4000;

/// A remote card's optional turn has the same pre-first-turn meaning as a
/// local ControlTarget. A shell cannot answer on a conversation's behalf.
pub fn control_target(card: &rp::Card) -> Option<crate::protocol::ControlTarget> {
    Some(crate::protocol::ControlTarget {
        session: card.session.clone()?,
        turn: card.turn.clone().unwrap_or_default(),
    })
}

/// The spaces listed, and those put aside, as the cards name them.
pub fn spaces(w: &Workspace) -> (Vec<rp::Space>, Vec<rp::Space>) {
    let space = |s: &Space| rp::Space {
        id: s.id.clone(),
        name: s.name.clone(),
        cwd: s.cwd.clone(),
        waiting: None,
    };
    let (quiet, spaces): (Vec<_>, Vec<_>) = w.shown_spaces().partition(|s| w.space_quiet(&s.id));
    (
        spaces.into_iter().map(space).collect(),
        quiet.into_iter().map(space).collect(),
    )
}

/// Every running terminal outside a space put aside, as a card.
pub fn cards(w: &Workspace, seen: &RecognitionStatus, now: u64) -> Vec<rp::Card> {
    let mut tab_title = w.terminal_tab_title_lookup();
    w.terminals
        .iter()
        .filter(|t| t.state == ProcessState::Running)
        // A space put aside stays off phones and other machines, older ones included.
        .filter(|t| !w.terminal_quiet(&t.id))
        .map(|t| card_with_tab(w, seen, t, now, tab_title(&t.id)))
        .collect()
}

/// An Agent in `terminal` that no conversation is tied to: what it is, in the host's words.
fn unbound(w: &Workspace, seen: &RecognitionStatus, terminal: &str) -> Option<crate::agent::Agent> {
    (w.current_agent(terminal).is_none())
        .then(|| seen.terminal_agents.get(terminal).copied())
        .flatten()
        .or(seen.terminal_trust.get(terminal).map(|p| p.agent))
        .or(seen.terminal_update.get(terminal).map(|p| p.agent))
        .or(seen.terminal_hooks.get(terminal).map(|p| p.agent))
}

/// The Agent a card names for `terminal`: its conversation's, else one found running there.
pub fn agent(
    w: &Workspace,
    seen: &RecognitionStatus,
    terminal: &str,
) -> Option<crate::agent::Agent> {
    (w.current_agent(terminal).map(|s| s.runtime)).or_else(|| unbound(w, seen, terminal))
}

/// What each Agent is doing and what it asks.
fn card_with_tab(
    w: &Workspace,
    seen: &RecognitionStatus,
    t: &Terminal,
    now: u64,
    tab: String,
) -> rp::Card {
    let session = w.current_agent(&t.id);
    let cwd = w.terminal_cwd(t);
    let content = session.and_then(|s| w.content.get(&s.id));
    let trust = seen.terminal_trust.get(&t.id);
    let said = |s: &str| Some(s.to_owned()).filter(|s| !s.is_empty());
    // What a change here set, until the log says something newer.
    let set = seen
        .terminal_modes
        .get(&t.id)
        .filter(|m| m.session.as_deref() == session.map(|s| s.id.as_str()));
    let log_model = content.map_or("", |c| c.model.as_str());
    let log_permission = content.map_or("", |c| c.permission.as_str());
    let set_permission = set.and_then(|m| TerminalModes::read(&m.permission, log_permission));
    let permission_full = if set_permission.is_some() {
        set.and_then(|m| m.permission_full)
    } else {
        content.and_then(|c| c.permission_full)
    };
    let report = seen.terminal_reports.get(&t.id);
    let asks_first = seen.asks_first(&t.id);
    let status = status::of_terminal(w, &t.id, asks_first, report, now);
    let phase = match status.map(status::Status::phase) {
        Some(status::Phase::Working) => rp::Phase::Working,
        Some(status::Phase::Waiting) => rp::Phase::Waiting,
        Some(status::Phase::Idle) => rp::Phase::Idle,
        None => rp::Phase::Shell,
    };
    let unbound = unbound(w, seen, &t.id);
    let update = seen
        .terminal_update
        .get(&t.id)
        .filter(|_| trust.is_none() && unbound.is_some());
    // Unlike an update offer it also comes up with a conversation already tied (a resume).
    let hooks = (seen.terminal_hooks.get(&t.id)).filter(|_| trust.is_none() && update.is_none());
    let note = unbound.filter(|_| trust.is_none()).and_then(|_| {
        (seen.terminal_update.get(&t.id).map(|p| p.note()))
            .or_else(|| hooks.map(|p| p.note()))
            .or_else(|| seen.terminal_notes.get(&t.id).map(|n| n.note.clone()))
    });
    // An update offer says it all in its own words; `why` belongs to the note beside it.
    let note_why = (note.is_some() && update.is_none() && hooks.is_none())
        .then(|| said(&seen.terminal_notes.get(&t.id)?.why))
        .flatten();
    let agent = agent(w, seen, &t.id);
    // The space the window lists the conversation under; a shell's own.
    let space = (session.and_then(|s| w.session_space(s)))
        .unwrap_or(&t.space)
        .to_owned();
    rp::Card {
        agent_name: agent.map_or_else(String::new, |a| a.name().to_owned()),
        controls: None,
        id: t.id.clone(),
        space: space.clone(),
        tab,
        cwd: cwd.clone(),
        phase,
        agent: agent.map(|a| a.key().to_lowercase()),
        session: session.map(|s| s.id.clone()),
        run: session.and_then(|s| w.session_run(s)).map(|run| run.token),
        title: Some(
            session
                .map(|s| w.session_title(s))
                .or_else(|| note.clone())
                .unwrap_or_else(|| cwd.clone()),
        ),
        approval: content.and_then(|c| said(&c.approval)),
        wait_instance: match (trust, update, hooks) {
            (Some(p), ..) => said(&p.instance),
            (_, Some(p), _) => said(&p.instance),
            (.., Some(p)) => said(&p.instance),
            _ => content.and_then(|c| c.wait_instance.clone()),
        },
        waiting: content.and_then(|c| asked(c).or_else(|| said(crate::i18n::say(&c.waiting)))),
        wait_kind: content.and_then(|c| wait_kind(c)),
        status: status.map(|s| s.key().to_owned()),
        status_label: status.map(|s| s.label().to_owned()),
        needs_you: asks_first || session.is_some_and(|s| w.needs_you(s, now)),
        trust: trust.map(|p| rp::TrustAsk {
            question: p.question.clone(),
            folder: p.folder.clone(),
        }),
        // Before any conversation, with no folder to trust first. `note` still says it for
        // phones from before they could answer it.
        update: update.map(|p| rp::UpdateAsk {
            question: p.question.clone(),
        }),
        hooks: hooks.map(|p| rp::HooksAsk {
            question: p.question.clone(),
        }),
        column: session
            .and_then(|s| status_group::column(w, s, now))
            .map(|c| c.key().to_owned()),
        note,
        note_why,
        turn: content
            .map(|c| c.turn_key.clone())
            .filter(|t| !t.is_empty()),
        outcome: session.map(|s| outcome_key(&s.outcome).to_owned()),
        reminder_due: session
            .zip(status)
            .is_some_and(|(s, state)| review_reminder(w, s, state, now)),
        outcome_seen: session.map(|s| serde_json::json!(&s.outcome)),
        outcome_version: session.and_then(|s| w.session_outcome_version(&s.id)),
        updated: session.map(|s| w.session_updated(s)),
        branch: None,
        running_since: session.and_then(|s| status::running_since(w, s, now)),
        // Its first ask is the card's title already; only a record says more.
        doing: session
            .zip(status)
            .and_then(|(s, state)| status::doing_line(w, s, state, now)),
        // The phrase above is a rule's; a phone has no hover card for the rest.
        error: session
            .filter(|_| status == Some(status::Status::Error))
            .and_then(|s| status::error_text(w, s))
            .map(|e| short(crate::redact::redact(e.trim()).as_ref(), ERROR_CHARS)),
        workflows: content
            .map(|c| {
                c.subagents
                    .iter()
                    .filter_map(|s| s.workflow_summary(status == Some(status::Status::Running)))
                    .collect()
            })
            .unwrap_or_default(),
        model: (set.and_then(|m| TerminalModes::read(&m.model, log_model)))
            .or_else(|| content.and_then(|c| said(&c.model))),
        permission_full,
        permission: set_permission
            .or_else(|| content.and_then(|c| said(&c.permission)))
            .map(|p| crate::i18n::say(&p).to_owned()),
        subagents: content.map(|c| c.subagents.clone()).unwrap_or_default(),
        subagents_line: content.and_then(|c| {
            // As the sidebar's row: 等后台 still has them, any other end closes them.
            let live = matches!(
                status,
                Some(status::Status::Running | status::Status::Background)
            );
            crate::subagents::line(&c.subagents, live)
        }),
        continue_after: session.and_then(|s| w.continue_shown(&s.id, now)),
        home: (w.terminal_home(&t.id).map(str::to_owned)).filter(|home| *home != space),
        launch: (agent.is_none())
            .then(|| crate::remote_others::launch(w, seen, &t.id, now))
            .flatten(),
        pass_on: (session.into_iter())
            .flat_map(|s| w.pass_on_to(&s.id))
            .map(|a| a.key().to_lowercase())
            .collect(),
        choice_notes: content.map_or_else(Vec::new, |c| c.notes_for_choices().to_vec()),
        own_answer: content
            .is_some_and(|c| c.own_answer && wait_kind(c) == Some(rp::WaitKind::Choices)),
    }
}

pub const QUEUED_QUESTION: &str = tk!("Codex 提出了一个问题");

/// Classifies the canonical untranslated `c.waiting` + `c.choices` so clients on any
/// locale know how to handle the wait without regex-matching localized strings.
fn wait_kind(c: &crate::content::Content) -> Option<rp::WaitKind> {
    if c.waiting.is_empty() {
        return None;
    }
    match c.plan_menu {
        crate::content::PlanMenu::AutoOrManual => return Some(rp::WaitKind::Plan),
        crate::content::PlanMenu::ManualOnly => return Some(rp::WaitKind::PlanManual),
        crate::content::PlanMenu::None => (),
    }
    if c.question_open {
        return Some(rp::WaitKind::Question);
    }
    if !c.choices.is_empty() {
        return Some(rp::WaitKind::Choices);
    }
    let w = c.waiting.as_str();
    if w == QUEUED_QUESTION {
        Some(rp::WaitKind::QueuedQuestion)
    } else if w.starts_with(not_ui!("MCP 请求在浏览器中完成")) {
        Some(rp::WaitKind::Browser)
    } else if w.starts_with(not_ui!("MCP 表单等待填写")) {
        Some(rp::WaitKind::Form)
    } else if w.starts_with(not_ui!("Agent 等待你的输入"))
        || w.starts_with(not_ui!("等待你的输入"))
        || w.starts_with(not_ui!("等待你处理"))
        || w.starts_with(not_ui!("子 Agent"))
    {
        Some(rp::WaitKind::FreeInput)
    } else {
        Some(rp::WaitKind::Menu)
    }
}

/// A question tool's question with its options as numbered lines (`1. 新对话继续`), the
/// way a phone offers a screen's options as buttons and answers one with its number key.
/// The card keeps them apart; as one text, a phone from before this reads them too.
pub(crate) fn asked(c: &crate::content::Content) -> Option<String> {
    if c.choices.is_empty() || c.waiting.is_empty() {
        return None;
    }
    let first = c.waiting.lines().next().unwrap_or_default();
    let listed = format!(
        "{}{}{}",
        not_ui!("（"),
        c.choices.join(" / "),
        not_ui!("）")
    );
    let question = first.strip_suffix(listed.as_str()).unwrap_or(first);
    let options = (c.choices.iter().take(9).enumerate())
        .map(|(i, o)| format!("{}. {}", i + 1, o.replace('\n', " ")))
        .collect::<Vec<_>>();
    Some(format!("{question}\n{}", options.join("\n")))
}

/// The review can return between the deadline and the host persisting its expiry.
pub(crate) fn review_reminder(
    w: &Workspace,
    s: &AgentSession,
    state: status::Status,
    now: u64,
) -> bool {
    state == status::Status::Review && status::reminded_at(w, s, now).is_some()
}

pub(crate) fn outcome_key(o: &Outcome) -> &'static str {
    match o {
        Outcome::Open => "open",
        Outcome::Completed => "done",
        Outcome::Deferred { .. } => "deferred",
        Outcome::Abandoned => "abandoned",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The one-at-a-time lookup used outside a batch.
    fn card(w: &Workspace, seen: &RecognitionStatus, t: &Terminal, now: u64) -> rp::Card {
        card_with_tab(w, seen, t, now, w.terminal_tab_title(&t.id))
    }

    #[test]
    fn card_tabs_match_individual_lookups_and_refresh_after_a_rename() {
        let mut w = crate::sample::every_state();
        let seen = RecognitionStatus::default();
        let now = crate::content::now();
        let split = |w: &Workspace| {
            let list = cards(w, &seen, now);
            let single: Vec<_> = w
                .terminals
                .iter()
                .filter(|t| t.state == ProcessState::Running)
                .map(|t| card(w, &seen, t, now))
                .collect();
            assert_eq!(list, single);
            list.into_iter()
                .filter(|c| matches!(c.id.as_str(), "pty-split" | "pty-split-two"))
                .map(|c| c.tab)
                .collect::<Vec<_>>()
        };
        let title = w.terminal_tab_title("pty-split");
        assert!(!title.is_empty());
        assert_eq!(split(&w), [title.clone(), title]);
        w.edit(Edit::RenameTab {
            id: "tab-split".into(),
            title: "release".into(),
        })
        .unwrap();
        assert_eq!(split(&w), ["release", "release"]);
    }

    #[test]
    fn a_lone_card_counts_exited_tabs_and_can_have_no_tab() {
        let mut w = crate::sample::every_state();
        w.agent_sessions.clear();
        for t in &mut w.terminals {
            t.state = ProcessState::Exited;
        }
        w.terminals[1].state = ProcessState::Running;
        let titles = |w: &Workspace| {
            cards(w, &RecognitionStatus::default(), 0)
                .into_iter()
                .map(|c| c.tab)
                .collect::<Vec<_>>()
        };
        assert_eq!(titles(&w), ["zsh 2"]);
        w.tabs.clear();
        assert_eq!(titles(&w), [""]);
        w.quiet_spaces.insert("space".into());
        assert!(titles(&w).is_empty());
    }

    #[test]
    fn live_cards_use_the_board_clock_and_leave_automation_off_the_board() {
        let w = crate::sample::every_state();
        let seen = RecognitionStatus::default();
        let cards = cards(&w, &seen, crate::content::now());
        let row = |id: &str| {
            cards
                .iter()
                .find(|c| c.session.as_deref() == Some(id))
                .unwrap()
        };
        let background = row("background");
        assert!(background.column.is_some());
        assert_eq!(
            background.running_since,
            Some(w.content["background"].clock_from())
        );
        assert!(row("hidden").column.is_none());
        assert!(row("review").running_since.is_none());
    }

    /// The phone turns numbered lines into buttons (`choices` in mobile/src/ui/parse.ts).
    #[test]
    fn a_question_reaches_the_phone_with_numbered_options() {
        let c = crate::content::Content {
            waiting: "【下一步】接下来怎么继续？（新对话继续 / 就在这里继续）".into(),
            choices: vec!["新对话继续".into(), "就在这里继续".into()],
            ..Default::default()
        };
        assert_eq!(
            asked(&c).as_deref(),
            Some("【下一步】接下来怎么继续？\n1. 新对话继续\n2. 就在这里继续")
        );
        let approval = crate::content::Content {
            waiting: "CLI 请求工具审批（Hook）".into(),
            ..Default::default()
        };
        assert_eq!(asked(&approval), None, "no options: the text as it is");
    }

    #[test]
    fn wait_kind_classifies_canonical_waits_independently_of_locale() {
        let check = |waiting: &str, choices: Vec<&str>, expected: Option<rp::WaitKind>| {
            let c = crate::content::Content {
                waiting: waiting.into(),
                choices: choices.into_iter().map(str::to_owned).collect(),
                ..Default::default()
            };
            assert_eq!(wait_kind(&c), expected, "waiting={waiting:?}");
        };
        check("", vec![], None);
        check(
            "【下一步】接下来怎么继续？（A / B）",
            vec!["A", "B"],
            Some(rp::WaitKind::Choices),
        );
        check(
            "MCP 请求在浏览器中完成（Hook）",
            vec![],
            Some(rp::WaitKind::Browser),
        );
        check("MCP 表单等待填写（Hook）", vec![], Some(rp::WaitKind::Form));
        check(
            "Agent 等待你的输入（Hook）",
            vec![],
            Some(rp::WaitKind::FreeInput),
        );
        check("等待你的输入", vec![], Some(rp::WaitKind::FreeInput));
        check("等待你处理", vec![], Some(rp::WaitKind::FreeInput));
        check(
            "子 Agent worker：等待你的输入",
            vec![],
            Some(rp::WaitKind::FreeInput),
        );
        check("CLI 请求工具审批（Hook）", vec![], Some(rp::WaitKind::Menu));
        // The plan text alone is no plan menu: 2.1.332's option 1 handed over everything.
        check(
            "【计划】按这个计划开始做吗？\n1、写",
            vec![],
            Some(rp::WaitKind::Menu),
        );
        let plan = crate::content::Content {
            waiting: "【计划】按这个计划开始做吗？\n1、写".into(),
            plan_menu: crate::content::PlanMenu::AutoOrManual,
            ..Default::default()
        };
        assert_eq!(wait_kind(&plan), Some(rp::WaitKind::Plan));
        let manual_only = crate::content::Content {
            waiting: "【计划】按这个计划开始做吗？\n1、写".into(),
            plan_menu: crate::content::PlanMenu::ManualOnly,
            ..Default::default()
        };
        assert_eq!(wait_kind(&manual_only), Some(rp::WaitKind::PlanManual));
    }

    /// A shell whose program reports its own state reaches the phone with that state, as
    /// the window's row shows it, not as a bare 终端.
    #[test]
    fn a_reporting_program_reaches_the_phone_with_its_state() {
        let mut w = crate::sample::every_state();
        let shell = "pty-deploy".to_owned();
        w.terminals.push(Terminal {
            id: shell.clone(),
            space: "space".into(),
            argv: vec!["/bin/zsh".into()],
            cwd: "/project".into(),
            pid: None,
            state: ProcessState::Running,
            exit_code: None,
            error: None,
        });
        let mut seen = RecognitionStatus::default();
        let card = |seen: &RecognitionStatus| {
            let t = w.terminals.iter().find(|t| t.id == shell).unwrap();
            card(&w, seen, t, crate::content::now())
        };
        assert_eq!(card(&seen).phase, rp::Phase::Shell);
        seen.terminal_reports.insert(
            shell.clone(),
            crate::protocol::ProgramReport {
                child_pending: false,
                state: "blocked".into(),
                kind: None,
                progress: None,
                app: String::new(),
                title: String::new(),
                msg: String::new(),
                since: 0,
            },
        );
        let blocked = card(&seen);
        assert_eq!(blocked.phase, rp::Phase::Waiting);
        assert_eq!(blocked.status.as_deref(), Some("waiting"));
    }

    #[test]
    fn a_failed_turn_tells_the_phone_what_it_stopped_on() {
        let mut w = crate::sample::every_state();
        let now = crate::content::now();
        let failed = |w: &Workspace| {
            (cards(w, &RecognitionStatus::default(), now).into_iter())
                .find(|c| c.status.as_deref() == Some("error"))
                .expect("the sample has a failed turn in an open terminal")
        };
        let session = failed(&w).session.unwrap();
        let c = std::sync::Arc::make_mut(w.content.get_mut(&session).unwrap());
        c.error = "You've hit your 5-hour limit · resets 9pm (Asia/Shanghai)".into();
        c.signal_at = now;
        let card = failed(&w);
        let line = card.doing.unwrap();
        assert!(
            line.starts_with("额度用完 · ") && line.ends_with(" 恢复"),
            "{line}"
        );
        // The state itself stays core's.
        assert_eq!(
            card.status_label.as_deref(),
            Some(status::Status::Error.label())
        );
    }

    /// The phone draws 「交给 Codex 接着做」 from this alone.
    #[test]
    fn a_card_names_who_can_take_over_only_while_the_limit_stands() {
        let mut w = crate::sample::every_state();
        w.scheduled = Some(Default::default());
        let now = crate::content::now();
        let cards = |w: &Workspace| cards(w, &RecognitionStatus::default(), now);
        let id = (cards(&w).into_iter())
            .find(|c| c.status.as_deref() == Some("error"))
            .and_then(|c| c.session)
            .expect("the sample has a failed turn in an open terminal");
        let at = w.agent_sessions.iter().position(|s| s.id == id).unwrap();
        let mut s = (*w.agent_sessions[at]).clone();
        s.runtime = crate::agent::Agent::Claude;
        s.transcript = "/logs/x.jsonl".into();
        w.agent_sessions[at] = s.into();
        let mut error = |text: &str| {
            let c = std::sync::Arc::make_mut(w.content.get_mut(&id).unwrap());
            (c.error, c.signal_at, c.turn_key) = (text.into(), now, "k".into());
            (cards(&w).into_iter())
                .filter(|c| !c.pass_on.is_empty())
                .map(|c| (c.session.unwrap(), c.pass_on))
                .collect::<Vec<_>>()
        };
        assert!(error("API Error: 529").is_empty());
        assert_eq!(
            error("You've hit your 5-hour limit · resets 9pm (Asia/Shanghai)"),
            [(id.clone(), vec!["codex".to_owned()])]
        );
    }

    #[test]
    fn a_failed_card_carries_the_whole_error_without_its_secrets() {
        let mut w = crate::sample::every_state();
        let now = crate::content::now();
        let read = |w: &Workspace| cards(w, &RecognitionStatus::default(), now);
        let failed = |w: &Workspace| {
            (read(w).into_iter())
                .find(|c| c.status.as_deref() == Some("error"))
                .unwrap()
        };
        let session = failed(&w).session.unwrap();
        let secret = format!("sk-ant-{}", "a1B2".repeat(8));
        let c = std::sync::Arc::make_mut(w.content.get_mut(&session).unwrap());
        c.error = format!("Something no rule knows\ntoken={secret} at https://example.com/fix");
        let card = failed(&w);
        assert_eq!(card.doing, None, "no rule: only the text says it");
        let text = card.error.unwrap();
        assert!(text.starts_with("Something no rule knows\n") && text.contains("[已隐藏]"));
        assert!(!text.contains(&secret), "{text}");
        let c = std::sync::Arc::make_mut(w.content.get_mut(&session).unwrap());
        c.error = "长".repeat(ERROR_CHARS * 3);
        let long = failed(&w).error.unwrap();
        assert_eq!(long.chars().count(), ERROR_CHARS + 1);
        // Only a failure: an error left in the log of a turn that went on is history.
        assert!(
            read(&w)
                .iter()
                .all(|c| c.error.is_none() || c.status.as_deref() == Some("error"))
        );
    }

    #[test]
    fn a_card_counts_its_subagents_in_the_sidebars_words() {
        let mut w = crate::sample::every_state();
        let now = crate::content::now();
        let read = |w: &Workspace| {
            (cards(w, &RecognitionStatus::default(), now).into_iter())
                .find(|c| c.id == "pty-review")
                .unwrap()
        };
        assert_eq!(read(&w).subagents_line, None);
        let sub = |ended, stopped| crate::subagents::Subagent {
            name: "a".into(),
            started: 1,
            ended,
            stopped,
            ..Default::default()
        };
        let c = std::sync::Arc::make_mut(w.content.get_mut("review").unwrap());
        c.subagents = vec![sub(None, false), sub(Some(2), true), sub(Some(3), false)];
        assert_eq!(
            read(&w).subagents_line.as_deref(),
            Some("子代理 1 中断 · 2 完成"),
            "its turn is over: the unfinished one ended with it"
        );
        let c = std::sync::Arc::make_mut(w.content.get_mut("review").unwrap());
        c.background = Some(crate::content::Background {
            agents: 1,
            ..Default::default()
        });
        let waits = read(&w);
        assert_eq!(waits.status.as_deref(), Some("running"));
        assert_eq!(
            waits.subagents_line.as_deref(),
            Some("子代理 1 在跑 · 1 中断 · 1 完成")
        );
        assert_eq!(waits.doing.as_deref(), Some("等 1 个子代理"));
    }

    #[test]
    fn an_expired_reminder_reaches_the_phone_after_its_outcome_opens() {
        let mut w = crate::sample::every_state();
        let at = crate::content::now();
        w.change_outcome(
            "review",
            Outcome::Deferred {
                reason: "later".into(),
                until: at + 5,
            },
            at,
            "snooze",
        )
        .unwrap();
        let read = |w: &Workspace, now| {
            cards(w, &RecognitionStatus::default(), now)
                .into_iter()
                .find(|c| c.id == "pty-review")
                .unwrap()
        };
        let waiting = read(&w, at);
        assert_eq!(waiting.outcome.as_deref(), Some("deferred"));
        assert!(!waiting.reminder_due);
        assert!(read(&w, at + 5).reminder_due);
        assert!(w.expire_outcomes(at + 5));
        let due = read(&w, at + 5);
        assert_eq!(due.outcome.as_deref(), Some("open"));
        assert_eq!(due.status.as_deref(), Some("review"));
        assert!(due.reminder_due);
        std::sync::Arc::make_mut(w.content.get_mut("review").unwrap()).turn_started = at + 6;
        assert!(!read(&w, at + 7).reminder_due);
    }

    /// Codex's 「Update available」 before any conversation reaches the phone as something
    /// to answer, with the line older phones show; a folder to trust comes first.
    #[test]
    fn an_update_picker_reaches_the_phone_to_answer() {
        let mut w = crate::sample::every_state();
        let id = "pty-codex".to_owned();
        w.terminals.push(Terminal {
            id: id.clone(),
            space: "space".into(),
            argv: vec!["codex".into()],
            cwd: "/project".into(),
            pid: None,
            state: ProcessState::Running,
            exit_code: None,
            error: None,
        });
        let mut seen = RecognitionStatus::default();
        seen.terminal_update.insert(
            id.clone(),
            crate::protocol::UpdatePrompt {
                instance: String::new(),
                agent: crate::agent::Agent::Codex,
                question: "Update available · 0.169.0 → 0.172.0".into(),
            },
        );
        let t = w.terminals.iter().find(|t| t.id == id).unwrap().clone();
        let c = card(&w, &seen, &t, crate::content::now());
        assert_eq!(
            c.update.map(|u| u.question).as_deref(),
            Some("Update available · 0.169.0 → 0.172.0")
        );
        assert!(c.note.is_some_and(|n| n.contains("Codex")));
        seen.terminal_trust.insert(
            id.clone(),
            crate::protocol::TrustPrompt {
                instance: String::new(),
                agent: crate::agent::Agent::Codex,
                question: "Trust this folder?".into(),
                folder: "/project".into(),
            },
        );
        let c = card(&w, &seen, &t, crate::content::now());
        assert!(c.update.is_none() && c.trust.is_some(), "the folder first");
        // Hooks to review come last of the three, and on a conversation already tied too.
        seen.terminal_hooks.insert(
            id.clone(),
            crate::protocol::HooksPrompt {
                instance: "seen".into(),
                agent: crate::agent::Agent::Codex,
                question: "4 hooks are new or changed.".into(),
            },
        );
        assert!(card(&w, &seen, &t, 0).hooks.is_none());
        seen.terminal_trust.clear();
        assert!(card(&w, &seen, &t, 0).hooks.is_none());
        seen.terminal_update.clear();
        let c = card(&w, &seen, &t, 0);
        assert_eq!(c.hooks.unwrap().question, "4 hooks are new or changed.");
        assert_eq!(c.wait_instance.as_deref(), Some("seen"));
        assert!(c.needs_you && c.note.is_some_and(|n| n.contains("hook")));
    }
}
