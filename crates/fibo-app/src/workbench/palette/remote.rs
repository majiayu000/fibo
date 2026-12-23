//! Saved messages on the other machines in this window. This machine's palette asks each
//! machine reached here the same question its own palette would, and lists the first page
//! of each as it comes in: a slow or unreachable machine holds up no one else's results.
//! Picking one draws that machine and opens the message in its own palette, where its
//! pages and 「开支线」 work as they do there.
use super::*;
use std::time::Duration;

pub(super) struct RemotePage {
    pub(super) host: String,
    pub(super) page: MessagePage,
}

impl Workbench {
    /// Called with the local search on every new query; a new query drops the requests
    /// still out for the last one.
    pub(super) fn search_remote_messages(&mut self, query: &str, cx: &mut Context<Self>) {
        self.search.remote_searches.clear();
        self.search.remote_messages.clear();
        // Only the window's own workbench asks: a machine drawn here has no other machines.
        if query.is_empty()
            || self.hosts.embedded
            || !self.search.is_open()
            || self.search.branch_parent.is_some()
        {
            return;
        }
        for (host, view) in self.hosts.views.clone() {
            if hosts::embedded_link(&view.read(cx).store) != crate::machines::Link::Online {
                continue;
            }
            let (view, query) = (view.downgrade(), query.to_owned());
            self.search
                .remote_searches
                .push(cx.spawn(async move |this, cx| {
                    // As the local search waits: typing does not ask every machine per key.
                    cx.background_executor()
                        .timer(Duration::from_millis(160))
                        .await;
                    let Ok(asked) = view.update(cx, |w, _| {
                        let sessions = w.searchable().into_iter().map(|s| s.id.clone()).collect();
                        w.store.send(Request::SearchMessages {
                            query: query.clone(),
                            sessions,
                            before: None,
                            redacted: false,
                        })
                    }) else {
                        return;
                    };
                    let reply = cx.background_executor().spawn(asked).await;
                    let _ = this.update(cx, |this, cx| {
                        if !this.search.is_open() || this.search_query(cx) != query {
                            return;
                        }
                        if let Ok(Reply::MessageMatches { messages, next }) = reply
                            && !messages.is_empty()
                        {
                            this.search.remote_messages.push(RemotePage {
                                host,
                                page: MessagePage {
                                    query,
                                    hits: messages,
                                    trail: Vec::new(),
                                    next,
                                },
                            });
                            this.pane_changed(cx);
                        }
                    });
                }));
        }
    }

    /// Every machine's matches for `query`, newest first.
    pub(super) fn remote_message_hits(&self, query: &str) -> Vec<Hit> {
        let mut hits: Vec<(i64, Hit)> = (self.search.remote_messages.iter())
            .filter(|p| p.page.query == query)
            .flat_map(|p| {
                p.page.hits.iter().map(|hit| {
                    let row = Hit::RemoteMessage {
                        host: p.host.clone(),
                        hit: hit.clone(),
                    };
                    (hit.position.at, row)
                })
            })
            .collect();
        hits.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        hits.into_iter().map(|(_, hit)| hit).collect()
    }

    /// The row's second line: who said it, in which session, on which machine.
    pub(super) fn remote_message_sub(
        &self,
        host: &str,
        hit: &MessageMatch,
        cx: &gpui::App,
    ) -> String {
        let who = if hit.user {
            t!("你")
        } else {
            t!("Agent 回复")
        };
        let title = self.machine_view_by_host(host).and_then(|view| {
            let w = view.read(cx);
            (w.workspace.agent_sessions.iter())
                .find(|s| s.id == hit.position.session)
                .map(|s| w.session_title(s))
        });
        let machine = super::super::sidebar_machines::machine_label(host);
        match title {
            Some(title) => format!("{who} · {title} · {machine}"),
            None => format!("{who} · {machine}"),
        }
    }

    pub(super) fn open_remote_message(
        &mut self,
        host: String,
        hit: MessageMatch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.machine_view_by_host(&host) else {
            return;
        };
        let page = (self.search.remote_messages.iter())
            .find(|p| p.host == host)
            .map(|p| p.page.clone());
        self.close_peek(cx);
        self.show_host(host, None, window, cx);
        view.update(cx, |w, cx| {
            w.open_palette(window, cx);
            // Its own palette shows this query and page, as if it had searched it there;
            // the field's observer sees nothing new and keeps them.
            let query = page.as_ref().map(|p| p.query.clone()).unwrap_or_default();
            w.search.observed_query = query.clone();
            w.set_query(&query, cx);
            w.search.message_result = page;
            w.search.index = (w.search_sections(&query).iter())
                .flat_map(|s| &s.hits)
                .position(|h| matches!(h, Hit::Message(m) if m.position == hit.position))
                .unwrap_or(0);
            // Focus stays in the palette rather than going to that machine's terminal.
            w.nav.pending_focus = false;
            w.open_search_message(hit, cx);
        });
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    /// ⌘P with `query` typed, as the field's observer sees typing.
    pub fn visual_search(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(window, cx);
        // Asked again each time: the field's observer only searches a changed query.
        self.search.observed_query.clear();
        self.set_query(query, cx);
    }
    /// The rows listed under 其他电脑的聊天正文: each one's machine and text.
    pub fn visual_remote_message_hits(&self, cx: &gpui::App) -> Vec<(String, String)> {
        let hits = self.remote_message_hits(&self.search_query(cx));
        (hits.into_iter())
            .filter_map(|hit| match hit {
                Hit::RemoteMessage { host, hit } => Some((host, hit.text)),
                _ => None,
            })
            .collect()
    }
    /// The palette row of the first remote result, selected, then ↵.
    pub fn visual_open_first_remote_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search_query(cx);
        let hits: Vec<Hit> = (self.search_sections(&query).into_iter())
            .flat_map(|s| s.hits)
            .collect();
        let row = hits
            .iter()
            .position(|h| matches!(h, Hit::RemoteMessage { .. }));
        self.search.index = row.expect("a remote result to open");
        self.open_selected_hit(window, cx);
    }
}
