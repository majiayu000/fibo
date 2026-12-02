//! Open a saved message in place, with the search and its page still available on Back.
use super::*;

pub(super) struct OpenedMessage {
    hit: MessageMatch,
    text: Option<Result<gpui::SharedString, ()>>,
    citations: Vec<super::citations::Citation>,
}

impl Workbench {
    pub(super) fn open_search_message(&mut self, hit: MessageMatch, cx: &mut Context<Self>) {
        // Stay on this result's page on Back even if the next page was in flight.
        self.search.message_search = None;
        let position = hit.position.clone();
        let generation = hit.generation.clone();
        let read = cx.background_spawn(self.store.send(Request::ReadSearchMessage {
            position: position.clone(),
            generation: generation.clone(),
        }));
        self.search.opened_message = Some(OpenedMessage {
            hit,
            text: None,
            citations: Vec::new(),
        });
        self.pane_changed(cx);
        cx.spawn(async move |this, cx| {
            let reply = read.await;
            let _ = this.update(cx, |this, cx| {
                let Some(open) = &mut this.search.opened_message else {
                    return;
                };
                if open.hit.position != position || open.hit.generation != generation {
                    return;
                }
                open.text = Some(match reply {
                    Ok(Reply::Text(text)) => {
                        open.citations = super::citations::recorded_citations(&text);
                        Ok(gpui::SharedString::from(text))
                    }
                    _ => Err(()),
                });
                this.pane_changed(cx);
            });
        })
        .detach();
    }

    pub(super) fn back_to_search_results(&mut self, cx: &mut Context<Self>) -> bool {
        if self.search.opened_message.take().is_none() {
            return false;
        }
        self.search.scroll.scroll_to_item(self.search.index);
        self.pane_changed(cx);
        true
    }

    fn start_reply_branch(
        &mut self,
        position: &MessagePosition,
        generation: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &self.search.opened_message else {
            return;
        };
        if &open.hit.position != position || open.hit.generation != generation {
            return;
        }
        let Some((session, space, draft)) = self
            .workspace
            .agent_sessions
            .iter()
            .find(|s| s.id == position.session)
            .and_then(|session| {
                let space = self.workspace.session_space(session)?;
                let draft = reply_draft(&open.hit, open.text.as_ref()?.as_ref().ok()?, session)?;
                Some((session, space, draft))
            })
        else {
            self.error = Some(t!("找不到原会话或它的工作目录，无法从这条回复开支线").into());
            cx.notify();
            return;
        };
        if session.cwd.is_empty() || (!self.host.attached() && !Path::new(&session.cwd).is_dir()) {
            self.error = Some(t!("找不到原会话或它的工作目录，无法从这条回复开支线").into());
            cx.notify();
            return;
        }
        if session.runtime.spec().is_none() {
            self.error = Some(t!("未找到原会话使用的 Agent，无法开支线").into());
            cx.notify();
            return;
        }
        if !self.host.attached() && self.agent_missing(session.runtime) {
            self.say_not_installed(session.runtime, cx);
            return;
        }
        self.launch_reply_branch(
            crate::workbench::launch_slot::ReplyBranch {
                space: space.to_owned(),
                cwd: session.cwd.clone(),
                agent: session.runtime,
                draft,
            },
            cx,
        );
    }

    pub(super) fn search_message_body(
        &self,
        open: &OpenedMessage,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let hit = &open.hit;
        let id = hit.position.session.clone();
        let title = self
            .workspace
            .agent_sessions
            .iter()
            .find(|s| s.id == id)
            .map(|s| self.session_title(s))
            .unwrap_or_default();
        let source = if hit.user {
            t!("你")
        } else {
            t!("Agent 回复")
        };
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(T::S8))
            .child(
                quiet(button("search-message-back", t!("返回搜索结果"))).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.back_to_search_results(cx);
                    },
                )),
            )
            .child(div().min_w_0().flex_1().truncate().child(title))
            .when_some(
                open.text.as_ref().and_then(|text| text.as_ref().ok()),
                |d, text| {
                    let text = text.clone();
                    d.child(
                        quiet(button(
                            "search-message-copy",
                            self.copy_label("search-message-copy", t!("复制原消息")),
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_text("search-message-copy", text.to_string(), cx);
                        })),
                    )
                },
            )
            .child(
                quiet(button("search-message-session", t!("打开会话"))).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.open_hit(
                            Hit::Session {
                                id: id.clone(),
                                quote: None,
                            },
                            window,
                            cx,
                        );
                    },
                )),
            );
        let location = format!(
            "{} · {}",
            self.host.name(),
            if hit.path.is_empty() {
                t!("原文路径未知").to_owned()
            } else {
                format!("{} @ {}", hit.path, hit.position.offset)
            }
        );
        let copy = location.clone();
        let text = match &open.text {
            None => label(t!("正在读取原消息…")).into_any_element(),
            Some(Err(())) => div()
                .flex()
                .flex_col()
                .gap(px(T::S4))
                .child(label(t!("原记录已变更或不可读取，以下为搜索时的片段")))
                .child(hit.text.clone())
                .into_any_element(),
            Some(Ok(text)) => div()
                .whitespace_normal()
                .child(text.clone())
                .into_any_element(),
        };
        div()
            .h(px(T::PALETTE_LIST))
            .flex()
            .flex_col()
            .gap(px(T::S8))
            .px(px(T::S16))
            .py(px(T::S10))
            .child(bar)
            .child(
                div()
                    .flex_none()
                    .text_size(px(T::SMALL))
                    .text_color(T::color(T::muted()))
                    .child(format!(
                        "{source} · {}",
                        ago(hit.position.at.max(0) as u64, now())
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(T::S8))
                    .child(label(location).flex_1().min_w_0().truncate())
                    .when(
                        !hit.user
                            && !hit.path.is_empty()
                            && open.text.as_ref().is_some_and(Result::is_ok),
                        |d| {
                            let position = hit.position.clone();
                            let generation = hit.generation.clone();
                            d.child(
                                quiet(button("search-message-branch", t!("从此回复开支线")))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_reply_branch(&position, &generation, cx);
                                    })),
                            )
                        },
                    )
                    .when(!hit.path.is_empty(), |d| {
                        d.child(
                            quiet(button(
                                "search-source-copy",
                                self.copy_label("search-source-copy", t!("复制原文位置")),
                            ))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.copy_text("search-source-copy", copy.clone(), cx);
                                },
                            )),
                        )
                    }),
            )
            .child(
                div()
                    .id("search-message-text")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .text_size(px(T::SMALL))
                    .child(text)
                    .when(!open.citations.is_empty(), |d| {
                        d.child(div().mt(px(T::S12)).child(label(t!("原消息引用的链接"))))
                            .children(open.citations.iter().enumerate().map(|(index, citation)| {
                                let url = citation.url.clone();
                                let version = citation.commit.as_deref().map_or_else(
                                    || t!("引用未固定版本").to_owned(),
                                    |commit| t!("引用的提交 {commit}", commit),
                                );
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(T::S4))
                                    .child(label(version))
                                    .child(
                                        quiet(button(
                                            ("search-citation", index),
                                            citation.url.clone(),
                                        ))
                                        .on_click(move |_, _, cx| cx.open_url(&url)),
                                    )
                            }))
                    }),
            )
    }

    pub(super) fn message_page_buttons(
        &self,
        query: &str,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let page = self
            .search
            .message_result
            .as_ref()
            .filter(|page| page.query == query)?;
        if page.trail.is_empty() && page.next.is_none() {
            return None;
        }
        let can_turn = self.search.message_search.is_none();
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(T::S6))
            .child(t!("第 {page} 页", page = page.trail.len() + 1));
        if !page.trail.is_empty() {
            row = row.child(
                quiet(button("search-messages-newer", t!("更新的消息"))).when(can_turn, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| this.turn_message_page(false, cx)))
                }),
            );
        }
        if page.next.is_some() {
            row = row.child(
                quiet(button("search-messages-older", t!("更早的消息"))).when(can_turn, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| this.turn_message_page(true, cx)))
                }),
            );
        }
        Some(row)
    }
}

/// The quote and the cursor that names this exact record, copied to the new conversation.
fn reply_draft(hit: &MessageMatch, text: &str, session: &AgentSession) -> Option<String> {
    if hit.user
        || hit.position.session != session.id
        || hit.path.is_empty()
        || hit.path != session.transcript
    {
        return None;
    }
    let source = format!(
        "{} · {} · {} @ {}#{}",
        session.runtime.name(),
        session.cli_session_id,
        hit.path,
        hit.position.offset,
        hit.position.ordinal,
    );
    Some(format!("{}\n{source}\n\n{text}", t!("原会话回复")))
}

#[cfg(feature = "visual-test")]
impl Workbench {
    pub(crate) fn visual_message_page(&self) -> Option<(usize, usize)> {
        self.search
            .message_result
            .as_ref()
            .map(|page| (page.trail.len() + 1, page.hits.len()))
    }

    pub(crate) fn visual_opened_search_message(&self) -> Option<String> {
        self.search
            .opened_message
            .as_ref()?
            .text
            .as_ref()?
            .as_ref()
            .ok()
            .map(ToString::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_branch_quotes_only_the_original_reply_with_its_locator() {
        let mut hit = MessageMatch {
            position: MessagePosition {
                at: 1,
                session: "indexed-session".into(),
                inode: 5,
                offset: 42,
                ordinal: 2,
            },
            generation: "index-generation".into(),
            path: "/projects/a/source.jsonl".into(),
            user: false,
            text: "search excerpt, not the reply".into(),
        };
        let mut session = AgentSession {
            id: hit.position.session.clone(),
            runtime: Agent::Codex,
            cli_session_id: "cli-session".into(),
            terminal: None,
            current: false,
            task: None,
            outcome: Default::default(),
            updated: 0,
            cwd: "/projects/a".into(),
            transcript: hit.path.clone(),
            name: String::new(),
            binding: None,
        };
        let full_reply = "First paragraph\n\nOriginal reply tail.";
        let draft = reply_draft(&hit, full_reply, &session).unwrap();
        assert!(draft.contains("cli-session · /projects/a/source.jsonl @ 42#2"));
        assert!(draft.ends_with(full_reply));
        assert!(!draft.contains(&hit.text));

        hit.user = true;
        assert!(reply_draft(&hit, full_reply, &session).is_none());
        hit.user = false;
        session.transcript = "/projects/a/replaced.jsonl".into();
        assert!(reply_draft(&hit, full_reply, &session).is_none());
        session.transcript = hit.path.clone();
        session.id = "other-session".into();
        assert!(reply_draft(&hit, full_reply, &session).is_none());
    }
}
