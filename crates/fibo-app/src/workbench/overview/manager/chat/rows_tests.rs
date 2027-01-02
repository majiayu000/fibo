use super::*;
use crate::workbench::overview::manager::chat::{Going, Outgoing};

fn segment(session: &str, messages: Vec<ChatMessage>) -> Segment {
    Segment {
        generation: "g".into(),
        messages,
        ..Segment::new(session, Agent::Claude, "Claude Code".into())
    }
}
fn mine(seq: i64, text: &str) -> ChatMessage {
    ChatMessage {
        seq,
        at: seq as u64,
        user: true,
        text: text.into(),
        tools: None,
    }
}
fn said(seq: i64, text: &str, commands: u32) -> ChatMessage {
    ChatMessage {
        seq,
        at: seq as u64,
        user: false,
        text: text.into(),
        tools: (commands > 0).then(|| ChatTools {
            commands,
            took: 10,
            calls: commands,
            ..Default::default()
        }),
    }
}
/// Everything is said on the same day.
fn same_day(_: u64) -> i64 {
    1
}
fn turns(rows: &[Row]) -> Vec<&Turn> {
    (rows.iter())
        .filter_map(|r| match r {
            Row::Turn(turn) => Some(turn),
            _ => None,
        })
        .collect()
}

#[test]
fn what_a_program_typed_is_one_line_and_the_users_words_stay_theirs() {
    let report =
        "<fibo from=\"c\" agent=\"Codex\" event=\"done\">\n改好了，测试全过\n</fibo>\n记得写步骤";
    assert_eq!(
        typed_by_program(report),
        Some(("回报".into(), "Codex：改好了，测试全过".into()))
    );
    // On one line its closing tag is not a part of what it said.
    let short = "<fibo from=\"c\" agent=\"Codex\" event=\"done\">好了</fibo>";
    assert_eq!(typed_by_program(short).unwrap().1, "Codex：好了");
    assert_eq!(
        typed_by_program("[收件] 有 2 封新的\n去看看"),
        Some(("收件".into(), "有 2 封新的".into()))
    );
    for own in [
        "现在三项各到哪了？",
        "[链接](https://fibo.page) 看下",
        "[1] 先做这个",
        "[ ] 没做的",
        "<b 是什么意思",
        "a < b 的时候呢",
        "<div>\n这段页面代码\n</div>\n帮我看下",
    ] {
        assert_eq!(typed_by_program(own), None, "{own}");
    }
}

/// Only its first line stands in the list, so the rest has to be there to open.
#[test]
fn the_rest_of_what_a_program_typed_is_kept() {
    let long = "<fibo from=\"c\" agent=\"Codex\">\n改好了\n还差一件事：\n要你批准\n</fibo>";
    let all = [
        mine(1, long),
        mine(2, "[急] 线上挂了\n先看日志"),
        mine(3, "[收件] 2 封"),
    ];
    let rows = rows(&[segment("s", all.into())], &[], same_day);
    let whole: Vec<_> = (rows.iter())
        .filter_map(|r| match r {
            Row::Auto { whole, .. } => Some(whole.as_deref()),
            _ => None,
        })
        .collect();
    assert_eq!(
        whole,
        [
            Some("改好了\n还差一件事：\n要你批准"),
            Some("线上挂了\n先看日志"),
            None
        ]
    );
}

#[test]
fn what_it_said_on_the_way_folds_and_the_answer_stands() {
    let long = "这一段值得原地看。".repeat(30);
    let one = segment(
        "s",
        vec![
            mine(1, "到哪了？"),
            said(2, "我先看步骤。", 2),
            said(3, &long, 0),
            said(4, "两项做完了。", 3),
        ],
    );
    let rows = rows(&[one], &[], same_day);
    assert!(matches!(
        &rows[..],
        [Row::Day(1), Row::Mine { .. }, Row::Turn(_)]
    ));
    let turn = turns(&rows)[0];
    assert_eq!(turn.work.notes, ["我先看步骤。"]);
    assert_eq!((turn.work.commands, turn.work.took), (5, 20));
    assert_eq!(turn.work.line(), "运行了 5 条命令");
    assert_eq!(turn.said.len(), 2, "the long one and the answer");
    assert_eq!(turn.source, "两项做完了。");
}

#[test]
fn a_stopped_turn_says_so_and_ends_there() {
    let mut one = segment(
        "s",
        vec![mine(1, "做"), said(2, "在看。", 1), mine(6, "换个做法")],
    );
    let stop = |seq| ChatStop {
        seq,
        at: seq as u64,
        tools: ChatTools {
            commands: 2,
            calls: 2,
            ..Default::default()
        },
    };
    // One after it said something, one before it said anything.
    one.stops = vec![stop(4), stop(8)];
    let rows = rows(&[one], &[], same_day);
    let turns = turns(&rows);
    assert_eq!(turns.len(), 2);
    assert!(turns.iter().all(|t| t.stopped));
    assert_eq!(turns[0].work.commands, 3);
    assert!(turns[1].said.is_empty());
}

#[test]
fn a_new_conversation_a_new_day_and_what_is_on_its_way_each_have_a_row() {
    let out = Outgoing {
        id: 1,
        text: "再来一句".into(),
        at: 9,
        state: Going::Sending,
        to: None,
    };
    let two = [
        segment("old", vec![mine(1, "早"), said(2, "早。", 0)]),
        segment("new", vec![mine(3, "在吗"), said(4, "在。", 0)]),
    ];
    let rows = rows(&two, std::slice::from_ref(&out), |at| at as i64 / 3);
    let kinds: Vec<&str> = (rows.iter())
        .map(|r| match r {
            Row::Day(_) => "day",
            Row::Fresh(_) => "fresh",
            Row::Mine { .. } => "mine",
            Row::Auto { .. } => "auto",
            Row::Turn(_) => "turn",
            Row::Sending(_) => "sending",
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "day", "mine", "turn", "fresh", "day", "mine", "turn", "sending"
        ]
    );
    // One with nothing in it yet draws no line under the one above.
    let started = [two[0].clone(), segment("empty", vec![])];
    assert!(!super::rows(&started, &[], same_day).contains(&Row::Fresh("empty".into())));
}

#[test]
fn only_the_rows_that_changed_are_laid_out_again() {
    let all = |n: u64| (0..n).map(Row::Day).collect::<Vec<_>>();
    assert_eq!(changed(&all(3), &all(3)), None);
    assert_eq!(changed(&all(3), &all(5)), Some((3..3, 2)), "at the end");
    let older = [vec![Row::Day(8), Row::Day(9)], all(3)].concat();
    assert_eq!(changed(&all(3), &older), Some((0..0, 2)), "above");
    let mut other = all(4);
    other[1] = Row::Day(7);
    assert_eq!(changed(&all(4), &other), Some((1..2, 1)));
    // The same row twice is not counted from both ends.
    let twins = vec![Row::Day(1), Row::Day(1)];
    assert_eq!(changed(&twins[..1], &twins), Some((1..1, 1)));
    assert_eq!(changed(&all(2), &[]), Some((0..2, 0)));
}
