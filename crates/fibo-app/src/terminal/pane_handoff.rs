//! Starting an Agent in the shell and placing a task or reply draft in its input box.
use super::state::{Handoff, Stage};
use super::{HandoffState, Pane};
use crate::ui::{
    theme::Theme as T,
    widgets::{button, label},
};
use fibo_core::agent::Agent;
use fibo_core::terminal::command_missing;
use fibo_core::terminal::libghostty_vt::terminal::Mode;
use gpui::{ClipboardItem, Context, Div, div, prelude::*, px};
use std::time::Instant;

const HANDOFF_LIMIT: u64 = 60;
/// Long enough for an Agent's paste handling to finish before Enter arrives.
const SUBMIT_AFTER: std::time::Duration = std::time::Duration::from_millis(300);
impl Pane {
    /// Launch an Agent in this shell, then send `text` to the Agent as its first ask.
    /// Nothing is ever typed into the shell but the command.
    pub fn start_agent(
        &mut self,
        agent: Option<Agent>,
        command: String,
        text: Option<String>,
        already_launched: bool,
        instance: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.start_handoff(agent, (command, instance), text, true, already_launched, cx);
    }
    /// Give the new conversation a draft, leaving its first submission to the user.
    pub fn start_reply_draft(
        &mut self,
        agent: Agent,
        command: String,
        text: String,
        instance: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.start_handoff(
            Some(agent),
            (command, instance),
            Some(text),
            false,
            false,
            cx,
        );
    }
    fn start_handoff(
        &mut self,
        agent: Option<Agent>,
        (command, instance): (String, Option<String>),
        text: Option<String>,
        submit: bool,
        already_launched: bool,
        cx: &mut Context<Self>,
    ) {
        self.handoff = Some(Handoff {
            agent,
            owner: instance.map(|id| (id, self.host().agent_revision())),
            command: Some(command),
            text,
            stage: if already_launched {
                Stage::Agent
            } else {
                Stage::Shell
            },
            submit,
            started: Instant::now(),
            released: already_launched,
            tail: String::new(),
            still: 0,
        });
        self.watch_handoff(cx);
    }
    /// The Agent was started by hand and may be in the middle of something: the text goes
    /// into its input box and waits for the user's Enter.
    pub fn place_text(&mut self, text: String, cx: &mut Context<Self>) {
        if self.connection.watch {
            self.take_input(Vec::new(), cx);
        }
        self.handoff = Some(Handoff {
            agent: None,
            owner: None,
            command: None,
            text: Some(text),
            stage: Stage::Agent,
            submit: false,
            started: Instant::now(),
            released: true,
            tail: String::new(),
            still: 0,
        });
        self.watch_handoff(cx);
    }
    pub fn retry_handoff(&mut self, cx: &mut Context<Self>) {
        if let Some(h) = &mut self.handoff
            && matches!(h.stage, Stage::NotReady | Stage::Missing)
        {
            // After a missing command the user installs it, so run the command again.
            if h.stage == Stage::Missing {
                h.stage = Stage::Shell;
                h.released = false;
            } else {
                h.stage = Stage::Agent;
                h.released = true;
            }
            h.started = Instant::now();
            h.still = 0;
            self.watch_handoff(cx);
        }
    }
    pub fn dismiss_handoff(&mut self, cx: &mut Context<Self>) {
        self.handoff = None;
        cx.notify();
    }
    /// What the bar above this pane says, or None when there is nothing to report.
    pub fn handoff_state(&self) -> Option<HandoffState> {
        let h = self.handoff.as_ref()?;
        Some(match h.stage {
            Stage::Shell | Stage::Agent => HandoffState::Waiting,
            Stage::Placed if h.submit => HandoffState::Sending,
            Stage::Placed => HandoffState::Placed,
            Stage::NotReady => HandoffState::NotReady,
            Stage::Missing => HandoffState::Missing,
        })
    }
    fn reply_draft(&self) -> Option<&Handoff> {
        self.handoff
            .as_ref()
            .filter(|h| h.command.is_some() && !h.submit)
    }

    pub(super) fn reply_draft_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let handoff = self.reply_draft()?;
        let stuck = matches!(handoff.stage, Stage::NotReady | Stage::Missing);
        let message = match handoff.stage {
            Stage::Shell | Stage::Agent => t!("正在启动支线，等待 Agent 输入框就绪").to_owned(),
            Stage::Placed => t!("已放入原回复草稿，写下后续任务后按回车发送").to_owned(),
            Stage::NotReady => t!("Agent 还没准备好，内容没有发送").to_owned(),
            Stage::Missing => t!(
                "找不到 {agent} 命令，内容没有发送。先安装它或把它加进 PATH，再点「再试一次」",
                agent = crate::attach::Host::of(&self.socket).agent_name(handoff.agent?)
            ),
        };
        Some(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(px(T::S6))
                .px(px(T::S12))
                .py(px(T::S4))
                .bg(T::surface(T::panel()))
                .child(label(message))
                .when(stuck, |bar| {
                    bar.child(
                        button("reply-draft-retry", t!("再试一次"))
                            .on_click(cx.listener(|pane, _, _, cx| pane.retry_handoff(cx))),
                    )
                })
                .child(
                    button("reply-draft-copy", t!("复制内容")).on_click(cx.listener(
                        |pane, _, _, cx| {
                            if let Some(text) = pane.reply_draft().and_then(|h| h.text.clone()) {
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                                pane.show_toast(t!("已复制原回复草稿"), cx);
                            }
                        },
                    )),
                )
                .child(
                    button("reply-draft-hide", t!("收起"))
                        .on_click(cx.listener(|pane, _, _, cx| pane.dismiss_handoff(cx))),
                ),
        )
    }

    pub(super) fn reply_draft_entered(&mut self, cx: &mut Context<Self>) {
        if self.reply_draft().is_some_and(|h| h.stage == Stage::Placed) {
            self.dismiss_handoff(cx);
        }
    }
    // A short-lived 250 ms check that ends with the handoff; idle panes keep no timer.
    fn watch_handoff(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;
                let busy = this
                    .update(cx, |pane, cx| {
                        pane.step_handoff(cx);
                        pane.handoff
                            .as_ref()
                            .is_some_and(|h| matches!(h.stage, Stage::Shell | Stage::Agent))
                    })
                    .unwrap_or(false);
                if !busy {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
    fn step_handoff(&mut self, cx: &mut Context<Self>) {
        if !self.handoff_current(cx) {
            return;
        }
        let Some(h) = self.handoff.as_mut() else {
            return;
        };
        if !matches!(h.stage, Stage::Shell | Stage::Agent) {
            return;
        }
        let (bracketed, tail) = {
            let Ok(state) = self.connection.state.lock() else {
                return;
            };
            if !state.writable || state.ended {
                return;
            }
            let Some(vt) = state.vt.as_ref() else {
                return;
            };
            (
                vt.terminal().mode(Mode::BRACKETED_PASTE).unwrap_or(false),
                // The whole viewport, minus blank rows under the content: a tall pane
                // with a shell at the top would otherwise show only blank rows here.
                vt.tail_text(usize::from(self.requested_size.1.max(40)))
                    .unwrap_or_default()
                    .trim_end()
                    .to_owned(),
            )
        };
        if tail == h.tail {
            h.still = h.still.saturating_add(1);
        } else {
            h.tail = tail;
            h.still = 0;
        }
        let elapsed = h.started.elapsed();
        match h.stage {
            Stage::Shell => {
                // A line editor that offers bracketed paste is ready; plain shells get 2 s.
                let ready = bracketed || (h.still >= 2 && elapsed.as_secs() >= 2);
                if ready {
                    let command = h.command.clone().unwrap_or_default();
                    h.stage = if h.text.is_some() {
                        Stage::Agent
                    } else {
                        Stage::Placed
                    };
                    h.started = Instant::now();
                    h.still = 0;
                    let mut bytes = command.into_bytes();
                    bytes.push(b'\r');
                    let done = h.stage == Stage::Placed;
                    if !self.send_handoff(bytes, cx) || done {
                        self.handoff = None;
                    }
                } else if elapsed.as_secs() >= HANDOFF_LIMIT {
                    h.stage = Stage::NotReady;
                }
            }
            Stage::Agent => {
                // The shell drops bracketed paste when it runs the command; the Agent turns
                // it back on even for onboarding pages. Require a visible input prompt too;
                // a menu or a security notice is not ready to receive task text.
                if !bracketed {
                    h.released = true;
                }
                // Back at the shell prompt, bracketed paste returns too: without this
                // check the task text would land on the shell's command line.
                if command_missing(&h.tail) {
                    h.stage = Stage::Missing;
                } else if h.released
                    && bracketed
                    && h.still >= 2
                    && crate::attach::Host::of(&self.socket).agent_input_ready(h.agent, &h.tail)
                {
                    let text = h.text.clone().unwrap_or_default();
                    let submit = h.submit;
                    h.stage = Stage::Placed;
                    let placed = self.prefill_text(&text, true, cx);
                    match (placed, submit) {
                        (true, true) => self.submit_handoff(cx),
                        (true, false) => (),
                        (false, _) => {
                            if let Some(h) = self.handoff.as_mut() {
                                h.stage = Stage::NotReady;
                            }
                        }
                    }
                } else if elapsed.as_secs() >= HANDOFF_LIMIT {
                    h.stage = Stage::NotReady;
                }
            }
            Stage::Placed | Stage::NotReady | Stage::Missing => (),
        }
        cx.notify();
    }
    /// The Enter after the paste, as its own write once the Agent has taken the paste in:
    /// inside the paste it would be a newline. Dismissing the bar first cancels it.
    fn submit_handoff(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SUBMIT_AFTER).await;
            let _ = this.update(cx, |pane, cx| {
                if pane
                    .handoff
                    .as_ref()
                    .is_some_and(|h| h.submit && h.stage == Stage::Placed)
                    && pane.handoff_current(cx)
                {
                    pane.send_handoff(b"\r".to_vec(), cx);
                    pane.handoff = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    /// Shell startup, a missing-command retry and the final Enter are delayed.
    /// Drop a stale command instead of mixing it with a new host or declaration.
    fn handoff_current(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(handoff) = &self.handoff else {
            return false;
        };
        let Some((instance, revision)) = &handoff.owner else {
            return true;
        };
        let host = self.host();
        let same = {
            let state = crate::sync::lock(&self.connection.state);
            // An initial attach has no greeting yet. A pending Enter, however,
            // was for a pane that had already greeted and accepted its text.
            if state.instance.is_none() && handoff.stage != Stage::Placed {
                return false;
            }
            state.instance.as_ref() == Some(instance)
        };
        if !same || !host.attached() {
            self.local_error = Some(t!("后台连接已更换，请重新打开后再试").into());
        } else if host.agent_revision() != *revision {
            self.local_error = Some(t!("Agent 声明已更新，请重新选择").into());
        } else {
            return true;
        }
        self.handoff = None;
        cx.notify();
        false
    }
    /// The normal keyboard path can reconnect and replay held bytes. Never
    /// put a remote command, its text or the delayed Enter into that queue.
    fn send_handoff(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) -> bool {
        if self.handoff.as_ref().is_none_or(|h| h.owner.is_none()) {
            return self.input_sent(bytes, cx);
        }
        if let Err(e) = self.connection.send(fibo_core::protocol::Request::Input {
            bytes,
            lossy: false,
        }) {
            self.local_error = Some(e);
        } else {
            self.local_error = None;
            cx.emit(super::PaneEvent::Typed);
            return true;
        }
        cx.notify();
        false
    }
    /// Whether the text went out.
    pub fn prefill(&mut self, command: &str, cx: &mut Context<Self>) -> bool {
        self.prefill_text(command, false, cx)
    }
    fn prefill_text(&mut self, command: &str, handoff: bool, cx: &mut Context<Self>) -> bool {
        let bracketed = self.bracketed();
        if !bracketed && (command.contains('\n') || command.contains('\r')) {
            self.local_error = Some(t!("终端尚未启用安全粘贴；请等待 shell 就绪后重试").into());
            cx.notify();
            return false;
        }
        if command.contains('\x1b') {
            self.local_error = Some(t!("待填入文本包含终端控制字符").into());
            cx.notify();
            return false;
        }
        let bytes = if bracketed {
            format!("\x1b[200~{command}\x1b[201~").into_bytes()
        } else {
            command.as_bytes().to_vec()
        };
        if handoff {
            self.send_handoff(bytes, cx)
        } else {
            self.input_sent(bytes, cx)
        }
    }
}
#[cfg(test)]
#[path = "pane_handoff_tests.rs"]
mod handoff_tests;
