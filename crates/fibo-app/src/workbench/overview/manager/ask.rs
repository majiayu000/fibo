//! What waits for the user, one question at a time, just above the box: the one thing on the
//! page with a color of its own. An answer picked here is held for a moment, so that it can
//! be taken back, then goes to whoever asked: the conversation that wrote the question when
//! it is there, else 总管, which hands it on. Only that one can say the question is settled
//! (`fibo step`); one that stays on is asked again.
use super::*;
use fibo_core::task_ask;

mod card;

/// An answer can be taken back for this long.
const HELD: Duration = Duration::from_secs(5);
/// Whoever it went to has had the time to write down what came of it.
const SETTLED: u64 = 120;
const FIELD_LINE: f32 = 24.;

/// One question: a step's, by its words. Written anew it is another one; the step changed
/// around it (what it waits for, who does it) is still this one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Key {
    pub(super) task: String,
    pub(super) step: String,
    /// Empty: what its conversation's own prompt asks.
    pub(super) asked: String,
}
pub(super) struct Ask<'a> {
    pub(super) key: Key,
    pub(super) flow: &'a Flow<'a>,
    pub(super) question: String,
    pub(super) at: u64,
    rest: String,
    ways: Vec<String>,
    /// Its conversation itself stands at a prompt of its own.
    there: Option<&'a AgentSession>,
    /// Answered from here before, or why that answer did not go.
    note: Option<String>,
}
#[cfg(feature = "visual-test")]
impl Ask<'_> {
    pub(super) fn has_ways(&self) -> bool {
        !self.ways.is_empty()
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Given {
    Held,
    Sending,
    Sent,
    Failed(String),
}
struct Answer {
    text: String,
    at: u64,
    given: Given,
}

#[derive(Default)]
pub(super) struct Asks {
    /// The one shown; gone, the first there is.
    shown: Option<Key>,
    tucked: bool,
    /// 「自己写」 was pressed for it.
    writing: Option<Key>,
    pub(super) field: Option<(Entity<Field>, gpui::Subscription)>,
    /// The question the words in the field answer.
    pub(super) words_of: Option<Key>,
    /// Words begun for others.
    begun: HashMap<Key, String>,
    answers: HashMap<Key, Answer>,
}
impl Asks {
    /// Back from 「自己写」 to the answers there are; false when it was not open.
    pub(super) fn stop_writing(&mut self) -> bool {
        self.writing.take().is_some()
    }
}

impl Workbench {
    /// Who takes an answer: the conversation that wrote the question while it is there. None:
    /// 总管.
    fn asker(&self, step: &TaskStep) -> Option<(&AgentSession, String)> {
        let id = step.from.as_ref()?;
        let session = self.workspace.agent_sessions.iter().find(|s| s.id == *id)?;
        if self.workspace.is_manager(session) {
            return None;
        }
        Some((session, live_terminal(&self.workspace, session)?.id.clone()))
    }
    /// Every question of `flows`, the newest first.
    pub(super) fn ask_queue<'a>(&self, flows: &'a [Flow<'a>], at: u64) -> Vec<Ask<'a>> {
        let steps = flows
            .iter()
            .flat_map(|f| f.steps.iter().map(move |s| (f, s)));
        let mut asks: Vec<Ask> = steps
            .filter(|(_, s)| s.state.needs_you())
            .filter_map(|(f, s)| self.ask_of(f, s, at))
            .collect();
        asks.sort_by_key(|a| std::cmp::Reverse(a.at));
        asks
    }
    fn ask_of<'a>(&self, flow: &'a Flow<'a>, step: &'a FlowStep<'a>, at: u64) -> Option<Ask<'a>> {
        let key = Key {
            task: flow.task.id.clone(),
            step: step.at.name.clone(),
            asked: match (&step.at.mark, step.state) {
                (StepMark::Asks(text), StepState::Asks) => text.clone(),
                _ => String::new(),
            },
        };
        let note = match self.overview.manager.asks.answers.get(&key) {
            None => None,
            Some(a) => match &a.given {
                Given::Held | Given::Sending => return None,
                Given::Failed(why) => Some(t!("没发出去：{why}", why)),
                Given::Sent => {
                    let busy = match self.asker(step.at) {
                        Some((session, _)) => status_of(&self.workspace, session).moving(),
                        None => !self.workspace.manager().idle(&self.workspace),
                    };
                    if busy || at.saturating_sub(a.at) < SETTLED {
                        return None;
                    }
                    Some(t!("你回过「{text}」，它还没记下", text = a.text))
                }
            },
        };
        let (question, rest, there) = match (&step.at.mark, step.state) {
            (StepMark::Asks(text), StepState::Asks) => {
                let (question, rest) = task_ask::parts(text);
                (question, rest, None)
            }
            // Its conversation stands at a prompt of its own.
            _ => {
                let session = step.session?;
                let (question, rest) = self.prompt_of(session);
                (question, rest, Some(session))
            }
        };
        Some(Ask {
            key,
            flow,
            at: step.at.at,
            question,
            rest,
            ways: step.at.answers(),
            there,
            note,
        })
    }
    pub(super) fn ask_shown<'a, 'f>(&self, asks: &'a [Ask<'f>]) -> Option<&'a Ask<'f>> {
        let asked = &self.overview.manager.asks;
        if asked.tucked {
            return None;
        }
        let shown = asked.shown.as_ref();
        (asks.iter().find(|a| Some(&a.key) == shown)).or(asks.first())
    }

    /// With each workspace: the one shown is one there is, and the field holds its words.
    pub(super) fn keep_asks(&mut self, cx: &mut Context<Self>) {
        let at = now();
        let (keys, approvals): (Vec<Key>, Vec<_>) = {
            let flows = self.manager_flows(at);
            let asks = self.ask_queue(&flows, at);
            let own = match self.workspace.manager() {
                Manager::Up { session, .. } => session,
                _ => None,
            };
            let there = asks.iter().filter_map(|a| a.there).chain(own);
            let approvals = there.filter_map(|s| self.approval_of(s)).collect();
            (asks.into_iter().map(|a| a.key).collect(), approvals)
        };
        self.read_approvals(approvals, cx);
        // Written down: what was answered is no question any more.
        let asks = &self.overview.manager.asks;
        let settled: Vec<Key> = (asks.answers.keys())
            .filter(|key| self.asked_now(key).as_deref() != Some(&key.asked))
            .filter(|key| asks.answers[*key].given != Given::Held)
            .cloned()
            .collect();
        let asked = &mut self.overview.manager.asks;
        asked.answers.retain(|key, _| !settled.contains(key));
        let known = |key: &Key| keys.contains(key) || asked.answers.contains_key(key);
        asked.begun.retain(|key, _| known(key));
        // Gone under the user's hands: the words go on in the box, not to another question.
        if let (Some(of), Some((field, _))) = (&asked.words_of, &asked.field)
            && !known(of)
        {
            let left = field.update(cx, |f, _| std::mem::take(&mut f.text));
            if !left.trim().is_empty() {
                asked.writing = None;
                self.write_to_manager(&left, cx);
            }
        }
        let asked = &self.overview.manager.asks;
        let shown = asked.shown.clone().filter(|key| keys.contains(key));
        self.turn_to(shown.or_else(|| keys.first().cloned()), cx);
    }
    /// What the step of `key` asks now.
    fn asked_now(&self, key: &Key) -> Option<String> {
        let steps = self.workspace.steps(&key.task);
        match &steps.iter().find(|s| s.name == key.step)?.mark {
            StepMark::Asks(text) => Some(text.clone()),
            _ => None,
        }
    }
    fn turn_to(&mut self, key: Option<Key>, cx: &mut Context<Self>) {
        let asked = &mut self.overview.manager.asks;
        asked.shown = key.clone();
        if asked.writing != key {
            asked.writing = None;
        }
        if asked.words_of == key && asked.field.is_some() {
            return;
        }
        if asked.field.is_none() {
            let field = cx.new(|cx| {
                Field::new(t!("你的回答"), "", cx)
                    .composer(FIELD_LINE * 5.)
                    .ink(T::color(T::MESH_INK))
                    .placeholder(t!("回一句，它会转过去"))
            });
            let events = cx.subscribe(&field, |this, _, event, cx| match event {
                FieldEvent::Submit => this.answer_written(cx),
                FieldEvent::Cancel => this.step_back(cx),
                FieldEvent::ClickOut => {}
            });
            self.overview.manager.asks.field = Some((field, events));
        }
        let asked = &mut self.overview.manager.asks;
        let words = key.as_ref().and_then(|k| asked.begun.remove(k));
        let Some((field, _)) = &asked.field else {
            return;
        };
        let before = field.update(cx, |f, cx| {
            let before = std::mem::take(&mut f.text);
            f.set_text(&words.unwrap_or_default());
            cx.notify();
            before
        });
        if let Some(of) = std::mem::replace(&mut asked.words_of, key)
            && !before.trim().is_empty()
        {
            asked.begun.insert(of, before);
        }
    }
    /// A question picked in the list, or the one that was put away.
    pub(super) fn show_ask(&mut self, key: Option<Key>, cx: &mut Context<Self>) {
        self.overview.manager.asks.tucked = false;
        self.open_steps(None, cx);
        if key.is_some() {
            self.turn_to(key, cx);
        }
    }
    fn step_ask(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next = {
            let at = now();
            let flows = self.manager_flows(at);
            let asks = self.ask_queue(&flows, at);
            let here = (self.ask_shown(&asks))
                .and_then(|s| asks.iter().position(|a| a.key == s.key))
                .unwrap_or(0);
            let by = if forward { 1 } else { asks.len().max(1) - 1 };
            asks.get((here + by) % asks.len().max(1))
                .map(|a| a.key.clone())
        };
        self.turn_to(next, cx);
        cx.notify();
    }

    fn answer_written(&mut self, cx: &mut Context<Self>) {
        let asked = &self.overview.manager.asks;
        let (Some(key), Some(field)) = (
            asked.words_of.clone(),
            asked.field.as_ref().map(|(f, _)| f.clone()),
        ) else {
            return;
        };
        let text = field.update(cx, |f, cx| f.take(cx));
        if text.is_empty() {
            return;
        }
        self.answer(key, text, cx);
    }
    /// Held first; the next question takes its place at once.
    pub(super) fn answer(&mut self, key: Key, text: String, cx: &mut Context<Self>) {
        self.step_ask(true, cx);
        let asked = &mut self.overview.manager.asks;
        asked.writing = None;
        asked.answers.insert(
            key.clone(),
            Answer {
                text,
                at: now(),
                given: Given::Held,
            },
        );
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HELD).await;
            this.update(cx, |this, cx| this.send_answer(&key, cx)).ok();
        })
        .detach();
        self.nav.pending_focus = true;
        cx.notify();
    }
    fn take_back(&mut self, key: &Key, cx: &mut Context<Self>) {
        let answer = self.overview.manager.asks.answers.remove(key);
        let steps = self.workspace.steps(&key.task);
        let ways = (steps.iter().find(|s| s.name == key.step)).map(|s| s.answers());
        let written = answer.map(|a| a.text).filter(|text| {
            // One of those on the card is picked again with a click.
            !ways.unwrap_or_default().contains(text)
        });
        let writes = written.is_some();
        if let Some(text) = written {
            self.give_back(key, text, cx);
        }
        self.show_ask(Some(key.clone()), cx);
        if writes {
            self.overview.manager.asks.writing = Some(key.clone());
        }
    }
    /// An answer that did not go, back where it is written.
    fn give_back(&mut self, key: &Key, text: String, cx: &mut Context<Self>) {
        let asked = &mut self.overview.manager.asks;
        match &asked.field {
            Some((field, _)) if asked.words_of.as_ref() == Some(key) => {
                field.update(cx, |f, cx| {
                    if f.text.trim().is_empty() {
                        f.set_text(&text);
                        cx.notify();
                    }
                })
            }
            _ => {
                asked.begun.entry(key.clone()).or_insert(text);
            }
        }
    }
    /// The user is at another question than `key`.
    fn writes_another(&self, key: &Key, cx: &Context<Self>) -> bool {
        let asked = &self.overview.manager.asks;
        let words = (asked.field.as_ref()).is_some_and(|(f, _)| !f.read(cx).text.trim().is_empty());
        (words && asked.words_of.as_ref() != Some(key))
            || asked.writing.as_ref().is_some_and(|w| w != key)
    }
    fn send_answer(&mut self, key: &Key, cx: &mut Context<Self>) {
        let Some(answer) =
            (self.overview.manager.asks.answers.get(key)).filter(|a| a.given == Given::Held)
        else {
            return;
        };
        let text = answer.text.clone();
        let asked = self.asked_now(key);
        let (Some(task), Some(step), true) = (
            self.workspace.tasks.iter().find(|t| t.id == key.task),
            (self.workspace.steps(&key.task).iter()).find(|s| s.name == key.step),
            asked.as_ref() == Some(&key.asked),
        ) else {
            // Settled meanwhile, or another question now: this was not the answer to that.
            self.overview.manager.asks.answers.remove(key);
            if let Some(asked) = asked {
                let given = Given::Failed(t!("问题刚改过，你答的是「{text}」", text));
                let (key, at) = (
                    Key {
                        asked,
                        ..key.clone()
                    },
                    now(),
                );
                let answer = Answer { text, at, given };
                self.overview.manager.asks.answers.insert(key, answer);
            }
            return cx.notify();
        };
        let words = t!(
            "关于「{title}」的「{name}」，我的回答是：{text}",
            title = task.title,
            name = step.name,
            text
        );
        let asker = self.asker(step).map(|(s, terminal)| (s.clone(), terminal));
        let given = match asker {
            // Its bubble says what became of it, like everything else said to 总管.
            None => {
                self.say(words, cx);
                Given::Sent
            }
            Some((session, terminal)) => {
                let sending = self.say_to(&terminal, &session, &words, cx);
                let key = key.clone();
                cx.spawn(async move |this, cx| {
                    let said = sending.await;
                    this.update(cx, |this, cx| this.settle_answer(&key, said, cx))
                })
                .detach();
                Given::Sending
            }
        };
        if let Some(answer) = self.overview.manager.asks.answers.get_mut(key) {
            (answer.given, answer.at) = (given, now());
        }
        cx.notify();
    }
    pub(super) fn settle_answer(&mut self, key: &Key, said: say::Said, cx: &mut Context<Self>) {
        let Some(answer) = self.overview.manager.asks.answers.get_mut(key) else {
            return;
        };
        answer.at = now();
        answer.given = match said {
            say::Said::Typed => Given::Sent,
            say::Said::Draft { words, .. } => Given::Failed(t!(
                "那个会话的输入框里还有没发的「{words}」",
                words = fibo_core::content::short(&words, 24)
            )),
            say::Said::Refused(why) | say::Said::Unsure(why) => Given::Failed(why),
        };
        if let Given::Failed(_) = answer.given {
            let text = answer.text.clone();
            self.give_back(key, text, cx);
            // It is among the questions again, with why; what is being written stays put.
            if !self.writes_another(key, cx) {
                self.turn_to(Some(key.clone()), cx);
                self.overview.manager.asks.writing = Some(key.clone());
            }
        }
        cx.notify();
    }

    /// What stands over the box when nothing else does.
    pub(super) fn ask_dock(
        &self,
        asks: &[Ask],
        tuck: bool,
        at: u64,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let shown = self.ask_shown(asks).filter(|_| !tuck);
        let row = div().w_full().flex().flex_col().gap(px(T::S4));
        let held = self.held_line(cx);
        if let Some(ask) = shown {
            let place = asks.iter().position(|a| a.key == ask.key).unwrap_or(0);
            return Some(row.children(held).child(self.ask_card(
                ask,
                (place + 1, asks.len()),
                at,
                cx,
            )));
        }
        let tucked = (!asks.is_empty()).then(|| {
            div().flex().child(
                pill("manager-asks", t!("{n} 件等你定", n = asks.len()))
                    .flex_row_reverse()
                    .gap(px(T::S8))
                    .px(px(T::S14))
                    .bg(soft())
                    .child(self.stand_glyph(Stand::NeedsYou, false, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.show_ask(None, cx))),
            )
        });
        (held.is_some() || tucked.is_some()).then(|| row.children(held).children(tucked))
    }
    /// The answer that can still be taken back.
    fn held_line(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        let answers = &self.overview.manager.asks.answers;
        let (key, answer) = (answers.iter())
            .filter(|(_, a)| a.given == Given::Held)
            .max_by_key(|(_, a)| a.at)?;
        let (key, text) = (key.clone(), fibo_core::content::short(&answer.text, 24));
        Some(
            div()
                .pl(px(T::S12))
                .flex()
                .items_center()
                .gap(px(T::S2))
                .text_size(px(T::CARD_TITLE))
                .text_color(Tone::Ok.ink())
                .child(t!("已回「{text}」", text))
                .child(
                    pill("manager-undo", t!("撤回").into())
                        .text_color(T::color(T::secondary()))
                        .on_click(cx.listener(move |this, _, _, cx| this.take_back(&key, cx))),
                ),
        )
    }

    /// Words of the user's own for the question that is shown.
    pub(super) fn write_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = &mut self.overview.manager.asks;
        asked.writing = asked.words_of.clone();
        if let Some((field, _)) = &asked.field {
            window.focus(&field.focus_handle(cx), cx);
        }
        cx.notify();
    }
    pub(super) fn tuck_asks(&mut self) {
        self.overview.manager.asks.tucked = true;
    }
}
