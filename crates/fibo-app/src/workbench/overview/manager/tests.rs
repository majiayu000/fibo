//! 总管 in a real window: what a click on each kind of box does, and every way back out.
use super::*;
use crate::workbench::tests::fixture;
use gpui::{Modifiers, TestAppContext, VisualTestContext};

fn step(name: &str, after: &[(&str, &str)], mark: StepMark) -> TaskStep {
    TaskStep {
        name: name.into(),
        by: None,
        after: (after.iter())
            .map(|(task, step)| StepRef {
                task: (*task).into(),
                step: (*step).into(),
            })
            .collect(),
        mark,
        from: None,
        at: now(),
    }
}
fn done() -> StepMark {
    StepMark::Done {
        said: "好了".into(),
        left: None,
    }
}
/// `todos` todos, `a` and `b` first: 上线 of `b` waits for 部署 of `a`.
fn stepped(todos: usize) -> Workspace {
    let mut w = fixture();
    let mut steps = std::collections::BTreeMap::new();
    for i in 0..todos {
        let id = char::from(b'a' + i as u8).to_string();
        w.tasks.push(Task {
            id: id.clone(),
            space: "space".into(),
            title: format!("待办 {id}"),
            description: String::new(),
            acceptance: vec![],
            agent: Agent::Claude,
        });
        let its = match id.as_str() {
            "a" => vec![
                step("改", &[], done()),
                step("测", &[("a", "改")], done()),
                step("合并", &[("a", "测")], done()),
                step("部署", &[("a", "合并")], StepMark::Waits("批准".into())),
                step("实测", &[("a", "部署")], StepMark::Open),
            ],
            "b" => vec![step("上线", &[("a", "部署")], StepMark::Open)],
            _ => vec![step("做", &[], StepMark::Waits("别人".into()))],
        };
        steps.insert(id, its);
    }
    w.task_steps = Some(steps);
    w
}
fn window(
    cx: &mut TestAppContext,
    workspace: Workspace,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    cx.update(|cx| cx.set_global(crate::workbench::statusbar::QuotaPins::default()));
    let (view, cx) = cx.add_window_view(|window, cx| {
        let (tx, _) = futures::channel::mpsc::unbounded();
        let socket = std::env::temp_dir().join(format!("fibo-manager-{}.sock", id()));
        let mut store = Store::new(socket, tx);
        store.observe_instance("here");
        assert!(store.accept_workspace(Some("here"), 1, 0));
        let host = crate::attach::Host::of(store.socket());
        let search = Search::new(window, cx);
        Workbench::initial(host, store, workspace, Nav::default(), search, cx)
    });
    let [width, height] = [1440., 900.].map(px);
    cx.simulate_resize(gpui::size(width, height));
    view.update_in(cx, |w, window, cx| {
        // Not `show_manager`: it asks the host, and there is none to wait for here.
        w.overview.manager.on = true;
        w.go(Navigate::Board, cx);
        window.focus(&w.overview.focus, cx);
    });
    cx.run_until_parked();
    (view, cx)
}
fn click(cx: &mut VisualTestContext, place: &'static str) {
    let at = cx
        .debug_bounds(place)
        .unwrap_or_else(|| panic!("{place} is not on the page"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}
fn chosen(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<(String, String)> {
    view.read_with(cx, |w, _| w.overview.manager.selected.clone())
}

#[gpui::test]
fn a_step_opens_its_words_and_escape_closes_them_before_the_page(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, stepped(2));
    click(cx, "manager-step-a-部署");
    assert_eq!(chosen(&view, cx), Some(("a".into(), "部署".into())));
    // Again closes it, another step takes its place.
    click(cx, "manager-step-a-部署");
    assert_eq!(chosen(&view, cx), None);
    click(cx, "manager-step-a-部署");
    click(cx, "manager-step-a-实测");
    assert_eq!(chosen(&view, cx), Some(("a".into(), "实测".into())));

    // A todo opened over the page closes before the step under it.
    view.update(cx, |w, cx| {
        w.nav.task_detail = Some("a".into());
        cx.notify();
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    assert_eq!(view.read_with(cx, |w, _| w.nav.task_detail.clone()), None);
    assert!(chosen(&view, cx).is_some());
    // Nor does the list of ended ones, opened from the sidebar, let Esc reach under it.
    view.update(cx, |w, _| {
        w.overview.show_closed = true;
        assert!(!w.close_step());
        w.overview.show_closed = false;
    });

    cx.simulate_keystrokes("escape");
    assert_eq!(chosen(&view, cx), None);
    assert!(view.read_with(cx, |w, _| w.nav.overview() && w.manager_shown()));
    cx.simulate_keystrokes("escape");
    assert!(!view.read_with(cx, |w, _| w.nav.overview()));
    // 鸟瞰 is the board: 总管 has its own way in.
    view.update(cx, |w, cx| w.go(Navigate::Board, cx));
    assert!(!view.read_with(cx, |w, _| w.manager_shown()));
}

#[gpui::test]
fn finished_first_steps_fold_and_open_again(cx: &mut TestAppContext) {
    let (_, cx) = window(cx, stepped(2));
    assert!(cx.debug_bounds("manager-step-a-改").is_none());
    click(cx, "manager-folded-a");
    assert!(cx.debug_bounds("manager-folded-a").is_none());
    let first = cx.debug_bounds("manager-step-a-改").unwrap();
    let last = cx.debug_bounds("manager-step-a-实测").unwrap();
    assert!(last.top() > first.bottom(), "the fifth goes on below");
    assert_eq!(last.left(), first.left());
}

#[gpui::test]
fn what_another_todo_has_leads_there(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, stepped(9));
    assert!(cx.debug_bounds("manager-step-a-部署").is_none(), "one line");
    click(cx, "manager-line-b");
    click(cx, "manager-on-b-a-部署");
    assert_eq!(chosen(&view, cx), Some(("a".into(), "部署".into())));
    assert!(cx.debug_bounds("manager-step-a-部署").is_some());
}

/// A todo is written on the board and a card's drawer belongs to it: neither may leave the
/// user on a page without it.
#[gpui::test]
fn what_needs_the_board_shows_the_board(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, stepped(1));
    view.update_in(cx, |w, window, cx| {
        w.overview.drawer = Some("s".into());
        assert!(!w.manager_shown());
        w.overview.drawer = None;
        assert!(w.manager_shown(), "back once it is closed");

        w.show_quick_task(window, cx);
        assert!(!w.manager_shown());
        assert!(w.tasks.board_quick.is_some());
    });
}

/// The arrows walk the board's cards; on 总管 none of them is in sight.
#[gpui::test]
fn arrows_do_not_pick_a_card_out_of_sight(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, stepped(1));
    view.update_in(cx, |w, window, cx| {
        w.step_board_keyboard(false, window, cx);
        assert_eq!(w.overview.keyboard_card, None);
    });
}

#[cfg(unix)]
mod handover_tests;
mod talk_tests;
