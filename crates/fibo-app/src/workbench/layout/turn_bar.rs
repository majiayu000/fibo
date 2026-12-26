//! The pane header's details: its state, clock, place and branch, and the turn bar.
use super::*;
use fibo_core::git_head::Branch;

/// A running turn's clock is redrawn once a second while one is on screen, and not at all
/// otherwise; one pending redraw serves every pane.
static TURN_TICK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const TURN_TICK_EVERY: Duration = Duration::from_secs(1);
/// Belongs to the workbench being read, including when its rows are drawn by
/// the outer window. The same path on two hosts can name different checkouts.
#[derive(Default)]
pub(in crate::workbench) struct Branches {
    known: HashMap<String, Entry>,
    pending: Vec<String>,
}

#[derive(Default)]
struct Entry {
    // No reply yet (or a failed read) is distinct from a non-Git folder.
    value: Option<Branch>,
    at: Option<std::time::Instant>,
    upstream: bool,
    loading: bool,
}
const BRANCH_TTL: Duration = Duration::from_secs(10);
const LOCAL_SPACE_TTL: Duration = Duration::from_secs(1);

fn read_branches(socket: Option<&Path>, dirs: &[String], upstream: &[bool]) -> Vec<Branch> {
    let Some(socket) = socket else {
        return fibo_core::git_head::read_status(dirs, upstream);
    };
    let ask = Request::GitBranches {
        dirs: dirs.to_vec(),
        upstream: if upstream.contains(&true) {
            upstream.to_vec()
        } else {
            Vec::new()
        },
    };
    match crate::attach::ask(socket, &ask) {
        Ok(Reply::GitBranchStatus(read)) => read,
        Ok(Reply::GitBranches(read)) => read
            .into_iter()
            .map(|name| Branch {
                name,
                upstream: None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn session_branch_label(
    session_dir: &str,
    space_dir: Option<&str>,
    branch_at: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    if space_dir == Some(session_dir) {
        return None;
    }
    let base_branch = space_dir.and_then(&branch_at);
    branch_at(session_dir).filter(|branch| base_branch.as_ref() != Some(branch))
}

impl Workbench {
    /// A pane's status as the sidebar shows it, and whether it asks for attention; a
    /// conversation already closed out and no longer live shows none.
    pub(in crate::workbench) fn pane_status(&self, id: &str) -> Option<(Status, bool)> {
        let s = self.pane_session(id)?;
        if live_terminal(&self.workspace, s).is_none() && !s.outcome.needs_review(now()) {
            return None;
        }
        Some(session_status(&self.workspace, &self.attention.unseen, s))
    }
    /// `claude · 5 分钟`, or `claude · 本轮 3:12` while a turn runs in a live terminal.
    pub(super) fn pane_meta(
        &self,
        session: Option<&AgentSession>,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let meta = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(T::S6))
            .text_size(px(T::META))
            .text_color(T::color(T::muted()))
            .font_features(T::tabular());
        let Some(s) = session else {
            return meta.child("Shell");
        };
        let content = self.workspace.content.get(&s.id);
        let started = content
            .filter(|_| live_terminal(&self.workspace, s).is_some())
            .and_then(|c| (fibo_core::content::Content::running_since)(c));
        let when = match started {
            Some(at) => {
                self.tick_turn(cx);
                t!("本轮 {v1}", v1 = turn_clock(now().saturating_sub(at)))
            }
            None => crate::model::time::short_ago(self.session_updated(s), now()),
        };
        meta.child(super::board::agent_mark(s.runtime, T::color(T::muted())))
            .child(self.host.agent_executable(s.runtime))
            .child(div().opacity(T::ZERO_OPACITY).child("·"))
            .child(when)
    }
    pub(in crate::workbench) fn tick_turn(&self, cx: &Context<Self>) {
        super::pace::wake(&TURN_TICK, TURN_TICK_EVERY, cx);
    }
    /// Another machine's card's time, read as this machine's rows read theirs: a running
    /// turn's clock while that machine is reachable, else how long ago it changed.
    pub(in crate::workbench) fn card_time(
        &self,
        card: &fibo_remote::protocol::Card,
        online: bool,
        cx: &Context<Self>,
    ) -> Option<String> {
        match card.running_since.filter(|_| online) {
            Some(at) => {
                self.tick_turn(cx);
                Some(super::turn_clock(now().saturating_sub(at)))
            }
            None => card.updated.map(|at| short_ago(at, now())),
        }
    }
    /// The cached branch for `dir`; a missing or old entry is read in the background and
    /// redraws the window only if it changed.
    pub(in crate::workbench) fn git_branch(&self, dir: &str, cx: &Context<Self>) -> Option<String> {
        self.branch_status(dir, false, cx).name
    }

    /// A space and its sessions may be drawn by the outer window. Both ask
    /// their owner, and a space upgrades a queued HEAD read in the same batch.
    pub(in crate::workbench) fn branch_status(
        &self,
        dir: &str,
        upstream: bool,
        cx: &Context<Self>,
    ) -> Branch {
        self.branch_reply(dir, upstream, cx).unwrap_or_default()
    }

    pub(in crate::workbench) fn branch_reply(
        &self,
        dir: &str,
        upstream: bool,
        cx: &Context<Self>,
    ) -> Option<Branch> {
        if dir.is_empty() {
            return Some(Branch::default());
        }
        let remote = self.host.attached() || self.hosts.embedded;
        let mut cache = self.layout.branches.borrow_mut();
        let entry = if let Some(entry) = cache.known.get_mut(dir) {
            entry
        } else {
            cache.known.entry(dir.to_owned()).or_default()
        };
        let ttl = if upstream && !remote {
            LOCAL_SPACE_TTL
        } else {
            BRANCH_TTL
        };
        if upstream && !entry.upstream {
            entry.upstream = true;
            entry.at = None;
        }
        let old = entry.value.clone();
        if entry.loading || entry.at.is_some_and(|at| at.elapsed() < ttl) {
            return old;
        }
        entry.loading = true;
        cache.pending.push(dir.to_owned());
        if cache.pending.len() > 1 {
            return old;
        }
        let branches = self.layout.branches.clone();
        let socket = remote.then(|| self.store.socket().to_owned());
        cx.spawn(async move |this, cx| {
            let dirs = std::mem::take(&mut branches.borrow_mut().pending);
            let upstream: Vec<_> = dirs
                .iter()
                .map(|d| branches.borrow().known[d].upstream)
                .collect();
            let (dirs, upstream, mut read) = cx
                .background_spawn(async move {
                    let read = read_branches(socket.as_deref(), &dirs, &upstream);
                    (dirs, upstream, read.into_iter())
                })
                .await;
            let mut cache = branches.borrow_mut();
            let mut changed = false;
            for (dir, counted) in dirs.into_iter().zip(upstream) {
                let branch = read.next();
                let Some(entry) = cache.known.get_mut(&dir) else {
                    continue;
                };
                // A space may have joined while its name alone was in flight.
                entry.loading = false;
                entry.at = (entry.upstream == counted).then(std::time::Instant::now);
                changed |= entry.at.is_none() || entry.value != branch;
                entry.value = branch;
            }
            drop(cache);
            if changed {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
        old
    }
    pub(in crate::workbench) fn sidebar_session_branch(
        &self,
        session: &AgentSession,
        space: Option<&str>,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let base = space
            .and_then(|id| self.workspace.spaces.iter().find(|s| s.id == id))
            .map(|s| s.cwd.as_str());
        session_branch_label(&session.cwd, base, |dir| self.git_branch(dir, cx)).map(|branch| {
            div()
                .flex_shrink_0()
                .max_w(px(T::SIDEBAR_BRANCH_WIDTH))
                .truncate()
                // Fibo disambiguates parallel sessions with a trailing -2, -3, …
                .text_ellipsis_middle()
                .font_family(T::mono(cx).family)
                .text_size(px(T::CHIP_SIZE))
                .text_color(T::color(T::muted()))
                .child(branch)
        })
    }
    /// The directory the pane's program is in: as the terminal reports it, else where its
    /// conversation or its terminal started.
    pub(super) fn pane_cwd(
        &self,
        id: &str,
        session: Option<&AgentSession>,
        cx: &Context<Self>,
    ) -> Option<String> {
        self.layout
            .panes
            .get(id)
            .and_then(|p| p.read(cx).cwd().map(|c| c.to_string_lossy().into_owned()))
            .or_else(|| {
                self.workspace
                    .terminals
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| self.workspace.terminal_cwd(t))
                    .filter(|c| !c.is_empty())
            })
            .or_else(|| session.map(|s| s.cwd.clone()))
            .filter(|c| !c.is_empty())
    }
    /// How long the pane's state has held, for its title: `本轮 3:12` while a turn runs in
    /// a live terminal, else the time since its last change (`34 分钟`).
    pub(super) fn pane_when(
        &self,
        session: Option<&AgentSession>,
        cx: &Context<Self>,
    ) -> Option<String> {
        let s = session?;
        let content = self.workspace.content.get(&s.id);
        let started = content
            .filter(|_| live_terminal(&self.workspace, s).is_some())
            .and_then(|c| (fibo_core::content::Content::running_since)(c));
        Some(match started {
            Some(at) => {
                self.tick_turn(cx);
                t!("本轮 {v1}", v1 = turn_clock(now().saturating_sub(at)))
            }
            None => crate::model::time::short_ago(self.session_updated(s), now()),
        })
    }
    /// The files this turn changed, from the session's own record of its edits.
    pub(in crate::workbench) fn turn_files(&self, s: &AgentSession) -> usize {
        let Some(c) = self.workspace.content.get(&s.id) else {
            return 0;
        };
        c.turn_file_count()
    }
    /// Under a pane's title while its turn waits for you to check it: `这一轮改了 3 个文件 ·
    /// 验收标准 1/3`, then 标记完成, the only solid button in the window. To say what is
    /// wrong, type in the terminal below. A part with nothing to say is left out.
    pub(super) fn turn_bar(
        &self,
        id: &str,
        s: &AgentSession,
        g: Status,
        cx: &Context<Self>,
    ) -> gpui::Div {
        // The session's own state ink, as its title's chip has it.
        let ink = g.colors().1;
        let files = self.turn_files(s);
        let task = self.workspace.pane_task(id, Some(s));
        let mut facts = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(T::S6))
            .overflow_hidden()
            .font_features(T::tabular());
        facts = facts.child(
            div()
                .flex_shrink_0()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(ink)
                .child(if files > 0 {
                    t!("这一轮改了 {files} 个文件", files)
                } else {
                    t!("这一轮做完了").to_owned()
                }),
        );
        let content = self.workspace.content.get(&s.id);
        if let Some(lines) = content.map(|c| c.turn_lines()).filter(|(a, r)| a + r > 0) {
            facts = facts.child(line_counts(lines));
        }
        if let Some(task) = task.filter(|t| !t.acceptance.is_empty()) {
            let tid = task.id.clone();
            facts = facts
                .child(div().text_color(T::color(T::muted())).child("·"))
                .child(
                    div()
                        .id(gpui::SharedString::from(format!("turn-criteria-{id}")))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .text_color(T::color(T::secondary()))
                        .hover(|d| d.text_color(T::color(T::primary())))
                        .child(t!(
                            "验收标准 {proven}/{len}",
                            proven = task.proven(),
                            len = task.acceptance.len()
                        ))
                        .tooltip(|_, cx| {
                            cx.new(|_| super::render::TextTip(t!("打开待办详情").into()))
                                .into()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.go(Navigate::Task(tid.clone()), cx);
                        })),
                );
        }
        let terminal = id.to_owned();
        let accept = ShownSession::capture(&self.workspace, s);
        let keycap = crate::keymap::keycap(cx, crate::keymap::Action::Complete);
        let open = self.turn_changes_shown(id);
        let toggle = id.to_owned();
        let shown = s.id.clone();
        // 看改动: what this turn did to its files, over the top half of the terminal.
        let changes = (files > 0).then(|| {
            button(
                gpui::SharedString::from(format!("turn-changes-{id}")),
                t!("看改动"),
            )
            .h(px(T::PANE_ACTION))
            .px(px(T::S10))
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::control()))
            .text_color(T::color(T::primary()))
            .when(open, |d| d.bg(T::color(T::selection())))
            .on_click(cx.listener(move |this, _, window, cx| {
                let session = (this.workspace.agent_sessions.iter())
                    .find(|s| s.id == shown)
                    .cloned();
                if let Some(session) = session {
                    this.toggle_changes(&toggle, &session, window, cx);
                }
            }))
        });
        let bar = div()
            .h(px(T::TURN_BAR))
            .flex_shrink_0()
            .pl(px(T::S14))
            .pr(px(T::S10))
            .flex()
            .items_center()
            .gap(px(T::S8))
            .border_b(px(T::BORDER_WIDTH))
            .border_color(T::color(T::border()))
            // A faint wash of the state's hue, as in the v3 design: the bar reads as the
            // turn's verdict, not as one more toolbar.
            .bg(g.colors().2.opacity(0.35))
            .text_size(px(T::SMALL))
            .child(facts)
            .children(changes)
            .child(super::forms::solid(
                button(
                    gpui::SharedString::from(format!("accept-pane-{id}")),
                    t!("标记完成"),
                )
                .h(px(T::PANE_ACTION))
                .px(px(T::S10))
                .when(!keycap.is_empty(), |d| {
                    d.tooltip(move |_, cx| {
                        cx.new(|_| super::render::TextTip(keycap.clone().into()))
                            .into()
                    })
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.complete_pane(terminal.clone(), &accept, cx);
                })),
            ));
        div().flex_shrink_0().flex().flex_col().child(bar)
    }
    /// `~/code/app · main`: where the pane's program is and on which branch.
    pub(super) fn pane_place(
        &self,
        id: &str,
        session: Option<&AgentSession>,
        cx: &Context<Self>,
    ) -> Option<String> {
        let cwd = self.pane_cwd(id, session, cx)?;
        Some(match self.git_branch(&cwd, cx) {
            Some(b) => format!("{} · {b}", home_relative(&self.host, &cwd)),
            None => home_relative(&self.host, &cwd),
        })
    }
    /// The title's hover card lines about the conversation: what it was asked, and where
    /// it stopped in full (the question, the error, else the latest reply's first line).
    pub(super) fn pane_story(&self, s: &AgentSession, g: Status) -> Vec<String> {
        let ask = self
            .workspace
            .content
            .get(&s.id)
            .and_then(|c| c.asks.first())
            .map(|q| {
                t!(
                    "你要它 {v1}",
                    v1 = fibo_core::content::short(q.text.trim(), 240)
                )
            });
        let at = self
            .attention_text(s, g)
            .map(|t| fibo_core::content::short(&fibo_core::content::plain_line(&t), 240))
            .or_else(|| self.row_detail(s, g).map(|detail| detail.into_text()))
            .map(|d| {
                // The sidebar's lines already say where it stands; their lead word in
                // either language is what comes before the first `{` of its key.
                let leads = [not_ui!("停在 {r}"), not_ui!("正在{d}"), not_ui!("后台")];
                if leads.iter().any(|key| {
                    let said = fibo_core::i18n::say(key);
                    [key, said].iter().any(|k| {
                        let lead = k.split('{').next().unwrap_or(k).trim_end();
                        !lead.is_empty() && d.starts_with(lead)
                    })
                }) {
                    d
                } else {
                    t!("停在 {d}", d)
                }
            });
        ask.into_iter().chain(at).collect()
    }
    /// Shown while another connection holds this pane's input: typing takes it back, and so
    /// does the button, for a program used only with the mouse.
    pub(super) fn pane_footer(&self, id: &str, takeover: String, cx: &Context<Self>) -> gpui::Div {
        div()
            .h(px(T::FOOTER))
            .flex_shrink_0()
            .px(px(T::S10))
            .flex()
            .items_center()
            .border_t(px(T::BORDER_WIDTH))
            .border_color(T::color(T::border()))
            .text_size(px(T::PANE_FOOTER_SIZE))
            .text_color(T::color(T::muted()))
            .child(div().flex_1().child(t!("当前只读 · 点一下或打字就接管")))
            .child(
                button(
                    gpui::SharedString::from(format!("takeover-{id}")),
                    t!("点击接管输入"),
                )
                .flex_shrink_0()
                .h(px(T::ICON_HEIGHT))
                .px(px(T::S6))
                .text_size(px(T::PANE_FOOTER_SIZE))
                .text_color(T::color(T::link()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let pane = cx.new(|cx| Pane::new(this.store.socket(), &takeover, true, cx));
                    window.focus(&pane.focus_handle(cx), cx);
                    Self::adopt_pane(&pane, cx);
                    this.layout.panes.insert(takeover.clone(), pane);
                    cx.notify();
                })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::session_branch_label;

    #[test]
    fn upstream_counts_and_names_come_from_one_owner_batch() {
        use fibo_core::git_head::Branch;
        use fibo_core::protocol::*;
        use fibo_platform::local;
        let dir = std::env::temp_dir().join(format!("fb-git-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/here\n").unwrap();
        let path = dir.join("s");
        let _ = std::fs::remove_file(&path);
        let listener = local::Listener::bind(&path).unwrap();
        let dirs = [dir.to_string_lossy().into_owned(), String::new()];
        let remote = Branch {
            name: Some("there".into()),
            upstream: Some((2, 1)),
        };
        let status = remote.clone();
        let worker = std::thread::spawn(move || {
            for reply in [
                Reply::GitBranchStatus(vec![status, Branch::default()]),
                Reply::GitBranches(vec![Some("there".into()), None]),
            ] {
                let mut s = listener.accept().unwrap();
                assert!(matches!(receive(&mut s).unwrap(), Request::Hello { .. }));
                send(
                    &mut s,
                    CONTROL,
                    &Reply::Hello {
                        major: MAJOR,
                        instance: "remote".into(),
                        build: Default::default(),
                    },
                )
                .unwrap();
                assert!(
                    matches!(receive(&mut s).unwrap(), Request::GitBranches {dirs, upstream} if dirs.len()==2 && upstream == [true,false])
                );
                send(&mut s, CONTROL, &reply).unwrap();
            }
        });
        let read = || super::read_branches(Some(&path), &dirs, &[true, false]);
        assert_eq!(read(), [remote.clone(), Branch::default()]);
        assert_eq!(
            read(),
            [
                Branch {
                    upstream: None,
                    ..remote
                },
                Branch::default()
            ]
        );
        worker.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 12-24: with the refreshes on a kept link, this was the one still opening a relay
    /// session every ten seconds.
    #[test]
    fn another_machine_is_asked_for_its_branches_on_one_link() {
        use fibo_core::protocol::*;
        let dir = std::env::temp_dir().join(format!("fb-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("workbench.sock");
        let _ = std::fs::remove_file(&path);
        let listener = fibo_platform::local::Listener::bind(&path).unwrap();
        std::thread::spawn(move || {
            // One link only: a second one is never greeted.
            let mut s = listener.accept().unwrap();
            assert!(matches!(receive(&mut s).unwrap(), Request::Hello { .. }));
            let hello = Reply::Hello {
                major: MAJOR,
                instance: "remote".into(),
                build: Default::default(),
            };
            send(&mut s, CONTROL, &hello).unwrap();
            while let Ok(Request::GitBranches { .. }) = receive(&mut s) {
                send(
                    &mut s,
                    CONTROL,
                    &Reply::GitBranches(vec![Some("there".into())]),
                )
                .unwrap();
            }
        });
        let dirs = ["/there".to_owned()];
        crate::attach::as_far(&path, || {
            for n in 0..3 {
                let read = super::read_branches(Some(&path), &dirs, &[false]);
                assert_eq!(read.len(), 1, "ask {n}");
                assert_eq!(read[0].name.as_deref(), Some("there"));
            }
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unreachable_host_never_shows_a_local_branch_at_the_same_path() {
        let dir = std::env::temp_dir().join(format!("branch-source-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/here\n").unwrap();
        let paths = [dir.to_string_lossy().to_string(), String::new()];
        assert_eq!(
            super::read_branches(None, &paths, &[true, true])
                .into_iter()
                .map(|b| b.name)
                .collect::<Vec<_>>(),
            [Some("here".into()), None]
        );
        assert!(
            super::read_branches(Some(&dir.join("missing.sock")), &paths, &[true, true]).is_empty()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sidebar_shows_a_session_branch_unless_the_space_already_shows_it() {
        let branch_at = |dir: &str| match dir {
            "/code/main" => Some("main".into()),
            "/code/session" | "/code/other-worktree" => Some("fibo/task".into()),
            _ => None,
        };
        for space in [None, Some(""), Some("/code"), Some("/code/main")] {
            assert_eq!(
                session_branch_label("/code/session", space, branch_at).as_deref(),
                Some("fibo/task"),
                "space directory: {space:?}"
            );
        }
        for space in [Some("/code/session"), Some("/code/other-worktree")] {
            assert_eq!(
                session_branch_label("/code/session", space, branch_at),
                None
            );
        }
        assert_eq!(session_branch_label("/code/plain", None, branch_at), None);
    }
}
#[cfg(all(test, feature = "visual-test"))]
#[gpui::test]
fn audit_parity_remembered_worktree_choice_survives_failed_lookup(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let fixture = crate::workbench::tests::fixture();
    let owner = crate::workbench::tests::bench(cx, "far", fixture);
    owner.update(cx, |w, cx| {
        w.nav.space = "space".into();
        w.hosts.embedded = true;
        w.tasks.in_worktree = true;
        let path = w.workspace.space_start_dir("space").to_owned();
        assert!(!path.is_empty());
        w.workspace.tasks.push(Task {
            id: "task".into(),
            space: "space".into(),
            title: "work".into(),
            description: String::new(),
            acceptance: vec![],
            agent: Agent::Codex,
        });
        let entry = Entry {
            value: Some(Branch {
                name: Some("main".into()),
                upstream: None,
            }),
            at: Some(std::time::Instant::now()),
            ..Default::default()
        };
        w.layout
            .branches
            .borrow_mut()
            .known
            .insert(path.clone(), entry);
        w.store.begin_busy(None);
        w.start_from_empty_tab(None, cx);
        w.end_busy();
        assert!(w.store.next_launch().unwrap().worktree.is_some());
        w.layout
            .branches
            .borrow_mut()
            .known
            .get_mut(&path)
            .unwrap()
            .at = None;
        assert_eq!(w.git_branch(&path, cx).as_deref(), Some("main"));
    });
    cx.run_until_parked();
    owner.update(cx, |w, cx| {
        let path = w.workspace.space_start_dir("space");
        assert!(!w.layout.branches.borrow().known[path].loading);
        assert!(w.git_branch(path, cx).is_none());
        assert!(w.tasks.in_worktree);
        assert!(w.worktree_wanted_for_task("task", cx));
        w.store.begin_busy(None);
        w.start_from_empty_tab(None, cx);
        w.end_busy();
        assert!(w.store.next_launch().unwrap().worktree.is_some());

        // A successful reply for a plain directory is different from no reply.
        let path = w.workspace.space_start_dir("space");
        w.layout
            .branches
            .borrow_mut()
            .known
            .get_mut(path)
            .unwrap()
            .value = Some(Branch::default());
        assert!(!w.worktree_wanted_for_task("task", cx));
        w.store.begin_busy(None);
        w.start_from_empty_tab(None, cx);
        w.end_busy();
        assert!(w.store.next_launch().unwrap().worktree.is_none());
    });
}
