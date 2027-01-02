//! Sending what the user writes here. It goes to 总管's conversation as if typed in its
//! terminal: with Enter when it rests, with its queue key while it works. Nobody sees that
//! terminal from here, so words already in its box are never sent along unasked. A sentence
//! stays in sight until the conversation's log has it (`chat::Outgoing`).
use super::chat::{ChatEvent, Going, ManagerChat, Outgoing};
use super::*;
use fibo_core::delivery::Settled;
use fibo_core::protocol::TurnInput;

/// An Agent that has a conversation only once something is said is told so without one, this
/// long after its terminal came up: before that it is still starting.
const SETTLES: Duration = Duration::from_secs(5);

/// A message for a terminal, `queue`: its Agent is at work.
fn message(terminal: &str, session: Option<&str>, text: &str, queue: bool) -> Request {
    let (id, text) = (terminal.to_owned(), text.to_owned());
    let session = session.map(str::to_owned);
    match queue {
        true => Request::SendTurn(TurnInput {
            session,
            id,
            text,
            steer: false,
        }),
        false => Request::SendText {
            session,
            id,
            text,
            submit: true,
        },
    }
}
fn once(inner: Request) -> Request {
    Request::Once {
        request: RequestId::fresh(),
        inner: Box::new(inner),
    }
}
/// What became of a message.
pub(super) enum Said {
    Typed,
    /// Nothing was typed: its box holds these words.
    Draft {
        words: String,
        instance: String,
    },
    Refused(String),
    Unsure(String),
}
fn same_words(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}
fn said(settled: Settled) -> Said {
    match settled {
        Settled::Confirmed(Reply::DraftHeld { words, instance }) => Said::Draft { words, instance },
        Settled::Confirmed(_) => Said::Typed,
        Settled::Refused(why) => Said::Refused(why),
        Settled::Unknown { sent: false, .. } => {
            Said::Refused(settled.words().unwrap_or_else(|| t!("没发出去").into()))
        }
        Settled::Unknown { sent: true, .. } => {
            Said::Unsure(t!("不确定有没有发到：等回复时断开了").into())
        }
    }
}

impl Workbench {
    pub(super) fn manager_chat(&mut self, cx: &mut Context<Self>) -> Entity<ManagerChat> {
        if let Some((chat, _)) = &self.overview.manager.chat {
            return chat.clone();
        }
        let chat = cx.new(ManagerChat::new);
        let events = cx.subscribe(&chat, |this, chat, event, cx| match event {
            ChatEvent::Older => this.fetch_older(cx),
            ChatEvent::Again(id) => {
                let id = *id;
                chat.update(cx, |c, cx| {
                    c.settle(id, |out| (out.state, out.at) = (Going::Waiting, now()), cx)
                });
                this.overview.manager.talk.note = None;
                this.flush_said(cx);
            }
            ChatEvent::Join(id) => this.join_draft(*id, cx),
            ChatEvent::Rewrite(id) => {
                let id = *id;
                if let Some(out) = chat.update(cx, |c, cx| c.take(id, cx)) {
                    this.write_to_manager(&out.text, cx);
                }
            }
            ChatEvent::Terminal => this.show_talk_terminal(true, cx),
        });
        self.overview.manager.chat = Some((chat.clone(), events));
        chat
    }

    /// Says `text` to 总管, starting it first when it is not there.
    pub(super) fn say(&mut self, text: String, cx: &mut Context<Self>) {
        self.manager_chat(cx).update(cx, |chat, cx| {
            chat.send(text, now(), cx);
            chat.show_last();
        });
        let talk = &mut self.overview.manager.talk;
        (talk.note, talk.spoken) = (None, true);
        self.flush_said(cx);
        cx.notify();
    }

    /// Sends what waits, one at a time and in order, once there is a conversation for it.
    pub(super) fn flush_said(&mut self, cx: &mut Context<Self>) {
        // The one it is to take the place of still stands there, and is about to be closed.
        if self.overview.manager.talk.starting.is_some() {
            return;
        }
        let Some(chat) = self.overview.manager.chat() else {
            return;
        };
        let next = {
            let all = chat.read(cx).outgoing();
            if all.iter().any(|o| o.state == Going::Sending) {
                return;
            }
            all.iter().find(|o| o.state == Going::Waiting).cloned()
        };
        let Some(next) = next else {
            return;
        };
        let (terminal, session) = match self.workspace.manager() {
            Manager::Up {
                terminal,
                session: Some(s),
            } => (terminal.id.clone(), Some(s.id.clone())),
            Manager::Up {
                terminal,
                session: None,
            } => {
                let id = terminal.id.clone();
                let talk = &mut self.overview.manager.talk;
                let since = match &talk.up {
                    Some((up, since)) if *up == id => *since,
                    _ => talk.up.insert((id.clone(), Instant::now())).1,
                };
                let known = self.store.recognition().terminal_agents.contains_key(&id);
                if since.elapsed() < SETTLES || !known || self.store.recognition().asks_first(&id) {
                    return self.flush_later(cx);
                }
                (id, None)
            }
            _ => {
                if self.overview.manager.talk.note.is_none() && !self.linked_manager() {
                    self.start_manager(self.picked_agent(), None, cx);
                }
                // Nothing is on its way to it after all: the words say so themselves.
                if self.overview.manager.talk.starting.is_none() {
                    let why = (self.overview.manager.talk.note.clone())
                        .unwrap_or_else(|| t!("总管没在运行").into());
                    chat.update(cx, |c, cx| {
                        c.settle(next.id, |out| out.state = Going::Refused(why), cx)
                    });
                }
                return;
            }
        };
        let queue = session.is_some() && !self.workspace.manager().idle(&self.workspace);
        let first = message(&terminal, session.as_deref(), &next.text, queue);
        // An Agent whose keys cannot queue refuses that before anything is typed.
        let second = queue.then(|| message(&terminal, session.as_deref(), &next.text, false));
        let tries = [Some(first), second].map(|m| m.map(|m| Request::UnlessDraft(Box::new(m))));
        self.send_said(next, session, tries, queue, cx);
    }
    fn flush_later(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.overview.manager.talk.looks_again, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            this.update(cx, |this, cx| {
                this.overview.manager.talk.looks_again = false;
                this.flush_said(cx)
            })
            .ok();
        })
        .detach();
    }
    fn send_said(
        &mut self,
        out: Outgoing,
        to: Option<String>,
        tries: [Option<Request>; 2],
        queued: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.overview.manager.chat() else {
            return;
        };
        let (id, text) = (out.id, out.text);
        let sending = |o: &mut Outgoing| (o.state, o.to) = (Going::Sending, to);
        chat.update(cx, |c, cx| c.settle(id, sending, cx));
        let sending = self.try_each(tries, cx);
        cx.spawn(async move |this, cx| {
            let said = sending.await;
            this.update(cx, |this, cx| {
                let state = match said {
                    Said::Typed => Going::Sent { queued },
                    // These very words, pasted by a try that could not press Enter: with
                    // them once more it would read everything twice.
                    Said::Draft { words, .. } if same_words(&words, &text) => {
                        Going::Unsure(t!("这句已经在它的输入框里，还没按回车").into())
                    }
                    Said::Draft { words, instance } => Going::Held { words, instance },
                    Said::Refused(why) => Going::Refused(why),
                    Said::Unsure(why) => Going::Unsure(why),
                };
                chat.update(cx, |c, cx| {
                    c.settle(id, |o| (o.state, o.at) = (state, now()), cx)
                });
                this.request(Request::Workspace, cx);
                this.flush_said(cx);
            })
        })
        .detach();
    }
    /// The first of `tries` that is not refused; each refusal types nothing.
    fn try_each(&self, tries: [Option<Request>; 2], cx: &Context<Self>) -> gpui::Task<Said> {
        // `deliver` sends when it is polled: the second only after the first's answer.
        let tries = tries.map(|t| t.map(|request| self.store.deliver(once(request))));
        cx.background_spawn(async move {
            let mut last = Said::Refused(t!("没发出去").into());
            for attempt in tries.into_iter().flatten() {
                last = said(attempt.await.1);
                if !matches!(last, Said::Refused(_)) {
                    break;
                }
            }
            last
        })
    }
    /// The words in its box go out with these, as the user saw them.
    fn join_draft(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(chat) = self.overview.manager.chat() else {
            return;
        };
        let Some(out) = (chat.read(cx).outgoing().iter().find(|o| o.id == id)).cloned() else {
            return;
        };
        let (
            Going::Held { instance, .. },
            Manager::Up {
                terminal,
                session: Some(s),
            },
        ) = (&out.state, self.workspace.manager())
        else {
            return;
        };
        let queue = !self.workspace.manager().idle(&self.workspace);
        let join = Request::JoinDraft {
            message: Box::new(message(&terminal.id, Some(&s.id), &out.text, queue)),
            instance: instance.clone(),
        };
        let to = Some(s.id.clone());
        self.send_said(out, to, [Some(join), None], queue, cx);
    }
    /// A message for another conversation, with what became of it.
    pub(super) fn say_to(
        &self,
        terminal: &str,
        session: &AgentSession,
        text: &str,
        cx: &Context<Self>,
    ) -> gpui::Task<Said> {
        let working = status_of(&self.workspace, session).moving();
        let of = |queue| {
            let message = message(terminal, Some(&session.id), text, queue);
            Request::UnlessDraft(Box::new(message))
        };
        self.try_each([Some(of(working)), working.then(|| of(false))], cx)
    }

    /// The round button while it works and nothing is written: what Esc does in its terminal.
    pub(super) fn stop_manager(&mut self, cx: &mut Context<Self>) {
        let Manager::Up { terminal, .. } = self.workspace.manager() else {
            return;
        };
        let menu = self.pane_menu(&terminal.id.clone(), Default::default(), None);
        self.layout.menu = Some(menu.clone());
        self.process_from_menu(&menu, crate::workbench::pane_menu::INTERRUPT_TURN, cx);
    }
}
