//! The window lists history; the same workbench that supplied a row opens its card.
use super::*;

pub(super) struct History<'a> {
    pub(super) owner: &'a Workbench,
    pub(super) remote: Option<(String, &'a str)>,
    pub(super) ended: Vec<&'a AgentSession>,
}

/// The board has already resolved the route (including aliases). Only compare
/// space ids inside its own workspace.
fn ended_on<'a>(
    w: &'a Workspace,
    at: u64,
    space: Option<&str>,
    since: Option<u64>,
    agent: Option<Agent>,
) -> Vec<&'a AgentSession> {
    history_sessions_in(w, at, false, |s| {
        space.is_none_or(|id| w.session_space(s) == Some(id))
            && since.is_none_or(|since| changed_since(w, s, since))
            && agent.is_none_or(|a| a == s.runtime)
    })
    .1
}

impl Workbench {
    pub(super) fn remote_history<'a>(&self, at: u64, cx: &'a gpui::App) -> Vec<History<'a>> {
        self.board_machines()
            .filter_map(|(i, space)| {
                let host = self.machine_host(i)?;
                let owner = self.sidebar_owner(i)?.read(cx);
                let instance = owner.store.workspace_instance()?;
                if hosts::embedded_link(&owner.store) != crate::machines::Link::Online {
                    return None;
                }
                let ended = ended_on(
                    &owner.workspace,
                    at,
                    space,
                    self.overview.changed_only.then_some(self.overview.since),
                    self.overview.agent,
                );
                Some(History {
                    owner,
                    remote: Some((host, instance)),
                    ended,
                })
            })
            .collect()
    }

    /// Revalidate the captured owner before showing any controls. In particular
    /// a reused route or the same session id here must never receive this click.
    fn open_history_row(
        &mut self,
        remote: Option<&(String, String)>,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some((host, instance)) = remote {
            let Some(view) = self
                .machine_index(host)
                .filter(|&i| self.listed_machine(i))
                .and_then(|i| self.sidebar_owner(i))
            else {
                return;
            };
            let owner = view.read(cx);
            if owner.store.workspace_instance() != Some(instance)
                || hosts::embedded_link(&owner.store) != crate::machines::Link::Online
                || !owner.workspace.agent_sessions.iter().any(|s| {
                    s.id == id
                        && !s.outcome.needs_review(now())
                        && sessions::session_hidden_in(&owner.workspace, s).is_none()
                })
            {
                return;
            }
            view.update(cx, |w, cx| {
                w.overview.filter_space = None;
                w.overview.changed_only = false;
                w.overview.agent = None;
                w.overview.closed_only = false;
                w.overview.show_closed = true;
                w.overview.drawer = None;
                w.go(Navigate::HereCard, cx);
                w.open_history_row(None, id, cx);
            });
            self.close_peek(cx);
            self.draw_over_board(host.clone(), cx);
        } else {
            self.overview.here_more = None;
            self.overview.here = Some(id.to_owned());
        }
        cx.notify();
    }

    pub(super) fn ended_rows(
        &self,
        mut view: gpui::Stateful<gpui::Div>,
        groups: Vec<History<'_>>,
        first: usize,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut index = first;
        for group in groups {
            for s in group.ended {
                let sid = s.id.clone();
                let title = group.owner.session_title(s);
                let mut text = format!("{} · {}", title, outcome_label(&s.outcome));
                let mut key = format!("closed-{sid}");
                let remote = group.remote.as_ref().map(|(host, instance)| {
                    key = format!("remote-closed-{}-{host}-{sid}", host.len());
                    text = format!("{} · {text}", sidebar_machines::machine_label(host));
                    (host.clone(), instance.to_string())
                });
                let expanded = remote.is_none() && self.overview.here.as_ref() == Some(&s.id);
                if expanded && self.hosts.embedded && self.nav.pending_focus {
                    self.overview.scroll.scroll_to_top_of_item(index);
                }
                view =
                    view.child(
                        div()
                            .p(px(T::S8))
                            .child(button(gpui::SharedString::from(key), text).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.open_history_row(remote.as_ref(), &sid, cx)
                                }),
                            ))
                            .when(expanded, |d| d.child(self.here_card(s, false, cx))),
                    );
                index += 1;
            }
        }
        view
    }

    #[cfg(feature = "visual-test")]
    pub(crate) fn visual_open_ended_row(&mut self, cx: &mut Context<Self>) {
        self.show_overview(cx);
        self.overview.show_closed = true;
        let groups = self.remote_history(now(), cx);
        assert_eq!(groups.iter().map(|g| g.ended.len()).sum::<usize>(), 1);
        let group = groups.iter().find(|g| !g.ended.is_empty()).unwrap();
        let sid = group.ended[0].id.clone();
        let (host, instance) = group.remote.as_ref().unwrap();
        let source = (host.clone(), instance.to_string());
        self.open_history_row(Some(&(source.0.clone(), "retired".into())), &sid, cx);
        assert!(self.hosted_view().is_none());
        self.open_history_row(Some(&source), &sid, cx);
        let owner = self.hosted_view().unwrap();
        assert_eq!(owner.read(cx).overview.here.as_ref(), Some(&sid));
        assert!(self.overview.here.is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_history_respects_space_changes_and_deferred_expiry() {
        let mut w = fibo_core::sample::every_state();
        let original = w
            .agent_sessions
            .iter()
            .find(|s| s.id == "review")
            .unwrap()
            .clone();
        let at = now();
        w.agent_sessions.clear();
        for (id, outcome) in [
            (
                "later",
                Outcome::Deferred {
                    until: at + 60,
                    reason: String::new(),
                },
            ),
            (
                "past",
                Outcome::Deferred {
                    until: at - 60,
                    reason: String::new(),
                },
            ),
            ("closed", Outcome::Completed),
            ("dropped", Outcome::Abandoned),
            ("open", Outcome::Open),
        ] {
            let mut s = original.clone();
            s.id = id.into();
            s.outcome = outcome;
            w.content.insert(id.into(), w.content["review"].clone());
            w.agent_sessions.push(s);
        }
        let space = w.session_space(&original).unwrap();
        let rows = ended_on(&w, at, Some(space), None, None);
        assert_eq!(
            rows.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["later", "closed", "dropped"]
        );
        assert!(ended_on(&w, at, Some("another"), None, None).is_empty());
        assert!(ended_on(&w, at, None, Some(u64::MAX), None).is_empty());
        assert_eq!(
            ended_on(&w, at + 61, None, None, Some(original.runtime)).len(),
            2
        );
    }
}
