//! Where the user is: the space, tab and pane in view, or the overview.

mod back;
mod transition;
pub(super) use transition::{Navigate, Page, Surface};

/// Where the user is. Every view reads it; the shell moves it.
#[derive(Default)]
pub(super) struct Nav {
    pub(super) space: String,
    pub(super) tab: Option<String>,
    pub(super) focused: Option<String>,
    pub(super) pending_focus: bool,
    pub(super) zoomed: Option<String>,
    overview: bool,
    /// An embedded drawer opened from the window's board, rather than a direct jump.
    pub(super) drawer_over_board: bool,
    pub(super) task_detail: Option<String>,
    /// Where ⌘J or a notification jumped from, for 回到刚才.
    pub(super) trail: Trail,
}
/// Space, tab, overview, task detail: the page the user chose.
pub(super) type SavedPage = (String, Option<String>, bool, Option<String>);
impl Nav {
    pub(super) fn new(space: String, tab: Option<String>, overview: bool) -> Self {
        Self {
            space,
            tab,
            overview,
            pending_focus: true,
            ..Default::default()
        }
    }

    pub(super) fn overview(&self) -> bool {
        self.overview
    }

    /// The page the user chose: a change means they went somewhere themselves.
    pub(super) fn page(&self) -> SavedPage {
        (
            self.space.clone(),
            self.tab.clone(),
            self.overview,
            self.task_detail.clone(),
        )
    }
}

/// A place to come back to: another machine's main area or this one's page, the pane
/// that had input and the board's 你在这里 card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Spot {
    pub(super) host: Option<String>,
    /// The connection that closing the global board will reveal.
    pub(super) behind_board: Option<String>,
    pub(super) hosted: Option<HostedSpot>,
    pub(super) peek: Option<PeekSpot>,
    pub(super) page: SavedPage,
    pub(super) focused: Option<String>,
    pub(super) here: Option<String>,
    /// The page is 总管, not the board.
    pub(super) manager: bool,
}

/// A peek belongs to its own route, independent of the workbench underneath.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PeekSpot {
    pub(super) host: Option<String>,
    /// A local terminal id or a remote terminal's machine-qualified key.
    pub(super) terminal: String,
    pub(super) session: String,
}

/// The frontmost location inside the configured remote route saved in `Spot::host`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum HostedSpot {
    Terminal(String),
    History(String),
    EmptySpace(String),
}

/// 回到刚才 (#515): ⌘J and a notification swap the view for the session that waits, so the
/// spot they left from is kept here. LastTab is the row's last tab, not this.
#[derive(Default)]
pub(super) struct Trail {
    back: Option<Spot>,
    /// What the last jump went to. Pressing ⌘J again while still on it goes on with the
    /// same trip, so the way back stays where the trip began.
    landed: Option<String>,
    /// The page it landed on: another page since (a to-do's detail over the same pane)
    /// means the user went somewhere themself, and the next jump starts a new trip.
    landed_page: Option<SavedPage>,
}
impl Trail {
    /// A jump from `from` to `to`; `here` is what `from` shows (a session or terminal),
    /// as ⌘J tells which one it is on.
    pub(super) fn jump(&mut self, from: Spot, here: Option<&str>, to: &str) {
        // A notification for the session already in view moves nothing.
        if here == Some(to) {
            return;
        }
        let going_on = self.back.is_some()
            && self.landed.is_some()
            && self.landed.as_deref() == here
            && self.landed_page.as_ref().is_none_or(|p| *p == from.page);
        if !going_on {
            self.back = Some(from);
        }
        self.landed = Some(to.to_owned());
        self.landed_page = None;
    }
    /// The last jump has drawn its page: kept to tell the user's own moves from it.
    pub(super) fn landed_on(&mut self, page: SavedPage) {
        if self.landed.is_some() && self.landed_page.is_none() {
            self.landed_page = Some(page);
        }
    }
    /// A route that settings removed can no longer own the saved place.
    pub(super) fn retire_host(&mut self, host: &str) {
        let Some(spot) = self.back.as_mut() else {
            return;
        };
        if spot.behind_board.as_deref() == Some(host) {
            spot.behind_board = None;
        }
        let owner = spot
            .peek
            .as_ref()
            .map_or(spot.host.as_deref(), |peek| peek.host.as_deref());
        if owner == Some(host) {
            *self = Self::default();
        } else if spot.host.as_deref() == Some(host) {
            // A healthy peek can still return. Its retired fallback cannot.
            spot.host = None;
            spot.hosted = None;
        }
    }

    /// The spot to go back to, if a jump left one; the spot left now becomes the way back,
    /// so pressing again returns, as cmux's ⌘⇧U does.
    pub(super) fn back(&mut self, from: Spot) -> Option<Spot> {
        let to = self.back.take()?;
        self.back = Some(from);
        self.landed = None;
        self.landed_page = None;
        Some(to)
    }
}

#[cfg(test)]
mod tests;
