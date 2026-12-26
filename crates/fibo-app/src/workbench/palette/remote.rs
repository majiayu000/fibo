//! Saved messages on the other machines in this window. This machine's palette asks each
//! machine reached here the same question its own palette would, and lists the first page
//! of each as it comes in: a slow or unreachable machine holds up no one else's results.
//! Picking one draws that machine and opens the message in its own palette, where its
//! pages and 「开支线」 work as they do there.
use super::*;
use std::time::Duration;

pub(super) struct RemoteSearch {
    instance: String,
    state: State,
}

enum State {
    Pending { _task: gpui::Task<()> },
    Ready(MessagePage),
    Failed,
}

impl RemoteSearch {
    pub(super) fn pending(&self) -> bool {
        matches!(self.state, State::Pending { .. })
    }

    pub(super) fn page(&self) -> Option<&MessagePage> {
        match &self.state {
            State::Ready(page) => Some(page),
            _ => None,
        }
    }
}

impl Search {
    /// An empty list is conclusive only after every source answered this query.
    pub(super) fn no_message_matches(&self, query: &str) -> bool {
        let empty = |page: &MessagePage| page.query == query && page.hits.is_empty();
        self.is_open()
            && !query.is_empty()
            && self.branch_parent.is_none()
            && self.message_search.is_none()
            && !self.message_failed
            && self.message_result.as_ref().is_some_and(empty)
            && self
                .remote_searches
                .values()
                .all(|search| search.page().is_some_and(empty))
    }
}

impl Workbench {
    pub(super) fn message_search_progress(&self) -> Option<String> {
        let mut pending = Vec::new();
        let mut failed = Vec::new();
        if self.search.message_search.is_some() {
            pending.push(self.host.name());
        } else if self.search.message_failed {
            failed.push(self.host.name());
        }
        for (host, search) in &self.search.remote_searches {
            match search.state {
                State::Pending { .. } => pending.push(host.clone()),
                State::Failed => failed.push(host.clone()),
                State::Ready(_) => {}
            }
        }
        let mut notes = Vec::new();
        for (hosts, status) in [
            (failed, t!("聊天正文搜索失败")),
            (pending, t!("正在搜索聊天正文…")),
        ] {
            if !hosts.is_empty() {
                if self.search.remote_searches.is_empty() {
                    return Some(status.to_owned());
                }
                notes.push(format!("{} · {status}", hosts.join(", ")));
            }
        }
        (!notes.is_empty()).then(|| notes.join("  /  "))
    }

    /// Called with the local search on every new query; a new query drops the requests
    /// still out for the last one.
    pub(super) fn search_remote_messages(&mut self, query: &str, cx: &mut Context<Self>) {
        self.search.remote_searches.clear();
        // Only the window's own workbench asks: a machine drawn here has no other machines.
        if query.is_empty()
            || self.hosts.embedded
            || !self.search.is_open()
            || self.search.branch_parent.is_some()
        {
            return;
        }
        // Try the chosen alias first, then the same owner as the combined sidebar.
        // Search still includes reached machines put aside, unlike the attention queue.
        let scope = self.machine_scope();
        let front = self.front_remote_route();
        let mut views = self.hosts.views.clone();
        views.sort_by_cached_key(|(host, _)| match self.machine_index(host) {
            Some(i) if scope == Some(i) => 0,
            Some(i) if front == Some(i) => 1,
            Some(i) if self.listed_machine(i) => 2,
            _ => 3,
        });
        let mut seen = HashSet::new();
        for (host, view) in views {
            let store = &view.read(cx).store;
            let Some(instance) = store.workspace_instance() else {
                continue;
            };
            if hosts::embedded_link(store) != crate::machines::Link::Online
                || self.store.instance() == Some(instance)
                || !seen.insert(instance.to_owned())
            {
                continue;
            }
            let instance = instance.to_owned();
            let (route, query) = (host.clone(), query.to_owned());
            let task = cx.spawn(async move |this, cx| {
                // As the local search waits: typing does not ask every machine per key.
                cx.background_executor()
                    .timer(Duration::from_millis(160))
                    .await;
                let asked = this.update(cx, |this, cx| {
                    let view = this.remote_search_view(&route, cx)?;
                    let w = view.read(cx);
                    let sessions = w.searchable().into_iter().map(|s| s.id.clone()).collect();
                    Some(w.store.send(Request::SearchMessages {
                        query: query.clone(),
                        sessions,
                        before: None,
                        redacted: false,
                    }))
                });
                let reply = match asked {
                    Ok(Some(asked)) => cx.background_executor().spawn(asked).await.ok(),
                    _ => None,
                };
                let _ = this.update(cx, |this, cx| {
                    this.receive_remote_messages(&route, query, reply, cx);
                });
            });
            self.search.remote_searches.insert(
                host,
                RemoteSearch {
                    instance,
                    state: State::Pending { _task: task },
                },
            );
        }
    }

    /// A connection name can be reused for a different host while the palette is open.
    fn remote_search_view(&self, host: &str, cx: &gpui::App) -> Option<Entity<Self>> {
        let search = self.search.remote_searches.get(host)?;
        let view = self.machine_view_by_host(host)?;
        let store = &view.read(cx).store;
        (store.workspace_instance() == Some(search.instance.as_str())
            && hosts::embedded_link(store) == crate::machines::Link::Online)
            .then_some(view)
    }

    fn receive_remote_messages(
        &mut self,
        host: &str,
        query: String,
        reply: Option<Reply>,
        cx: &mut Context<Self>,
    ) {
        if !self.search.is_open() || self.search_query(cx) != query {
            return;
        }
        let state = match reply {
            Some(Reply::MessageMatches { messages, next })
                if self.remote_search_view(host, cx).is_some() =>
            {
                State::Ready(MessagePage {
                    query,
                    hits: messages,
                    trail: Vec::new(),
                    next,
                })
            }
            _ => State::Failed,
        };
        if let Some(search) = self.search.remote_searches.get_mut(host) {
            search.state = state;
            self.pane_changed(cx);
        }
    }

    /// Every machine's matches for `query`, newest first.
    pub(super) fn remote_message_hits(&self, query: &str) -> Vec<Hit> {
        let mut hits: Vec<(i64, Hit)> = self
            .search
            .remote_searches
            .iter()
            .filter_map(|(host, search)| Some((host, search.page()?)))
            .filter(|(_, page)| page.query == query)
            .flat_map(|(host, page)| {
                page.hits.iter().map(move |hit| {
                    let row = Hit::RemoteMessage {
                        host: host.clone(),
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
        let title = self.remote_search_view(host, cx).and_then(|view| {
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
        let Some(view) = self.remote_search_view(&host, cx) else {
            if let Some(search) = self.search.remote_searches.get_mut(&host) {
                search.state = State::Failed;
                self.pane_changed(cx);
            }
            return;
        };
        let Some(page) = self
            .search
            .remote_searches
            .get(&host)
            .and_then(RemoteSearch::page)
            .filter(|p| p.query == self.search_query(cx) && p.hits.contains(&hit))
            .cloned()
        else {
            return;
        };
        self.search.hide();
        self.close_peek(cx);
        self.show_host(host, None, window, cx);
        view.update(cx, |w, cx| {
            w.open_palette(window, cx);
            // Its own palette shows this query and page, as if it had searched it there;
            // the field's observer sees nothing new and keeps them.
            let query = page.query.clone();
            w.search.observed_query = query.clone();
            w.set_query(&query, cx);
            w.search.message_result = Some(page);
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

#[cfg(all(test, feature = "visual-test"))]
mod tests {
    use super::*;
    use crate::machines::{Remote, Spec};
    use crate::workbench::tests::bench;
    use gpui::TestAppContext;

    const QUERY: &str = "samplefindtext967803test";

    // The local host finished first. Leave the other hosts' replies under test control.
    fn start(w: &mut Workbench, query: &str, window: &mut Window, cx: &mut Context<Workbench>) {
        if !w.search.is_open() {
            w.open_palette(window, cx);
        }
        w.search.observed_query = query.to_owned();
        w.set_query(query, cx);
        w.search.message_result = Some(MessagePage {
            query: query.to_owned(),
            hits: vec![],
            trail: vec![],
            next: None,
        });
        w.search_remote_messages(query, cx);
    }

    fn found(messages: Vec<MessageMatch>) -> Option<Reply> {
        Some(Reply::MessageMatches {
            messages,
            next: None,
        })
    }

    fn message() -> MessageMatch {
        MessageMatch {
            position: MessagePosition {
                at: 7,
                session: "history".into(),
                inode: 1,
                offset: 2,
                ordinal: 0,
            },
            generation: "index".into(),
            user: false,
            text: QUERY.into(),
        }
    }

    #[gpui::test]
    fn only_an_all_empty_success_allows_enter_to_launch(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let a = bench(cx, "one", Workspace::default());
        let b = bench(cx, "two", Workspace::default());
        local.update_in(cx, |w, window, cx| {
            w.hosts.views = vec![("alpha".into(), a), ("bravo".into(), b)];
            start(w, QUERY, window, cx);
            let pending = w.search.cache_key();
            w.receive_remote_messages(
                "alpha",
                QUERY.into(),
                Some(Reply::Error("failed".into())),
                cx,
            );
            let progress = w.message_search_progress().unwrap();
            assert!(progress.contains("alpha") && progress.contains(t!("聊天正文搜索失败")));
            assert!(progress.contains("bravo") && progress.contains(t!("正在搜索聊天正文…")));
            assert!(pending != w.search.cache_key());
            w.receive_remote_messages("bravo", QUERY.into(), found(vec![]), cx);
            assert!(!w.message_search_progress().unwrap().contains("bravo"));
            w.store.begin_busy(None);
            w.open_selected_hit(window, cx);
            w.end_busy();
            assert!(w.search.is_open() && w.store.next_launch().is_none());

            let next = "secondquery87654321";
            start(w, next, window, cx);
            w.receive_remote_messages("alpha", QUERY.into(), found(vec![message()]), cx);
            assert!(w.search.remote_searches["alpha"].pending());
            w.receive_remote_messages("bravo", next.into(), found(vec![]), cx);
            assert!(!w.search.no_message_matches(next));
            let last = w.search.cache_key();
            w.receive_remote_messages("alpha", next.into(), found(vec![]), cx);
            assert!(last != w.search.cache_key());
            assert!(w.message_search_progress().is_none());
            assert!(w.search.no_message_matches(next));
            assert!(!w.search.no_message_matches(QUERY));
            w.store.begin_busy(None);
            w.open_selected_hit(window, cx);
            w.end_busy();
            assert!(!w.search.is_open() && w.store.next_launch().is_some());
        });
    }

    #[gpui::test]
    fn an_empty_embedded_search_only_queues_on_the_shown_workbench(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let far = bench(cx, "other", Workspace::default());
        far.update(cx, |w, _| w.hosts.embedded = true);
        local.update_in(cx, |w, window, cx| {
            w.hosts.views.push(("far".into(), far.clone()));
            w.draw_host("far".into(), cx);
            w.store.begin_busy(None);
            w.open_search(window, cx);
            assert!(!w.search.is_open());
            far.update(cx, |shown, cx| {
                assert!(shown.search.is_open());
                start(shown, QUERY, window, cx);
                assert!(shown.search.remote_searches.is_empty());
                shown.store.begin_busy(None);
                shown.open_selected_hit(window, cx);
                shown.end_busy();
                assert!(!shown.search.is_open() && shown.store.next_launch().is_some());
            });
            w.end_busy();
            assert!(w.store.next_launch().is_none());
        });
    }

    #[gpui::test]
    fn a_route_removed_during_debounce_finishes_as_failed(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let far = bench(cx, "other", Workspace::default());
        local.update_in(cx, |w, window, cx| {
            w.hosts.views.push(("far".into(), far));
            start(w, QUERY, window, cx);
            w.hosts.views.clear();
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        local.read_with(cx, |w, _| {
            let progress = w.message_search_progress().unwrap();
            assert!(progress.contains("far") && progress.contains(t!("聊天正文搜索失败")));
            assert!(!w.search.no_message_matches(QUERY));
        });
    }

    #[gpui::test]
    fn one_search_per_instance_keeps_the_selected_alias_when_opening(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let ssh = bench(cx, "same", Workspace::default());
        let relay = bench(cx, "same", Workspace::default());
        let other = bench(cx, "other", Workspace::default());
        let loopback = bench(cx, "here", Workspace::default());
        local.update_in(cx, |w, window, cx| {
            for (host, instance, revision, view) in [
                ("ssh", "same", 4, ssh.clone()),
                ("relay", "same", 5, relay.clone()),
                ("different", "other", 5, other),
                ("loopback", "here", 1, loopback),
            ] {
                let route = Remote::fixed(Spec::new(host.into()), vec![], vec![]);
                crate::sync::lock(&route.view).snapshot = Some((instance.into(), revision));
                w.machines.push(route);
                w.hosts.views.push((host.into(), view));
            }
            w.refresh_remote_waiting();
            start(w, QUERY, window, cx);
            assert_eq!(w.search.remote_searches.len(), 2);
            assert!(w.search.remote_searches.contains_key("relay"));
            assert!(w.search.remote_searches.contains_key("different"));
            w.receive_remote_messages("relay", QUERY.into(), found(vec![message()]), cx);
            w.receive_remote_messages("different", QUERY.into(), found(vec![message()]), cx);
            assert!(!w.search.no_message_matches(QUERY));
            assert_eq!(
                w.remote_message_hits(QUERY).len(),
                2,
                "same locator on different hosts"
            );

            w.sidebar.machine_scope = Some("ssh".into());
            w.search_remote_messages(QUERY, cx);
            assert_eq!(w.search.remote_searches.len(), 2);
            assert!(!w.search.remote_searches.contains_key("relay"));
            w.receive_remote_messages("ssh", QUERY.into(), found(vec![message()]), cx);
            assert!(w.search.remote_searches["different"].pending());
            w.sidebar.machine_scope = None;
            w.machines.swap(0, 1);
            w.refresh_remote_waiting();
            w.visual_open_first_remote_hit(window, cx);
            assert_eq!(w.hosts.showing.as_deref(), Some("ssh"));
            assert!(ssh.read(cx).search.opened_message.is_some());
            assert_eq!(ssh.read(cx).visual_message_page(), Some((1, 1)));
            assert!(!relay.read(cx).search.is_open());
            assert!(!w.search.is_open());
        });
    }

    #[gpui::test]
    fn a_reused_route_cannot_open_the_old_result_on_its_replacement(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let local = bench(cx, "here", Workspace::default());
        let far = bench(cx, "old", Workspace::default());
        let replacement = bench(cx, "new", Workspace::default());
        local.update_in(cx, |w, window, cx| {
            w.hosts.views.push(("far".into(), far));
            start(w, QUERY, window, cx);
            w.receive_remote_messages("far", QUERY.into(), found(vec![message()]), cx);
            w.hosts.views[0].1 = replacement.clone();
            w.visual_open_first_remote_hit(window, cx);
            assert!(w.hosts.showing.is_none() && !replacement.read(cx).search.is_open());
            assert!(w.search.is_open() && !w.search.no_message_matches(QUERY));
            assert!(w.remote_message_hits(QUERY).is_empty());
        });
    }
}
