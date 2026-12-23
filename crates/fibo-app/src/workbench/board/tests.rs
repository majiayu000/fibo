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
        (2, 30, "local-new".into(), None),
        (0, 50, "remote-asks".into(), None),
        (2, 10, "remote-old".into(), None),
    ];
    order_indexed(Column::Needs, &mut keyed);
    let ids: Vec<_> = keyed.iter().map(|k| k.2.as_str()).collect();
    assert_eq!(ids, ["remote-asks", "remote-old", "local-new"]);
    order_indexed(Column::Review, &mut keyed);
    let ids: Vec<_> = keyed.iter().map(|k| k.2.as_str()).collect();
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
            (0, at, "local".to_owned(), Some(1)),
            (0, 200, "remote".to_owned(), None),
            (0, 100, "another".to_owned(), Some(0)),
        ];
        order_indexed(Column::Running, &mut cards);
        assert_eq!(
            cards.iter().map(|k| k.2.as_str()).collect::<Vec<_>>(),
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
        card_tier(
            &serde_json::from_value(serde_json::json!({
                "id":"t", "space":"s", "tab":"tab", "cwd":"/", "phase":"idle",
                "status": status, "waiting": waiting,
            }))
            .unwrap(),
        )
    };
    let mut keyed = vec![
        (needs_order(Status::Review), 10, "finished".into(), None),
        (
            card(Some("review"), None),
            20,
            "remote-finished".into(),
            None,
        ),
        (needs_order(Status::Error), 30, "failed".into(), None),
        (card(None, Some("?")), 40, "remote-asks".into(), None),
        (needs_order(Status::Waiting), 50, "asks".into(), None),
    ];
    order_indexed(Column::Needs, &mut keyed);
    let ids: Vec<_> = keyed.iter().map(|k| k.2.as_str()).collect();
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
