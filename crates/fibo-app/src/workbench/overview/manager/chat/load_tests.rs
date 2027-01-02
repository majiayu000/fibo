#![cfg(feature = "visual-test")]
use super::*;
use fibo_core::protocol::ChatMessage;
use gpui::TestAppContext;

fn session(id: &str) -> AgentSession {
    AgentSession {
        id: id.into(),
        runtime: Agent::Claude,
        ..AgentSession::clone(&crate::workbench::tests::fixture().agent_sessions[0])
    }
}
fn message(seq: i64, user: bool, text: &str) -> ChatMessage {
    ChatMessage {
        seq,
        at: 1000 + seq as u64,
        user,
        text: text.into(),
        tools: None,
    }
}
fn page(generation: &str, more: bool, messages: Vec<ChatMessage>) -> std::io::Result<Reply> {
    Ok(Reply::Chat {
        messages,
        generation: generation.into(),
        more,
        partial: false,
        stops: vec![],
    })
}
fn content() -> Arc<Content> {
    Arc::new(Content::default())
}
fn texts(chat: &ManagerChat) -> Vec<&str> {
    (chat.segments.iter())
        .flat_map(|s| s.messages.iter().map(|m| m.text.as_str()))
        .collect()
}

#[gpui::test]
fn it_asks_only_when_the_conversation_changed_and_only_for_what_is_new(cx: &mut TestAppContext) {
    let chat = cx.new(ManagerChat::new);
    chat.update(cx, |chat, cx| {
        let s = session("a");
        let now = content();
        let ask = chat.follow(&s, "Claude".into(), Some(&now), cx).unwrap();
        assert_eq!((ask.after, ask.before), (None, None));
        assert!(chat.follow(&s, "Claude".into(), Some(&now), cx).is_none());
        // It changed while the answer was on its way: asked again after it, not twice.
        assert!(
            chat.follow(&s, "Claude".into(), Some(&content()), cx)
                .is_none()
        );
        let first = page(
            "g",
            false,
            vec![message(1, true, "在吗"), message(2, false, "在")],
        );
        let again = chat.take_newer(&ask, first, cx).unwrap();
        assert_eq!(again.after, Some(2));
        assert!(
            chat.take_newer(&again, page("g", false, vec![message(3, true, "好")]), cx)
                .is_none()
        );
        assert_eq!(texts(chat), ["在吗", "在", "好"]);

        // Its log was read anew: the old places mean nothing, and all of it is asked for.
        let ask = chat
            .follow(&s, "Claude".into(), Some(&content()), cx)
            .unwrap();
        let anew = chat.take_newer(&ask, page("h", false, vec![]), cx).unwrap();
        assert_eq!((anew.after, anew.generation.as_str()), (None, ""));
        // An answer that failed leaves what is shown, and the next change asks again.
        chat.take_newer(&anew, page("h", false, vec![message(1, true, "在吗")]), cx);
        let ask = chat
            .follow(&s, "Claude".into(), Some(&content()), cx)
            .unwrap();
        let lost = Err(std::io::Error::other("gone"));
        assert!(chat.take_newer(&ask, lost, cx).is_none());
        assert_eq!(texts(chat), ["在吗"]);
        assert!(
            chat.follow(&s, "Claude".into(), Some(&content()), cx)
                .is_some()
        );
    });
}

#[gpui::test]
fn what_was_sent_gives_way_to_what_the_log_has(cx: &mut TestAppContext) {
    let chat = cx.new(ManagerChat::new);
    chat.update(cx, |chat, cx| {
        let s = session("a");
        let ask = chat
            .follow(&s, "Claude".into(), Some(&content()), cx)
            .unwrap();
        chat.take_newer(&ask, page("g", false, vec![message(1, true, "继续")]), cx);
        // The same words as before: what was said long ago is not this one.
        chat.send("继续".into(), 2000, cx);
        chat.send("两行\n的话".into(), 2001, cx);
        chat.settle(1, |o| o.state = Going::Sent { queued: false }, cx);
        chat.settle(2, |o| o.state = Going::Sent { queued: false }, cx);
        let ask = chat
            .follow(&s, "Claude".into(), Some(&content()), cx)
            .unwrap();
        let mut old = message(2, true, "继续");
        old.at = 1500;
        // A CLI writes line ends its own way.
        let mut new = message(3, true, "两行 的话");
        new.at = 1999;
        chat.take_newer(&ask, page("g", false, vec![old, new]), cx);
        let left: Vec<_> = chat.outgoing.iter().map(|o| o.text.as_str()).collect();
        assert_eq!(left, ["继续"]);

        // Never seen in the log: gone after a while, but not one that was refused.
        chat.settle(1, |o| o.state = Going::Sent { queued: false }, cx);
        chat.send("没发出去的".into(), 2000, cx);
        chat.settle(3, |o| o.state = Going::Refused("没在运行".into()), cx);
        chat.forget_unseen(2000 + UNSEEN, cx);
        assert_eq!(chat.outgoing.len(), 2);
        chat.forget_unseen(2001 + UNSEEN, cx);
        assert_eq!(chat.outgoing[0].text, "没发出去的");
    });
}

/// 「继续」 said twice is two sentences: one in the log is not both.
#[gpui::test]
fn one_message_in_the_log_is_one_of_those_sent(cx: &mut TestAppContext) {
    let chat = cx.new(ManagerChat::new);
    chat.update(cx, |chat, cx| {
        let s = session("a");
        let ask = chat
            .follow(&s, "Claude".into(), Some(&content()), cx)
            .unwrap();
        for id in 1..=3 {
            chat.send("继续".into(), 1000, cx);
            chat.settle(id, |o| o.state = Going::Sent { queued: false }, cx);
        }
        chat.settle(1, |o| o.state = Going::Waiting, cx);
        chat.take_newer(&ask, page("g", false, vec![message(1, true, "继续")]), cx);
        let left: Vec<_> = chat.outgoing.iter().map(|o| o.id).collect();
        assert_eq!(left, [1, 3], "one that has not gone is never the one there");
    });
}

/// The old conversation was closed with it still waiting there for its turn.
#[gpui::test]
fn what_the_conversation_before_may_not_have_read_says_so(cx: &mut TestAppContext) {
    let chat = cx.new(ManagerChat::new);
    chat.update(cx, |chat, cx| {
        chat.follow(&session("a"), "Claude".into(), Some(&content()), cx);
        for (queued, to) in [(true, Some("a")), (false, Some("a")), (false, None)] {
            chat.send("话".into(), 1000, cx);
            let id = chat.sent;
            let to = to.map(str::to_owned);
            chat.settle(id, |o| (o.state, o.to) = (Going::Sent { queued }, to), cx);
        }
        chat.follow(&session("b"), "Codex".into(), Some(&content()), cx);
        let left: Vec<_> = chat.outgoing.iter().map(|o| (o.id, &o.state)).collect();
        assert!(
            matches!(left[..], [(1, Going::Unsure(_)), (3, Going::Sent { .. })]),
            "{left:?}"
        );
    });
}

#[gpui::test]
fn above_it_comes_the_rest_of_it_then_the_conversation_before(cx: &mut TestAppContext) {
    let chat = cx.new(ManagerChat::new);
    chat.update(cx, |chat, cx| {
        let (old, s) = (session("old"), session("a"));
        let before = || Some((&old, "Codex".to_owned()));
        assert!(chat.above(before()).is_none(), "nothing is shown yet");
        let ask = chat
            .follow(&s, "Claude".into(), Some(&content()), cx)
            .unwrap();
        assert!(chat.above(before()).is_none(), "its own words come first");
        chat.take_newer(&ask, page("g", true, vec![message(5, true, "五")]), cx);

        let ask = chat.above(before()).unwrap();
        assert_eq!((ask.session.as_str(), ask.before), ("a", Some(5)));
        assert!(chat.above(before()).is_none(), "one at a time");
        assert!(!chat.take_older(&ask, page("g", false, vec![message(4, true, "四")]), cx));
        let ask = chat.above(before()).unwrap();
        assert_eq!((ask.session.as_str(), ask.before), ("old", None));
        chat.take_older(&ask, page("x", false, vec![message(1, true, "一")]), cx);
        assert_eq!(texts(chat), ["一", "四", "五"]);
        assert!(chat.above(None).is_none());

        // The host has read only the end of a long log: it is asked to read on.
        let ask = Ask {
            session: "old".into(),
            generation: "x".into(),
            after: None,
            before: Some(1),
        };
        let dry = Ok(Reply::Chat {
            messages: vec![],
            generation: "x".into(),
            more: false,
            partial: true,
            stops: vec![],
        });
        assert!(chat.take_older(&ask, dry, cx));

        // The older one taken up again: the newer one is not below it any more.
        chat.follow(&old, "Codex".into(), Some(&content()), cx);
        assert_eq!(texts(chat), ["一"]);
    });
}
