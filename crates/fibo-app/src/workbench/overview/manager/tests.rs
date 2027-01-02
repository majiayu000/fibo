//! 总管's page in a real window: what each click on its list does, and every way back out.
use super::*;
use crate::workbench::tests::fixture;
use gpui::{Modifiers, TestAppContext, VisualTestContext};

/// Too narrow for the conversation and the list side by side.
const NARROW: gpui::Size<gpui::Pixels> = gpui::size(px(NARROW_W), px(NARROW_H));
const NARROW_W: f32 = 1000.;
const NARROW_H: f32 = 700.;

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
        ways: vec![],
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
        w.sync_panes(cx);
        window.focus(&w.overview.focus, cx);
    });
    cx.run_until_parked();
    (view, cx)
}
fn seen(cx: &mut VisualTestContext, place: &'static str) -> bool {
    cx.debug_bounds(place).is_some()
}
fn click(cx: &mut VisualTestContext, place: &'static str) {
    let at = cx
        .debug_bounds(place)
        .unwrap_or_else(|| panic!("{place} is not on the page"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}
/// The todo whose steps are open, and the step of it whose words are.
fn open(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> (Option<String>, Option<String>) {
    view.read_with(cx, |w, _| {
        let page = &w.overview.manager;
        (page.open.clone(), page.step.clone())
    })
}

#[gpui::test]
fn a_todos_steps_open_over_the_box_and_escape_closes_them_before_the_page(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, stepped(2));
    assert!(!seen(cx, "manager-item"));
    click(cx, "manager-todo-a");
    assert_eq!(open(&view, cx), (Some("a".into()), None));
    let item = cx.debug_bounds("manager-item").unwrap();
    let field = cx.debug_bounds("manager-box").unwrap();
    assert!(item.bottom() < field.top() && item.left() == field.left());
    // In the order they can be done, whatever is open.
    let [first, last] =
        ["manager-step-a-改", "manager-step-a-实测"].map(|at| cx.debug_bounds(at).unwrap());
    assert!(last.top() > first.bottom());

    click(cx, "manager-step-a-部署");
    assert_eq!(open(&view, cx).1.as_deref(), Some("部署"));
    assert!(seen(cx, "manager-step-words"));
    click(cx, "manager-step-a-部署");
    assert!(!seen(cx, "manager-step-words"));
    // Another todo takes its place; the same one again puts it away.
    click(cx, "manager-todo-b");
    assert_eq!(open(&view, cx), (Some("b".into()), None));
    click(cx, "manager-todo-b");
    assert!(!seen(cx, "manager-item"));
    click(cx, "manager-todo-a");
    click(cx, "manager-item-close");
    assert!(!seen(cx, "manager-item"));

    // A todo's own page opened over this one closes before the steps under it.
    click(cx, "manager-todo-a");
    click(cx, "manager-item-title");
    assert_eq!(
        view.read_with(cx, |w, _| w.nav.task_detail.clone()),
        Some("a".into())
    );
    cx.simulate_keystrokes("escape");
    assert_eq!(view.read_with(cx, |w, _| w.nav.task_detail.clone()), None);
    assert_eq!(open(&view, cx).0.as_deref(), Some("a"));
    cx.simulate_keystrokes("escape");
    assert_eq!(open(&view, cx), (None, None));
    assert!(view.read_with(cx, |w, _| w.nav.overview() && w.manager_shown()));
    cx.simulate_keystrokes("escape");
    assert!(!view.read_with(cx, |w, _| w.nav.overview()));
    // 鸟瞰 is the board: 总管 has its own way in.
    view.update(cx, |w, cx| w.go(Navigate::Board, cx));
    assert!(!view.read_with(cx, |w, _| w.manager_shown()));
}

#[gpui::test]
fn a_long_group_shows_its_first_and_the_rest_when_asked(cx: &mut TestAppContext) {
    const ALL: [&str; 6] = [
        "manager-todo-a",
        "manager-todo-b",
        "manager-todo-c",
        "manager-todo-d",
        "manager-todo-e",
        "manager-todo-f",
    ];
    let (_, cx) = window(cx, stepped(ALL.len()));
    let shown = |cx: &mut VisualTestContext| ALL.iter().filter(|at| seen(cx, at)).count();
    assert_eq!(shown(cx), 3);
    click(cx, "manager-more-Stopped");
    assert_eq!(shown(cx), ALL.len());
    click(cx, "manager-more-Stopped");
    assert_eq!(shown(cx), 3);
}

/// Every step is done; only the user says the todo is.
#[gpui::test]
fn a_finished_todo_is_marked_done_from_its_line(cx: &mut TestAppContext) {
    let mut w = stepped(1);
    w.task_steps = Some([("a".into(), vec![step("改", &[], done())])].into());
    let (view, cx) = window(cx, w);
    click(cx, "manager-complete-a");
    // The button is not the line under it.
    assert_eq!(open(&view, cx).0, None);
}

#[gpui::test]
fn the_list_can_be_put_away_and_takes_the_page_when_there_is_no_room_for_both(
    cx: &mut TestAppContext,
) {
    let (view, cx) = window(cx, stepped(1));
    let list = cx.debug_bounds("manager-list").unwrap();
    let talk = cx.debug_bounds("manager-talk").unwrap();
    assert!(
        talk.right() <= list.left(),
        "the conversation is the middle"
    );
    click(cx, "manager-progress");
    assert!(!seen(cx, "manager-list"));
    assert!(cx.debug_bounds("manager-talk").unwrap().right() > talk.right());
    click(cx, "manager-progress");
    assert!(seen(cx, "manager-list"));

    cx.simulate_resize(NARROW);
    cx.run_until_parked();
    assert!(seen(cx, "manager-talk") && !seen(cx, "manager-list"));
    click(cx, "manager-progress");
    let list = cx.debug_bounds("manager-list").unwrap();
    assert!(!seen(cx, "manager-talk") && list.right() <= NARROW.width);
    // What is picked there is shown where there is room for it.
    click(cx, "manager-todo-a");
    assert!(seen(cx, "manager-item") && !seen(cx, "manager-list"));
    click(cx, "manager-progress");
    cx.simulate_keystrokes("escape");
    assert!(seen(cx, "manager-talk") && view.read_with(cx, |w, _| w.manager_open()));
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

mod ask_tests;
mod talk_tests;
