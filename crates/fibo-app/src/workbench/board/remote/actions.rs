//! What a stopped session's card offers when another machine runs it: the rows a card of
//! this machine has, read from its owner's workspace and carried out there.
use super::*;

impl Workbench {
    /// The workbench that owns `card`, and the card's session and folder there, while it is
    /// connected and still the host whose list the card came from.
    pub(super) fn card_owner<'a>(
        &self,
        card: &'a RemoteCard,
        instance: Option<&str>,
        cx: &'a App,
    ) -> Option<(&'a Workbench, &'a str, &'a str)> {
        let owner = self.sidebar_owner(card.index)?.read(cx);
        let (session, cwd) = card.session_source(instance, owner.store.workspace_instance())?;
        Some((owner, session, cwd))
    }

    /// An ended card opens its transcript on its machine's board, just as a local
    /// card opens the drawer. Only the drawer's explicit continue action resumes it.
    pub(in crate::workbench) fn open_remote_board_session(
        &mut self,
        index: usize,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(host), Some(view)) = (self.machine_host(index), self.machine_view(index)) else {
            return false;
        };
        let over_board = self.board_in_front();
        let showed = view.update(cx, |w, cx| {
            if !w.workspace.agent_sessions.iter().any(|s| s.id == id) {
                return false;
            }
            w.overview.agent = None;
            w.overview.filter_space = None;
            w.overview.changed_only = false;
            w.overview.show_closed = false;
            w.overview.show_hidden = false;
            w.overview.card_menu = None;
            w.show_overview(cx);
            w.nav.drawer_over_board = over_board;
            w.overview.drawer = Some(id.to_owned());
            w.hosts.go = None;
            true
        });
        if showed {
            self.close_peek(cx);
            if over_board {
                self.cancel_pending_notice(cx);
                self.draw_over_board(host, cx);
                cx.notify();
            } else {
                self.show_host(host, None, window, cx);
            }
        }
        showed
    }

    /// 额度恢复后接着做 and 交给另一家. Absent while the machine is away, like its pull
    /// request, and with a host too old to list either.
    pub(super) fn remote_limit_rows(
        &self,
        card: &RemoteCard,
        instance: Option<&str>,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let Some((owner, session, _)) = self.card_owner(card, instance, cx) else {
            return Vec::new();
        };
        let host = self.machine_host(card.index);
        [
            owner.continue_row(session, true, host.as_deref(), cx),
            owner.pass_on_row(session, true, host.as_deref(), cx),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The evidence walk, a step at a time: both rows offered (0), ticked and listed by that
    /// host (1), then handed over, its words on screen in that machine's drawer (2).
    #[cfg(feature = "visual-test")]
    pub(crate) fn visual_remote_limit(
        &mut self,
        step: usize,
        first: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let host = self.machine_host(0).unwrap();
        let instance = crate::sync::lock(&self.machines[0].view)
            .snapshot
            .as_ref()
            .map(|(id, _)| id.clone());
        let Some(card) = self.machine_cards(0, None).pop() else {
            return false;
        };
        let id = card.session().unwrap().to_owned();
        let owner = self.machine_view(0).unwrap();
        let (turn, to) = {
            let w = &owner.read(cx).workspace;
            let turn = w.current_turn(&id).unwrap().to_owned();
            (turn, w.pass_on_to(&id).first().copied())
        };
        match (step, first) {
            (0, _) => {}
            (1, true) => self.continue_after_quota(Some(&host), &id, &turn, true, cx),
            (2, true) => self.open_pass_on(Some(&host), &id, &turn, to.unwrap(), window, cx),
            _ => {}
        }
        let rows = self.remote_limit_rows(&card, instance.as_deref(), cx).len();
        let owner = owner.read(cx);
        match step {
            0 => rows == 2,
            1 => (owner.workspace.scheduled_for(&id)).is_some_and(|e| e.waiting()),
            _ => {
                owner.visual_pass_on_read()
                    && owner.overview.drawer.as_ref() == Some(&id)
                    && self.hosts.showing.as_ref() == Some(&host)
            }
        }
    }
}

#[cfg(all(test, feature = "visual-test"))]
mod tests;
