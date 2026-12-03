//! The screen a pane last showed, kept when the pane goes (its tab was switched away) so
//! the next pane on the same terminal draws it while the host's snapshot is on its way.
//! Without it a pane opens empty with 「正在恢复终端…」 until the snapshot lands, which
//! on a busy machine took seconds (11-19) and read as if the session had to be restored.
use super::Pane;
use crate::{terminal::screen::Screen, ui::theme::Theme as T};
use fibo_core::terminal::{
    SearchMatch, TermColors, Vt,
    libghostty_vt::{
        screen::Screen as TerminalScreen,
        selection::Selection,
        terminal::{Point, PointCoordinate, PointSpace, ScrollViewport},
    },
};
use gpui::{App, Context, Window};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::{cell::RefCell, collections::HashMap, path::PathBuf};

/// Terminals whose last screen is kept; the one kept longest ago goes first.
const KEPT: usize = 64;

struct Kept {
    screen: Screen,
    /// The theme it was painted under: after a switch it would show the old colors.
    scheme: TermColors,
    order: u64,
}

#[derive(Default)]
struct Shelf {
    next: u64,
    kept: HashMap<(PathBuf, String), Kept>,
}

thread_local! {
    // Panes are made and dropped on the UI thread only.
    static SHELF: RefCell<Shelf> = RefCell::default();
}

fn put(key: (PathBuf, String), screen: Screen, scheme: TermColors) {
    SHELF.with_borrow_mut(|shelf| {
        shelf.next += 1;
        let order = shelf.next;
        shelf.kept.insert(
            key,
            Kept {
                screen,
                scheme,
                order,
            },
        );
        while shelf.kept.len() > KEPT {
            let Some(oldest) = (shelf.kept.iter())
                .min_by_key(|(_, k)| k.order)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            shelf.kept.remove(&oldest);
        }
    });
}

fn take(key: &(PathBuf, String), scheme: TermColors) -> Option<Screen> {
    SHELF.with_borrow_mut(|shelf| {
        let kept = shelf.kept.remove(key)?;
        (kept.scheme == scheme).then_some(kept.screen)
    })
}

fn forget(key: &(PathBuf, String)) {
    SHELF.with_borrow_mut(|shelf| {
        shelf.kept.remove(key);
    });
}

impl Pane {
    /// Starts from the screen the last pane on this terminal left, if any.
    pub(super) fn restore_last_screen(&mut self) {
        if let Some(mut screen) = take(&(self.socket.clone(), self.terminal.clone()), T::term()) {
            // A selection belonged to that pane.
            screen.selection.iter_mut().for_each(|s| *s = None);
            self.screen = screen;
            self.showing_kept = true;
        }
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        let key = (self.socket.clone(), self.terminal.clone());
        // Scrolled into history, the pane shows old rows the next one would not open on.
        if self.scrolled_back || self.screen.rows.is_empty() {
            forget(&key);
            return;
        }
        put(key, std::mem::take(&mut self.screen), T::term());
    }
}

/// The reading state belongs to one workbench's pane, independently of the shared
/// last-screen cache. It holds no attachment or live UI object.
pub(crate) struct ReadingBookmark {
    socket: PathBuf,
    search: Option<SavedSearch>,
    text: Option<TextPosition>,
}
struct SavedSearch {
    query: String,
    searched: bool,
    current: Option<SearchMatch>,
}
#[derive(PartialEq)]
struct History {
    screen: TerminalScreen,
    cols: u16,
    rows: u16,
    total: usize,
}
impl History {
    fn of(vt: &Vt) -> Option<Self> {
        let terminal = vt.terminal();
        Some(Self {
            screen: terminal.active_screen().ok()?,
            cols: terminal.cols().ok()?,
            rows: terminal.rows().ok()?,
            total: vt.viewport().ok()?.1,
        })
    }
}
struct MarkedText {
    start: PointCoordinate,
    end: PointCoordinate,
    rectangle: bool,
    text: u64,
}
struct TextPosition {
    history: History,
    scroll: Option<(usize, u64)>,
    selection: Option<MarkedText>,
}
fn text_signature(text: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    text.hash(&mut hash);
    hash.finish()
}
/// Coordinates count from the top of scrollback. Check the text around the old first
/// row too: a full scrollback can roll over without changing its row count.
fn row_context(vt: &Vt, row: usize, history: &History) -> Option<u64> {
    let mut hash = DefaultHasher::new();
    let mut chars = ['\0'; 32];
    for y in row.saturating_sub(1)..(row + 2).min(history.total) {
        for x in 0..history.cols {
            let cell = vt
                .terminal()
                .grid_ref(Point::Screen(PointCoordinate { x, y: y as u32 }))
                .ok()?;
            let len = cell.graphemes(&mut chars).ok()?;
            chars[..len].hash(&mut hash);
        }
    }
    Some(hash.finish())
}

impl TextPosition {
    fn remember(vt: &Vt) -> Option<Self> {
        let terminal = vt.terminal();
        let history = History::of(vt)?;
        let scroll = if !terminal.viewport_active().ok()? {
            let top = vt.viewport().ok()?.0;
            row_context(vt, top, &history).map(|context| (top, context))
        } else {
            None
        };
        let selection = terminal.selection().ok().flatten().and_then(|selection| {
            Some(MarkedText {
                start: terminal
                    .point_from_grid_ref(&selection.start(), PointSpace::Screen)
                    .ok()??,
                end: terminal
                    .point_from_grid_ref(&selection.end(), PointSpace::Screen)
                    .ok()??,
                rectangle: selection.is_rectangle(),
                text: text_signature(&vt.selection_text().ok()??),
            })
        });
        (scroll.is_some() || selection.is_some()).then_some(Self {
            history,
            scroll,
            selection,
        })
    }

    fn restore(self, vt: &mut Vt) {
        let Some(history) = History::of(vt) else {
            return;
        };
        // An append can add rows without moving the ones the user was reading.
        // Check the saved text at its original coordinates before restoring it.
        if history.screen != self.history.screen
            || history.cols != self.history.cols
            || history.rows != self.history.rows
            || history.total < self.history.total
        {
            return;
        }
        if let Some((row, context)) = self.scroll
            && row_context(vt, row, &self.history) == Some(context)
        {
            vt.scroll(ScrollViewport::Row(row));
        }
        if let Some(mark) = self.selection {
            let terminal = vt.terminal();
            let install = || {
                let start = terminal.grid_ref(Point::Screen(mark.start)).ok()?;
                let end = terminal.grid_ref(Point::Screen(mark.end)).ok()?;
                terminal
                    .set_selection(Some(&Selection::new(start, end, mark.rectangle)))
                    .ok()
            };
            if install().is_some()
                && vt
                    .selection_text()
                    .ok()
                    .flatten()
                    .as_deref()
                    .map(text_signature)
                    != Some(mark.text)
            {
                let _ = terminal.set_selection(None);
            }
        }
    }
}

impl Pane {
    pub(crate) fn remember_reading(&mut self, cx: &App) -> Option<ReadingBookmark> {
        if let Some(pending) = self.reading_bookmark.take() {
            return Some(pending);
        }
        let search = self.search.field.as_ref().map(|field| {
            let query = field.read(cx).text.clone();
            let searched = self.search.searched.as_deref() == Some(query.trim());
            let current = self
                .search
                .current_match
                .and_then(|i| self.search.matches.get(i))
                .cloned();
            SavedSearch {
                query,
                searched,
                current,
            }
        });
        let text = self
            .connection
            .state
            .lock()
            .ok()
            .and_then(|state| TextPosition::remember(state.vt.as_ref()?));
        (search.is_some() || text.is_some()).then_some(ReadingBookmark {
            socket: self.socket.clone(),
            search,
            text,
        })
    }

    pub(crate) fn use_reading_bookmark(&mut self, bookmark: Option<ReadingBookmark>) {
        self.reading_bookmark = bookmark.filter(|bookmark| bookmark.socket == self.socket);
    }

    pub(super) fn restore_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading_bookmark.is_none() {
            return;
        }
        let search = {
            let Ok(mut state) = self.connection.state.lock() else {
                return;
            };
            let Some(vt) = &mut state.vt else { return };
            let bookmark = self
                .reading_bookmark
                .take()
                .expect("has a reading bookmark");
            if let Some(text) = bookmark.text {
                text.restore(vt);
            }
            bookmark.search
        };
        if let Some(search) = search
            && self.search.field.is_none()
        {
            self.open_restored_search(&search.query, search.searched, search.current, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::screen::Run;

    fn screen(text: &str) -> Screen {
        Screen {
            rows: vec![vec![Run {
                col: 0,
                cols: text.len() as u16,
                text: text.into(),
                fg: 0,
                bg: None,
                attrs: Default::default(),
            }]],
            selection: vec![Some((0, 3))],
            ..Screen::default()
        }
    }
    fn key(id: &str) -> (PathBuf, String) {
        (PathBuf::from("/sock"), id.into())
    }

    #[test]
    fn kept_screen_comes_back_once_and_only_under_the_same_theme() {
        let scheme = T::term();
        put(key("a"), screen("hello"), scheme);
        let back = take(&key("a"), scheme).expect("kept");
        assert_eq!(back.rows[0][0].text, "hello");
        assert!(take(&key("a"), scheme).is_none(), "taken once");

        let mut other = scheme;
        other.bg = other.bg.wrapping_add(1);
        put(key("b"), screen("x"), other);
        assert!(take(&key("b"), scheme).is_none(), "another theme's colors");
    }

    #[test]
    fn oldest_goes_past_the_limit() {
        let scheme = T::term();
        for i in 0..=KEPT {
            put(key(&format!("t{i}")), screen("x"), scheme);
        }
        assert!(take(&key("t0"), scheme).is_none());
        assert!(take(&key(&format!("t{KEPT}")), scheme).is_some());
    }

    fn transcript(prefix: &str) -> Vt {
        let mut vt = Vt::new(24, 4).unwrap();
        for line in 0..16 {
            vt.feed(format!("{prefix} line {line}\r\n").as_bytes());
        }
        vt
    }

    fn bookmark(vt: &mut Vt) -> TextPosition {
        vt.scroll(ScrollViewport::Row(4));
        let t = vt.terminal();
        let start = t
            .grid_ref(Point::Screen(PointCoordinate { x: 0, y: 4 }))
            .unwrap();
        let end = t
            .grid_ref(Point::Screen(PointCoordinate { x: 5, y: 4 }))
            .unwrap();
        t.set_selection(Some(&Selection::new(start, end, false)))
            .unwrap();
        TextPosition::remember(vt).expect("a scroll and selection bookmark")
    }

    #[test]
    fn reading_position_uses_new_terminal_references() {
        let mut old = transcript("saved");
        let bookmark = bookmark(&mut old);
        let selected = old.selection_text().unwrap();
        drop(old);

        let mut fresh = transcript("saved");
        bookmark.restore(&mut fresh);
        assert_eq!(fresh.viewport().unwrap().0, 4);
        assert_eq!(fresh.selection_text().unwrap(), selected);
    }

    #[test]
    fn reading_position_survives_background_output_appended_to_the_same_terminal() {
        let mut host = transcript("saved");
        let mut last_pane = Vt::restore(&host.snapshot().unwrap()).unwrap();
        let bookmark = bookmark(&mut last_pane);
        let selected = last_pane.selection_text().unwrap();

        host.feed(b"new trailing line\r\n");
        let mut next_pane = Vt::restore(&host.snapshot().unwrap()).unwrap();
        assert!(next_pane.viewport().unwrap().1 > bookmark.history.total);
        bookmark.restore(&mut next_pane);

        assert_eq!(next_pane.viewport().unwrap().0, 4);
        assert_eq!(next_pane.selection_text().unwrap(), selected);
    }

    #[test]
    fn reading_position_does_not_mark_an_evicted_row_after_background_output() {
        let mut host = transcript("saved");
        let mut last_pane = Vt::restore(&host.snapshot().unwrap()).unwrap();
        let bookmark = bookmark(&mut last_pane);
        host.feed(b"other line\r\n".repeat(5_100).as_slice());
        assert!(host.search("saved").unwrap().is_empty());
        let mut next_pane = Vt::restore(&host.snapshot().unwrap()).unwrap();
        let following = next_pane.viewport().unwrap();

        bookmark.restore(&mut next_pane);

        assert_eq!(next_pane.viewport().unwrap(), following);
        assert!(next_pane.selection_text().unwrap().is_none());
    }

    #[test]
    fn reading_position_does_not_select_replaced_history_with_the_same_dimensions() {
        let mut old = transcript("saved");
        let bookmark = bookmark(&mut old);
        let mut fresh = transcript("moved");
        assert!(History::of(&fresh).as_ref() == Some(&bookmark.history));
        let following = fresh.viewport().unwrap();
        bookmark.restore(&mut fresh);
        assert_eq!(fresh.viewport().unwrap(), following);
        assert!(fresh.selection_text().unwrap().is_none());
    }
}
