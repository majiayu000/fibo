use super::*;
use crate::content::now;
use crate::model::{Outcome, StepRef, StepSession, TaskLog, TaskStep};

fn step(name: &str, by: &str, after: &[&str], mark: StepMark) -> TaskStep {
    TaskStep {
        name: name.into(),
        by: (!by.is_empty()).then(|| StepSession {
            id: by.into(),
            agent: Agent::Claude,
            title: format!("记下时的 {by}"),
        }),
        after: (after.iter())
            .map(|s| StepRef {
                task: "task".into(),
                step: (*s).into(),
            })
            .collect(),
        mark,
        from: None,
        at: now(),
    }
}
/// One todo under way, one with every step done, one 总管 noted and has not split, and one of
/// the user's own it has nothing to do with.
fn busy() -> Workspace {
    let mut w = crate::model::manager_desk_changing();
    let task = w.tasks.iter().find(|t| t.id == "task").unwrap().clone();
    let mut add = |id: &str, title: &str, source: Option<&str>| {
        let mut t = task.clone();
        (t.id, t.title) = (id.into(), title.into());
        w.tasks.push(t);
        w.task_outcomes.insert(id.into(), Outcome::Open);
        w.task_logs.insert(
            id.into(),
            TaskLog {
                source: source.map(str::to_owned),
                ..Default::default()
            },
        );
    };
    add("finished", "都好了的", Some("s-old"));
    add("unsplit", "刚记下的", Some("s-old"));
    add("mine", "用户自己记的", None);
    let done = |said: &str, left: Option<&str>| StepMark::Done {
        said: said.into(),
        left: left.map(str::to_owned),
    };
    w.task_steps = Some(
        [
            (
                "task".to_owned(),
                vec![
                    step("修", "running", &[], done("改好了。", Some("竖屏没测"))),
                    step("复查", "running", &["修"], StepMark::Open),
                    step(
                        "问价",
                        "review",
                        &[],
                        StepMark::Asks("最多花 30，准吗？".into()),
                    ),
                    step(
                        "转告",
                        "review",
                        &[],
                        StepMark::Waits("定了用方案 B，等它停下来转告".into()),
                    ),
                    step("部署", "waiting", &[], StepMark::Open),
                ],
            ),
            (
                "finished".to_owned(),
                vec![step("做", "", &[], done("好了", None))],
            ),
        ]
        .into(),
    );
    w
}
fn sheet<'a>() -> Sheet<'a> {
    Sheet {
        id: "3f2a9c",
        from: Agent::Claude,
        to: Agent::Codex,
        holds: true,
        why: Why::Limit,
        said: vec!["折扣以后都向下取整".into(), "说大白话".into()],
        more: false,
        last: Some("支付那件等你定价格".into()),
        unread: false,
        log: Some("/logs/old.jsonl"),
    }
}

#[test]
fn a_receipt_names_what_is_begun_and_what_was_noted_and_nothing_else() {
    let w = busy();
    let mut ids: Vec<_> = in_hand(&w, now())
        .iter()
        .map(|h| h.task.id.clone())
        .collect();
    ids.sort();
    assert_eq!(ids, ["task", "unsplit"]);
}

#[test]
fn the_sheet_says_all_of_it_in_order_and_how_to_take_over() {
    let w = busy();
    let text = sheet().text(&w, now());
    let at = |s: &str| {
        text.find(s)
            .unwrap_or_else(|| panic!("{s} missing in {text}"))
    };
    assert!(text.starts_with("<fibo handover=\"3f2a9c\">\n") && text.ends_with("\n</fibo>"));
    assert!(at("Claude Code → Codex") < at("额度用完"), "{text}");
    // Each thing in hand, how each step stands and who has it.
    assert!(at("手上有 2 件") < at("修：做好了，改好了；没做到：竖屏没测"));
    assert!(at("还没分步，也没派出去") > at("手上有 2 件"));
    let running = w.agent_sessions.iter().find(|s| s.id == "running").unwrap();
    let terminal = running.terminal.as_ref().unwrap();
    assert!(text.contains(&format!("终端 {terminal}）")), "{text}");
    // Finished ones are named apart and are not on the receipt.
    assert!(at("都好了的") > at("等用户标记完成"));
    assert!(at("折扣以后都向下取整") < at("说大白话"));
    assert!(at("说了还没办的") < at("转告：定了用方案 B"));
    assert!(at("在等用户的") < at("问价：最多花 30，准吗？"));
    assert!(at("task / 部署：") > at("在等用户的"), "its own question");
    assert!(at("支付那件等你定价格") < at("/logs/old.jsonl"));
    let receipt = text
        .lines()
        .find(|l| l.contains("fibo handoff accept"))
        .unwrap();
    assert!(receipt.contains("accept 3f2a9c --tasks "), "{receipt}");
    for id in ["task", "unsplit"] {
        assert!(receipt.contains(id), "{receipt}");
    }
    assert!(!receipt.contains("finished") && !text.contains("用户自己记的"));
    assert!(text.contains("只看不动") && text.contains("不要重派") && text.contains("不要再问"));
}

#[test]
fn with_nobody_in_office_there_is_no_receipt_to_give() {
    let text = Sheet {
        holds: false,
        why: Why::Fresh,
        ..sheet()
    }
    .text(&busy(), now());
    assert!(
        text.contains("现在就是你在位") && !text.contains("handoff accept"),
        "{text}"
    );
    assert!(text.contains("核对一遍"));
}

#[test]
fn nothing_in_hand_still_has_a_receipt_and_what_could_not_be_read_is_said() {
    let mut w = busy();
    w.task_steps = Some(Default::default());
    w.task_logs.clear();
    let text = Sheet {
        said: vec![],
        last: None,
        log: None,
        unread: true,
        ..sheet()
    }
    .text(&w, now());
    assert!(text.contains("fibo handoff accept 3f2a9c\n"), "{text}");
    assert!(text.contains("有一部分读不出来"));
    assert!(
        !text.contains("用户说过的话，原话"),
        "no heading over nothing: {text}"
    );
}

/// It goes to another provider: what looks like a secret does not, wherever it stood.
#[test]
fn secrets_stay_here() {
    let key = "ghp_0123456789abcdefghijABCDEFGHIJ";
    let mut w = busy();
    let steps = w.task_steps.as_mut().unwrap().get_mut("task").unwrap();
    steps[3].mark = StepMark::Waits(format!("用 {key} 登录"));
    let block = format!(
        "-----BEGIN PRIVATE KEY-----\n{}",
        "MIIEvQIBADANBgkq\n".repeat(80)
    );
    let text = Sheet {
        said: vec![format!("密钥是 {key}"), block, "最后一句".into()],
        last: Some(key.into()),
        ..sheet()
    }
    .text(&w, now());
    assert!(!text.contains("ghp_") && !text.contains("MIIEvQ"), "{text}");
    assert!(text.contains("最后一句") && text.contains("fibo handoff accept"));
}

#[test]
fn reports_and_earlier_sheets_are_not_the_users_words() {
    let said = |user, text: &str| ChatMessage {
        seq: 1,
        at: 0,
        user,
        text: text.into(),
        tools: None,
    };
    assert!(users_words(&said(true, "先别合并")));
    assert!(!users_words(&said(false, "先别合并")));
    for fibo in [
        "<fibo from=\"t\" agent=\"Codex\" event=\"done\">\n好了\n</fibo>",
        "\n<fibo handover=\"3f2a9c\">\n…",
        "<fibo event=\"answer\">\n…",
    ] {
        assert!(!users_words(&said(true, fibo)), "{fibo}");
    }
}
