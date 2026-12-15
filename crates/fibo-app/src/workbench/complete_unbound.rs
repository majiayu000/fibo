//! Matching a screen identifies the conversation for a new decision. The original
//! click had no session, turn or execution to authorize marking or closing it.
use super::*;

impl Workbench {
    /// Whether `terminal` runs an Agent Fibo has said it has not tied to a conversation.
    pub(super) fn unbound_agent(&self, terminal: &str) -> bool {
        self.current_agent(terminal).is_none()
            && self
                .store
                .recognition()
                .terminal_notes
                .contains_key(terminal)
    }
    pub(super) fn complete_unbound(&mut self, terminal: String, cx: &mut Context<Self>) {
        if !self.unbound_agent(&terminal) {
            self.error = Some(t!("卡片已变化，请看过当前内容再操作").into());
            self.unsure = None;
            cx.notify();
            return;
        }
        let asked = self.store.send(Request::AssociateScreen {
            id: terminal.clone(),
        });
        let task = cx.background_spawn(asked);
        cx.spawn(async move |this, cx| {
            let reply = task.await;
            let _ = this.update(cx, |this, cx| {
                match reply {
                    Ok(Reply::ScreenAssociated { session: Some(_) }) => {
                        this.sync(cx);
                        this.show_toast(
                            t!("已经识别对话，请确认后再标记完成").into(),
                            None,
                            false,
                            cx,
                        );
                    }
                    Ok(Reply::ScreenAssociated { session: None })
                        if this.unbound_agent(&terminal) =>
                    {
                        this.layout.confirm_close = Some(Closing::Unmatched(terminal));
                    }
                    Ok(Reply::ScreenAssociated { session: None }) => {
                        this.error = Some(t!("卡片已变化，请看过当前内容再操作").into())
                    }
                    Ok(other) => {
                        this.error = Some(t!(
                            "认对话时后台答非所问：{other}",
                            other = format!("{other:?}")
                        ))
                    }
                    Err(e) => this.error = Some(t!("认不出对话：{e}", e)),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
