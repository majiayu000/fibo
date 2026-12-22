//! 逐个验收's reply box: one line to the session on the card, then the next card. The words go
//! only to the turn the card showed (`AgentControl::Say`), through the workbench's own host, so
//! another machine's cards need nothing of their own. It marks nothing: a session that got a
//! reply is simply working again. States and exits: docs/decisions/2026-12-22-review-reply.md.
use super::overview::quiet;
use super::*;
use crate::ui::field::{Field, FieldEvent};
mod draft;
mod tally;
#[cfg(feature = "visual-test")]
mod visual;
use draft::{Draft, Shown, Step};
use fibo_core::delivery::Settled;

#[derive(Default)]
pub(super) struct ReviewReply {
    /// One box for every card; `of` is the session whose draft it holds.
    field: Option<(Entity<Field>, [gpui::Subscription; 2])>,
    of: Option<String>,
    drafts: HashMap<String, Draft>,
    /// Sessions answered in this round of the queue.
    pub(super) replied: HashSet<String>,
}

/// Those whose reply asks something first, each part in the order it had.
pub(super) fn asking_first(w: &Workspace, sessions: &mut [&AgentSession]) {
    sessions.sort_by_cached_key(|s| w.content.get(&s.id).and_then(|c| c.asks_back()).is_none());
}

impl Workbench {
    fn review_card(&self) -> Option<&AgentSession> {
        let o = &self.overview;
        let id = o
            .cleanup_review
            .then(|| o.cleanup.get(o.cleanup_index))
            .flatten()?;
        (self.workspace.agent_sessions.iter())
            .find(|s| &s.id == id)
            .map(|s| &**s)
    }

    /// Letters, Enter and Backspace belong to the sentence while the box has the keyboard, an
    /// input method's candidates included.
    pub(super) fn reply_typing(&self, window: &Window, cx: &gpui::App) -> bool {
        (self.overview.reply.field.as_ref())
            .is_some_and(|(f, _)| f.focus_handle(cx).is_focused(window))
    }

    /// Each frame: the box holds the draft of the card in hand, and lets go of the keyboard
    /// when no card is left.
    pub(super) fn settle_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let card = self.review_card().map(|s| s.id.clone());
        if self.overview.reply.of == card {
            return;
        }
        self.overview.reply.of = card.clone();
        let Some(id) = card else {
            if self.reply_typing(window, cx) {
                window.focus(&self.overview.focus, cx);
            }
            return;
        };
        if self.overview.reply.field.is_none() {
            let field = cx.new(|cx| {
                Field::new(t!("回一句"), "", cx)
                    .placeholder(t!("回一句，回车发给它（R）"))
                    .compact()
            });
            let events =
                cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
                    FieldEvent::Submit => this.send_reply(cx),
                    FieldEvent::Cancel => window.focus(&this.overview.focus, cx),
                    FieldEvent::ClickOut => {}
                });
            let changes = cx.observe(&field, |this, field, cx| {
                let text = field.read(cx).text.clone();
                this.reply_typed(&text, cx);
            });
            self.overview.reply.field = Some((field, [events, changes]));
        }
        self.show_draft(&id, cx);
    }

    /// Puts the draft's words in the box, when the box is this session's.
    fn show_draft(&mut self, id: &str, cx: &mut Context<Self>) {
        let reply = &self.overview.reply;
        if reply.of.as_deref() != Some(id) {
            return;
        }
        let text = reply.drafts.get(id).map_or("", |d| &d.text).to_owned();
        if let Some((field, _)) = &reply.field {
            field.update(cx, |f, cx| {
                f.set_text(&text);
                cx.notify();
            });
        }
    }

    fn reply_typed(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(s) = self.review_card() else {
            return;
        };
        let (id, now) = (s.id.clone(), Shown::of(&self.workspace, s));
        let reply = &mut self.overview.reply;
        // The box still holds the last card's words until the next frame.
        if reply.of.as_ref() != Some(&id) {
            return;
        }
        let draft = reply.drafts.entry(id.clone()).or_default();
        if draft.text == text && (draft.seen.is_some() || text.trim().is_empty()) {
            return;
        }
        draft.typed(text, now);
        if draft.is_empty() {
            reply.drafts.remove(&id);
        }
        cx.notify();
    }

    /// Why this card cannot take a reply now.
    fn reply_refusal(&self, s: &AgentSession) -> Option<String> {
        if self.store.link_down() {
            return Some(t!("和后台的连接断开了，恢复后再发，写的字会留着").into());
        }
        fibo_core::status::reply_refusal(&self.workspace, s, now())
    }

    /// The card cannot be marked while a reply to it is on its way: 完成 closes the terminal.
    pub(super) fn reply_unsettled(&self, id: &str) -> Option<String> {
        match self.overview.reply.drafts.get(id)?.step {
            Step::Writing => None,
            Step::Sending(_) => Some(t!("正在把你的话发给它，发完再标记").into()),
            Step::Unsure(_) => Some(t!("上一句回话还没确认结果，先处理它再标记").into()),
        }
    }

    /// R: the keyboard goes to the box.
    pub(super) fn focus_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((field, _)) = &self.overview.reply.field {
            window.focus(&field.focus_handle(cx), cx);
            cx.notify();
        }
    }

    /// The user opened this session, so its terminal's words have been seen.
    pub(super) fn reply_looked(&mut self, id: &str) {
        if let Some(draft) = self.overview.reply.drafts.get_mut(id) {
            draft.looked();
        }
    }

    fn send_reply(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.review_card() else {
            return;
        };
        let (id, now) = (s.id.clone(), Shown::of(&self.workspace, s));
        let refusal = self.reply_refusal(s);
        let Some(draft) = self.overview.reply.drafts.get_mut(&id) else {
            return;
        };
        if let Some(request) = draft.enter(refusal.as_deref(), now) {
            self.show_draft(&id, cx);
            self.deliver_reply(id, request, cx);
        }
        cx.notify();
    }

    fn ask_reply_again(&mut self, id: &str, cx: &mut Context<Self>) {
        let draft = self.overview.reply.drafts.get_mut(id);
        if let Some(request) = draft.and_then(Draft::ask_again) {
            self.deliver_reply(id.to_owned(), request, cx);
        }
        cx.notify();
    }

    fn deliver_reply(&mut self, id: String, request: Request, cx: &mut Context<Self>) {
        let asked = (self.workspace.content.get(&id)).is_some_and(|c| c.asks_back().is_some());
        let task = cx.background_spawn(self.store.deliver(request));
        cx.spawn(async move |this, cx| {
            let (_, settled, _) = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(draft) = this.overview.reply.drafts.get_mut(&id) else {
                    return;
                };
                if draft.settle(&settled) {
                    if draft.is_empty() {
                        this.overview.reply.drafts.remove(&id);
                    }
                    this.reply_landed(&id, asked, cx);
                } else {
                    this.show_draft(&id, cx);
                }
                // The host counts typing without announcing it: ask, or a card keeps an old count.
                if !matches!(settled, Settled::Unknown { .. }) {
                    this.request(Request::Workspace, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// On to the next card, unless the user already left this one. The keyboard stays in the
    /// box: letters typed ahead must not turn into 放弃 or 完成 on the card that comes up.
    fn reply_landed(&mut self, id: &str, asked: bool, cx: &mut Context<Self>) {
        tally::add(self.host.attached(), asked, cx);
        self.overview.reply.replied.insert(id.to_owned());
        if self.review_card().is_some_and(|s| s.id == id) {
            self.skip_cleanup();
        }
    }

    /// The question the reply ends with, above the box: 停在 shows only its beginning.
    pub(super) fn reply_question(&self, s: &AgentSession) -> Option<gpui::Div> {
        let question = self.workspace.content.get(&s.id)?.asks_back()?;
        Some(
            div()
                .flex()
                .gap(px(T::S14))
                .child(
                    label(t!("在问你"))
                        .w(px(T::CLEANUP_LABEL))
                        .flex_shrink_0()
                        .text_size(px(T::BODY_SIZE))
                        .text_color(crate::ui::tone::Tone::Warn.ink()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(T::color(T::primary()))
                        .child(fibo_core::content::plain_line(&question)),
                ),
        )
    }

    pub(super) fn reply_box(&self, s: &AgentSession, cx: &Context<Self>) -> Option<gpui::Div> {
        let reply = &self.overview.reply;
        let (field, _) = reply.field.as_ref()?;
        let draft = reply.drafts.get(&s.id);
        let quote = |text: &str, words: String| {
            div()
                .flex()
                .flex_col()
                .gap(px(T::S4))
                .child(div().text_color(T::color(T::body())).child(text.to_owned()))
                .child(label(words))
        };
        let mut area = div().flex().flex_col().gap(px(T::S6));
        match draft.map(|d| (&d.step, &d.note)) {
            Some((Step::Sending(sent), _)) => {
                return Some(
                    area.child(quote(&sent.text, t!("正在发送…").into()))
                        .child(field.clone()),
                );
            }
            Some((Step::Unsure(sent), note)) => {
                let id = s.id.clone();
                let again = quiet(button("reply-ask-again", t!("再确认一次")))
                    .on_click(cx.listener(move |this, _, _, cx| this.ask_reply_again(&id, cx)));
                let id = s.id.clone();
                let back = quiet(button("reply-take-back", t!("改写"))).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(draft) = this.overview.reply.drafts.get_mut(&id) {
                            draft.take_back();
                        }
                        this.show_draft(&id, cx);
                        cx.notify();
                    },
                ));
                return Some(
                    area.child(quote(&sent.text, note.clone().unwrap_or_default()))
                        .child(div().flex().gap(px(T::S8)).child(again).child(back))
                        .child(field.clone()),
                );
            }
            _ => {}
        }
        area = area.child(field.clone());
        // Why nothing can go out now outranks what became of the last try.
        let words = self
            .reply_refusal(s)
            .or_else(|| draft.and_then(|d| d.note.clone()));
        Some(area.children(words.map(|w| {
            label(w)
                .text_size(px(T::SMALL))
                .text_color(T::color(T::secondary()))
                .whitespace_normal()
        })))
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    /// The box and its draft on the card in hand, for review_reply/visual.rs.
    pub(super) fn visual_reply_draft(&self, cx: &gpui::App) -> String {
        let reply = &self.overview.reply;
        let draft = reply.of.as_ref().and_then(|id| reply.drafts.get(id));
        format!(
            "text={:?} step={} note={}",
            (reply.field.as_ref()).map_or(String::new(), |(f, _)| f.read(cx).text.clone()),
            draft.map_or("writing", |d| match d.step {
                Step::Writing => "writing",
                Step::Sending(_) => "sending",
                Step::Unsure(_) => "unsure",
            }),
            draft.is_some_and(|d| d.note.is_some()),
        )
    }
}
