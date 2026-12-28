//! The speed warning lives on the quota opener, outside its clipped list of pins.
use super::*;
use fibo_core::quota::pace::Pace;

fn change(pace: &Pace) -> String {
    let (from, to) = (pace.from, pace.to);
    t!("近 30 分钟 · 周额度已用 {from}% → {to}%", from, to)
}

impl Workbench {
    pub(super) fn pace_mark(&self, agent: Agent, pace: &Pace) -> gpui::Stateful<gpui::Div> {
        let name = self.host.agent_name(agent);
        let delta = pace.to.saturating_sub(pace.from);
        let warning = t!("{name} 周额度用得较快", name);
        div()
            .id("quota-pace")
            .debug_selector(|| "quota-pace".into())
            .flex_shrink_0()
            .text_color(Tone::Warn.ink())
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .aria_label(warning.clone())
            .child(t!("{name} 周 +{delta} 点 / 30m", name, delta))
            .tooltip(super::super::diagnostics::tip(vec![warning, change(pace)]))
    }

    pub(super) fn pace_rows(&self, pace: &Pace, cx: &Context<Self>) -> gpui::Div {
        let mut rows = div().flex().flex_col().gap(px(T::S4)).pt(px(T::S4)).child(
            div()
                .when(pace.fast(), |d| d.text_color(Tone::Warn.ink()))
                .child(change(pace)),
        );
        if pace.leaders.is_empty() {
            return rows.child(label(t!("这台电脑上没有可定位的主对话")));
        }
        rows = rows.child(label(t!("本机 Token 占比 · 不含缓存，含子线程")));
        for row in &pace.leaders {
            let id = row.session.id.clone();
            let title = self.session_title(&row.session);
            let share = format!("{:.1}%", row.tokens as f64 / pace.tokens as f64 * 100.);
            let count = row.children;
            let tokens = row.tokens;
            let action = t!("定位主对话「{title}」", title);
            rows = rows.child(
                div()
                    .id(gpui::SharedString::from(format!("quota-session-{id}")))
                    .debug_selector(|| format!("quota-session-{id}"))
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(action.clone())
                    .tooltip(super::super::diagnostics::tip(vec![
                        action,
                        t!("非缓存输入和输出合计 {tokens} Token", tokens),
                    ]))
                    .h(px(T::ROW))
                    .px(px(T::S4))
                    .flex()
                    .items_center()
                    .gap(px(T::S6))
                    .rounded(px(T::CHIP_RADIUS))
                    .cursor_pointer()
                    .hover(|d| d.bg(T::color(T::button_hover())))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .when(count > 0, |d| d.child(label(t!("{count} 个子线程", count))))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(share))
                    .child(label("›"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.locate_contributor(&id, window, cx);
                    })),
            );
        }
        rows
    }

    fn locate_contributor(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.statusbar = None;
        let session = self
            .workspace
            .agent_sessions
            .iter()
            .find(|s| s.id == id && fibo_core::status_group::shown(&self.workspace, s))
            .cloned();
        if let Some(session) = session {
            // As in the sessions popover: select an existing terminal or show the card.
            self.enter_card(&session, window, cx);
        } else {
            self.error = Some(t!("主对话已不在当前工作区").into());
            cx.notify();
        }
    }
}

#[cfg(all(test, feature = "visual-test"))]
#[gpui::test]
fn quota_pace_click_locates_the_parent_without_resuming_history(cx: &mut gpui::TestAppContext) {
    use fibo_core::content::Content;
    use fibo_core::quota::pace::ThreadUsage;
    use gpui::Modifiers;
    let mut workspace = crate::workbench::tests::fixture();
    let mut child = workspace.agent_sessions[0].clone();
    child.id = "worker".into();
    child.cli_session_id = "child-cli".into();
    child.terminal = None;
    workspace.agent_sessions.push(child);
    let at = now();
    for (id, parent, used, age) in [("history", "", 0, 1500), ("worker", "cli", 5, 120)] {
        let q = Quota {
            at: at - age,
            windows: vec![QuotaWindow {
                minutes: 10080,
                resets_at: at + 18000,
                used,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut usage = ThreadUsage::new(Some("sample"));
        usage.record(&q, 100);
        workspace.content.insert(
            id.into(),
            Content {
                interactive: parent.is_empty(),
                parent: parent.into(),
                quota: Some(q),
                recent_usage: Some(Box::new(usage)),
                ..Content::default()
            }
            .into(),
        );
    }
    cx.update(|cx| cx.set_global(QuotaPins::default()));
    let (view, cx) = cx.add_window_view(|window, cx| {
        let (tx, _) = futures::channel::mpsc::unbounded();
        let socket = std::env::temp_dir().join(format!("fibo-quota-{}.sock", id()));
        let mut store = Store::new(socket, tx);
        store.observe_instance("here");
        assert!(store.accept_workspace(Some("here"), 1, 0));
        let host = crate::attach::Host::of(store.socket());
        let search = Search::new(window, cx);
        Workbench::initial(host, store, workspace, Nav::default(), search, cx)
    });
    cx.simulate_resize(gpui::size(px(1240.), px(850.)));
    cx.run_until_parked();
    let marker = cx
        .debug_bounds("quota-pace")
        .expect("fast use even with no providers pinned");
    cx.simulate_click(marker.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("quota-session-worker").is_none());
    let parent = cx
        .debug_bounds("quota-session-history")
        .expect("one clickable parent");
    cx.simulate_click(parent.center(), Modifiers::none());
    cx.run_until_parked();
    view.read_with(cx, |w, _| {
        assert_eq!(w.statusbar, None);
        assert_eq!(w.overview.here.as_deref(), Some("history"));
        assert!(w.resuming.resumed.is_empty());
    });

    // The same row now has a running terminal. Locate it, never start a second one.
    view.update_in(cx, |w, window, cx| {
        let root = &mut w.workspace.agent_sessions[0];
        root.terminal = Some("t2".into());
        root.current = true;
        root.outcome = fibo_core::model::Outcome::Open;
        w.workspace.revision += 1;
        w.nav.focused = Some("t0".into());
        w.locate_contributor("history", window, cx);
        assert_eq!(w.nav.focused.as_deref(), Some("t2"));
        assert!(w.resuming.resumed.is_empty());
        // A delayed click on a removed row must not pick the next session in line.
        w.workspace.agent_sessions.remove(0);
        w.workspace.revision += 1;
        w.locate_contributor("history", window, cx);
        assert!(w.error.is_some());
        assert_eq!(w.nav.focused.as_deref(), Some("t2"));
        assert!(w.resuming.resumed.is_empty());
    });
}
