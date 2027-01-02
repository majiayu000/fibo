//! What waits for the user: one question at a time, each way to answer it, and where the
//! answer goes.
use super::talk_tests::{linked_window, managed, typing};
use super::*;

/// Three questions, the newest first: 准不准, one to write, and one a session itself asks.
fn asking() -> Workspace {
    let mut w = managed(ProcessState::Running, None, true);
    let ask = |name: &str, text: &str, ways: &[&str], at: u64| {
        let mut s = step(name, &[], StepMark::Asks(text.into()));
        s.ways = ways.iter().map(|w| w.to_string()).collect();
        (s.from, s.at) = (Some("ms".into()), now() - at);
        s
    };
    w.tasks.push(Task {
        id: "b".into(),
        title: "待办 b".into(),
        ..w.tasks[0].clone()
    });
    w.task_steps = Some(
        [
            (
                "a".into(),
                vec![ask(
                    "花钱",
                    "现在余额 1400。问三句要花 30 积分，准不准？",
                    &["准", "先放着"],
                    10,
                )],
            ),
            (
                "b".into(),
                vec![ask("写一句", "最近哪个项目返工最多？", &[], 20)],
            ),
        ]
        .into(),
    );
    w
}
fn said(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |w, cx| {
        (w.overview.manager.chat().iter())
            .flat_map(|c| c.read(cx).outgoing().iter().map(|o| o.text.clone()))
            .collect()
    })
}
fn wait(cx: &mut VisualTestContext, seconds: u64) {
    cx.executor().advance_clock(Duration::from_secs(seconds));
    cx.run_until_parked();
}

#[gpui::test]
fn an_answer_can_be_taken_back_and_then_goes_with_what_it_answers(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, asking());
    assert!(seen(cx, "manager-ask") && seen(cx, "manager-way-1"));
    assert!(
        !seen(cx, "manager-ask-field"),
        "there are answers to pick from"
    );
    click(cx, "manager-way-0");
    // The next one takes its place, and nothing has been said yet.
    assert!(seen(cx, "manager-undo") && seen(cx, "manager-ask-field"));
    assert!(!seen(cx, "manager-ask-a-花钱") && said(&view, cx).is_empty());
    click(cx, "manager-undo");
    assert!(seen(cx, "manager-way-0") && !seen(cx, "manager-undo"));
    wait(cx, 6);
    assert!(said(&view, cx).is_empty(), "it was taken back");

    click(cx, "manager-way-1");
    wait(cx, 6);
    assert!(!seen(cx, "manager-undo"));
    assert_eq!(
        said(&view, cx),
        ["关于「待办 a」的「花钱」，我的回答是：先放着"]
    );
}

#[gpui::test]
fn words_of_the_users_own_stay_with_their_question(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, asking());
    click(cx, "manager-write");
    cx.simulate_input("准，但");
    // To the next and back: each has its own words.
    click(cx, "manager-ask-next");
    assert!(seen(cx, "manager-ask-field"));
    click(cx, "manager-ask-prev");
    click(cx, "manager-write");
    cx.simulate_input("只问一句");
    cx.simulate_keystrokes("enter");
    wait(cx, 6);
    let said = said(&view, cx);
    assert!(
        said[0].starts_with("关于「待办 a」的「花钱」，我的回答是："),
        "{said:?}"
    );
    assert!(
        said[0].contains("准，但") && said[0].contains("只问一句"),
        "{said:?}"
    );
}

#[gpui::test]
fn it_can_be_put_away_and_is_picked_from_the_list(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, asking());
    click(cx, "manager-ask-tuck");
    assert!(!seen(cx, "manager-ask") && seen(cx, "manager-asks"));
    click(cx, "manager-asks");
    assert!(seen(cx, "manager-way-0"));
    click(cx, "manager-ask-b-写一句");
    assert!(seen(cx, "manager-ask-field") && !seen(cx, "manager-way-0"));
    // Its todo's steps stand in its place; closing them brings it back.
    click(cx, "manager-ask-todo");
    assert!(seen(cx, "manager-item") && !seen(cx, "manager-ask"));
    click(cx, "manager-item-close");
    assert!(seen(cx, "manager-ask"));
    // Esc leaves the writing before it leaves the page.
    click(cx, "manager-ask-a-花钱");
    click(cx, "manager-write");
    cx.simulate_keystrokes("escape");
    assert!(seen(cx, "manager-way-0") && view.read_with(cx, |w, _| w.manager_open()));
}

/// The host wrote down what came of it, or asks something else: the old answer is no more.
#[gpui::test]
fn a_question_that_changed_is_a_new_one(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, asking());
    click(cx, "manager-way-0");
    view.update(cx, |w, cx| {
        let mut next = asking();
        let steps = next.task_steps.as_mut().unwrap();
        steps.get_mut("a").unwrap()[0].mark = StepMark::Asks("花 300 积分准不准？".into());
        w.apply_workspace(next, cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(seen(cx, "manager-ask-a-花钱"));
    wait(cx, 6);
    assert!(
        said(&view, cx).is_empty(),
        "it was an answer to the one before"
    );
    assert!(!seen(cx, "manager-undo"));
    click(cx, "manager-ask-a-花钱");
    assert!(seen(cx, "manager-ask-note"), "why it did not go");
}

/// Away from the page nothing keeps the questions: the answer looks for itself.
#[gpui::test]
fn an_answer_held_while_the_page_was_left_goes_only_to_its_own_question(cx: &mut TestAppContext) {
    for changed in [true, false] {
        let (view, cx) = window(cx, asking());
        click(cx, "manager-way-0");
        view.update(cx, |w, cx| {
            w.leave_overview(cx);
            let mut next = asking();
            let step = &mut next.task_steps.as_mut().unwrap().get_mut("a").unwrap()[0];
            step.at = now() + 1;
            if changed {
                step.mark = StepMark::Open;
            }
            w.apply_workspace(next, cx);
        });
        wait(cx, 6);
        assert_eq!(said(&view, cx).is_empty(), changed);
    }
}

#[gpui::test]
fn a_written_answer_taken_back_is_still_written(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, asking());
    click(cx, "manager-write");
    cx.simulate_input("准，只问一句");
    cx.simulate_keystrokes("enter");
    click(cx, "manager-undo");
    let words = |cx: &mut VisualTestContext| {
        view.read_with(cx, |w, cx| {
            let (field, _) = w.overview.manager.asks.field.as_ref().unwrap();
            field.read(cx).text.clone()
        })
    };
    assert!(seen(cx, "manager-ask-field"));
    assert_eq!(words(cx), "准，只问一句");
}

/// The one being answered is settled elsewhere: what was written is not another's answer.
#[gpui::test]
fn words_for_a_question_that_went_away_go_on_in_the_box(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, asking());
    click(cx, "manager-write");
    cx.simulate_input("准，但是");
    view.update(cx, |w, cx| {
        let mut next = asking();
        next.task_steps.as_mut().unwrap().get_mut("a").unwrap()[0].mark = StepMark::Open;
        w.apply_workspace(next, cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(typing(&view, cx));
    cx.simulate_input("别太多");
    view.read_with(cx, |w, cx| {
        let (field, _) = w.overview.manager.compose.field.as_ref().unwrap();
        assert_eq!(field.read(cx).text, "准，但是别太多");
        let (field, _) = w.overview.manager.asks.field.as_ref().unwrap();
        assert_eq!(field.read(cx).text, "");
    });
}

/// Another answer did not go, while this one is being written.
#[gpui::test]
fn an_answer_that_failed_does_not_take_the_keyboard(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, asking());
    click(cx, "manager-way-0");
    // The next question came in its place.
    click(cx, "manager-ask-field");
    cx.simulate_input("最近是");
    let key = ask::Key {
        task: "a".into(),
        step: "花钱".into(),
        asked: "现在余额 1400。问三句要花 30 积分，准不准？".into(),
    };
    view.update(cx, |w, cx| {
        w.settle_answer(&key, say::Said::Refused("没在运行".into()), cx)
    });
    cx.run_until_parked();
    view.read_with(cx, |w, cx| {
        let asked = &w.overview.manager.asks;
        let (field, _) = asked.field.as_ref().unwrap();
        assert_eq!(field.read(cx).text, "最近是");
        assert_eq!(asked.words_of.as_ref().unwrap().task, "b");
    });
    assert!(seen(cx, "manager-ask-a-花钱"), "it is asked again");
}

#[gpui::test]
fn another_computers_manager_is_answered_the_same_way(cx: &mut TestAppContext) {
    let (_view, duty, cx) = linked_window(cx, asking());
    click(cx, "manager");
    click(cx, "manager-way-0");
    assert!(typing(&duty, cx));
    wait(cx, 6);
    assert_eq!(
        said(&duty, cx),
        ["关于「待办 a」的「花钱」，我的回答是：准"]
    );
}

/// 「测」 of 待办 a is with a conversation that stands at `waiting`.
pub(super) fn prompting(waiting: &str, approval: Option<&str>) -> Workspace {
    let mut w = managed(ProcessState::Running, None, true);
    let mut s = AgentSession::clone(&w.agent_sessions[0]);
    (s.id, s.cli_session_id, s.name) = ("ws".into(), "ws".into(), "购物车计价".into());
    (s.terminal, s.current, s.outcome) = (Some("t0".into()), true, Default::default());
    w.agent_sessions.push(s.into());
    let content = fibo_core::content::Content {
        interactive: true,
        turn: fibo_core::content::Turn::Waiting,
        waiting: waiting.into(),
        approval: approval.unwrap_or_default().into(),
        wait_instance: approval.map(Into::into),
        ..Default::default()
    };
    w.content.insert("ws".into(), content.into());
    let mut asks = step("测", &[], StepMark::Open);
    asks.by = Some(fibo_core::model::StepSession {
        id: "ws".into(),
        title: "购物车计价".into(),
        agent: Agent::Claude,
    });
    w.task_steps = Some([("a".into(), vec![asks])].into());
    w
}
fn first_ask(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |w, _| {
        let flows = w.manager_flows(now());
        w.ask_queue(&flows, now())[0].question.clone()
    })
}

/// It read 「approve Read: /Users/…（程序上报）」, with only the way to its terminal.
#[gpui::test]
fn what_a_conversation_wants_to_do_is_told_and_allowed_here(cx: &mut TestAppContext) {
    let reported = "approve Read: /work/shop/cart.py（程序上报）";
    let (view, cx) = window(cx, prompting(reported, None));
    assert_eq!(first_ask(&view, cx), "「购物车计价」要做一件事，准吗？");
    // Its screen was not read yet: nothing to say yes to from here.
    assert!(seen(cx, "manager-ask-open") && !seen(cx, "manager-ask-allow"));

    let on_screen = || {
        prompting(
            "Do you want to proceed?（画面上的提示）",
            Some("Do you want to proceed?"),
        )
    };
    view.update(cx, |w, cx| {
        w.apply_workspace(on_screen(), cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(first_ask(&view, cx), "「购物车计价」要做一件事，准吗？");
    let about = |truncated| fibo_remote::protocol::Ask {
        subject: "Read(/work/shop/cart.py)".into(),
        truncated,
        ..Default::default()
    };
    for truncated in [true, false] {
        view.update(cx, |w, cx| {
            let approvals = &mut w.overview.manager.approvals;
            approvals.get_mut("t0").unwrap().about = Some(about(truncated));
            cx.notify();
        });
        cx.run_until_parked();
        assert!(seen(cx, "manager-ask-about") && seen(cx, "manager-ask-open"));
        assert_eq!(
            seen(cx, "manager-ask-allow"),
            !truncated,
            "all of it, or no"
        );
    }
    // Another one comes while this one is being read: the yes is not for that.
    view.update(cx, |w, cx| {
        let mut next = on_screen();
        let content = std::sync::Arc::make_mut(next.content.get_mut("ws").unwrap());
        content.wait_instance = Some("the next one".into());
        w.apply_workspace(next, cx);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(seen(cx, "manager-ask-open") && !seen(cx, "manager-ask-allow"));
}

#[gpui::test]
fn a_question_or_an_error_of_its_own_is_told_as_one(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, prompting("answer: 先修哪个？（程序上报）", None));
    assert_eq!(first_ask(&view, cx), "先修哪个？");
    view.update(cx, |w, cx| {
        let mut next = prompting("", None);
        let content = std::sync::Arc::make_mut(next.content.get_mut("ws").unwrap());
        content.turn = fibo_core::content::Turn::Error;
        content.error = "API Error: 529".into();
        w.apply_workspace(next, cx);
    });
    assert_eq!(first_ask(&view, cx), "「购物车计价」出了错，没能做完");
}

/// It stood under 「停住了」 from the answer until somebody had its next step.
#[gpui::test]
fn a_todo_just_answered_is_being_seen_to(cx: &mut TestAppContext) {
    let stands = |view: &Entity<Workbench>, cx: &mut VisualTestContext| {
        view.read_with(cx, |w, _| {
            let flows = w.manager_flows(now());
            let asks = w.ask_queue(&flows, now());
            w.stands(flows.iter().find(|f| f.task.id == "a").unwrap(), &asks)
        })
    };
    let (view, cx) = window(cx, asking());
    assert_eq!(stands(&view, cx), Stand::NeedsYou);
    click(cx, "manager-way-0");
    assert_eq!(stands(&view, cx), Stand::Moving);
    assert!(seen(cx, "manager-todo-a"), "it stays in the list");
    // 总管 wrote it down, and has not handed out what comes next.
    for (busy, stand) in [(true, Stand::Moving), (false, Stand::Stopped)] {
        view.update(cx, |w, cx| {
            let mut next = asking();
            next.task_steps.as_mut().unwrap().insert(
                "a".into(),
                vec![step("花钱", &[], done()), step("写", &[], StepMark::Open)],
            );
            let content = std::sync::Arc::make_mut(next.content.get_mut("ms").unwrap());
            if busy {
                content.turn = fibo_core::content::Turn::Running;
                content.turn_started = now() - 5;
            }
            w.apply_workspace(next, cx);
        });
        assert_eq!(stands(&view, cx), stand);
    }
}
