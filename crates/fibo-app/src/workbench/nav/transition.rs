//! A page is a projection of the existing form, review queue and task.
//! Do not store it alongside those objects: their lifetimes already say where Back goes.
use super::super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::workbench) enum Surface {
    Tab,
    Board,
    Queue,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::workbench) enum Page {
    Main(Surface),
    TaskDetail(Surface),
    Form { back_to: Surface },
}

impl Page {
    fn current(board: bool, queued: bool, task: bool, form: bool) -> Self {
        let base = if queued {
            Surface::Queue
        } else if board {
            Surface::Board
        } else {
            Surface::Tab
        };
        if form {
            Self::Form { back_to: base }
        } else if task && !queued {
            Self::TaskDetail(base)
        } else {
            Self::Main(base)
        }
    }

    fn surface(self) -> Surface {
        match self {
            Self::Main(base) | Self::TaskDetail(base) | Self::Form { back_to: base } => base,
        }
    }

    pub(in crate::workbench) fn visible_overview(self) -> Option<Surface> {
        match self {
            Self::Form { .. } => None,
            _ if self.surface() == Surface::Tab => None,
            _ => Some(self.surface()),
        }
    }
}

/// Commands, not additional page state. A pending resume can still fail, so
/// stop reviewing immediately but wait for a real tab before attaching panes.
#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub(in crate::workbench) enum Navigate {
    Session,
    Terminal,
    /// The ordinary launch may have been followed by opening a task before its receipt.
    LaunchReceipt,
    Space,
    CreateTab,
    ChooseTab,
    Board,
    HereCard,
    Welcome,
    Leave,
    Queue,
    BackToBoard,
    OpenForm,
    CloseForm,
    Task(String),
    SearchTask(String),
    Notification,
    Diagnostic,
    #[cfg(feature = "visual-test")]
    Fixture(bool),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum QueueChange {
    Keep,
    Park,
    Discard,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Panes {
    Keep,
    Focus,
    Sync,
    SyncAndFocus,
}

#[derive(Debug, Eq, PartialEq)]
#[cfg_attr(test, derive(Clone))]
enum Detail {
    Keep,
    Close,
    Open(String),
}

#[derive(Debug, Eq, PartialEq)]
struct Change {
    surface: Surface,
    queue: QueueChange,
    panes: Panes,
    detail: Detail,
    close_form: bool,
    leave_board: bool,
}

impl Page {
    fn transition(self, event: Navigate) -> Change {
        use Navigate as Go;
        use Panes::{Focus, Sync, SyncAndFocus};
        use QueueChange::{Discard, Park};
        use Surface::{Board, Queue, Tab};
        let base = self.surface();
        let behind_queue = if base == Queue { Board } else { base };
        let (surface, queue, panes) = match &event {
            Go::Session => (behind_queue, Park, Panes::Keep),
            Go::CreateTab => (Tab, Park, Focus),
            Go::Terminal | Go::LaunchReceipt | Go::ChooseTab | Go::SearchTask(_) => {
                (Tab, Park, SyncAndFocus)
            }
            Go::Space => (base, QueueChange::Keep, SyncAndFocus),
            Go::Task(_) => (
                behind_queue,
                Park,
                if base == Queue { Focus } else { Panes::Keep },
            ),
            Go::HereCard => (Board, Park, SyncAndFocus),
            Go::Board | Go::Welcome => (Board, Discard, SyncAndFocus),
            Go::Leave | Go::Diagnostic => (Tab, Discard, SyncAndFocus),
            Go::BackToBoard => (Board, Discard, Focus),
            Go::Queue => (Queue, QueueChange::Keep, SyncAndFocus),
            Go::OpenForm => (
                if base == Queue { Queue } else { Tab },
                QueueChange::Keep,
                Sync,
            ),
            Go::CloseForm => (
                base,
                QueueChange::Keep,
                if base == Queue { Focus } else { Panes::Keep },
            ),
            Go::Notification => (behind_queue, Discard, Panes::Keep),
            #[cfg(feature = "visual-test")]
            Go::Fixture(board) => (if *board { Board } else { Tab }, Discard, Panes::Keep),
        };
        let close_form = matches!(event, Go::Notification | Go::Diagnostic | Go::CloseForm);
        let leave_board = matches!(event, Go::ChooseTab | Go::Leave);
        let detail = match event {
            Go::Task(id) | Go::SearchTask(id) => Detail::Open(id),
            Go::Board
            | Go::Session
            | Go::HereCard
            | Go::Terminal
            | Go::ChooseTab
            | Go::Leave
            | Go::Diagnostic => Detail::Close,
            _ => Detail::Keep,
        };
        Change {
            surface,
            queue,
            panes,
            detail,
            close_form,
            leave_board,
        }
    }
}

impl Workbench {
    pub(in crate::workbench) fn current_page(&self) -> Page {
        Page::current(
            self.nav.overview(),
            !self.overview.cleanup.is_empty(),
            self.nav.task_detail.is_some(),
            self.tasks.form.is_some(),
        )
    }

    /// A space click filters only the board visible in this window. A hidden
    /// workbench can still have its own board, queue or history drawer open.
    pub(in crate::workbench) fn board_in_front(&self) -> bool {
        self.hosts.showing.is_none()
            && !self.hosts.embedded
            && self.current_page() == Page::Main(Surface::Board)
    }

    pub(in crate::workbench) fn overview_active(&self) -> bool {
        self.current_page().surface() != Surface::Tab
    }

    /// Apply a route once, at the input event or receipt. Rendering only projects it.
    pub(in crate::workbench) fn go(&mut self, event: Navigate, cx: &mut Context<Self>) {
        // A tab can be picked inside an embedded view. Routed sessions are
        // chosen by the window, before the embedded view settles its focus.
        // Filtering the board or syncing a pane is not a navigation.
        if matches!(event, Navigate::ChooseTab)
            || !self.hosts.embedded
                && matches!(
                    event,
                    Navigate::Session | Navigate::Terminal | Navigate::HereCard
                )
        {
            self.reveal_workbench(cx);
        }
        // An embedded queue uses its host's sessions, but the board it returns
        // to belongs to the window. Leave the embedded workbench on its tab.
        let event = if self.hosts.embedded && matches!(event, Navigate::BackToBoard) {
            cx.emit(hosts::HostEvent::BackToBoard);
            Navigate::Leave
        } else {
            event
        };
        let next = self.current_page().transition(event);
        match next.queue {
            QueueChange::Keep => {}
            QueueChange::Park => self.leave_for_one(),
            QueueChange::Discard => {
                self.overview.cleanup.clear();
                self.overview.review_output = None;
                self.overview.review_changes = None;
            }
        }
        match next.detail {
            Detail::Open(id) => self.nav.task_detail = Some(id),
            Detail::Close => self.nav.task_detail = None,
            Detail::Keep => {}
        }
        if next.close_form {
            self.tasks.form = None;
        }
        if next.leave_board {
            self.overview.closed_only = false;
            self.overview.welcome = false;
            self.overview.card_menu = None;
        }
        self.nav.overview = next.surface != Surface::Tab;
        if !self.nav.overview() {
            self.overview.manager.on = false;
            self.hosts.behind_board = None;
            self.nav.drawer_over_board = false;
            if self.hosts.embedded {
                self.overview.show_closed = false;
            }
        }
        // A → B → A must not bring back keys typed into an unfinished launch.
        if self.layout.opening.is_some() && self.opening_here().is_none() {
            self.layout.opening = None;
        }
        if matches!(next.panes, Panes::Focus | Panes::SyncAndFocus) {
            self.nav.pending_focus = true;
        }
        if matches!(next.panes, Panes::Sync | Panes::SyncAndFocus) {
            self.sync_panes(cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "transition_tests.rs"]
mod tests;
