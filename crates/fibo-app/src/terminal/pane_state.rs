//! The pane's state, grouped by what uses it, so each part of the pane touches only
//! its own group.
use crate::terminal::screen;
use gpui::{Pixels, Point};
use std::time::Instant;

/// Selecting text by dragging, and the scrollbar drag that shares the mouse.
pub(super) struct Selection {
    /// The selection gesture; the selection itself lives on the terminal, so it stays
    /// on its text as output or the scrollbar moves it.
    pub(super) selecting: Option<crate::terminal::selection::Selecting>,
    pub(super) pressed_button: Option<gpui::MouseButton>,
    /// The scrollbar thumb is being dragged.
    pub(super) dragging_scrollbar: bool,
    /// Pressed in a pane another window or machine holds: the release takes the input
    /// over, unless the press dragged out a selection, which is copied instead.
    pub(super) take_on_release: bool,
}
impl Selection {
    pub(super) fn new() -> Self {
        Self {
            selecting: crate::terminal::selection::Selecting::new().ok(),
            pressed_button: None,
            dragging_scrollbar: false,
            take_on_release: false,
        }
    }
}
/// The asks pinned along the top and floated over history.
#[derive(Default)]
pub(super) struct AskPin {
    /// What this terminal's conversation was asked, oldest first, as the workbench last
    /// saw it, and where each sits in history once found.
    pub(super) asks: Vec<String>,
    pub(super) ask_rows: Vec<Option<usize>>,
    /// When the asks were last looked for, and the history's length then.
    pub(super) asks_located: Option<(Instant, usize)>,
    pub(super) locating_asks: bool,
    pub(super) pinned: fibo_core::prompt_pin::Pinned,
    /// When the viewport last moved through history, for the floating ask.
    pub(super) scrolled_at: Option<Instant>,
    pub(super) hide_float: Option<gpui::Task<()>>,
}
/// The search box and its matches.
#[derive(Default)]
pub(super) struct Search {
    pub(super) field: Option<gpui::Entity<crate::ui::field::Field>>,
    pub(super) matches: Vec<fibo_core::terminal::SearchMatch>,
    /// The query `matches` came from; Enter on an edited query searches again.
    pub(super) searched: Option<String>,
    /// A restored search and a manual search can submit the same text.
    pub(super) request_sequence: u64,
    pub(super) _events: Option<gpui::Subscription>,
    /// The match the view moved to; ↑/↓ and Enter step through them.
    pub(super) current_match: Option<usize>,
}
/// Links and path words under the pointer.
#[derive(Default)]
pub(super) struct Links {
    pub(super) hover_link: Option<(u16, u16)>,
    /// The path word under the pointer, and where it points when that exists on disk.
    pub(super) hover_word: Option<screen::Link>,
    pub(super) hover_path: Option<super::Hovered>,
    /// Precomputed `(click_hint, reveal_hint)` for `hover_path` computed off the UI thread.
    pub(super) hover_hints: Option<(String, String)>,
    /// Cancellable background check for the hovered path word.
    pub(super) hover_check: Option<gpui::Task<()>>,
    /// The modifiers last seen, so links are underlined only while ⌘ is held, and where
    /// the pointer is, for the note saying what a click would do.
    pub(super) modifiers: gpui::Modifiers,
    pub(super) pointer: Option<Point<Pixels>>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Shell,
    Agent,
    Placed,
    NotReady,
    /// The shell could not find the Agent command; nothing was placed.
    Missing,
}
pub(super) struct Handoff {
    /// The CLI being started; `None` for one started by hand, which any input box fits.
    pub(super) agent: Option<fibo_core::agent::Agent>,
    /// Remote commands and their input must stay on this one connection owner.
    pub(super) owner: Option<(String, u64)>,
    pub(super) command: Option<String>,
    pub(super) text: Option<String>,
    pub(super) stage: Stage,
    /// Send it once placed; otherwise it waits for the user's Enter.
    pub(super) submit: bool,
    pub(super) started: Instant,
    pub(super) released: bool,
    pub(super) tail: String,
    pub(super) still: u8,
}
