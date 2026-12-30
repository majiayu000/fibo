//! `visual_page`: each named page set up from fixture data.
use super::*;

impl Workbench {
    pub fn visual_page(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        Self::visual_hold_landing(None);
        self.tasks.form = None;
        self.tasks.quick_task = None;
        self.tasks.picking = None;
        self.nav.task_detail = None;
        self.tasks.attaching = None;
        self.tasks.expanded.clear();
        self.overview.here = None;
        self.overview.here_more = None;
        self.search.hide();
        let overview = matches!(
            name,
            "Overview"
                | "SpaceFromBoard"
                | "RemoteSpaceFromBoard"
                | "OverviewEnd"
                | "OverviewList"
                | "RemoteHistory"
                | "RemoteSpaceGit"
                | "Closed"
                | "BoardDrawer"
                | "BoardDueMissed"
                | "BoardPassOn"
                | "CiFixBlocked"
                | "CiFixDrawer"
                | "CiFixPreview"
                | "CiFixSend"
                | "BoardAccept"
                | "BoardRefuse"
                | "BoardDrag"
                | "BoardRefuseDrag"
                | "Manager"
                | "ManagerLight"
                | "ManagerStep"
                | "ManagerPick"
                | "ManagerSheet"
                | "ManagerTaking"
                | "ManagerStuck"
                | "ManagerAnswer"
        );
        self.go(Navigate::Fixture(overview), cx);
        self.overview.manager.on = false;
        self.overview.drawer = None;
        self.leave_ci_fix(cx);
        self.overview.toast = None;
        self.overview.closed_only = name == "Closed";
        // 鸟瞰's list page, as 「稍后再看与已结束」 opens it.
        self.overview.show_closed =
            matches!(name, "OverviewList" | "RemoteHistory" | "RemoteSpaceGit");
        self.nav.zoomed = None;
        self.nav.space = "s0".into();
        self.nav.tab = Some(
            match name {
                "TodoStart" | "UnboundAgent" | "UnboundAgentMenu" | "UnboundAgentConfirm" => {
                    "start"
                }
                // No tab of the fixture's: the empty tab's 在这里开始 and its Agent links.
                "EmptyTab" => "visual-empty-tab",
                _ => "feedback",
            }
            .into(),
        );
        self.overview.show_running = false;
        self.statusbar = None;
        // `MainSpace` narrows 会话优先 to the sample's 工作空间, as a click on its chip does.
        self.sidebar.space_filter = (name == "MainSpace").then(|| SpaceFilter::local("s0".into()));
        self.sync_panes(cx);
        if std::env::var("MOORING_FIXTURE_CHILD_ADAPTERS").as_deref() == Ok("workflows") {
            for (id, c) in &self.workspace.content {
                if c.subagents.iter().any(|s| s.workflow.is_some()) {
                    self.layout.subagents_toggled.insert(id.clone(), true);
                    for s in &c.subagents {
                        self.layout.workflows_open.insert(format!("{id}:{}", s.id));
                    }
                }
            }
        }
        match name {
            "SpaceFromBoard" => self.new_space_on(None, cx),
            "RemoteSpaceFromBoard" => {
                self.visual_remote_history(true, window, cx);
                self.visual_choose_preset("machine-rail", cx);
                self.set_machine_scope(Some("studio".into()));
                let view = self.machine_view_by_host("studio").unwrap();
                cx.observe(&view, |_, _, cx| cx.notify()).detach();
                self.visual_begin_add_machine_space(
                    self.machine_index("studio").unwrap(),
                    window,
                    cx,
                );
            }
            // The status bar's 工作中 popover beside the sidebar: one session, one color.
            "StatusSessions" => self.statusbar = Some(super::statusbar::StatusPop::Sessions),
            // 额度's popover, with MOORING_FIXTURE_QUOTA_SPARE a week about to go unused.
            "StatusQuota" => self.statusbar = Some(super::statusbar::StatusPop::Quota),
            // Main is the window as it opens (docs/ui-v3/v3-4.png); 看进度's card has its own.
            "Main" | "MainSpace" | "UnboundAgent" | "EmptyTab" => {}
            // MOORING_FIXTURE_IMAGE_PROMPT=1 MOORING_FIXTURE_CODEX_LIMIT=1
            "CompleteError" => {
                assert!(matches!(self.pane_status("p0"), Some((Status::Error, _))));
                self.visual_complete("p0", cx);
            }
            // The turn bar still shows the last conversation after Codex returned to zsh.
            "CompleteHistory" => {
                assert!(self.current_agent("p1").is_none());
                assert!(matches!(self.pane_status("p1"), Some((Status::Review, _))));
                let session = self.pane_session("p1").unwrap();
                let shown = ShownSession::capture(&self.workspace, session);
                self.complete_pane("p1".into(), &shown, cx);
            }
            // 标记完成 on it, in its menu; asked for real, the fixture's screen names no
            // conversation, so the host's answer opens the close-only confirmation.
            "UnboundAgentMenu" => {
                self.layout.menu = Some(self.pane_menu(
                    "pstart",
                    gpui::point(px(T::WINDOW_WIDTH / 2.), px(T::TOP * 3.)),
                    None,
                ))
            }
            "UnboundAgentConfirm" => {
                self.layout.menu = None;
                self.complete_unbound("pstart".into(), cx)
            }
            // In the split, typing in p0, a click on p2's sidebar row: where it landed.
            "FocusJump" => {
                // Its ring as it shows 150 ms after the click, in every frame drawn.
                Self::visual_hold_landing(Some(150));
                self.nav.focused = Some("p0".into());
                let row = self.workspace.agent_sessions.iter();
                let row = row.into_iter().find(|s| s.cli_session_id == "visual-2");
                if let Some(s) = row.cloned() {
                    self.click_row(None, &s, None, window, cx);
                }
            }
            "HereClickOut" => {
                self.overview.here = self.workspace.current_agent("p0").map(|s| s.id.clone())
            }
            // The sidebar with the space's todos unfolded above its sessions.
            "SidebarTodos" => self.tasks.todos_open = true,
            // MOORING_FIXTURE_STEPS: 总管, and the words of one of its steps.
            "Manager" => self.visual_manager(None, cx),
            "ManagerLight" => {
                let _ = crate::ui::appearance::set_mode(crate::ui::appearance::Mode::Light, cx);
                self.visual_manager(Some(("steps1", "节点尺寸")), cx);
            }
            "ManagerStep" => self.visual_manager(Some(("steps1", "节点尺寸")), cx),
            // MOORING_FIXTURE_MANAGER with it: 换人, from who to how it stops.
            "ManagerPick" | "ManagerSheet" | "ManagerTaking" | "ManagerStuck" | "ManagerAnswer" => {
                self.visual_handover(name, cx)
            }
            // The board: a card's drawer, an accepted drop with 撤销, a refused one.
            "BoardDrawer" => {
                use super::board::Column;
                self.overview.drawer = self
                    .column_sessions(Column::Needs, now())
                    .first()
                    .map(|s| s.id.clone());
            }
            // The drawer of the session whose pull request has failed checks, and its preview.
            "CiFixBlocked" => self.visual_ci_fix(super::ci_fix::Shot::Blocked, cx),
            "CiFixDrawer" => self.visual_ci_fix(super::ci_fix::Shot::Offered, cx),
            "CiFixPreview" => self.visual_ci_fix(super::ci_fix::Shot::Preview, cx),
            "CiFixSend" => self.visual_ci_fix(super::ci_fix::Shot::Sent, cx),
            "BoardAccept" | "BoardRefuse" => {
                use super::board::Column;
                let from = if name == "BoardAccept" {
                    Column::Review
                } else {
                    Column::Needs
                };
                let card = self.column_sessions(from, now()).first().map(|s| {
                    super::board_drawer::DraggedCard::local(self, s, self.session_title(s), from)
                });
                if let Some(card) = card {
                    self.drop_card(&card, Column::Done, cx);
                }
            }
            // The card open on the focused waiting pane; the harness then types a key.
            "HereTyped" => {
                self.overview.here = self.workspace.current_agent("p0").map(|s| s.id.clone());
                self.nav.focused = Some("p0".into());
                if let Some(pane) = self.layout.panes.get("p0") {
                    window.focus(&pane.focus_handle(cx), cx);
                }
            }
            // The close dialog over a waiting Agent, and over one whose turn is under way.
            // The top bar's entry for an older host, and its restart dialog.
            "RestartHost" => {
                let host = crate::lifecycle::visual_stale_host();
                self.layout.confirm_close = Some(Closing::Host(host));
            }
            "CloseIdle" | "CloseWorking" => {
                if name == "CloseWorking"
                    && let Some(s) = self.workspace.current_agent("p0").map(|s| s.id.clone())
                    && let Some(c) = self
                        .workspace
                        .content
                        .get_mut(&s)
                        .map(std::sync::Arc::make_mut)
                {
                    c.turn = fibo_core::content::Turn::Running;
                }
                self.layout.confirm_close = Some(Closing::Pane("p0".into()));
            }
            // An Agent reply in Markdown, as the pane header shows it.
            "Markdown" => {
                for c in self
                    .workspace
                    .content
                    .values_mut()
                    .map(std::sync::Arc::make_mut)
                {
                    if c.turn == fibo_core::content::Turn::Completed {
                        c.last_reply =
                            "**建议都接收**，见 `a.rs`\n\n| 投稿 | 建议处理 |\n|---|---|\n| 3 | 接收 |"
                                .into();
                    }
                }
            }
            "SelectHint" => {
                if let Some(pane) = self.layout.panes.get("p0") {
                    pane.update(cx, |p, cx| p.visual_select_hint(cx));
                }
            }
            "HereMore" => {
                self.overview.here = self.workspace.current_agent("p0").map(|s| s.id.clone());
                self.overview.here_more = self.shown_pane("p0");
            }
            // The filled form, the line being written last; the login shell's answer is
            // fixed so the run does not depend on what this machine has installed.
            "TodoNew" | "TodoNewBare" | "TodoNewChecks" => {
                let all: HashSet<String> = Agent::all()
                    .into_iter()
                    .map(|a| a.executable().to_owned())
                    .collect();
                self.tasks.found = Some(all.clone());
                self.show_form(FormKind::Task, window, cx);
                let mut task = self
                    .workspace
                    .tasks
                    .iter()
                    .find(|t| t.id == "task0")
                    .cloned()
                    .unwrap();
                match name {
                    "TodoNewBare" => task.acceptance.clear(),
                    // Every check at once: no title after a save, a repeated line, a space
                    // whose folder is gone and an Agent the shell cannot find.
                    "TodoNewChecks" => {
                        task.title.clear();
                        let repeat = task.acceptance[1].description.clone();
                        task.acceptance.push(AcceptanceCriterion {
                            id: "repeat".into(),
                            description: repeat,
                            evidence: vec![],
                        });
                        if let Some(gone) = self
                            .workspace
                            .spaces
                            .iter()
                            .find(|s| !Path::new(&s.cwd).is_dir())
                        {
                            task.space = gone.id.clone();
                        }
                        if let Some(missing) = Agent::all().into_iter().last() {
                            task.agent = missing;
                            self.tasks.found = Some(
                                all.into_iter()
                                    .filter(|e| e != missing.executable())
                                    .collect(),
                            );
                        }
                    }
                    _ => (),
                }
                self.fill_task_form(&task, window, cx);
                if let Some(form) = &mut self.tasks.form {
                    form.tried = name == "TodoNewChecks";
                    if let Some(last) = form.criteria.last() {
                        window.focus(&last.field.focus_handle(cx), cx);
                    }
                }
            }
            "TodoDetail" | "TodoDetailAttach" | "TodoDetailFull" => {
                self.visual_attach_evidence(name == "TodoDetailFull", cx);
                self.nav.task_detail = Some("task0".into());
                if name == "TodoDetailAttach" {
                    self.tasks.attaching = self
                        .workspace
                        .tasks
                        .iter()
                        .find(|t| t.id == "task0")
                        .and_then(|t| t.acceptance.get(1))
                        .map(|c| c.id.clone());
                }
            }
            // 标记完成 on a session tied to a todo: the offer over the main area.
            "TodoOffer" => {
                let session = (self.workspace.agent_sessions.iter())
                    .find(|s| s.task.as_deref() == Some("task0"))
                    .map(|s| s.id.clone());
                if let Some(session) = session {
                    self.offer_session_todos(&session, cx);
                }
            }
            // A todo settled without criteria or sessions.
            "TodoDetailDone" => {
                self.edit(
                    Edit::SetTaskOutcome {
                        seen: None,
                        id: "task2".into(),
                        outcome: Outcome::Completed,
                    },
                    cx,
                );
                self.nav.task_detail = Some("task2".into());
            }
            // 交给另一个 Agent: what it would be told, in the drawer.
            "BoardPassOn" => self.visual_pass_on(cx),
            // 到期自动开工: to pick, ticked, and missed (in the detail and on the card).
            "TodoDue" | "TodoDueOn" | "TodoDueMissed" | "BoardDueMissed" => {
                self.visual_due_start(name);
                if name != "BoardDueMissed" {
                    self.nav.task_detail = Some("task2".into());
                }
            }
            "TodoStart" => {
                let text = self
                    .workspace
                    .tasks
                    .iter()
                    .find(|t| t.id == "task1")
                    .unwrap()
                    .prompt();
                let agent = self
                    .workspace
                    .tasks
                    .iter()
                    .find(|t| t.id == "task1")
                    .unwrap()
                    .agent;
                self.layout.panes["pstart"].update(cx, |pane, cx| {
                    pane.start_agent(Some(agent), agent.command(), Some(text), false, None, cx)
                });
            }
            "Cleanup" | "CleanupOpen" => {
                let queue = self
                    .workspace
                    .agent_sessions
                    .iter()
                    .filter(|s| status_of(&self.workspace, s) == Status::Stale)
                    .map(|s| s.id.clone())
                    .collect();
                self.start_cleanup(queue, cx);
                assert!(!self.overview.cleanup.is_empty());
                // 逐个清理 under way, a click on p2's sidebar row, which it does not hold
                // (#614): where it landed, its ring as FocusJump holds it.
                if name == "CleanupOpen" {
                    Self::visual_hold_landing(Some(150));
                    let row = self.workspace.agent_sessions.iter();
                    let row = row.into_iter().find(|s| s.cli_session_id == "visual-2");
                    let s = row.cloned().expect("visual-2's session");
                    assert!(!self.overview.cleanup.contains(&s.id));
                    self.click_row(None, &s, None, window, cx);
                }
            }
            // 逐个验收 on the finished turns waiting for a word.
            "Review" => {
                self.start_review(now(), cx);
                assert!(!self.overview.cleanup.is_empty());
            }
            "QuickTask" => {
                self.show_quick_task(window, cx);
                if let Some((field, _)) = &self.tasks.quick_task {
                    field.update(cx, |f, cx| {
                        f.set_text("给离线模式补一组断网回归测试");
                        cx.notify();
                    });
                }
            }
            "ScreenWait" => {
                self.overview.here = self.workspace.current_agent("p1").map(|s| s.id.clone())
            }
            "StartPick" => self.tasks.picking = Some(("task2".into(), false)),
            // The logo's menu, then the menu after choosing the mascot from it.
            "IconMenu" => {
                self.layout.icon_menu = Some(gpui::point(px(T::TRAFFIC_LIGHT_INSET), px(T::TOP)))
            }
            "IconMascot" => {
                layout::choose_icon(AppIcon::Mascot, cx);
                self.layout.icon_menu = Some(gpui::point(px(T::TRAFFIC_LIGHT_INSET), px(T::TOP)));
            }
            // The left column's presets, set in memory so the evidence run writes no choice.
            "SidebarDirectory" | "SidebarRail" | "SidebarWasm" | "SidebarWasmOpen"
            | "SidebarWasmClosed" | "SidebarViewMenu" => {
                self.sidebar.preset = match name {
                    "SidebarDirectory" => "directory",
                    // The example WebAssembly plugin, installed into the scratch config.
                    "SidebarWasm" | "SidebarWasmOpen" | "SidebarWasmClosed" => "wasm-status",
                    _ => "recent",
                }
                .into();
                self.sidebar.collapsed = name == "SidebarRail";
                self.sidebar.toggled.clear();
                // The ≑ beside 会话 with its menu open, as a click on it leaves it.
                self.sidebar.view_menu = (name == "SidebarViewMenu")
                    .then(|| gpui::point(px(T::SIDEBAR - 24.), px(T::TOP + 170.)));
                if name == "SidebarWasmOpen" || name == "SidebarWasmClosed" {
                    for section in ["rest", "closed"] {
                        self.sidebar
                            .toggled
                            .insert(format!("wasm:wasm-status:{section}"), true);
                    }
                }
                // Closes the tab's last pane, a finished Agent, so the plugin has a closed
                // session to place. Run it last: the fixture keeps the pane closed.
                if name == "SidebarWasmClosed"
                    && let Some(last) = self.workspace.tab_terminals("feedback").pop()
                {
                    self.close_now(Closing::Pane(last), cx);
                }
            }
            // The two looks, set in memory so the evidence run writes no choice.
            "StyleStandard" | "StyleTerminal" => {
                use crate::ui::style::Style;
                cx.set_global(if name == "StyleTerminal" {
                    Style::Terminal
                } else {
                    Style::Standard
                });
                self.nav.focused = Some("p0".into());
            }
            "PaneMenu" => {
                self.nav.focused = Some("p0".into());
                self.layout.menu = Some(self.pane_menu(
                    "p0",
                    gpui::point(px(T::WINDOW_WIDTH / 2.), px(T::TOP * 3.)),
                    None,
                ));
            }
            // Runs the first action a real pane offers, as a click in its menu would.
            "ActionRun" => {
                let target = self.workspace.tabs.iter().find_map(|tab| {
                    let id = self.workspace.tab_terminals(&tab.id).first()?.clone();
                    Some((tab.space.clone(), tab.id.clone(), id))
                });
                if let Some((space, tab, terminal)) = target {
                    self.nav.space = space;
                    self.nav.tab = Some(tab);
                    self.nav.focused = Some(terminal.clone());
                    self.sync_panes(cx);
                    if let Some(action) = self.actions_for(&terminal).first().copied() {
                        self.run_action(&terminal, action, cx);
                    }
                }
            }
            // The palette empty, narrowed to 要你处理, with a query, and with one that finds
            // nothing but whose halves do.
            "SearchEmpty" | "SearchGroup" | "Search" | "SearchNone" => {
                self.nav.focused = Some("p0".into());
                self.open_search(window, cx);
                if name == "SearchGroup" {
                    self.search
                        .pick_group(Some(fibo_core::status_group::Column::Needs));
                }
                if name == "Search" || name == "SearchNone" {
                    let query = match name {
                        "SearchNone" => "反馈报销".into(),
                        _ => {
                            std::env::var("MOORING_SEARCH_QUERY").unwrap_or_else(|_| "反馈".into())
                        }
                    };
                    self.search.field().update(cx, |f, cx| {
                        f.set_text(&query);
                        cx.notify();
                    });
                }
            }
            "Closed" => self.visual_close_two_sessions(),
            // 按机器 with one of this Mac's spaces picked, then 本机 folded: the list under
            // the folded heading stays empty, with no 「这个空间还没有会话」 note.
            "MainSpaceFolded" => {
                self.visual_remote_history(false, window, cx);
                self.visual_choose_preset("machine-fold", cx);
                self.sidebar.space_filter = Some(SpaceFilter::local("s0".into()));
                self.visual_toggle_group("machine:local", cx);
            }
            "RemoteHistory" | "RemoteSpaceGit" => {
                self.visual_remote_history(name == "RemoteSpaceGit", window, cx);
                if name == "RemoteSpaceGit" {
                    self.visual_choose_preset("machine-rail", cx);
                    self.set_machine_scope(Some("studio".into()));
                    self.sidebar.space_filter = Some(SpaceFilter {
                        host: Some("studio".into()),
                        id: "s0".into(),
                    });
                }
            }
            // The overview's foot: the folded groups below the cards.
            "OverviewEnd" => self.overview.scroll.scroll_to_bottom(),
            "Overview" | "OverviewList" | "Menubar" | "BoardDrag" | "BoardRefuseDrag" => (),
            // `Settings-{General|Look|Terminal|Keys|Notifications|Phones|Plugins|About}`: the
            // settings window open on that page (MOORING_LANG=en for its English).
            settings if settings.starts_with("Settings-") => {
                use super::settings::Page;
                let page = match &settings["Settings-".len()..] {
                    "Look" => Page::Look,
                    "Terminal" => Page::Terminal,
                    "Keys" => Page::Keys,
                    "Notifications" => Page::Notifications,
                    "Phones" => Page::Phones,
                    "Plugins" | "RemotePlugins" => Page::Plugins,
                    "About" => Page::About,
                    _ => Page::General,
                };
                // A fixture can change which computer owns the panel between captures.
                if page == Page::Plugins && self.settings.is_some() {
                    self.close_settings(cx);
                }
                self.show_settings_page(page, window, cx);
                if settings == "Settings-RemotePlugins" {
                    self.visual_remote_plugins(cx);
                }
                // MOORING_SETTINGS_QUERY: typed into its search, for a card below the fold.
                if let Ok(query) = std::env::var("MOORING_SETTINGS_QUERY") {
                    self.visual_settings_query(cx).update(cx, |f, cx| {
                        f.set_text(&query);
                        cx.notify();
                    });
                }
            }
            // `SidebarUnlinked-{all|s0|s1}-{today}{older}-{none|codex|claude}-{recent|directory}`:
            // the terminals `MOORING_FIXTURE_UNLINKED` starts, under each fold (`o` open, `f`
            // folded) and selection; `s1` holds none of them.
            unlinked if unlinked.starts_with("SidebarUnlinked-") => {
                let parts: Vec<&str> = unlinked.split('-').collect();
                let (scope, folds, selected) = (parts[1], parts[2].as_bytes(), parts[3]);
                self.sidebar.preset = parts[4].into();
                self.sidebar.collapsed = false;
                self.sidebar.space_filter =
                    (scope != "all").then(|| SpaceFilter::local(scope.to_owned()));
                self.sidebar.toggled.clear();
                for (key, fold) in [("recent:today", folds[0]), ("recent:older", folds[1])] {
                    self.sidebar.toggled.insert(key.into(), fold == b'o');
                }
                self.nav.focused = Some(if selected == "none" {
                    "p0".to_owned()
                } else {
                    self.nav.tab = Some("unlinked".into());
                    format!("punlinked-{selected}")
                });
                self.sync_panes(cx);
            }
            // `Dense-{directory|wasm|first}-{standard|terminal}-{light|dark}[-open|-fold|-menu|-bg|-peek|-pop|-sub|-many|-manyall|-twins]`:
            // the denser presets over sessions shaped like sidebar-density.html's; `-bg`
            // stops the second running turn while a sub-agent of it still runs; `-pop` opens
            // the status bar's 工作中 popover beside the column.
            dense if dense.starts_with("Dense-") => {
                use crate::ui::{appearance::Mode, style::Style};
                let parts: Vec<&str> = dense.split('-').collect();
                self.visual_dense_fixture();
                self.sidebar.preset = match parts[1] {
                    "wasm" => "wasm-status",
                    // 会话优先, the built-in default.
                    "first" => "recent",
                    other => other,
                }
                .into();
                self.sidebar.collapsed = false;
                self.sidebar.toggled.clear();
                self.visual_spread_spaces(parts.get(4).copied());
                self.visual_bare_space(parts.get(4).copied());
                self.visual_unknown_state(parts.get(4).copied(), window, cx);
                self.visual_crowded(parts.get(4).copied());
                self.visual_twins(parts.get(4).copied());
                if parts.get(4) == Some(&"open") {
                    for key in ["status:rest", "wasm:wasm-status:rest"] {
                        self.sidebar.toggled.insert(key.into(), true);
                    }
                }
                // `-fold`: 会话优先 with 要你处理 and 今天 folded to their headings.
                if parts.get(4) == Some(&"fold") {
                    for key in ["recent:need", "recent:today"] {
                        self.sidebar.toggled.insert(key.into(), false);
                    }
                }
                cx.set_global(if parts[2] == "terminal" {
                    Style::Terminal
                } else {
                    Style::Standard
                });
                let _ = crate::ui::appearance::set_mode(
                    if parts[3] == "dark" {
                        Mode::Dark
                    } else {
                        Mode::Light
                    },
                    cx,
                );
                // `-done`: the ✓ row unfolded, as a click on it leaves it.
                self.layout.done_open =
                    (parts.get(4) == Some(&"done")).then(|| "dense-s6".to_owned());
                // `-shell`: the same turn ended with only a server left in a background
                // shell: 等你验收, with a note of what is left running.
                let shell = parts.get(4) == Some(&"shell");
                if (parts.get(4) == Some(&"bg") || shell)
                    && let Some(c) = self
                        .workspace
                        .content
                        .values_mut()
                        .map(std::sync::Arc::make_mut)
                        .find(|c| c.title == "标签命名依旧有问题")
                {
                    c.turn = fibo_core::content::Turn::Completed;
                    c.completed_claim = false;
                    c.background = Some(fibo_core::content::Background {
                        agents: u32::from(!shell),
                        shells: u32::from(shell),
                        ..Default::default()
                    });
                    c.shells = if shell {
                        vec![fibo_core::content::ShellTask {
                            id: "server".into(),
                            port: Some(5569),
                            ..Default::default()
                        }]
                    } else {
                        vec![]
                    };
                }
                if let Some(v @ ("sub" | "many" | "manyall" | "marks")) = parts.get(4).copied() {
                    self.sample_subagents(v);
                }
                self.nav.focused = Some(
                    match parts.get(4) {
                        Some(&"bare") => "dense-bare",
                        Some(&"crowded") => "crowd-t0",
                        _ => "dense-t2",
                    }
                    .into(),
                );
                // `-peek`: the first session floats over the focused one.
                self.peek = (parts.get(4) == Some(&"peek")).then(|| {
                    let pane = cx.new(|cx| {
                        let mut pane = Pane::new(self.store.socket(), "dense-t0", false, cx);
                        pane.peek = true;
                        pane
                    });
                    super::peek::Peek {
                        terminal: "dense-t0".into(),
                        session: "dense-s0".into(),
                        pane,
                        answering: false,
                        note: None,
                        confirm_end: false,
                        remote: None,
                    }
                });
                self.layout.space_menu = (parts.get(4) == Some(&"menu")).then(|| {
                    (
                        SpaceFilter::local("s0".into()),
                        gpui::point(px(T::S20), px(T::TOP * 2.)),
                    )
                });
                self.layout.space_switch = true;
                if parts.get(4) == Some(&"pop") {
                    self.statusbar = Some(super::statusbar::StatusPop::Sessions);
                }
                if parts.get(4) == Some(&"doneclick") {
                    let session = self.visual_session_of("dense-s6");
                    self.click_row(None, &session, Some(&session.id), window, cx);
                }
            }
            _ => panic!("unknown visual page"),
        }
        cx.notify();
        window.refresh();
    }
}
