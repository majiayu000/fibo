//! What the user types reaching the program.
use super::Pane;
use crate::{connection::Connection, terminal::screen};
use fibo_core::{
    protocol::Request,
    terminal::libghostty_vt::{key::Mods, terminal::ScrollViewport},
};
use gpui::{Context, KeyDownEvent, Window};
use std::time::Instant;

/// Where input comes from. Only what the user typed is kept while the link is down.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    /// Keys, paste, IME, a dropped path, an interrupt.
    Typed,
    /// Made up by the pane from the screen it shows: wheel arrows, focus reports.
    Made,
    /// Mouse reports, which the host may drop while the program is behind on input.
    Pointer,
}

impl Pane {
    pub fn interrupt(&mut self, cx: &mut Context<Self>) {
        self.input(vec![3], cx);
    }
    /// Like Ghostty, typing also drops the selection.
    pub(super) fn input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.input_sent(bytes, cx);
    }
    /// `input`, false when the link refused it (the pane says why): nothing was sent,
    /// kept or held.
    pub(super) fn input_sent(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) -> bool {
        // Clear a painted highlight even when the program sends no output.
        if self.clear_selection() && self.screen.selection.iter().any(Option::is_some) {
            cx.notify();
        }
        self.follow_input(cx);
        let sent = self.deliver(bytes, Origin::Typed, cx);
        if sent {
            cx.emit(super::PaneEvent::Typed);
        }
        sent
    }
    pub fn terminal_id(&self) -> &str {
        &self.terminal
    }
    pub(super) fn follow_input(&mut self, cx: &mut Context<Self>) {
        self.scroll_lines = 0.;
        let moved = self.connection.state.lock().is_ok_and(|mut state| {
            state.vt.as_mut().is_some_and(|vt| {
                let away = !vt.terminal().viewport_active().unwrap_or(true);
                if away {
                    vt.scroll(ScrollViewport::Bottom);
                }
                away
            })
        });
        // A key the program does not echo would otherwise leave the old frame drawn.
        if moved {
            cx.notify();
        }
    }
    /// Mouse reports may be dropped by the host while the program is behind on input.
    pub(super) fn pointer(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.send_input(bytes, Origin::Pointer, cx);
    }
    /// Whether this pane should actively blink its cursor right now.
    pub(super) fn should_blink(&self) -> bool {
        self.last_focus
            && crate::ui::terminal_text::current().cursor_blink
            && self.screen.cursor_blinking
    }
    /// Requests a cursor-only repaint without notifying `Pane` observers (`adopt_pane` →
    /// `pane_changed`), preventing the 600 ms idle cascade into `Workbench`, `CATCH_UP`,
    /// `refresh_cwd`, and `refresh_pinned`.
    pub(super) fn notify_blink(&mut self, cx: &mut Context<Self>) {
        self.blink_only = true;
        self.blink_tick.update(cx, |_, cx| cx.notify());
    }
    /// Starts or stops the blink timer after focus, settings, or terminal DECSCUSR state changes.
    pub(super) fn sync_blink(&mut self, cx: &mut Context<Self>) {
        if self.should_blink() {
            if self.blink_task.is_none() {
                self.blink_epoch += 1;
                self.start_blink_timer(cx);
            }
        } else if self.blink_task.is_some() || !self.blink_on {
            self.blink_epoch += 1;
            self.blink_task = None;
            self.blink_on = true;
        }
    }
    /// Ghostty's 600 ms phase. The timer runs only while this pane holds focus in the
    /// active window and blinking is enabled, so idle/steady panes keep no timer and
    /// rapid typing cancels the prior task.
    pub(super) fn restart_blink(&mut self, cx: &mut Context<Self>) {
        self.blink_epoch += 1;
        if !self.blink_on {
            self.blink_on = true;
            self.notify_blink(cx);
        }
        if !self.should_blink() {
            self.blink_task = None;
            return;
        }
        self.start_blink_timer(cx);
    }
    fn start_blink_timer(&mut self, cx: &mut Context<Self>) {
        let epoch = self.blink_epoch;
        self.blink_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(600))
                    .await;
                let running = this.update(cx, |pane, cx| {
                    if pane.blink_epoch != epoch {
                        return false;
                    }
                    if !pane.should_blink() {
                        if !pane.blink_on {
                            pane.blink_on = true;
                            pane.notify_blink(cx);
                        }
                        pane.blink_task = None;
                        return false;
                    }
                    pane.blink_on = !pane.blink_on;
                    pane.notify_blink(cx);
                    true
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        }));
    }
    /// A peek that is used, not just looked at, sizes the terminal to itself. A look at
    /// another machine's terminal also takes its input over, as typing in a pane does.
    pub(super) fn take_size(&mut self, cx: &mut Context<Self>) {
        if !self.peek {
            return;
        }
        self.peek = false;
        if self.host().attached() {
            self.take_input(Vec::new(), cx);
        } else {
            cx.notify();
        }
    }
    /// Attach as the writer on explicit use. Held bytes wait for the writable screen.
    pub(crate) fn take_input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.connection.watch {
            self.local_error = self.connection.claim_input(bytes).err();
            self.requested_size = (0, 0);
            self.recover(cx);
            cx.notify();
            return;
        }
        let wake = self.wake.clone();
        self.connection = Connection::new(&self.socket, &self.terminal, true, wake);
        self.bells_seen = 0;
        self.requested_size = (0, 0);
        self.local_error = None;
        self.held = bytes;
        cx.notify();
    }
    /// Another window or machine holds this pane's input, over a link that is up.
    pub(super) fn held_elsewhere(&self) -> bool {
        self.connection.state.lock().is_ok_and(|s| {
            (!s.writable || s.claim.is_some())
                && !s.ended
                && !s.dropped
                && s.error.is_none()
                && (self.connection.watch || s.vt.is_some())
        })
    }
    /// Use the host's live grid until the pane has a real measurement. A hidden
    /// window might not get a first frame at all. Once measured, send the saved
    /// font's grid before input, even if the read-only view enlarged its text.
    fn sync_writer_size(&mut self) -> bool {
        let Some(base) = self.base_metrics else {
            return true;
        };
        let dims = (
            (self.writer_size.width / base.width)
                .floor()
                .clamp(2., 400.) as u16,
            (self.writer_size.height / base.height)
                .floor()
                .clamp(1., 200.) as u16,
        );
        let cell = base.device_pixels(self.scale);
        if (self.requested_size, self.requested_cell) != (dims, cell) {
            if self
                .connection
                .send(Request::Resize {
                    cols: dims.0,
                    rows: dims.1,
                    cell_width: cell.0,
                    cell_height: cell.1,
                })
                .is_err()
            {
                return false;
            }
            self.requested_size = dims;
            self.requested_cell = cell;
        }
        true
    }
    pub(super) fn size_and_send_held(&mut self) {
        if !self.sync_writer_size() {
            return;
        }
        let bytes = if self.connection.watch {
            let mut state = crate::sync::lock(&self.connection.state);
            if !state.writable {
                return;
            }
            state.claim.take().unwrap_or_default()
        } else {
            std::mem::take(&mut self.held)
        };
        if bytes.is_empty() {
            return;
        }
        if let Err(error) = self.connection.send(Request::Input {
            bytes,
            lossy: false,
        }) {
            self.local_error = Some(error);
        }
    }
    pub(super) fn send_input(&mut self, bytes: Vec<u8>, origin: Origin, cx: &mut Context<Self>) {
        self.deliver(bytes, origin, cx);
    }
    fn deliver(&mut self, bytes: Vec<u8>, origin: Origin, cx: &mut Context<Self>) -> bool {
        let lossy = origin == Origin::Pointer;
        if origin == Origin::Typed {
            self.take_size(cx);
        }
        self.typed = Some(Instant::now());
        self.restart_blink(cx);
        // Behind what is still waiting for the taken link, in order.
        if !self.held.is_empty() {
            self.held.extend(bytes);
            return true;
        }
        // Mouse reports and focus reports are not wanting the terminal: moving the pointer
        // over a pane must not take it from whoever is typing there.
        if self.held_elsewhere() {
            if origin == Origin::Typed {
                self.take_input(bytes, cx);
                return self.local_error.is_none();
            }
            return false;
        }
        // Typed while the link is down: kept for the user to send once it is back.
        if self.keep_offline(&bytes, origin == Origin::Typed, cx) {
            return true;
        }
        let (ready, writer) = {
            let s = crate::sync::lock(&self.connection.state);
            (s.vt.is_some(), super::offline::link_back(&s))
        };
        if !ready && !self.connection.watch && self.host().attached() {
            self.held = bytes;
            return true;
        }
        // READY may already have fired between taking the pane and typing.
        if writer
            && origin == Origin::Typed
            && self.requested_size == (0, 0)
            && !self.sync_writer_size()
        {
            if self.connection.watch {
                self.local_error =
                    Some(t!("当前为只读，请先点击「接管输入」；这次的输入没发").into());
                return false;
            }
            self.held = bytes;
            return true;
        }
        match self.connection.send(Request::Input { bytes, lossy }) {
            Err(error) => {
                self.local_error = Some(error);
                cx.notify();
                false
            }
            // A refusal is about that one input: once typing gets through again, the
            // line stops claiming the pane is broken.
            Ok(()) => {
                if !lossy && self.local_error.take().is_some() {
                    cx.notify();
                }
                true
            }
        }
    }
    /// The terminal's own keymap actions (查找、清屏、字号、滚动), from a key or the menu bar.
    pub(crate) fn run_key(
        &mut self,
        action: crate::keymap::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::keymap::Action;
        match action {
            Action::ZoomIn | Action::ZoomOut | Action::ZoomReset => {
                if let Err(error) = screen::zoom(match action {
                    Action::ZoomIn => Some(1),
                    Action::ZoomOut => Some(-1),
                    _ => None,
                }) {
                    self.local_error = Some(error);
                }
                cx.refresh_windows();
            }
            Action::SelectAll => self.select_all(cx),
            Action::Find => self.open_search(window, cx),
            Action::ScrollTop => self.scroll_to(ScrollViewport::Top, cx),
            Action::ScrollBottom => self.scroll_to(ScrollViewport::Bottom, cx),
            Action::PageUp | Action::PageDown => {
                let rows = self.screen.rows.len().max(1) as isize;
                let rows = if action == Action::PageUp {
                    -rows
                } else {
                    rows
                };
                self.scroll_to(ScrollViewport::Delta(rows), cx);
            }
            Action::Clear => {
                self.clear_selection();
                if let Err(e) = self.connection.send(Request::ClearHistory) {
                    self.local_error = Some(e.to_string());
                }
                cx.notify();
            }
            _ => (),
        }
    }
    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &event.keystroke;
        if crate::keymap::command_key(&k.modifiers) && k.key.eq_ignore_ascii_case("c") {
            self.copy(cx);
            cx.stop_propagation();
            return;
        }
        if crate::keymap::command_key(&k.modifiers) && k.key.eq_ignore_ascii_case("v") {
            self.paste(cx);
            cx.stop_propagation();
            return;
        }
        // Keymap shortcuts: the terminal's own run here, the workbench's pass up without
        // reaching the program; any other Cmd key still goes to it.
        if let Some(action) = crate::keymap::action(k, cx) {
            if !action.in_terminal() {
                return;
            }
            self.run_key(action, window, cx);
            cx.stop_propagation();
            return;
        }
        // The search field has the keyboard: what it left alone (arrows, Tab, Ctrl-C)
        // bubbles here, and is not the program's. ↑ ↓ are the panel's 上一个 / 下一个.
        if self.search_has_keys(window, cx) {
            let step = match k.key.as_str() {
                "up" => -1,
                "down" => 1,
                _ => return,
            };
            if !k.modifiers.modified() {
                self.step_match(step, cx);
                cx.stop_propagation();
            }
            return;
        }
        if !self.marked.is_empty() {
            return;
        }
        let Some(key) = crate::terminal::keyboard::physical_key(&k.key) else {
            return;
        };
        // Ordinary text belongs to the IME/text-input path, avoiding duplicate commits.
        if !k.modifiers.control
            && !k.modifiers.alt
            && crate::terminal::keyboard::is_text_key(&k.key)
        {
            return;
        }
        // Option typing a layout's character (German @, Polish ą) goes the same way:
        // macOS inserts what it composed, dead keys included.
        if k.modifiers.alt
            && !k.modifiers.control
            && !k.modifiers.platform
            && crate::terminal::keyboard::option_types(
                crate::ui::terminal_text::option_key(),
                &k.key,
                k.key_char.as_deref(),
            )
        {
            return;
        }
        let recovering = self.reconnecting || self.reconnect_delay > 0;
        let result = (|| -> Result<Vec<u8>, String> {
            let state = self
                .connection
                .state
                .lock()
                .map_err(|_| "terminal state unavailable")?;
            // Before the new screen arrives Backspace and Enter are kept with the text
            // typed around them, or the line offered later is not the one typed (#517).
            let vt = match state.vt.as_ref() {
                None if !super::offline::link_down(&state, recovering) => {
                    return Err(t!("终端尚未恢复").into());
                }
                vt => vt,
            };
            let mut mods = Mods::empty();
            if k.modifiers.control {
                mods |= Mods::CTRL;
            }
            if k.modifiers.alt {
                mods |= Mods::ALT;
            }
            if k.modifiers.shift {
                mods |= Mods::SHIFT;
            }
            if k.modifiers.platform {
                mods |= Mods::SUPER;
            }
            crate::terminal::keyboard::encode(vt, key, &k.key, mods)
        })();
        match result {
            Ok(bytes) => {
                let enter = k.key == "enter" && !k.modifiers.modified();
                if self.input_sent(bytes, cx) && enter {
                    self.reply_draft_entered(cx);
                }
            }
            Err(error) => {
                self.local_error = Some(error);
                cx.notify();
            }
        }
        let _ = window;
        cx.stop_propagation();
    }
}

#[cfg(all(test, feature = "visual-test"))]
#[gpui::test]
fn a_ready_writer_sends_size_then_held_keys_without_another_frame(cx: &mut gpui::TestAppContext) {
    use fibo_core::terminal::Vt;
    let (pane, cx) = cx.add_window_view(|_, cx| {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let mut pane = Pane::with(
            Connection::unstarted(false),
            "test.sock".into(),
            "t",
            tx,
            rx,
            cx,
        );
        pane.peek = true;
        pane
    });
    cx.run_until_parked();
    pane.update(cx, |p, cx| {
        assert!(p.bounds.is_some() && p.base_metrics.is_some(), "the preview was measured");
        p.held = b"hello".to_vec();
        crate::sync::lock(&p.connection.state).vt = Some(Vt::new(80, 24).unwrap());
        p.recover(cx);
        assert_eq!(p.held, b"hello", "a passive viewer must never write");
        p.peek = false;
        p.input(b"-far\r".to_vec(), cx);
        p.recover(cx);
        assert_eq!(p.held, b"hello-far\r", "still waiting for input ownership");
        crate::sync::lock(&p.connection.state).writable = true;
        p.recover(cx);
        p.recover(cx);
        let sent = p.connection.finish_unstarted();
        assert!(matches!(sent.as_slice(), [
            Request::Resize { cols, rows, cell_width, cell_height },
            Request::Input { bytes, lossy: false }
        ] if *cols > 2 && *rows > 1 && *cell_width > 0 && *cell_height > 0 && bytes == b"hello-far\r"),
            "one size and one input, in order: {sent:?}");
        assert!(p.held.is_empty());

        // A fast attach can also finish between the click and the first key.
        // No further wake or frame is guaranteed then, either.
        p.connection = Connection::unstarted(false);
        p.requested_size = (0, 0);
        {
            let mut state = crate::sync::lock(&p.connection.state);
            state.vt = Some(Vt::new(80, 24).unwrap());
            state.writable = true;
        }
        p.input(b"fast\r".to_vec(), cx);
        let sent = p.connection.finish_unstarted();
        assert!(matches!(sent.as_slice(), [
            Request::Resize { .. },
            Request::Input { bytes, lossy: false }
        ] if bytes == b"fast\r"), "size must precede even a fast writer's first key: {sent:?}");
    });
}

#[cfg(all(test, feature = "visual-test"))]
#[gpui::test]
fn typing_before_first_layout_keeps_the_host_grid_until_measured(cx: &mut gpui::TestAppContext) {
    use fibo_core::terminal::Vt;
    let (pane, cx) = cx.add_window_view(|_, cx| {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        Pane::with(
            Connection::unstarted(false),
            "test.sock".into(),
            "t",
            tx,
            rx,
            cx,
        )
    });
    cx.run_until_parked();
    pane.update(cx, |p, cx| {
        let measurement = p.base_metrics.take().unwrap();
        {
            let mut state = crate::sync::lock(&p.connection.state);
            state.vt = Some(Vt::new(80, 24).unwrap());
            state.writable = true;
        }
        p.held = b"first".to_vec();
        p.recover(cx);
        assert!(p.held.is_empty(), "READY must not need a first paint");
        p.input(b" line\r".to_vec(), cx);
        assert_eq!(p.requested_size, (0, 0), "no invented size");
        p.base_metrics = Some(measurement);
        p.size_and_send_held();
        let sent = p.connection.finish_unstarted();
        assert!(
            matches!(sent.as_slice(), [
            Request::Input { bytes, lossy: false },
            Request::Resize { cols, rows, .. },
        ] if bytes == b"first line\r" && *cols > 2 && *rows > 1),
            "{sent:?}"
        );
    });
}

#[cfg(all(test, feature = "visual-test"))]
#[gpui::test]
fn remote_claim_retains_the_screen_and_releases_only_this_grants_keys(
    cx: &mut gpui::TestAppContext,
) {
    use fibo_core::terminal::Vt;
    let (pane, cx) = cx.add_window_view(|_, cx| {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        Pane::with(
            Connection::unstarted(true),
            "test.sock".into(),
            "far",
            tx,
            rx,
            cx,
        )
    });
    cx.run_until_parked();
    pane.update(cx, |p, cx| {
        let original = p.connection.state.clone();
        crate::sync::lock(&original).vt = Some(Vt::new(80, 24).unwrap());
        p.send_input(b"focus".to_vec(), Origin::Made, cx);
        p.send_input(b"mouse".to_vec(), Origin::Pointer, cx);
        assert!(crate::sync::lock(&original).claim.is_none());
        p.input(b"discard".to_vec(), cx);
        assert!(std::sync::Arc::ptr_eq(&original, &p.connection.state));
        {
            let mut s = crate::sync::lock(&original);
            assert!(s.vt.is_some());
            s.set_writable(false);
            assert_eq!(s.claim.as_deref(), Some(&b"discard"[..]));
            s.set_writable(true);
            s.set_writable(false);
            assert!(s.claim.is_none(), "keys survived a revoked grant");
        }
        p.recover(cx);
        p.input(b"hello".to_vec(), cx);
        p.send_input(b"mouse".to_vec(), Origin::Pointer, cx);
        p.input(b"-far".to_vec(), cx);
        p.recover(cx);
        crate::sync::lock(&original).set_writable(true);
        p.input(b"\r".to_vec(), cx);
        p.recover(cx);
        let sent = p.connection.finish_unstarted();
        assert!(
            matches!(sent.as_slice(), [
            Request::ClaimInput, Request::ClaimInput, Request::Resize { .. },
            Request::Input { bytes, lossy:false }
        ] if bytes == b"hello-far\r"),
            "one claim per attempt, first size then keys: {sent:?}"
        );
    });
}
