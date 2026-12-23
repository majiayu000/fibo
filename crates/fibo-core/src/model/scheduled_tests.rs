use super::*;
use crate::content::Content;

const LIMIT: &str = "You've hit your usage limit. Try again at Dec 22nd, 2026 7:04 AM.";

/// One Codex conversation its usage limit stopped, in a running terminal.
fn stopped() -> Workspace {
    let mut w = Workspace {
        scheduled: Some(Default::default()),
        ..Default::default()
    };
    w.terminals.push(Terminal {
        id: "t".into(),
        space: "s".into(),
        argv: vec![],
        cwd: "/tmp".into(),
        pid: Some(1),
        state: ProcessState::Running,
        exit_code: None,
        error: None,
    });
    let s = AgentSession {
        id: "a".into(),
        runtime: Agent::Codex,
        cli_session_id: "a".into(),
        terminal: Some("t".into()),
        current: true,
        task: None,
        outcome: Outcome::Open,
        updated: 1,
        cwd: "/tmp".into(),
        transcript: String::new(),
        name: String::new(),
        binding: None,
    };
    w.agent_sessions.push(s.into());
    let content = Content {
        turn: Turn::Error,
        turn_key: "k1".into(),
        error: LIMIT.into(),
        signal_at: 1_797_500_000,
        ..Default::default()
    };
    w.content.insert("a".into(), content.into());
    w
}
fn tick(w: &mut Workspace, turn: &str, on: bool) -> Result<(), String> {
    w.edit(Edit::ContinueAfterQuota {
        session: "a".into(),
        turn: turn.into(),
        on,
    })
}
fn change(w: &mut Workspace, f: impl FnOnce(&mut Content)) {
    let mut c = (*w.content["a"]).clone();
    f(&mut c);
    w.content.insert("a".into(), c.into());
}

#[test]
fn nothing_waits_until_it_is_ticked_and_unticking_takes_it_back() {
    let mut w = stopped();
    let at = w.continue_offer("a").expect("offered");
    assert!(w.scheduled_for("a").is_none(), "off by default");
    tick(&mut w, "k1", true).unwrap();
    let entry = w.scheduled_for("a").unwrap().clone();
    assert_eq!(entry.due, at);
    assert!(entry.waiting());
    assert_eq!(w.scheduled_refusal(&entry), None);
    tick(&mut w, "k1", false).unwrap();
    assert!(w.scheduled_for("a").is_none());
    // Too late to take back what is being typed.
    tick(&mut w, "k1", true).unwrap();
    let all = w.scheduled.as_mut().unwrap();
    all.get_mut("a").unwrap().step = Step::Acting { at: 5 };
    assert!(tick(&mut w, "k1", false).is_err());
    assert!(w.scheduled_for("a").is_some());
}

#[test]
fn it_is_offered_only_where_it_can_be_kept() {
    let offered = |f: &dyn Fn(&mut Workspace)| {
        let mut w = stopped();
        f(&mut w);
        let offer = w.continue_offer("a").is_some();
        assert_eq!(tick(&mut w, "k1", true).is_ok(), offer);
        offer
    };
    assert!(offered(&|_| {}));
    assert!(!offered(
        &|w| change(w, |c| c.error = "API Error: 529".into())
    ));
    assert!(!offered(&|w| w.terminals[0].state = ProcessState::Exited));
    assert!(!offered(&|w| {
        let mut s = (*w.agent_sessions[0]).clone();
        s.runtime = Agent::Grok;
        w.agent_sessions[0] = s.into();
    }));
    // A host from before it lists nothing, and its window shows no checkbox.
    let mut old = stopped();
    old.scheduled = None;
    assert_eq!(old.continue_offer("a"), None);
    // The card was drawn for a turn that is over.
    assert!(tick(&mut stopped(), "k0", true).is_err());
}

#[test]
fn whatever_the_user_did_meanwhile_ends_it() {
    let why = |f: &dyn Fn(&mut Workspace)| {
        let mut w = stopped();
        tick(&mut w, "k1", true).unwrap();
        let entry = w.scheduled_for("a").unwrap().clone();
        f(&mut w);
        w.scheduled_refusal(&entry)
    };
    let session = |w: &mut Workspace, f: &dyn Fn(&mut AgentSession)| {
        let mut s = (*w.agent_sessions[0]).clone();
        f(&mut s);
        w.agent_sessions[0] = s.into();
    };
    assert_eq!(why(&|_| {}), None);
    let on = |w: &mut Workspace| {
        change(w, |c| {
            c.turn = Turn::Running;
            c.turn_key = "k2".into();
        })
    };
    assert_eq!(why(&on), Some(Dropped::WentOn));
    // Gone on by hand and out of quota again: another turn, not the one ticked.
    assert_eq!(
        why(&|w| change(w, |c| c.turn_key = "k2".into())),
        Some(Dropped::WentOn)
    );
    // Codex wrote the same failed turn again under its recovered key.
    let recovered = |w: &mut Workspace| {
        change(w, |c| {
            c.turn_key = "k1b".into();
            c.turn_key_before_recovery = "k1".into();
        })
    };
    assert_eq!(why(&recovered), None);
    assert_eq!(
        why(&|w| w.terminals[0].state = ProcessState::Exited),
        Some(Dropped::Moved)
    );
    assert_eq!(
        why(&|w| session(w, &|s| s.current = false)),
        Some(Dropped::Moved)
    );
    assert_eq!(
        why(&|w| session(w, &|s| s.terminal = Some("other".into()))),
        Some(Dropped::Moved)
    );
    assert_eq!(why(&|w| w.agent_sessions.clear()), Some(Dropped::Moved));
    assert_eq!(
        why(&|w| session(w, &|s| s.outcome = Outcome::Completed)),
        Some(Dropped::Settled)
    );
    // Snoozing is not settling it: the point is that it goes on by itself.
    let snooze = Outcome::Deferred {
        reason: "later".into(),
        until: 9,
    };
    assert_eq!(why(&|w| session(w, &|s| s.outcome = snooze.clone())), None);
}

#[test]
fn a_send_the_host_did_not_live_to_confirm_is_unsure_and_settled_ones_age_out() {
    let mut w = stopped();
    tick(&mut w, "k1", true).unwrap();
    let set = |w: &mut Workspace, step| {
        w.scheduled.as_mut().unwrap().get_mut("a").unwrap().step = step;
    };
    w.settle_interrupted_schedule(50);
    assert!(w.scheduled_for("a").unwrap().waiting(), "nothing was typed");
    set(&mut w, Step::Acting { at: 40 });
    w.settle_interrupted_schedule(50);
    let unsure = Step::Dropped {
        at: 50,
        why: Dropped::Unsure,
    };
    assert_eq!(w.scheduled_for("a").unwrap().step, unsure);
    w.prune_schedule(50 + KEPT - 1);
    assert!(w.scheduled_for("a").is_some());
    w.prune_schedule(50 + KEPT);
    assert!(w.scheduled_for("a").is_none());
}

/// Old windows and hosts, and a kind of work only a newer host knows.
#[test]
fn entries_pass_other_versions() {
    let mut w = stopped();
    tick(&mut w, "k1", true).unwrap();
    let mut json = serde_json::to_value(&w).unwrap();
    json["scheduled"]["b"] = serde_json::json!({"work": {"Brew": {}}, "due": 1});
    let read: Workspace = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(
        read.scheduled, w.scheduled,
        "only the unknown one is left out"
    );
    json.as_object_mut().unwrap().remove("scheduled");
    let old: Workspace = serde_json::from_value(json).unwrap();
    assert_eq!(old.scheduled, None);
}

#[test]
fn every_state_says_what_happens_next() {
    let mut w = stopped();
    tick(&mut w, "k1", true).unwrap();
    let mut e = w.scheduled_for("a").unwrap().clone();
    let mut say = |now: u64, step: Step| {
        e.step = step;
        e.words(now)
    };
    let due = w.scheduled_for("a").unwrap().due;
    let wait = |hold| Step::Waiting {
        hold,
        again: 0,
        tried: None,
    };
    assert_eq!(say(due - 60, wait(None)), "约 今天 07:05 接着做");
    assert!(say(due - 60, wait(Some(Hold::Prompt))).contains("不处理就发不了"));
    assert!(say(due + 60, wait(Some(Hold::Prompt))).contains("处理完才会发"));
    let spent = wait(Some(Hold::Spent(Some(due + 3600))));
    assert_eq!(say(due + 60, spent), "额度还没恢复，约 今天 08:05 再看");
    let done = Step::Done { at: due };
    assert_eq!(say(due + 120, done), "已发「继续」· 2 分钟前");
}

#[test]
fn the_card_shows_the_box_and_what_came_of_it() {
    let mut w = stopped();
    let at = w.continue_offer("a").unwrap();
    let before = w.continue_shown("a", at - 60).unwrap();
    assert_eq!(before.ticked, Some(false));
    assert!(before.line.unwrap().contains("恢复"));
    tick(&mut w, "k1", true).unwrap();
    assert_eq!(w.continue_shown("a", at - 60).unwrap().ticked, Some(true));
    // Settled: the outcome stays readable, and a turn still standing can be ticked again.
    let entry = w.scheduled.as_mut().unwrap().get_mut("a").unwrap();
    entry.step = Step::Dropped {
        at,
        why: Dropped::GaveUp,
    };
    let after = w.continue_shown("a", at + 60).unwrap();
    assert_eq!(after.ticked, Some(false));
    assert!(after.line.unwrap().starts_with("没有自动发"));
    // Not a limit, or a host that keeps no schedule: nothing to show.
    let mut other = stopped();
    change(&mut other, |c| c.error = "API Error: 529".into());
    assert_eq!(other.continue_shown("a", 0), None);
    let mut old = stopped();
    old.scheduled = None;
    assert_eq!(old.continue_shown("a", 0), None);
}

/// A phone shows the last card it got: its 取消 must not take back a tick made for a later turn.
#[test]
fn a_card_of_an_earlier_turn_cannot_untick_a_later_one() {
    let mut w = stopped();
    tick(&mut w, "k1", true).unwrap();
    assert!(tick(&mut w, "k0", false).is_err());
    assert!(w.scheduled_for("a").is_some());
    tick(&mut w, "k1", false).unwrap();
    assert!(w.scheduled_for("a").is_none());
}
