use super::*;
use fibo_core::content::{Content, Turn};
use fibo_core::protocol::Reply;

/// The session in the first terminal, its turn `turn` over and `input` writes typed there.
fn card(turn: &str, input: u64) -> Workspace {
    let mut w = super::super::super::tests::fixture();
    let mut s = (*w.agent_sessions[0]).clone();
    (s.current, s.terminal) = (true, Some("t0".into()));
    let id = s.id.clone();
    w.agent_sessions[0] = From::from(s);
    w.content.insert(
        id.clone(),
        std::sync::Arc::new(Content {
            turn: Turn::Completed,
            turn_key: turn.into(),
            ..Default::default()
        }),
    );
    w.agent_runs.insert(
        id,
        fibo_core::model::RunStamp {
            token: "run".into(),
            input: Some(input),
        },
    );
    w
}
fn shown(turn: &str, input: u64) -> Option<Shown> {
    let w = card(turn, input);
    let shown = Shown::of(&w, &w.agent_sessions[0]);
    assert!(
        shown.is_some(),
        "the fixture's first session has a live terminal"
    );
    shown
}
fn written(text: &str) -> Draft {
    let mut d = Draft::default();
    d.typed(text, shown("one", 3));
    d
}
fn sending(text: &str) -> (Draft, Request) {
    let mut d = written(text);
    let request = d.enter(None, shown("one", 3)).expect("sent");
    (d, request)
}
fn lost(sent: bool) -> Settled {
    Settled::Unknown {
        sent,
        error: std::io::Error::other("gone"),
    }
}

#[test]
fn enter_sends_the_words_bound_to_the_turn_and_the_input_the_card_showed() {
    let (mut d, request) = sending("  可以，你做吧 ");
    let Request::Once { inner, .. } = &request else {
        panic!("{request:?}")
    };
    let Request::ControlAgent {
        target,
        action: AgentControl::Say { text, idle_input },
        ..
    } = &**inner
    else {
        panic!("{inner:?}")
    };
    assert_eq!(
        (target.turn.as_str(), text.as_str(), *idle_input),
        ("one", "可以，你做吧", Some(3))
    );
    assert!(d.text.is_empty());
    // A second Enter while it is on its way sends nothing, whatever was typed since.
    d.typed("还有", shown("one", 3));
    assert!(d.enter(None, shown("one", 3)).is_none());
    assert!(d.settle(&Settled::Confirmed(Reply::Ok)));
    assert_eq!(d.text, "还有", "typed ahead, not lost");
    d.typed("", None);
    assert!(d.is_empty());
}

#[test]
fn an_empty_box_and_a_card_that_cannot_take_a_reply_send_nothing() {
    assert!(written("   ").enter(None, shown("one", 3)).is_none());
    let mut d = written("好");
    assert!(d.enter(Some("它在等你审批"), shown("one", 3)).is_none());
    assert!(d.enter(None, None).is_none(), "no live terminal");
    assert_eq!(d.text, "好");
}

#[test]
fn a_turn_that_moved_on_while_writing_is_refused_once_then_rebound() {
    let mut d = written("好");
    assert!(d.enter(None, shown("two", 9)).is_none());
    assert_eq!(d.text, "好");
    assert!(d.note.is_some());
    // The user has seen the new turn: this Enter is for it.
    assert!(d.enter(None, shown("two", 9)).is_some());
}

#[test]
fn typing_in_the_terminal_blocks_the_reply_until_the_session_was_opened() {
    let mut d = written("好");
    for _ in 0..2 {
        assert!(d.enter(None, shown("one", 4)).is_none());
        assert_eq!(d.text, "好");
    }
    d.looked();
    assert!(d.enter(None, shown("one", 4)).is_some());
}

#[test]
fn a_refused_reply_comes_back_and_is_not_pasted_twice() {
    let (mut d, _) = sending("好");
    d.typed("快点", shown("one", 3));
    assert!(!d.settle(&Settled::Refused("它在等你审批".into())));
    assert_eq!(d.text, "好 快点");
    assert_eq!(d.note.as_deref(), Some("它在等你审批"));
    // The host had pasted it but not pressed Enter: the terminal's input count moved.
    assert!(d.enter(None, shown("one", 4)).is_none());
    // A host too old for `Say` is named as such, not quoted.
    let (mut d, _) = sending("好");
    d.settle(&Settled::Refused(
        "unsupported or invalid request: unknown variant `Say`".into(),
    ));
    assert!(!d.note.unwrap().contains("unsupported"));
}

#[test]
fn an_unknown_outcome_only_ever_asks_about_the_same_request() {
    let (mut d, first) = sending("好");
    assert!(!d.settle(&lost(true)));
    assert!(matches!(d.step, Step::Unsure(_)));
    d.typed("再来", shown("one", 3));
    assert!(
        d.enter(None, shown("one", 3)).is_none(),
        "no new message meanwhile"
    );
    let id = |r: &Request| match r {
        Request::Once { request, .. } => request.clone(),
        _ => panic!("{r:?}"),
    };
    let again = d.ask_again().expect("asked again");
    assert_eq!(id(&first), id(&again));
    // Not even connecting this time does not prove the first try never arrived.
    assert!(!d.settle(&lost(false)));
    assert!(matches!(d.step, Step::Unsure(_)));
    d.take_back();
    assert_eq!(d.text, "好 再来");
    assert!(d.enter(None, shown("one", 5)).is_none(), "it had arrived");
}

#[test]
fn a_reply_that_never_left_can_simply_be_sent_again() {
    let (mut d, _) = sending("好");
    assert!(!d.settle(&lost(false)));
    assert_eq!(d.text, "好");
    assert!(d.enter(None, shown("one", 3)).is_some());
}

#[test]
fn replies_that_ask_come_first_and_keep_their_order() {
    let mut w = card("one", 0);
    let replies = ["已完成。", "要我合并吗？", "已归档。", "先做哪个？"];
    let sessions: Vec<_> = (0..4)
        .map(|i| {
            let mut s = (*w.agent_sessions[0]).clone();
            s.id = format!("s{i}");
            s
        })
        .collect();
    for (s, reply) in sessions.iter().zip(replies) {
        w.content.insert(
            s.id.clone(),
            std::sync::Arc::new(Content {
                turn: Turn::Completed,
                last_reply: reply.into(),
                ..Default::default()
            }),
        );
    }
    let mut list: Vec<&AgentSession> = sessions.iter().collect();
    super::super::asking_first(&w, &mut list);
    let ids: Vec<_> = list.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["s1", "s3", "s0", "s2"]);
}
