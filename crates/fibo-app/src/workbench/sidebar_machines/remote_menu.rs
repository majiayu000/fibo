//! Resolve a remote terminal or a saved conversation for a row click.
//! The menu and session commands live in sidebar_list/session_menu.rs.
use super::*;
use crate::workbench::sidebar_list::SessionAction;

impl Workbench {
    /// The session `target` names on machine `index`: its terminal's, or itself once it
    /// ended.
    fn target_session(&self, index: usize, target: &str, cx: &gpui::App) -> Option<String> {
        if let Some(r) = self.remote_card(index, target) {
            return r.card.session;
        }
        let view = self.machine_view(index)?;
        let w = view.read(cx);
        (w.workspace.agent_sessions.iter())
            .find(|s| s.id == target)
            .map(|s| s.id.clone())
    }
    /// Machine `index`'s card for `terminal`, as its row has it.
    fn remote_card(&self, index: usize, terminal: &str) -> Option<RemoteRow> {
        let remote = self.machines.get(index)?;
        let view = crate::sync::lock(&remote.view);
        let card = view
            .terminals
            .iter()
            .find(|c| navigable_card(c) && c.id == terminal)?
            .clone();
        let host_name = view
            .machine
            .as_ref()
            .map_or_else(|| view.spec.host.clone(), |m| m.name.clone());
        Some(RemoteRow {
            host_name,
            key: remote_key(&view, &card.id),
            card,
        })
    }
    #[cfg(feature = "visual-test")]
    pub(in crate::workbench) fn remote_menu_entries(
        &self,
        index: usize,
        terminal: &str,
        cx: &gpui::App,
    ) -> Vec<(&'static str, SessionAction)> {
        let Some(view) = self.machine_view(index) else {
            return Vec::new();
        };
        let w = view.read(cx);
        let session = self.target_session(index, terminal, cx);
        let mut entries = session
            .and_then(|id| w.shown_session(&id))
            .map_or_else(Vec::new, |shown| w.session_menu_entries(&shown));
        // An ended or exited terminal there has no live terminal to pin.
        let live = w
            .workspace
            .terminals
            .iter()
            .any(|t| t.id == terminal && t.state == ProcessState::Running);
        if entries.is_empty() && live && w.can_pin() {
            let pinned = w.pins().iter().any(|p| p == terminal);
            let name = if pinned {
                t!("取消置顶")
            } else {
                t!("置顶")
            };
            entries.push((name, SessionAction::Pin(terminal.to_owned())));
        }
        entries
    }

    /// Preview a terminal or use the same session action as a local row.
    pub(in crate::workbench) fn remote_action(
        &mut self,
        index: usize,
        terminal: &str,
        action: &SessionAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let card = self.remote_card(index, terminal);
        let session = self.target_session(index, terminal, cx);
        let live_terminal = session.is_none()
            && self.machine_view(index).is_some_and(|v| {
                v.read(cx)
                    .workspace
                    .terminals
                    .iter()
                    .any(|t| t.id == terminal && t.state == ProcessState::Running)
            });
        match resolve_remote_action(action, session, card.is_some(), live_terminal) {
            RemoteDispatch::Ignore => (),
            RemoteDispatch::Pin(pin_terminal) => {
                if let Some(view) = self.machine_view(index) {
                    view.update(cx, |w, cx| w.toggle_pin(pin_terminal, cx));
                }
            }
            RemoteDispatch::OpenCard => {
                if let Some(r) = card {
                    self.open_remote_peek(index, r.card, &r.host_name, window, cx);
                }
            }
            RemoteDispatch::OpenTerminal => {
                let _ = self.open_on_host(index, terminal.to_owned(), window, cx);
            }
            RemoteDispatch::Session(session) => {
                if let Some(host) = self.machine_host(index) {
                    self.dispatch_session_action(Some(&host), &session, action, window, cx);
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RemoteDispatch<'a> {
    Pin(&'a str),
    OpenCard,
    OpenTerminal,
    Session(String),
    Ignore,
}

/// Decides how a remote menu or row click executes: terminal-level actions (Pin, Open on a
/// live terminal or card) work even when no conversation is linked to the terminal yet.
fn resolve_remote_action<'a>(
    action: &'a SessionAction,
    session: Option<String>,
    has_card: bool,
    live_terminal: bool,
) -> RemoteDispatch<'a> {
    if let SessionAction::Pin(terminal) = action {
        return RemoteDispatch::Pin(terminal);
    }
    if matches!(action, SessionAction::Open) {
        if has_card {
            return RemoteDispatch::OpenCard;
        }
        if session.is_none() && live_terminal {
            return RemoteDispatch::OpenTerminal;
        }
    }
    match session {
        Some(id) => RemoteDispatch::Session(id),
        None => RemoteDispatch::Ignore,
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    /// Pins or unpins `terminal` on machine `index`, by its host.
    pub(in crate::workbench) fn pin_remote(
        &mut self,
        index: usize,
        terminal: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self.machine_view(index) {
            view.update(cx, |w, cx| w.toggle_pin(terminal, cx));
        }
    }
    /// What this workbench's host keeps in 置顶 now, asked of it directly.
    pub fn visual_host_pins(&self) -> Option<Vec<String>> {
        match crate::rpc(self.store.socket(), &Request::Workspace) {
            Ok(Reply::Workspace(w)) => w.pinned_terminals,
            _ => None,
        }
    }
    /// Another window on this workbench's host pins or unpins `terminal` there.
    pub fn visual_host_pin(&self, terminal: &str, pinned: bool) {
        let id = terminal.to_owned();
        let edit = Edit::PinTerminal { id, pinned };
        let _ = crate::rpc(
            self.store.socket(),
            &Request::Edit {
                request: None,
                edit,
            },
        );
    }
    /// The first terminal of tab `id`.
    pub fn visual_tab_terminal(&self, id: &str) -> Option<String> {
        self.workspace.tab_terminals(id).into_iter().next()
    }
    /// Machine `index`'s pins as this window's sidebar has them.
    pub fn visual_machine_pins(&self, index: usize) -> Option<Vec<String>> {
        crate::sync::lock(&self.machines.get(index)?.view)
            .pins
            .clone()
    }
    /// What machine `index`'s row for `terminal` lists on a right-click.
    pub fn visual_remote_menu(
        &self,
        index: usize,
        terminal: &str,
        cx: &gpui::App,
    ) -> Vec<&'static str> {
        (self.remote_menu_entries(index, terminal, cx).into_iter())
            .map(|(name, _)| name)
            .collect()
    }
    /// That menu's entry `name` clicked; false when it does not list it.
    pub fn visual_remote_menu_do(
        &mut self,
        index: usize,
        terminal: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let entry =
            (self.remote_menu_entries(index, terminal, cx).into_iter()).find(|(n, _)| *n == name);
        let found = entry.is_some();
        if let Some((_, action)) = entry {
            let host = self.machine_host(index).unwrap();
            let session = self.target_session(index, terminal, cx).unwrap();
            self.dispatch_session_action(Some(&host), &session, &action, window, cx);
        }
        cx.notify();
        found
    }
    /// The outcome machine `index`'s card for `terminal` says.
    pub fn visual_remote_outcome(&self, index: usize, terminal: &str) -> Option<String> {
        self.remote_card(index, terminal)?.card.outcome
    }
    /// Right-click on machine `index`'s row for `terminal`, then its menu's one entry: what
    /// that entry said.
    pub fn visual_remote_menu_pin(
        &mut self,
        index: usize,
        terminal: &str,
        cx: &mut Context<Self>,
    ) -> Option<&'static str> {
        let entry = (self.remote_menu_entries(index, terminal, cx).into_iter())
            .find(|(_, a)| matches!(a, SessionAction::Pin(_)))?
            .0;
        self.pin_remote(index, terminal, cx);
        Some(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "visual-test")]
    #[gpui::test]
    fn a_plain_shell_has_a_peek_target_and_a_way_back(cx: &mut gpui::TestAppContext) {
        use crate::machines::{Remote, Spec};
        use crate::workbench::tests::{bench, fixture};
        let cx = cx.add_empty_window();
        let window = bench(cx, "here", Workspace::default());
        let far = Remote::new(Spec::new("far".into()));
        let w = fixture();
        window.update(cx, |this, _| {
            let cards = fibo_core::remote_cards::cards(&w, this.store.recognition(), now());
            crate::sync::lock(&far.view).terminals = cards;
            this.machines.push(far);
            let row = this
                .remote_card(0, "t0")
                .expect("a plain shell can open in a peek");
            assert!(!listed_card(&row.card));
            let (_, back) = this.remote_row_with_key("far", &row.key).unwrap();
            assert_eq!(back.card.id, "t0");
        });
    }

    #[test]
    fn unlinked_live_remote_terminal_can_be_pinned_and_opened() {
        let pin = SessionAction::Pin("pty-unlinked".into());
        assert_eq!(
            resolve_remote_action(&pin, None, false, true),
            RemoteDispatch::Pin("pty-unlinked")
        );
        assert_eq!(
            resolve_remote_action(&pin, Some("sess-1".into()), true, true),
            RemoteDispatch::Pin("pty-unlinked")
        );
        assert_eq!(
            resolve_remote_action(&SessionAction::Open, None, true, true),
            RemoteDispatch::OpenCard
        );
        assert_eq!(
            resolve_remote_action(&SessionAction::Open, None, false, true),
            RemoteDispatch::OpenTerminal
        );
        assert_eq!(
            resolve_remote_action(&SessionAction::Rename, None, false, true),
            RemoteDispatch::Ignore
        );
        assert_eq!(
            resolve_remote_action(&SessionAction::Rename, Some("sess-1".into()), true, true),
            RemoteDispatch::Session("sess-1".into())
        );
    }
}
