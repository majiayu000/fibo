//! What the palette finds for a query, and moving through and opening the hits.
use super::*;

#[cfg(all(test, feature = "visual-test"))]
mod session_tests;

fn worktree_hit(available: bool, query: Option<&SearchQuery>) -> Option<Hit> {
    (available
        && query.is_none_or(|needle| {
            needle.matches(&format!(
                "{} {}",
                not_ui!("git worktree new terminal 新建终端 独立工作区 分支"),
                t!("在新 worktree 里新建终端")
            ))
        }))
    .then_some(Hit::NewWorktree)
}

/// Only the folded session rows are stable across ↑, ↓ and Tab. Actions, tasks and
/// incoming message pages are read afresh. A weak reference tracks the same invalidation
/// as the status bar (including same-revision title updates) without retaining a snapshot.
pub(super) struct SessionSections {
    facts: std::rc::Weak<super::super::frame_facts::FrameFacts>,
    lang: fibo_core::i18n::Lang,
    query: String,
    parent: Option<String>,
    group: Option<Column>,
    shown: HashMap<&'static str, usize>,
    rows: Vec<Section>,
}

impl Workbench {
    pub(super) fn visible_sessions(&self) -> impl Iterator<Item = &AgentSession> {
        self.workspace
            .agent_sessions
            .iter()
            .map(|s| &**s)
            // A space put aside is still found: search is one way back to it.
            .filter(|s| sessions::automation_hidden_in(&self.workspace, s).is_none())
    }
    /// Every session search can show, newest first.
    pub(super) fn searchable(&self) -> Vec<&AgentSession> {
        let mut visible: Vec<_> = self.visible_sessions().collect();
        visible.sort_by_cached_key(|s| std::cmp::Reverse(self.workspace.session_updated(s)));
        visible
    }
    /// The board column a session not yet wrapped up is in (core's 没收尾, #520): the
    /// palette counts what the board's heading and the status bar count.
    fn counted_group(&self, s: &AgentSession) -> Option<Column> {
        fibo_core::status_group::unfinished_column(&self.workspace, s, now())
    }
    pub(super) fn status_counts(&self) -> Vec<(Column, &'static str, usize)> {
        super::super::board::heading::palette_counts(&self.workspace, now())
    }
    /// A group's first rows and a 「再显示」 row for the rest.
    fn section(&self, title: &'static str, note: String, mut hits: Vec<Hit>) -> Section {
        let total = hits.len();
        let limit = COLLAPSED + self.search.shown.get(title).copied().unwrap_or(0);
        if total > limit {
            hits.truncate(limit);
            hits.push(Hit::More {
                section: title,
                hidden: total - limit,
            });
        }
        Section {
            title: Some(title),
            note,
            total,
            hits,
        }
    }
    fn session_sections(&self, query: &str) -> Vec<Section> {
        let facts = std::rc::Rc::downgrade(&self.facts());
        if let Some(cached) = self.search.sessions.borrow().as_ref()
            && cached.facts.ptr_eq(&facts)
            && cached.lang == fibo_core::i18n::lang()
            && cached.query == query
            && cached.parent == self.search.branch_parent
            && cached.group == self.search.group
            && cached.shown == self.search.shown
        {
            return cached.rows.clone();
        }
        let rows = self.match_sessions(query);
        self.search.sessions.replace(Some(SessionSections {
            facts,
            lang: fibo_core::i18n::lang(),
            query: query.to_owned(),
            parent: self.search.branch_parent.clone(),
            group: self.search.group,
            shown: self.search.shown.clone(),
            rows: rows.clone(),
        }));
        rows
    }

    fn match_sessions(&self, query: &str) -> Vec<Section> {
        let visible = self.searchable();
        let session = |s: &AgentSession, quote: Option<String>| Hit::Session {
            id: s.id.clone(),
            quote,
        };
        // A path copied from the preview belongs to this host. Keep the literal
        // query for titles, IDs and first asks, even when it starts with ~/.
        let expanded = query.strip_prefix("~/").and_then(|rest| {
            let home = self.host.home().filter(|home| !home.is_empty())?;
            Some(SearchQuery::new(&format!("{home}/{rest}")))
        });
        let home_match = |s: &AgentSession| {
            expanded
                .as_ref()
                .is_some_and(|q| q.position(&s.cwd) == Some(0))
        };
        if let Some(parent) = &self.search.branch_parent {
            let needle = SearchQuery::new(query);
            let hits: Vec<_> = visible
                .into_iter()
                .filter(|s| &s.id != parent && !self.workspace.review_branches.contains_key(&s.id))
                .filter(|s| {
                    query.is_empty()
                        || home_match(s)
                        || needle.matches(&format!(
                            "{} {} {}",
                            self.session_title(s),
                            s.cli_session_id,
                            s.cwd,
                        ))
                })
                .map(|s| session(s, None))
                .collect();
            return vec![self.section(t!("选择支线会话"), hits.len().to_string(), hits)];
        }
        let mut sections = Vec::new();
        if query.is_empty() {
            let group = self.search.group;
            let at = now();
            let mut runs: Vec<(&'static str, Vec<Hit>)> = Vec::new();
            for s in visible
                .into_iter()
                .filter(|s| !self.workspace.session_quiet(s))
                .filter(|s| group.is_none() || self.counted_group(s) == group)
            {
                let title = recency(self.workspace.session_updated(s), at);
                match runs.last_mut() {
                    Some((last, hits)) if *last == title => hits.push(session(s, None)),
                    _ => runs.push((title, vec![session(s, None)])),
                }
            }
            for (title, hits) in runs {
                sections.push(self.section(title, hits.len().to_string(), hits));
            }
            return sections;
        }
        let needle = SearchQuery::new(query);
        let latest_ask = |s: &AgentSession| {
            self.workspace.content.get(&s.id).and_then(|c| {
                c.asks
                    .iter()
                    .rev()
                    .find(|q| needle.matches(&q.text))
                    .map(|q| q.text.clone())
            })
        };
        let sessions: Vec<Hit> = visible
            .iter()
            .filter(|s| {
                // The first ask stays findable after the conversation is renamed.
                let first = self
                    .workspace
                    .content
                    .get(&s.id)
                    .and_then(|c| c.asks.first().filter(|_| c.first_ask_known))
                    .map_or("", |q| q.text.as_str());
                home_match(s)
                    || needle.matches(&format!(
                        "{} {first} {} {}",
                        self.session_title(s),
                        s.cli_session_id,
                        s.cwd
                    ))
            })
            .map(|s| session(s, latest_ask(s)))
            .collect();
        if !sessions.is_empty() {
            sections.push(self.section(t!("会话"), sessions.len().to_string(), sessions));
        }
        sections
    }

    /// What the palette lists for `query` (already trimmed): actions, recent sessions by
    /// time and the todos when empty, otherwise matching sessions, quotes and todos.
    pub(super) fn search_sections(&self, query: &str) -> Vec<Section> {
        let sessions = self.session_sections(query);
        if self.search.branch_parent.is_some() {
            return sessions;
        }
        let mut sections = Vec::new();
        let worktree = self.search.worktree_space.as_ref() == Some(&self.nav.space);
        if query.is_empty() {
            let group = self.search.group;
            if group.is_none() {
                let mut actions = vec![Hit::NewSession];
                actions.extend(worktree_hit(worktree, None));
                let waiting = self.wants().0;
                if waiting > 0 {
                    actions.push(Hit::NextWaiting(waiting));
                }
                sections.push(Section {
                    title: None,
                    note: String::new(),
                    total: actions.len(),
                    hits: actions,
                });
            }
            sections.extend(sessions);
            if group.is_none() && !self.workspace.tasks.is_empty() {
                let tasks: Vec<Hit> = self
                    .workspace
                    .tasks
                    .iter()
                    .map(|t| Hit::Task(t.id.clone()))
                    .collect();
                sections.push(self.section(t!("待办"), tasks.len().to_string(), tasks));
            }
            return sections;
        }
        let needle = SearchQuery::new(query);
        let tasks: Vec<Hit> = self
            .workspace
            .tasks
            .iter()
            .filter(|t| needle.matches(&format!("{} {}", t.title, t.description)))
            .map(|t| Hit::Task(t.id.clone()))
            .collect();
        let pane = self.nav.focused.clone();
        let actions: Vec<Hit> = pane
            .map(|p| self.actions_for(&p))
            .unwrap_or_default()
            .into_iter()
            .filter(|a| needle.matches(&format!("{} {}", a.title, a.command)))
            .filter_map(|a| {
                fibo_core::action::all()
                    .iter()
                    .position(|b| std::ptr::eq(a, b))
                    .map(Hit::Action)
            })
            .collect();
        // 「视图」 or 「左栏」 lists every view; a view's own name finds it too.
        let active = self
            .hosts
            .window_preset
            .unwrap_or_else(|| self.sidebar.preset().id.as_str());
        let views: Vec<Hit> = self
            .sidebar_presets()
            .filter(|p| {
                // Chinese words always match; the current language's word too.
                let words = format!("{} {}", not_ui!("左栏 侧栏 视图"), t!("左栏视图"));
                needle.matches(&format!(
                    "{words} {} {}",
                    p.name,
                    fibo_core::i18n::say(&p.name)
                ))
            })
            .map(|p| Hit::View {
                id: p.id.clone(),
                active: p.id == active,
            })
            .collect();
        let tools: Vec<Hit> = needle
            .matches(&format!(
                "{} {}",
                not_ui!("本机诊断 诊断 卡顿 占用 CPU GPU 内存 diagnostics"),
                t!("本机诊断")
            ))
            .then_some(Hit::Diagnostics)
            .into_iter()
            .chain(
                needle
                    .matches(&format!(
                        "{} {}",
                        not_ui!("Agent Hook hooks 钩子 安装 卸载 状态不准 审批 claude"),
                        t!("安装或卸载 Agent 的 Hook")
                    ))
                    .then_some(Hit::Hooks),
            )
            .chain(self.machine_hits(query))
            .chain(self.space_hits(query))
            .collect();
        let mut commands = self.command_hits(&needle);
        commands.extend(worktree_hit(worktree, Some(&needle)));
        // Typed queries select the first row without searching just to find its index.
        if !commands.is_empty() {
            sections.push(self.section(t!("命令"), commands.len().to_string(), commands));
        }
        sections.extend(sessions);
        for (title, hits) in [
            (t!("待办"), tasks),
            (t!("动作"), actions),
            (t!("左栏视图"), views),
            (t!("工具"), tools),
        ] {
            if !hits.is_empty() {
                sections.push(self.section(title, hits.len().to_string(), hits));
            }
        }
        if let Some(page) = self
            .search
            .message_result
            .as_ref()
            .filter(|page| page.query == query && !page.hits.is_empty())
        {
            let ids: HashSet<&str> = self.visible_sessions().map(|s| s.id.as_str()).collect();
            let hits: Vec<_> = page
                .hits
                .iter()
                .filter(|hit| ids.contains(hit.position.session.as_str()))
                .cloned()
                .map(Hit::Message)
                .collect();
            if !hits.is_empty() {
                sections.push(self.section(t!("聊天正文"), hits.len().to_string(), hits));
            }
        }
        let remote = self.remote_message_hits(query);
        if !remote.is_empty() {
            let title = t!("其他电脑的聊天正文");
            sections.push(self.section(title, remote.len().to_string(), remote));
        }
        sections
    }

    pub(super) fn remote_message_request(
        &self,
        route: &str,
        query: &str,
        cx: &gpui::App,
    ) -> Option<(Entity<Self>, Request)> {
        let view = self.remote_search_view(route, cx)?;
        // The selected alias owns the request and the jump, but another online
        // alias of this same instance may already know about newer sessions.
        let instance = view.read(cx).store.workspace_instance()?;
        let latest = self
            .hosts
            .views
            .iter()
            .map(|(_, view)| view.read(cx))
            .filter(|w| {
                w.store.workspace_instance() == Some(instance)
                    && hosts::embedded_link(&w.store) == crate::machines::Link::Online
            })
            .max_by_key(|w| w.workspace.revision)?;
        let sessions = latest
            .searchable()
            .into_iter()
            .map(|s| s.id.clone())
            .collect();
        Some((
            view,
            Request::SearchMessages {
                query: query.to_owned(),
                sessions,
                before: None,
                redacted: false,
            },
        ))
    }

    pub(super) fn search_messages(&mut self, query: &str, cx: &mut Context<Self>) {
        self.search.message_search = None;
        self.search.message_result = None;
        self.search.message_failed = false;
        self.search.opened_message = None;
        self.search_remote_messages(query, cx);
        if query.is_empty() || !self.search.is_open() || self.search.branch_parent.is_some() {
            return;
        }
        self.request_message_page(query.to_owned(), Vec::new(), true, cx);
    }

    pub(super) fn turn_message_page(&mut self, older: bool, cx: &mut Context<Self>) {
        if self.search.message_search.is_some() {
            return;
        }
        let Some(page) = self.search.message_result.as_ref() else {
            return;
        };
        let mut trail = page.trail.clone();
        if older {
            let Some(next) = &page.next else {
                return;
            };
            trail.push(next.clone());
        } else if trail.pop().is_none() {
            return;
        }
        self.request_message_page(page.query.clone(), trail, false, cx);
        self.pane_changed(cx);
    }

    fn request_message_page(
        &mut self,
        query: String,
        trail: Vec<MessagePosition>,
        typing: bool,
        cx: &mut Context<Self>,
    ) {
        self.search.message_failed = false;
        self.search.message_search = Some(cx.spawn(async move |this, cx| {
            if typing {
                cx.background_executor()
                    .timer(Duration::from_millis(160))
                    .await;
            }
            let asked = this.update(cx, |this, _| {
                let sessions = this
                    .searchable()
                    .into_iter()
                    .map(|s| s.id.clone())
                    .collect();
                this.store.send(Request::SearchMessages {
                    query: query.clone(),
                    sessions,
                    before: trail.last().cloned(),
                    redacted: false,
                })
            });
            let Ok(asked) = asked else {
                return;
            };
            let reply = cx.background_executor().spawn(asked).await;
            let _ = this.update(cx, |this, cx| {
                if !this.search.is_open() || this.search_query(cx) != query {
                    return;
                }
                match reply {
                    Ok(Reply::MessageMatches { messages, next }) => {
                        this.search.message_result = Some(MessagePage {
                            query,
                            hits: messages,
                            trail,
                            next,
                        });
                        if !typing {
                            this.search.shown.remove(t!("聊天正文"));
                            this.search.index = this
                                .search_sections(&this.search_query(cx))
                                .iter()
                                .flat_map(|s| &s.hits)
                                .position(|hit| matches!(hit, Hit::Message(_)))
                                .unwrap_or(0);
                            this.search.scroll.scroll_to_item(this.search.index);
                        }
                    }
                    _ => this.search.message_failed = true,
                }
                this.search.message_search.take();
                this.pane_changed(cx);
            });
        }));
    }

    /// Where the selection starts: on the first session, so its preview shows at once;
    /// ↑ reaches 新建会话 above it.
    pub(super) fn first_recent_session_row(&self) -> usize {
        self.search_sections("")
            .iter()
            .flat_map(|s| &s.hits)
            .position(|h| matches!(h, Hit::Session { .. }))
            .unwrap_or(0)
    }
    pub(super) fn search_query(&self, cx: &gpui::App) -> String {
        self.search.field.read(cx).text.trim().to_owned()
    }
    #[cfg(feature = "visual-test")]
    pub fn visual_branch_options(&self, cx: &gpui::App) -> Vec<String> {
        self.search_sections(&self.search_query(cx))
            .into_iter()
            .flat_map(|s| s.hits)
            .filter_map(|hit| {
                let Hit::Session { id, .. } = hit else {
                    return None;
                };
                self.workspace
                    .agent_sessions
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| s.cli_session_id.clone())
            })
            .collect()
    }

    fn selected_hit(&self, cx: &gpui::App) -> Option<Hit> {
        let sections = self.search_sections(&self.search_query(cx));
        let total = sections.iter().map(|s| s.hits.len()).sum();
        displayed_hit(&sections, self.search.index, total)
            .1
            .cloned()
    }
    /// ↑ ↓ move through every row; Tab and ⇧Tab jump between groups.
    pub(super) fn search_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if self.search.opened_message.is_some() || self.search.field.read(cx).composing() {
            return;
        }
        if matches!(k.key.as_str(), "pageup" | "pagedown") {
            self.turn_message_page(k.key == "pagedown", cx);
            cx.stop_propagation();
            return;
        }
        if !matches!(k.key.as_str(), "up" | "down" | "tab") {
            return;
        }
        // Recency and the available actions can change between painting and this key.
        let sizes: Vec<_> = self
            .search_sections(&self.search_query(cx))
            .iter()
            .map(|s| s.hits.len())
            .collect();
        let len = sizes.iter().sum();
        self.search.index = match k.key.as_str() {
            "up" => step(self.search.index, len, -1),
            "down" => step(self.search.index, len, 1),
            "tab" => section_jump(&sizes, self.search.index, k.modifiers.shift),
            _ => return,
        };
        self.search.scroll.scroll_to_item(self.search.index);
        cx.stop_propagation();
        cx.notify();
    }
    pub(super) fn open_hit(&mut self, hit: Hit, window: &mut Window, cx: &mut Context<Self>) {
        // 「再显示」 unfolds in place; the palette stays open on the same row.
        if let Hit::More { section, .. } = hit {
            *self.search.shown.entry(section).or_default() += MORE_STEP;
            cx.notify();
            return;
        }
        if let Some(parent) = self.search.branch_parent.clone() {
            if let Hit::Session { id, .. } = hit {
                self.close_search(cx);
                self.edit(
                    Edit::ReviewBranch {
                        parent,
                        child: id,
                        attach: true,
                    },
                    cx,
                );
            }
            return;
        }
        if !matches!(&hit, Hit::Message(_) | Hit::RemoteMessage { .. }) {
            self.search.hide();
        }
        match hit {
            Hit::NewSession => self.launch(false, None, cx),
            Hit::NewWorktree => self.new_worktree(window.modifiers().shift, window, cx),
            Hit::NextWaiting(_) => self.next_waiting(window, cx),
            Hit::View { id, .. } => self.choose_sidebar_preset(&id, cx),
            Hit::Machine(index) => self.switch_machine_quiet(index, cx),
            Hit::Space(id) => self.switch_space_quiet(&id, cx),
            Hit::Diagnostics => self.show_diagnostics(window, cx),
            Hit::Hooks => self.show_settings_page(settings::Page::General, window, cx),
            Hit::Settings(page) => self.show_settings_page(page, window, cx),
            Hit::Command(action) => {
                self.shortcut(action, window, cx);
            }
            Hit::Action(i) => {
                if let (Some(action), Some(pane)) =
                    (fibo_core::action::all().get(i), self.nav.focused.clone())
                {
                    self.run_action(&pane, action, cx);
                }
            }
            Hit::Message(hit) => {
                self.open_search_message(hit, cx);
                return;
            }
            Hit::RemoteMessage {
                host,
                instance,
                hit,
            } => {
                self.open_remote_message(host, &instance, hit, window, cx);
                return;
            }
            Hit::Session { id, .. } => {
                if let Some(s) = self.workspace.agent_sessions.iter().find(|s| s.id == id) {
                    let s = s.clone();
                    let space = self.workspace.session_space(&s).map(str::to_owned);
                    self.close_peek(cx);
                    self.leave_host(cx);
                    self.reveal_machine(None, space.as_deref());
                    self.open_session(&s, window, cx);
                }
            }
            Hit::Task(id) => {
                if let Some(task) = self.workspace.tasks.iter().find(|t| t.id == id) {
                    self.nav.space = task.space.clone();
                    self.go(Navigate::SearchTask(id), cx);
                }
            }
            Hit::More { .. } => {}
        }
        self.nav.pending_focus = true;
        cx.notify();
    }
    /// ↵ opens the selected row; with nothing found it starts a session, as the empty
    /// result's button says.
    pub(super) fn open_selected_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.opened_message.is_some() {
            return;
        }
        match self.selected_hit(cx) {
            Some(hit) => self.open_hit(hit, window, cx),
            None if self.can_launch_from_empty(&self.search_query(cx)) => {
                self.open_hit(Hit::NewSession, window, cx)
            }
            None => {}
        }
    }
    pub(in crate::workbench) fn set_query(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search.field.update(cx, |f, cx| {
            f.set_text(text);
            cx.notify();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_command_is_available_by_name_and_on_an_empty_git_palette_only() {
        for (git, expected) in [(true, Some(Hit::NewWorktree)), (false, None)] {
            assert_eq!(worktree_hit(git, None), expected);
            for term in ["worktree", "Git", "独立工作区", "new terminal"] {
                assert_eq!(worktree_hit(git, Some(&SearchQuery::new(term))), expected);
            }
            assert_eq!(
                worktree_hit(git, Some(&SearchQuery::new("diagnostics"))),
                None
            );
        }
    }

    #[test]
    fn displayed_hit_remains_selectable_after_search_results_shrink() {
        let mut sections = [Section {
            title: None,
            note: String::new(),
            total: 3,
            hits: vec![
                Hit::Task("first".into()),
                Hit::Task("second".into()),
                Hit::More {
                    section: "tasks",
                    hidden: 1,
                },
            ],
        }];
        let selected = 1;
        assert_eq!(
            displayed_hit(&sections, selected, 3),
            (1, Some(&Hit::Task("second".into())))
        );
        sections[0].hits.truncate(1);
        assert_eq!(
            displayed_hit(&sections, selected, 1),
            (0, Some(&Hit::Task("first".into())))
        );

        sections[0].hits.insert(0, Hit::Task("newer".into()));
        assert_eq!(
            displayed_hit(&sections, selected, 2),
            (1, Some(&Hit::Task("first".into())))
        );
        sections[0].hits.swap(0, 1);
        assert_eq!(
            displayed_hit(&sections, selected, 2),
            (1, Some(&Hit::Task("newer".into())))
        );
        assert_eq!(displayed_hit(&[], selected, 0), (0, None));
    }
    #[cfg(feature = "visual-test")]
    #[gpui::test]
    fn palette_navigation_keeps_expansion_pages_and_snapshot_titles_current(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::workbench::tests::{bench, fixture};
        let mut w = fixture();
        let template = w.agent_sessions.pop().unwrap();
        for n in 0..COLLAPSED + 2 {
            let mut session = template.clone();
            session.id = format!("session{n}");
            session.name = format!("marker-{n}");
            w.content.insert(
                session.id.clone(),
                fibo_core::content::Content {
                    interactive: true,
                    ..Default::default()
                }
                .into(),
            );
            w.agent_sessions.push(session);
        }
        let cx = cx.add_empty_window();
        let local = bench(cx, "palette-navigation", w);
        local.update(cx, |this, cx| {
            this.set_query("marker", cx);
            let initial = this.search_sections("marker");
            assert_eq!(initial[0].hits.len(), COLLAPSED + 1);
            let title = initial[0].title.unwrap();
            let key = |key| gpui::KeyDownEvent {
                keystroke: gpui::Keystroke::parse(key).unwrap(),
                is_held: false,
                prefer_character_input: false,
            };
            this.search_key(&key("down"), cx);
            assert_eq!(this.search.index, 1);
            this.search.shown.insert(title, MORE_STEP);
            assert_eq!(this.search_sections("marker")[0].hits.len(), COLLAPSED + 2);
            // A message page can arrive while navigating the same session matches.
            this.search.message_result = Some(MessagePage {
                query: "marker".into(),
                hits: vec![MessageMatch {
                    position: MessagePosition {
                        session: "session0".into(),
                        at: 1,
                        inode: 1,
                        offset: 1,
                        ordinal: 1,
                    },
                    generation: "1".into(),
                    user: true,
                    text: "marker message".into(),
                }],
                trail: vec![],
                next: None,
            });
            this.search_key(&key("tab"), cx);
            assert_eq!(this.search.index, COLLAPSED + 2);
            let sections = this.search_sections("marker");
            assert!(matches!(&sections[1].hits[0], Hit::Message(_)));
            this.search.branch_parent = Some("session0".into());
            assert_eq!(this.search_sections("marker")[0].total, COLLAPSED + 1);
            this.search.branch_parent = None;
            assert_eq!(this.search_sections("marker")[0].total, COLLAPSED + 2);
            this.workspace.agent_sessions[0].name = "changed".into();
            this.facts.forget();
            assert_eq!(this.search_sections("marker")[0].total, COLLAPSED + 1);
            assert_eq!(this.session_sections("changed")[0].total, 1);
            this.search.hide();
            assert!(this.search.sessions.borrow().is_none());
        });
    }
}
#[cfg(all(test, feature = "visual-test"))]
#[gpui::test]
fn audit_parity_no_default_new_session_while_remote_is_pending(cx: &mut gpui::TestAppContext) {
    use crate::workbench::tests::bench;
    let cx = cx.add_empty_window();
    let local = bench(cx, "here", Workspace::default());
    let far = bench(cx, "other", Workspace::default());
    local.update_in(cx, |w, window, cx| {
        w.hosts.views.push(("far".into(), far));
        w.open_palette(window, cx);
        let query = "samplefindtext967803test";
        w.search.observed_query = query.to_owned();
        w.set_query(query, cx);
        w.search.message_result = Some(MessagePage {
            query: query.to_owned(),
            hits: vec![],
            trail: vec![],
            next: None,
        });
        w.search_remote_messages(query, cx);
        assert_eq!(w.search.remote_searches.len(), 1);
        assert!(w.search.message_search.is_none() && !w.search.message_failed);
        assert!(w.selected_hit(cx).is_none());
        w.store.begin_busy(None);
        w.open_selected_hit(window, cx);
        w.end_busy();
        let queued = w.store.next_launch().is_some();
        assert!(
            w.search.is_open() && !queued,
            "search open={}, remaining remote tasks={}, local launch queued={queued}",
            w.search.is_open(),
            w.search.remote_searches.len()
        );
    });
}
