use super::*;

/// `line_clamp` alone stops at the last line that fits with no mark that more was cut
/// (11-06): a card's title read as complete when it wasn't.
#[test]
fn clamped_card_text_says_it_was_cut() {
    for mut text in [card_title("t"), card_quote("q")] {
        let style = text.style().text.clone();
        assert!(style.line_clamp.is_some());
        assert!(style.text_overflow.is_some());
    }
}

/// The same cut, anywhere in the window: nine more places had it after the board was fixed.
#[test]
fn every_line_clamp_has_an_ellipsis() {
    fn sources(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("source directory") {
            let path = entry.expect("source entry").path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|e| e == "rs") {
                found.push(path);
            }
        }
    }
    let mut files = vec![];
    sources(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let call = concat!(".line", "_clamp(");
    let mark = concat!(".text", "_ellipsis()");
    let mut bare = vec![];
    for file in files {
        let text = std::fs::read_to_string(&file).expect("source file");
        for (at, _) in text.match_indices(call) {
            let after = &text[at..];
            let end = after.find(".child(").unwrap_or(after.len());
            if !after[..end].contains(mark) {
                bare.push(format!("{}:{at}", file.display()));
            }
        }
    }
    assert!(bare.is_empty(), "clamped with no ellipsis: {bare:?}");
}

#[test]
fn branches_color_by_their_prefix() {
    assert_eq!(branch_hue("feat/peek"), Some(T::BRANCH_FEAT));
    assert_eq!(branch_hue("fix/timer"), branch_hue("hotfix/x"));
    assert_eq!(branch_hue("main"), None);
    assert_eq!(branch_hue("wip-thing"), None);
}

#[test]
fn a_space_keeps_its_gradient() {
    assert_eq!(mesh_index("mooring"), mesh_index("mooring"));
    let distinct: std::collections::HashSet<_> = ["a", "b", "c", "d", "e", "f", "g", "h"]
        .iter()
        .map(|s| mesh_index(s))
        .collect();
    assert!(distinct.len() > 2, "spaces spread over the palettes");
}
fn column(ids: &[&str], extra: usize) -> ColumnList {
    ColumnList {
        state: gpui::ListState::new(
            ids.len() + extra,
            gpui::ListAlignment::Top,
            px(T::CARD_ESTIMATE),
        ),
        ids: ids.iter().map(|s| s.to_string()).collect(),
        revision: 1,
    }
}
#[test]
fn session_arrival_and_removal_preserve_the_visible_session() {
    let mut list = column(&["a", "b", "c", "d"], 0);
    list.state.scroll_to(gpui::ListOffset {
        item_ix: 2,
        offset_in_item: px(T::S12),
    });
    list.sync(&["new", "a", "b", "c", "d"].map(String::from), 2);
    let top = list.state.logical_scroll_top();
    assert_eq!(list.ids[top.item_ix], "c");
    assert_eq!(top.offset_in_item, px(T::S12));
    list.sync(&["b", "c", "d"].map(String::from), 3);
    let top = list.state.logical_scroll_top();
    assert_eq!(list.ids[top.item_ix], "c");
    assert_eq!(top.offset_in_item, px(T::S12));
}
#[test]
fn content_updates_keep_the_scroll_anchor() {
    let mut list = column(&["a", "b", "c"], 0);
    list.state.scroll_to(gpui::ListOffset {
        item_ix: 1,
        offset_in_item: px(T::S8),
    });
    list.sync(&["a", "b", "c"].map(String::from), 2);
    let top = list.state.logical_scroll_top();
    assert_eq!(top.item_ix, 1);
    assert_eq!(top.offset_in_item, px(T::S8));
    assert_eq!(list.state.item_count(), 3);
}
#[test]
fn todo_add_row_survives_filtering_to_empty_and_back() {
    let mut list = column(&["a", "b"], 1);
    list.sync(&[], 2);
    assert_eq!(list.state.item_count(), 1);
    list.sync(&["c".to_string()], 3);
    assert_eq!(list.state.item_count(), 2);
    assert_eq!(list.ids, ["c"]);
}

/// 在跑's card said nothing of what the Agent was doing (#516). It says the turn's latest
/// record, as its sidebar row does; a card in another column without a question says nothing.
#[test]
fn a_running_card_says_what_its_turn_is_at() {
    use super::card::card_quote_in;
    let mut w = crate::workbench::tests::fixture();
    let s = w.agent_sessions[0].clone();
    w.content.insert(
        s.id.clone(),
        std::sync::Arc::new(crate::workbench::sessions::running_turn(
            "crates/app/src/tabs.rs",
        )),
    );
    let quote = |column| card_quote_in(&w, &s, column, false, "fix the login");
    assert_eq!(quote(Column::Running).as_deref(), Some("正在改 tabs.rs"));
    assert_eq!(quote(Column::Review), None);
    let src = include_str!("card.rs");
    assert!(
        src.contains("card_quote_in(&self.workspace, session, column, asks_you.is_some(), &title)")
    );
}

#[test]
fn mixed_columns_keep_one_order() {
    let mut keyed = vec![
        (2, 30, "local-new", ()),
        (0, 50, "remote-asks", ()),
        (2, 10, "remote-old", ()),
    ];
    order_indexed(Column::Needs, &mut keyed);
    let ids: Vec<_> = keyed.iter().map(|k| k.2).collect();
    assert_eq!(ids, ["remote-asks", "remote-old", "local-new"]);
    order_indexed(Column::Review, &mut keyed);
    let ids: Vec<_> = keyed.iter().map(|k| k.2).collect();
    assert_eq!(ids, ["remote-asks", "local-new", "remote-old"]);
}

#[test]
fn running_board_shows_progress_only_from_this_turn() {
    use super::card::running_quote;
    let mut c = crate::workbench::sessions::running_turn("worktree_form.rs");
    c.last_reply = "**已核对输入框**\n正在复测".into();
    c.progress_at = Some(115);
    let line = |c: &fibo_core::content::Content| running_quote(Some(c), "解释发生了什么");
    assert_eq!(line(&c), "正在改 worktree_form.rs");
    c.evidence[0].kind = "error".into();
    assert_eq!(line(&c), "已核对输入框 正在复测");
    c.progress_at = Some(99);
    assert_eq!(line(&c), "等待进度更新");
    c.progress_at = None;
    assert_eq!(line(&c), "等待进度更新");
    assert_eq!(running_quote(None, "title"), "等待进度更新");
}

#[test]
fn running_board_keeps_turn_order_as_output_arrives() {
    let mut w = crate::workbench::tests::fixture();
    let s = w.agent_sessions[0].clone();
    let mut c = crate::workbench::sessions::running_turn("file.rs");
    for updated in [120, 900] {
        c.updated = updated;
        w.content
            .insert(s.id.clone(), std::sync::Arc::new(c.clone()));
        let at = board_time(&w, &s, Column::Running);
        assert_eq!(at, 100);
        let mut cards = vec![
            (0, at, "local", Some(1)),
            (0, 200, "remote", None),
            (0, 100, "another", Some(0)),
        ];
        order_indexed(Column::Running, &mut cards);
        assert_eq!(
            cards.iter().map(|k| k.2).collect::<Vec<_>>(),
            ["remote", "another", "local"]
        );
        assert_eq!(cards[2].3, Some(1));
    }
}

/// 要你处理 put the one question under two finished turns that had waited longer (12-23),
/// while the sidebar and ⌘J had it first.
#[test]
fn what_blocks_an_agent_comes_first_in_needs_whichever_machine_has_it() {
    let card = |status: Option<&str>, waiting: Option<&str>| {
        order::card_tier(
            &serde_json::from_value(serde_json::json!({
                "id":"t", "space":"s", "tab":"tab", "cwd":"/", "phase":"idle",
                "status": status, "waiting": waiting,
            }))
            .unwrap(),
        )
    };
    let mut keyed = vec![
        (needs_order(Status::Review), 10, "finished", ()),
        (card(Some("review"), None), 20, "remote-finished", ()),
        (needs_order(Status::Error), 30, "failed", ()),
        (card(None, Some("?")), 40, "remote-asks", ()),
        (needs_order(Status::Waiting), 50, "asks", ()),
    ];
    order_indexed(Column::Needs, &mut keyed);
    let ids: Vec<_> = keyed.iter().map(|k| k.2).collect();
    assert_eq!(
        ids,
        [
            "remote-asks",
            "asks",
            "failed",
            "finished",
            "remote-finished"
        ]
    );
}

#[test]
fn a_terminal_name_does_not_break_a_tie_between_sessions() {
    use fibo_remote::protocol::Card;
    let terminal = |id: &str, session: &str| -> Card {
        serde_json::from_value(serde_json::json!({
            "id":id, "space":"s", "tab":"tab", "cwd":"/", "phase":"working",
            "session":session, "running_since":100, "updated":120, "status":"review",
        }))
        .unwrap()
    };
    let cards = [terminal("a", "z"), terminal("z", "a")];
    for column in [Column::Running, Column::Needs, Column::Review] {
        let mut rows = cards.each_ref().map(|card| {
            let (tier, at, session) = order::terminal_order(card, column);
            (tier, at, session, remote::remote_id(0, &card.id))
        });
        assert_eq!(rows[0].1, if column == Column::Running { 100 } else { 120 });
        order_indexed(column, &mut rows);
        assert_eq!(rows[0].2, "a");
        assert_eq!(rows[0].3, remote::remote_id(0, "z"));
    }
}

#[cfg(feature = "visual-test")]
mod parity {
    use super::*;
    use crate::machines::{Link, Remote, Spec};
    use crate::workbench::tests::bench;
    use fibo_core::{
        protocol::{HooksPrompt, RecognitionStatus},
        remote_cards,
        sample::every_state,
    };
    use gpui::{TestAppContext, VisualTestContext};

    fn with_remote(
        cx: &mut VisualTestContext,
        ws: Workspace,
        seen: RecognitionStatus,
    ) -> Entity<Workbench> {
        let machine = Remote::new(Spec::new("far".into()));
        let at = now();
        {
            let mut view = crate::sync::lock(&machine.view);
            view.link = Link::Online;
            view.snapshot = Some(("far".into(), 1));
            view.terminals = remote_cards::cards(&ws, &seen, at);
            view.board_history = remote::board_history(&ws, &view.terminals, at).into();
        }
        let far = bench(cx, "far", ws);
        far.update(cx, |w, _| {
            w.store.set_recognition(seen, w.workspace.revision)
        });
        let here = bench(cx, "here", Workspace::default());
        here.update(cx, |w, _| {
            w.machines.push(machine);
            w.hosts.views.push(("far".into(), far));
            w.refresh_remote_waiting();
        });
        here
    }

    #[gpui::test]
    fn hook_order_matches_board(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let mut ws = every_state();
        ws.agent_sessions
            .retain(|s| matches!(s.id.as_str(), "review" | "error"));
        let mut seen = RecognitionStatus::default();
        seen.terminal_hooks.insert(
            "pty-review".into(),
            HooksPrompt {
                instance: "hook".into(),
                agent: Agent::Claude,
                question: "Review hooks".into(),
            },
        );
        let here = with_remote(cx, ws, seen);
        here.update(cx, |w, cx| {
            let remote = w.remote_cards(cx, |_| {});
            assert_eq!(
                w.board_column_items(Column::Needs, &[], &remote).0,
                ["remote:0:pty-review", "remote:0:pty-error"]
            );
            let owner = w.machine_view(0).unwrap();
            let local = owner.read(cx);
            let rows: Vec<_> = local
                .workspace
                .agent_sessions
                .iter()
                .enumerate()
                .map(|(i, s)| (i, &**s))
                .collect();
            assert_eq!(
                local.board_column_items(Column::Needs, &rows, &[]).0,
                ["review", "error"]
            );
            let sessions = local.column_sessions(Column::Needs, now());
            assert_eq!(
                sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
                ["review", "error"]
            );
        });
    }

    fn active_and_history(agent: Agent) -> Workspace {
        let mut ws = every_state();
        ws.agent_sessions
            .retain(|s| matches!(s.id.as_str(), "review" | "exited"));
        for s in &mut ws.agent_sessions {
            s.runtime = agent;
            s.current = s.id == "review";
        }
        ws
    }

    #[gpui::test]
    fn agent_filter_preserves_identity(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let agent = Agent::from_key("audit-custom-x");
        let here = with_remote(cx, active_and_history(agent), Default::default());
        here.update(cx, |w, cx| {
            w.overview.agent = Some(agent);
            let mut counts = vec![];
            let rows = w.remote_cards(cx, |a| counts.push(a));
            assert_eq!(
                rows.iter().filter_map(|r| r.session()).collect::<Vec<_>>(),
                ["review", "exited"]
            );
            assert_eq!(counts, [agent, agent]);
            w.overview.agent = Some(Agent::Claude);
            assert!(w.remote_cards(cx, |_| {}).is_empty());
        });
    }

    #[gpui::test]
    fn offline_counts_exclude_copies(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let here = with_remote(cx, active_and_history(Agent::Claude), Default::default());
        here.update(cx, |w, cx| {
            for (link, count) in [
                (Link::Online, 1),
                (Link::Offline("disconnected".into()), 0),
                (Link::Online, 1),
            ] {
                crate::sync::lock(&w.machines[0].view).link = link;
                w.refresh_remote_waiting();
                let mut agents = 0;
                let cards = w.remote_cards(cx, |_| agents += 1);
                assert_eq!(heading::unfinished_on(&[], &cards).elsewhere, count * 2);
                assert_eq!(agents, count * 2);
                for column in [Column::Review, Column::Needs] {
                    let (ids, _, active) = w.board_column_items(column, &[], &cards);
                    assert_eq!(ids.len(), 1);
                    assert_eq!(active, count, "{column:?}");
                }
            }
        });
    }

    #[gpui::test]
    fn changed_filter_covers_done(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let mut ws = every_state();
        ws.agent_sessions.retain(|s| s.id == "review");
        ws.task_outcomes.insert("task".into(), Outcome::Completed);
        let here = bench(cx, "here", ws);
        here.update_in(cx, |w, window, cx| {
            w.overview.since = 1;
            for changed in [false, true, false] {
                w.overview.changed_only = changed;
                let _ = w.board_body_content(window, cx);
                let columns = w.overview.columns.borrow();
                assert_eq!(columns[&Column::Needs].ids, ["review"]);
                let done = &columns[&Column::Done].ids;
                if changed {
                    assert!(done.is_empty());
                } else {
                    assert_eq!(done, &["todo:task"]);
                }
            }
        });
    }
}
