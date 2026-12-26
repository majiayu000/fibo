//! The same focused pane accepts committed text before and after a remote open.
//! It has no network connection until the workbench confirms its exact terminal.
use super::{Pane, offline};
use crate::{
    connection::{Connection, Launched},
    ui::theme::Theme as T,
};
use gpui::{
    Context, Div, ElementInputHandler, KeyDownEvent, Stateful, Window, canvas, div, prelude::*,
};
use std::path::Path;

pub(super) struct OpeningInput {
    instance: Option<String>,
    text: String,
}

impl Pane {
    pub(crate) fn opening(
        socket: &Path,
        id: &str,
        instance: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let mut pane = Self::with(
            Connection::unstarted(false),
            socket.to_owned(),
            id,
            tx,
            rx,
            cx,
        );
        pane.opening = Some(OpeningInput {
            instance: instance.map(str::to_owned),
            text: String::new(),
        });
        pane
    }

    pub(crate) fn connect_opening(
        &mut self,
        receipt: Option<&str>,
        stream: Option<Launched>,
        cx: &mut Context<Self>,
    ) {
        // A retried launch can land after a host restart. It may still be shown,
        // but never send keys from the previous instance over a replacement link.
        if stream.as_ref().map(|(_, id)| id.as_str()) != receipt
            || self.opening.as_ref().and_then(|o| o.instance.as_deref()) != receipt
        {
            self.cancel_opening_input();
        }
        #[cfg(test)]
        if cx.background_executor().is_test() {
            return; // As in Pane::on_stream, never wake the GPUI test scheduler from a socket.
        }
        self.connection = Connection::on_stream(
            &self.socket,
            &self.terminal,
            true,
            self.wake.clone(),
            stream,
        );
        cx.notify();
    }

    pub(super) fn cancel_opening_input(&mut self) {
        if let Some(input) = &mut self.opening {
            input.instance = None;
            input.text.clear();
            self.marked.clear();
            self.selection = 0..0;
        }
    }

    pub(super) fn type_opening(&mut self, text: &str, window: &Window) {
        if let Some(input) = &mut self.opening
            && input.instance.is_some()
            && self.focus.is_focused(window)
            && crate::ui::window_active(window)
            && !text.contains(char::is_control)
            && !text.contains(['\u{2028}', '\u{2029}'])
        {
            if input.text.len() + text.len() <= offline::LIMIT {
                input.text.push_str(text);
            } else {
                // Don't leave a truncated command on the next prompt.
                input.text.clear();
                input.instance = None;
            }
        }
    }

    fn opening_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if !self.marked.is_empty() {
            return;
        }
        if let Some(input) = &mut self.opening {
            match k.key.as_str() {
                "c" if k.modifiers.control => input.text.clear(),
                _ if k.modifiers.modified() => return,
                "backspace" => {
                    input.text.pop();
                }
                "escape" => input.text.clear(),
                "enter" => (),
                _ => return, // The input method commits ordinary text.
            }
            cx.stop_propagation();
            cx.notify();
        }
    }

    // Only the first paint of this writer can send the pending text. Don't leave it
    // in the general input queue for a reconnect or a later ownership change.
    pub(super) fn finish_opening(&mut self, window: &Window) {
        let Some(input) = self.opening.take() else {
            return;
        };
        let can_write = self.focus.is_focused(window)
            && crate::ui::window_active(window)
            && input.instance.is_some()
            && self.connection.state.lock().is_ok_and(|s| {
                offline::link_back(&s) && s.error.is_none() && s.instance == input.instance
            });
        if can_write && !input.text.is_empty() && self.held.is_empty() {
            self.held = input.text.into_bytes();
            self.size_and_send_held();
            self.held.clear(); // A failed resize must not cause replay on a new link.
        }
    }

    pub(super) fn opening_view(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let input = self.opening.as_ref()?;
        let (failed, ready, refused) = {
            let state = crate::sync::lock(&self.connection.state);
            (
                state.dropped || state.ended || state.error.is_some(),
                state.vt.is_some(),
                state.instance.is_some() && (!state.writable || state.instance != input.instance),
            )
        };
        // An Attached reply precedes the first screen. Keep the text-only surface
        // until READY, even if the host has already refused the write.
        if failed || refused {
            self.cancel_opening_input();
        }
        if failed || ready {
            if failed || refused {
                self.opening = None;
            }
            return None;
        }
        let input = self.opening.as_ref()?;
        let count = input.text.chars().count();
        let status = if input.instance.is_none() {
            t!("连接后请重新输入").to_owned()
        } else if count == 0 {
            t!("连接中…").to_owned()
        } else {
            t!("待发送 {count} 个字符，不含回车", count)
        };
        let entity = cx.entity();
        let focus = self.focus.clone();
        Some(
            div()
                .id("opening-terminal")
                .role(gpui::accesskit::Role::Status)
                .aria_label(status.clone())
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .track_focus(&self.focus)
                .bg(T::surface(T::pane()))
                .text_color(T::color(T::link()))
                .on_key_down(cx.listener(Self::opening_key))
                .child(crate::ui::widgets::label(status))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, cx| {
                            window.handle_input(
                                &focus,
                                ElementInputHandler::new(bounds, entity),
                                cx,
                            );
                        },
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
    }
}

#[cfg(all(test, feature = "visual-test"))]
mod tests {
    use super::*;
    use fibo_core::{protocol::Request, terminal::Vt};
    use gpui::{EntityInputHandler, TestAppContext, VisualTestContext};

    fn opening(cx: &mut TestAppContext) -> (gpui::Entity<Pane>, &mut VisualTestContext) {
        let (pane, cx) = cx.add_window_view(|_, cx| {
            Pane::opening(Path::new("fixture.sock"), "new", Some("original"), cx)
        });
        pane.update_in(cx, |p, window, cx| {
            window.activate_window();
            window.focus(&p.focus, cx);
        });
        cx.run_until_parked();
        (pane, cx)
    }

    fn ready(p: &mut Pane, host: &str, writable: bool, cx: &mut Context<Pane>) {
        let mut s = crate::sync::lock(&p.connection.state);
        s.instance = Some(host.into());
        s.writable = writable;
        s.vt = Some(Vt::new(80, 24).unwrap());
        cx.notify();
    }

    #[gpui::test]
    fn opening_commits_text_once_and_never_submits(cx: &mut TestAppContext) {
        let (pane, cx) = opening(cx);
        cx.simulate_keystrokes("x escape y ctrl-c a b backspace cmd-v enter");
        pane.update_in(cx, |p, window, cx| {
            assert_eq!(p.opening.as_ref().unwrap().text, "a");
            p.replace_and_mark_text_in_range(None, "zhong", None, window, cx);
            assert_eq!(p.opening.as_ref().unwrap().text, "a", "no preedit");
            for text in ["中", "bad\r", "a\nb", "\x1b[A", "bad\u{2028}line", "\t"] {
                p.replace_text_in_range(None, text, window, cx);
            }
            assert_eq!(p.opening.as_ref().unwrap().text, "a中");
            assert!(p.held.is_empty());
            let (stream, _peer) = fibo_platform::local::Stream::pair().unwrap();
            p.connect_opening(Some("original"), Some((stream, "original".into())), cx);
            p.replace_text_in_range(None, "!", window, cx);
            ready(p, "original", true, cx);
        });
        cx.run_until_parked();
        pane.update(cx, |p, cx| {
            assert!(p.opening.is_none());
            p.recover(cx);
            let sent = p.connection.finish_unstarted();
            let inputs: Vec<_> = sent
                .iter()
                .filter_map(|r| match r {
                    Request::Input { bytes, .. } => Some(bytes.as_slice()),
                    _ => None,
                })
                .collect();
            assert_eq!(inputs, ["a中!".as_bytes()]);
        });
    }

    #[gpui::test]
    fn opening_blur_then_refocus_never_replays(cx: &mut TestAppContext) {
        let (pane, cx) = opening(cx);
        cx.simulate_keystrokes("a");
        let other = cx.update(|window, cx| {
            let other = cx.focus_handle();
            window.focus(&other, cx);
            other
        });
        cx.run_until_parked();
        pane.update_in(cx, |p, window, cx| {
            assert!(other.is_focused(window));
            assert!(p.opening.as_ref().unwrap().text.is_empty());
            window.focus(&p.focus, cx);
        });
        cx.run_until_parked();
        pane.update(cx, |p, cx| ready(p, "original", true, cx));
        cx.run_until_parked();
        pane.read_with(cx, |p, _| {
            assert!(
                !p.connection
                    .finish_unstarted()
                    .iter()
                    .any(|r| matches!(r, Request::Input { .. }))
            );
        });
    }

    #[gpui::test]
    fn opening_disarms_on_receipt_mismatch_read_only_and_reconnect(cx: &mut TestAppContext) {
        for reason in [
            "stream",
            "receipt",
            "host",
            "before-ready",
            "read-only",
            "failure",
            "dropped",
            "overflow",
        ] {
            let (pane, cx) = opening(cx);
            cx.simulate_keystrokes("a");
            pane.update_in(cx, |p, window, cx| {
                assert_eq!(p.opening.as_ref().unwrap().text, "a");
                match reason {
                    "stream" => p.connect_opening(Some("original"), None, cx),
                    "receipt" => {
                        let (stream, _peer) = fibo_platform::local::Stream::pair().unwrap();
                        p.connect_opening(Some("new"), Some((stream, "new".into())), cx)
                    }
                    "host" => ready(p, "restarted", true, cx),
                    "before-ready" => {
                        crate::sync::lock(&p.connection.state).instance = Some("original".into());
                    }
                    "read-only" => ready(p, "original", false, cx),
                    "failure" => {
                        crate::sync::lock(&p.connection.state).error = Some("failed".into())
                    }
                    "dropped" => crate::sync::lock(&p.connection.state).dropped = true,
                    _ => p.replace_text_in_range(None, &"a".repeat(offline::LIMIT), window, cx),
                }
                cx.notify();
            });
            cx.run_until_parked();
            pane.update(cx, |p, cx| {
                assert!(
                    p.opening.as_ref().is_none_or(|o| o.text.is_empty()),
                    "{reason}"
                );
                if reason == "before-ready" {
                    assert!(p.opening.is_some(), "must still block Enter");
                } else {
                    assert!(
                        !p.connection
                            .finish_unstarted()
                            .iter()
                            .any(|r| matches!(r, Request::Input { .. })),
                        "{reason}"
                    );
                    p.connection = Connection::unstarted(false);
                }
                ready(p, "original", true, cx);
            });
            cx.run_until_parked();
            pane.read_with(cx, |p, _| {
                assert!(
                    !p.connection
                        .finish_unstarted()
                        .iter()
                        .any(|r| matches!(r, Request::Input { .. })),
                    "{reason}"
                );
            });
        }
    }
}
