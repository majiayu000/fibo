//! 「让它修」: a pull request's failed checks, handed to the session whose branch it is.
//! Only a click opens the preview, and only a second click sends the very text it shows, to
//! the conversation, turn and terminal on screen when it was opened. The host that owns them
//! checks all three again (`AgentControl::Say`). Nothing here asks GitHub anything: the
//! checks are the ones `pr_status` already read (docs/pr-status/spec.md).
use super::overview::{quiet, solid};
use super::*;
use fibo_core::pr_status::{FailedCheck, PrState, PrStatus};
use fibo_core::protocol::{AgentControl, ControlTarget, RequestId};
use std::sync::Arc;
use tries::Tries;

mod tries;

/// How many checks the drawer names before it only counts them.
const NAMED: usize = 4;

/// Everything a send needs, as shown. It names its host by connection and instance, so
/// neither a changed focus nor a reused socket can point it at another session.
#[derive(Clone)]
pub(super) struct Offer {
    socket: PathBuf,
    instance: String,
    terminal: String,
    target: ControlTarget,
    /// Working when this was drawn: the host then queues it behind the step at hand.
    queued: bool,
    to: String,
    pr: Arc<PrStatus>,
    text: String,
}

impl Offer {
    /// The same conversation on the same host: by its socket, or by its instance when it is
    /// reached over a second connection.
    fn same_session(&self, other: &Self) -> bool {
        self.target.session == other.target.session
            && (self.socket == other.socket || self.instance == other.instance)
    }
    fn request(&self, request: RequestId) -> Request {
        Request::Once {
            request,
            inner: Box::new(Request::ControlAgent {
                id: self.terminal.clone(),
                target: self.target.clone(),
                action: AgentControl::Say {
                    text: self.text.clone(),
                    idle_input: None,
                },
            }),
        }
    }
}

/// The preview open in this workbench, one of `Tries`. One id for every try from it: a try
/// after a lost reply gets the first one's outcome instead of typing the text twice.
#[derive(Default)]
pub(super) struct CiFix {
    open: Option<RequestId>,
}

/// Where the message would go, or why it cannot. `None` when nothing failed on an open
/// pull request: there is nothing to offer.
fn target(
    w: &Workspace,
    s: &AgentSession,
    pr: &PrStatus,
) -> Option<Result<(String, ControlTarget, Phase), &'static str>> {
    if pr.checks.failed == 0 || !matches!(pr.state, PrState::Open | PrState::Draft) {
        return None;
    }
    if pr.failing.is_empty() {
        return Some(Err(t!("这台电脑的后台是旧版，更新后台后才能从这里发给它")));
    }
    let Some(terminal) = live_terminal(w, s) else {
        return Some(Err(t!("终端已关掉，先「接着聊」再让它修")));
    };
    if w.current_agent(&terminal.id).map(|a| &a.id) != Some(&s.id) {
        return Some(Err(t!("终端里已经是别的对话")));
    }
    let phase = status_of(w, s).phase();
    if phase == Phase::Waiting {
        return Some(Err(t!("先处理它的提问或审批，再让它修")));
    }
    let turn = w.current_turn(&s.id).unwrap_or_default().to_owned();
    let session = s.id.clone();
    Some(Ok((
        terminal.id.clone(),
        ControlTarget { session, turn },
        phase,
    )))
}

impl Workbench {
    fn ci_fix_shown<'a>(&self, cx: &'a gpui::App) -> Option<&'a tries::Try> {
        cx.try_global::<Tries>()?
            .get(self.overview.ci.open.as_ref()?)
    }
    pub(super) fn ci_fix_open(&self, cx: &gpui::App) -> bool {
        self.ci_fix_shown(cx).is_some()
    }
    /// Closes the preview, except while its send is under way: that has to be seen to end.
    pub(super) fn dismiss_ci_fix(&mut self, cx: &mut Context<Self>) {
        if !self.ci_fix_shown(cx).is_some_and(|t| t.sending) {
            self.leave_ci_fix(cx);
            cx.notify();
        }
    }
    /// Leaving the board ends the preview; a send under way still reports by toast.
    pub(super) fn leave_ci_fix(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.overview.ci.open.take() {
            cx.default_global::<Tries>().close(&id);
        }
    }

    /// `self` owns the session; `machine` names it when another window shows the card.
    pub(super) fn ci_fix_offer(
        &self,
        s: &AgentSession,
        pr: &Arc<PrStatus>,
        machine: Option<&str>,
    ) -> Option<Result<Offer, &'static str>> {
        let (terminal, target, phase) = match target(&self.workspace, s, pr)? {
            Ok(found) => found,
            Err(why) => return Some(Err(why)),
        };
        let title = self.session_title(s);
        let agent = self.host.agent_name(s.runtime);
        Some(Ok(Offer {
            socket: self.store.socket().to_owned(),
            instance: self.store.workspace_instance()?.to_owned(),
            terminal,
            target,
            queued: phase == Phase::Working,
            to: match machine {
                Some(machine) => format!("{title} · {agent} · {machine}"),
                None => format!("{title} · {agent}"),
            },
            text: pr.fix_message()?,
            pr: pr.clone(),
        }))
    }

    pub(super) fn preview_ci_fix(&mut self, offer: Offer, cx: &mut Context<Self>) {
        if self.ci_fix_shown(cx).is_some_and(|t| t.sending) {
            return;
        }
        self.leave_ci_fix(cx);
        self.overview.ci.open = Some(cx.default_global::<Tries>().open(offer));
        cx.notify();
    }

    fn send_ci_fix(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.overview.ci.open.clone() else {
            return;
        };
        cx.notify();
        let Some(offer) = cx.default_global::<Tries>().send(&request) else {
            return;
        };
        let ask = offer.request(request.clone());
        let settled = cx.background_spawn(async move {
            fibo_core::delivery::attempt_on(&offer.socket, &offer.instance, &ask)
        });
        cx.spawn(async move |this, cx| {
            let settled = settled.await;
            // Kept for the App, so also when the workbench that sent it is gone.
            let outcome = cx.update(|cx| {
                // Another workbench may be showing the same preview.
                cx.refresh_windows();
                cx.default_global::<Tries>().settle(&request, &settled)
            });
            let _ = this.update(cx, |this, cx| {
                match outcome {
                    Some(Ok(to)) => this.show_toast(t!("已发给「{to}」", to), None, false, cx),
                    // The preview says it when it is still open.
                    Some(Err(why)) if this.overview.ci.open.as_ref() != Some(&request) => {
                        this.show_toast(why, None, true, cx)
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The drawer's lines under what the Agent last said: what failed, and the way to hand
    /// it over or why there is none.
    pub(super) fn ci_fix_section(
        &self,
        s: &AgentSession,
        pr: &Arc<PrStatus>,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let offer = self.ci_fix_offer(s, pr, None)?;
        let more = pr.checks.failed as usize - pr.failing.len().min(NAMED);
        let sent = cx
            .try_global::<Tries>()
            .and_then(|t| t.sent_at(&s.id, &pr.failing));
        let note = |text: String| label(text).text_color(T::color(T::muted()));
        let act = match offer {
            Err(why) => note(why.to_owned()).into_any_element(),
            Ok(offer) => div()
                .flex()
                .items_center()
                .gap(px(T::S10))
                .child(
                    quiet(button(
                        "ci-fix",
                        if sent.is_some() {
                            t!("再发一次…")
                        } else {
                            t!("让它修…")
                        },
                    ))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.preview_ci_fix(offer.clone(), cx)),
                    ),
                )
                .children(sent.map(|at| note(t!("{ago}发过给它", ago = short_ago(at, now())))))
                .into_any_element(),
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(T::S6))
                .child(
                    label(t!(
                        "PR #{number} 有 {n} 项检查没过",
                        number = pr.number,
                        n = pr.checks.failed
                    ))
                    .text_color(Tone::Danger.ink()),
                )
                .children(pr.failing.iter().take(NAMED).map(|check| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(T::SMALL))
                        .text_color(T::color(T::body()))
                        .child(check.name.clone())
                }))
                .when(more > 0 && !pr.failing.is_empty(), |d| {
                    d.child(note(t!("另有 {more} 项", more)))
                })
                .child(act)
                .into_any_element(),
        )
    }

    /// The same on another machine's card, which opens a peek and has no drawer here. Only
    /// when it can be sent: the peek already shows what else the session needs.
    pub(super) fn ci_fix_chip(
        &self,
        owner: &Workbench,
        session: &str,
        pr: &Arc<PrStatus>,
        machine: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let s = (owner.workspace.agent_sessions.iter()).find(|s| s.id == session)?;
        let offer = owner.ci_fix_offer(s, pr, Some(machine))?.ok()?;
        Some(
            div()
                .id(gpui::SharedString::from(format!("ci-fix-{session}")))
                .flex_shrink_0()
                .cursor_pointer()
                .text_size(px(T::META))
                .text_color(T::color(T::link()))
                .child(t!("让它修…"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.preview_ci_fix(offer.clone(), cx)
                }))
                .into_any_element(),
        )
    }

    /// The text about to be sent, over the board; a click outside cancels.
    pub(super) fn ci_fix_view(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let shown = self.ci_fix_shown(cx)?;
        let (offer, error) = (&shown.offer, &shown.error);
        let (sending, unsure) = (shown.sending, shown.unsure());
        let cancel = |this: &mut Self, cx: &mut Context<Self>| {
            this.dismiss_ci_fix(cx);
        };
        let panel = div()
            .id("ci-fix-preview")
            .w(px(T::HERE_WIDTH))
            .max_h(gpui::relative(0.8))
            .p(px(T::S16))
            .flex()
            .flex_col()
            .gap(px(T::S12))
            .bg(T::color(T::raised()))
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::control()))
            .rounded(px(T::CARD_RADIUS))
            .shadow_lg()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(T::CARD_TITLE))
                    .child(t!("把这段话发给它？")),
            )
            .child(label(offer.to.clone()))
            .child(
                div()
                    .id("ci-fix-text")
                    .flex_shrink(1.)
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(T::S10))
                    .rounded(px(T::CONTROL_RADIUS))
                    .bg(T::color(T::popover()))
                    .text_size(px(T::SMALL))
                    .text_color(T::color(T::body()))
                    .child(offer.text.clone()),
            )
            .when(offer.queued && !unsure, |d| {
                d.child(label(t!("它正在干活，这段话会排在手头这一步后面。")))
            })
            .children((error.as_ref()).map(|e| label(e.clone()).text_color(Tone::Danger.ink())))
            .when(unsure, |d| {
                d.child(label(t!("「再确认一次」只问那一次的结果，不会发第二遍。")))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(T::S8))
                    .child(
                        button("ci-fix-cancel", t!("取消"))
                            .when(sending, |b| b.opacity(0.5))
                            .on_click(cx.listener(move |this, _, _, cx| cancel(this, cx))),
                    )
                    .child(
                        solid(button(
                            "ci-fix-send",
                            if sending {
                                t!("正在发送…")
                            } else if unsure {
                                t!("再确认一次")
                            } else {
                                t!("发送")
                            },
                        ))
                        .when(sending, |b| b.opacity(0.5))
                        .on_click(cx.listener(|this, _, _, cx| this.send_ci_fix(cx))),
                    ),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(T::scrim()))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| cancel(this, cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}

/// How far the evidence pages go: the drawer of a session that cannot be told, of one that
/// can, then 让它修 pressed, then 发送.
#[cfg(feature = "visual-test")]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd)]
pub(super) enum Shot {
    Blocked,
    Offered,
    Preview,
    Sent,
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub(super) fn visual_ci_fix(&mut self, shot: Shot, cx: &mut Context<Self>) {
        let found = (self.board_sessions(now()).into_iter()).find_map(|(_, s)| {
            let pr = self.pr_status(s, cx)?;
            let offer = self.ci_fix_offer(s, &pr, None)?.ok();
            (live_terminal(&self.workspace, s).is_some()
                && offer.is_some() == (shot != Shot::Blocked))
                .then(|| (s.id.clone(), offer))
        });
        let Some((id, offer)) = found else {
            // The first ask goes out with this frame; look again when it is back.
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let _ = this.update(cx, |this, cx| this.visual_ci_fix(shot, cx));
            })
            .detach();
            return;
        };
        self.overview.drawer = Some(id);
        if let Some(offer) = offer.filter(|_| shot >= Shot::Preview) {
            self.preview_ci_fix(offer, cx);
        }
        if shot == Shot::Sent {
            self.send_ci_fix(cx);
        }
        cx.notify();
    }

    /// The same on the first other machine's card, a step at a time: offered (0), then
    /// previewed (1), then sent (2). Whether that step is there yet.
    pub(crate) fn visual_remote_ci_fix(&mut self, step: usize, cx: &mut Context<Self>) -> bool {
        let Some(owner) = self.machine_view(0) else {
            return false;
        };
        let owner = owner.read(cx);
        let Some(s) = owner.workspace.agent_sessions.first() else {
            return false;
        };
        let id = s.id.clone();
        let offer = (owner.pr_status(s, cx))
            .and_then(|pr| owner.ci_fix_offer(s, &pr, Some("Build Mac"))?.ok());
        match step {
            0 => offer.is_some(),
            1 => offer.map(|offer| self.preview_ci_fix(offer, cx)).is_some(),
            _ => {
                if let Some(why) = self.ci_fix_shown(cx).and_then(|t| t.error.as_ref()) {
                    panic!("not sent: {why}");
                }
                self.send_ci_fix(cx);
                cx.default_global::<Tries>().was_sent(&id)
            }
        }
    }
}

#[cfg(all(test, feature = "visual-test"))]
mod resend_tests;
#[cfg(test)]
mod tests;
