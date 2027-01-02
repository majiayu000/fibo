//! Fetching 总管's conversations for `ManagerChat`. New messages are asked for when the host
//! says the conversation changed (its content is another one), older ones when the top is in
//! sight: first this conversation's, then the one 总管 had before it. An answer is good only
//! for the conversation and the reading of its log it was asked of.
use super::rows::Segment;
use super::*;
use crate::workbench::*;
use fibo_core::content::Content;
use fibo_core::model::Manager;
use std::sync::Arc;

const PAGE: usize = 60;
/// A message said from here shows in the log with a clock that may differ by this much.
const SLACK: u64 = 5;
/// Sent, and the log never said so (a command the CLI ran itself): shown no longer than this
/// once the conversation is idle.
const UNSEEN: u64 = 120;

#[derive(Default)]
pub(super) struct Loading {
    /// What the newest messages were last asked for with. Held, so that its address is not
    /// another one's.
    seen: Option<Arc<Content>>,
    newer: bool,
    /// It changed while an answer was on its way.
    again: bool,
    older: bool,
}
/// What to ask the host for.
#[derive(Debug, PartialEq, Eq)]
struct Ask {
    session: String,
    generation: String,
    after: Option<i64>,
    before: Option<i64>,
}

fn said(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

impl ManagerChat {
    /// The conversation there is now, and its content. Some: what to fetch.
    fn follow(
        &mut self,
        session: &AgentSession,
        name: String,
        content: Option<&Arc<Content>>,
        cx: &mut Context<Self>,
    ) -> Option<Ask> {
        if self.segments.last().is_none_or(|s| s.session != session.id) {
            match self.segments.iter().position(|s| s.session == session.id) {
                // An older one taken up again: what came after it is not above it any more.
                Some(at) => self.segments.truncate(at + 1),
                None => (self.segments).push(Segment::new(&session.id, session.runtime, name)),
            }
            self.loading = Loading::default();
            self.left_behind(&session.id);
            self.lay(cx);
        }
        let same = match (&self.loading.seen, content) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        if same || content.is_none() {
            return None;
        }
        self.loading.seen = content.cloned();
        self.newest()
    }
    /// What was typed into another conversation than `now`. One that waited for its turn
    /// there may never have been read: it says so instead of disappearing.
    fn left_behind(&mut self, now: &str) {
        let other = |out: &Outgoing| out.to.as_deref().is_some_and(|to| to != now);
        (self.outgoing).retain(|out| !(other(out) && out.state == Going::Sent { queued: false }));
        for out in self.outgoing.iter_mut().filter(|out| other(out)) {
            if matches!(out.state, Going::Sent { .. }) {
                out.state = Going::Unsure(t!("换了新的对话，它可能没读到这句").into());
            }
        }
    }
    fn newest(&mut self) -> Option<Ask> {
        if std::mem::replace(&mut self.loading.newer, true) {
            self.loading.again = true;
            return None;
        }
        let last = self.segments.last()?;
        let newest = last.messages.last().map(|m| m.seq);
        Some(Ask {
            session: last.session.clone(),
            generation: last.generation.clone(),
            after: newest.max(last.stops.last().map(|s| s.seq)),
            before: None,
        })
    }
    /// The answer to what `follow` or this asked. Some: ask again at once.
    fn take_newer(
        &mut self,
        ask: &Ask,
        reply: std::io::Result<Reply>,
        cx: &mut Context<Self>,
    ) -> Option<Ask> {
        let last = (self.segments.last_mut()).filter(|s| s.session == ask.session)?;
        self.loading.newer = false;
        let again = std::mem::take(&mut self.loading.again);
        let Ok(Reply::Chat {
            messages,
            generation,
            more,
            partial,
            stops,
        }) = reply
        else {
            // Asked again when the conversation next changes; what is shown stays.
            self.loading.seen = None;
            return None;
        };
        let full = messages.len() >= PAGE;
        let fresh: Vec<(Vec<String>, u64)> = (messages.iter())
            .filter(|m| m.user)
            .map(|m| (said(&m.text).into_iter().map(str::to_owned).collect(), m.at))
            .collect();
        let mut changed = ask.after.is_none() || !messages.is_empty() || !stops.is_empty();
        if ask.after.is_none() {
            last.read.clear();
            (last.messages, last.stops) = (messages, stops);
            (last.more, last.generation) = (more || partial, generation);
        } else if generation == last.generation {
            last.messages.extend(messages);
            last.stops.extend(stops);
        } else {
            // Its log was read anew: every place in it is another one.
            (last.messages, last.stops, last.generation) = (vec![], vec![], String::new());
            return self.newest();
        }
        // One in its log is one of those sent, the first with these words.
        for (text, at) in fresh {
            let typed = |out: &Outgoing| {
                matches!(
                    out.state,
                    Going::Sending | Going::Sent { .. } | Going::Unsure(_)
                )
            };
            let this = (self.outgoing.iter())
                .position(|out| typed(out) && said(&out.text) == text && at + SLACK >= out.at);
            if let Some(this) = this {
                self.outgoing.remove(this);
                changed = true;
            }
        }
        if changed {
            self.lay(cx);
        }
        // A page as long as asked for may have more behind it.
        (again || ask.after.is_some() && full)
            .then(|| self.newest())
            .flatten()
    }
    /// The first conversation shown is not its first one: what to fetch above it.
    fn above(&mut self, before: Option<(&AgentSession, String)>) -> Option<Ask> {
        if self.loading.older || self.segments.is_empty() {
            return None;
        }
        let first = &self.segments[0];
        if first.more {
            self.loading.older = true;
            return Some(Ask {
                session: first.session.clone(),
                generation: first.generation.clone(),
                after: None,
                before: first.messages.first().map(|m| m.seq),
            });
        }
        // Nothing of this one is here yet: its own words come before another's.
        if self.loading.newer && self.segments.len() == 1 {
            return None;
        }
        let (session, name) = before?;
        self.loading.older = true;
        self.segments
            .insert(0, Segment::new(&session.id, session.runtime, name));
        Some(Ask {
            session: session.id.clone(),
            generation: String::new(),
            after: None,
            before: None,
        })
    }
    /// The answer to `above`. True: the host has to read further back in the log first.
    fn take_older(
        &mut self,
        ask: &Ask,
        reply: std::io::Result<Reply>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.loading.older = false;
        let Some(first) = (self.segments.first_mut()).filter(|s| s.session == ask.session) else {
            return false;
        };
        let Ok(Reply::Chat {
            messages,
            generation,
            more,
            partial,
            stops,
        }) = reply
        else {
            first.more = false;
            return false;
        };
        if first.generation.is_empty() {
            first.generation = generation;
        } else if first.generation != generation {
            return false;
        }
        let dry = messages.is_empty() && !more && partial;
        first.more = more || partial;
        first.messages.splice(0..0, messages);
        first.stops.splice(0..0, stops);
        self.lay(cx);
        dry
    }
    pub(super) fn sessions(&self) -> impl Iterator<Item = &str> {
        self.segments.iter().map(|s| s.session.as_str())
    }
    /// What was sent long ago and never showed up.
    fn forget_unseen(&mut self, at: u64, cx: &mut Context<Self>) {
        let old = |out: &Outgoing| {
            matches!(out.state, Going::Sent { .. }) && at.saturating_sub(out.at) > UNSEEN
        };
        if self.outgoing.iter().any(old) {
            self.outgoing.retain(|out| !old(out));
            self.lay(cx);
        }
    }
}

impl Ask {
    fn request(&self) -> Request {
        Request::Chat {
            session: self.session.clone(),
            after: self.after,
            before: self.before,
            limit: PAGE,
            tools: true,
        }
    }
}

impl Workbench {
    /// The conversation shown: the one there is, else the last there was.
    pub(in crate::workbench) fn talk_session(&self) -> Option<&AgentSession> {
        match self.workspace.manager() {
            Manager::Up { session, .. } => session,
            Manager::Down { last, .. } => last,
            Manager::Never => None,
        }
    }
    /// With each workspace while the page is in front.
    pub(in crate::workbench) fn sync_chat(&mut self, cx: &mut Context<Self>) {
        let chat = self.manager_chat(cx);
        let idle = self.workspace.manager().idle(&self.workspace);
        let Some(session) = self.talk_session() else {
            return;
        };
        let name = self.host.agent_name(session.runtime);
        let content = self.workspace.content.get(&session.id);
        let ask = chat.update(cx, |chat, cx| {
            if idle {
                chat.forget_unseen(now(), cx);
            }
            chat.follow(session, name, content, cx)
        });
        if let Some(ask) = ask {
            self.fetch_newer(ask, cx);
        }
    }
    fn fetch_newer(&mut self, ask: Ask, cx: &mut Context<Self>) {
        let sent = cx.background_spawn(self.store.send(ask.request()));
        cx.spawn(async move |this, cx| {
            let reply = sent.await;
            this.update(cx, |this, cx| {
                let Some((chat, _)) = &this.overview.manager.chat else {
                    return;
                };
                let more = (chat.clone()).update(cx, |chat, cx| chat.take_newer(&ask, reply, cx));
                // Whether it is empty decides what the page shows.
                cx.notify();
                if let Some(ask) = more {
                    this.fetch_newer(ask, cx);
                }
            })
        })
        .detach();
    }
    pub(in crate::workbench) fn fetch_older(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.overview.manager.chat() else {
            return;
        };
        let ask = {
            let w = &self.workspace;
            let shown: HashSet<String> = chat.read(cx).sessions().map(str::to_owned).collect();
            let oldest = (w.agent_sessions.iter())
                .filter(|s| shown.contains(&s.id))
                .map(|s| w.session_updated(s))
                .min();
            let before = oldest.and_then(|oldest| {
                (w.agent_sessions.iter())
                    .filter(|s| w.is_manager(s) && !shown.contains(&s.id))
                    .filter(|s| w.session_updated(s) < oldest)
                    .filter(|s| w.content.get(&s.id).is_some_and(|c| !c.asks.is_empty()))
                    .max_by_key(|s| w.session_updated(s))
            });
            let before = before.map(|s| (&**s, self.host.agent_name(s.runtime)));
            chat.update(cx, |chat, _| chat.above(before))
        };
        let Some(ask) = ask else {
            return;
        };
        let sent = cx.background_spawn(self.store.send(ask.request()));
        cx.spawn(async move |this, cx| {
            let reply = sent.await;
            this.update(cx, |this, cx| {
                if chat.update(cx, |chat, cx| chat.take_older(&ask, reply, cx)) {
                    this.read_back(ask.session, cx);
                }
            })
        })
        .detach();
    }
    /// The host read only the end of a long log when it found it: it reads a stretch more.
    fn read_back(&mut self, session: String, cx: &mut Context<Self>) {
        let request = Request::Backfill { session };
        let sent = cx.background_spawn(self.store.send(request));
        cx.spawn(async move |this, cx| {
            if matches!(sent.await, Ok(Reply::Backfilled { added, .. }) if added > 0) {
                this.update(cx, |this, cx| this.fetch_older(cx)).ok();
            }
        })
        .detach();
    }
}

#[cfg(test)]
#[path = "load_tests.rs"]
mod tests;
