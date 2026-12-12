use super::*;
use Surface::{Board, Queue, Tab};

#[test]
fn content_and_keyboard_owner_follow_the_open_form_then_queue_then_task() {
    use Page::{Form, Main, TaskDetail};
    // Each bit supplies one independent fact: the board, queue, task and form.
    let pages = std::array::from_fn::<_, 16, _>(|flags| {
        Page::current(
            flags & 1 != 0,
            flags & 2 != 0,
            flags & 4 != 0,
            flags & 8 != 0,
        )
    });
    let tab_form = Form { back_to: Tab };
    let board_form = Form { back_to: Board };
    let queue_form = Form { back_to: Queue };
    assert_eq!(
        pages,
        [
            Main(Tab),
            Main(Board),
            Main(Queue),
            Main(Queue),
            TaskDetail(Tab),
            TaskDetail(Board),
            Main(Queue),
            Main(Queue),
            tab_form,
            board_form,
            queue_form,
            queue_form,
            tab_form,
            board_form,
            queue_form,
            queue_form,
        ]
    );
    assert_eq!(
        pages.map(Page::visible_overview),
        [
            None,
            Some(Board),
            Some(Queue),
            Some(Queue),
            None,
            Some(Board),
            Some(Queue),
            Some(Queue),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ]
    );
}

#[test]
fn every_route_preserves_the_intended_page_queue_detail_and_keyboard_owner() {
    use Detail::{Close, Open};
    use Navigate as Go;
    use Panes::{Focus, Sync, SyncAndFocus};
    use QueueChange::{Discard, Park};
    let keep = QueueChange::Keep;
    let stay = Panes::Keep;
    let hold = Detail::Keep;
    let cases = [
        // Destination and pane effects for the tab, board, and queue respectively.
        (
            Go::Session,
            [Tab, Board, Board],
            Park,
            [stay; 3],
            Close,
            false,
            false,
        ),
        (
            Go::CreateTab,
            [Tab; 3],
            Park,
            [Focus; 3],
            hold.clone(),
            false,
            false,
        ),
        (
            Go::Terminal,
            [Tab; 3],
            Park,
            [SyncAndFocus; 3],
            Close,
            false,
            false,
        ),
        (
            Go::LaunchReceipt,
            [Tab; 3],
            Park,
            [SyncAndFocus; 3],
            hold.clone(),
            false,
            false,
        ),
        (
            Go::Space,
            [Tab, Board, Queue],
            keep,
            [SyncAndFocus; 3],
            hold.clone(),
            false,
            false,
        ),
        (
            Go::ChooseTab,
            [Tab; 3],
            Park,
            [SyncAndFocus; 3],
            Close,
            false,
            true,
        ),
        (
            Go::Board,
            [Board; 3],
            Discard,
            [SyncAndFocus; 3],
            Close,
            false,
            false,
        ),
        (
            Go::Welcome,
            [Board; 3],
            Discard,
            [SyncAndFocus; 3],
            hold.clone(),
            false,
            false,
        ),
        (
            Go::HereCard,
            [Board; 3],
            Park,
            [SyncAndFocus; 3],
            Close,
            false,
            false,
        ),
        (
            Go::Leave,
            [Tab; 3],
            Discard,
            [SyncAndFocus; 3],
            Close,
            false,
            true,
        ),
        (
            Go::Queue,
            [Queue; 3],
            keep,
            [SyncAndFocus; 3],
            hold.clone(),
            false,
            false,
        ),
        (
            Go::BackToBoard,
            [Board; 3],
            Discard,
            [Focus; 3],
            hold.clone(),
            false,
            false,
        ),
        (
            Go::OpenForm,
            [Tab, Tab, Queue],
            keep,
            [Sync; 3],
            hold.clone(),
            false,
            false,
        ),
        (
            Go::CloseForm,
            [Tab, Board, Queue],
            keep,
            [stay, stay, Focus],
            hold.clone(),
            true,
            false,
        ),
        (
            Go::Task("task".into()),
            [Tab, Board, Board],
            Park,
            [stay, stay, Focus],
            Open("task".into()),
            false,
            false,
        ),
        (
            Go::SearchTask("found".into()),
            [Tab; 3],
            Park,
            [SyncAndFocus; 3],
            Open("found".into()),
            false,
            false,
        ),
        (
            Go::Notification,
            [Tab, Board, Board],
            Discard,
            [stay; 3],
            hold.clone(),
            true,
            false,
        ),
        (
            Go::Diagnostic,
            [Tab; 3],
            Discard,
            [SyncAndFocus; 3],
            Close,
            true,
            false,
        ),
        #[cfg(feature = "visual-test")]
        (
            Go::Fixture(false),
            [Tab; 3],
            Discard,
            [stay; 3],
            hold.clone(),
            false,
            false,
        ),
        #[cfg(feature = "visual-test")]
        (
            Go::Fixture(true),
            [Board; 3],
            Discard,
            [stay; 3],
            hold,
            false,
            false,
        ),
    ];
    for (event, destinations, queue, panes, detail, close_form, leave_board) in cases {
        for (page, i) in [
            (Page::Main(Tab), 0),
            (Page::Main(Board), 1),
            (Page::Main(Queue), 2),
            (Page::TaskDetail(Tab), 0),
            (Page::TaskDetail(Board), 1),
            (Page::Form { back_to: Tab }, 0),
            (Page::Form { back_to: Board }, 1),
            (Page::Form { back_to: Queue }, 2),
        ] {
            assert_eq!(
                page.transition(event.clone()),
                Change {
                    surface: destinations[i],
                    queue,
                    panes: panes[i],
                    detail: detail.clone(),
                    close_form,
                    leave_board
                },
                "{page:?} -> {event:?}"
            );
        }
    }
}
