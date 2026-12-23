//! 额度恢复后接着做: the box on a card whose turn the usage limit ended, and the line under
//! it saying when it goes on, what holds it back, or what came of it. What may be ticked and
//! every word come from core (`model/scheduled.rs`); the host does the sending.
use super::hooks::tick_box;
use super::*;
use fibo_core::model::Step;

/// What a card shows of it: the box, ticked or not, and a line.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    /// None: nothing to tick here any more.
    ticked: Option<bool>,
    line: Option<String>,
}

fn shown(w: &Workspace, session: &str, now: u64) -> Option<Shown> {
    let entry = w.scheduled_for(session);
    let pending = entry.is_some_and(|e| e.waiting() || matches!(e.step, Step::Acting { .. }));
    let offer = w.continue_offer(session);
    let ticked = if pending {
        Some(true)
    } else {
        offer.map(|_| false)
    };
    let line = match (entry, offer) {
        (Some(e), _) => Some(e.words(now)),
        (None, Some(at)) if at > now => Some(t!(
            "额度预计 {when} 恢复",
            when = fibo_core::time::upcoming(at, now)
        )),
        (None, Some(_)) => Some(t!("恢复时间已过，勾上后先确认额度再发").into()),
        (None, None) => None,
    };
    (ticked.is_some() || line.is_some()).then_some(Shown { ticked, line })
}

impl Workbench {
    /// The box and its line. `brief`: a board card, which speaks only while there is
    /// something to tick; the drawer also says what came of it afterwards. `self` owns the
    /// session; `host` is its machine when another window shows the card.
    pub(super) fn continue_row(
        &self,
        session: &str,
        brief: bool,
        host: Option<&str>,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let content = self.workspace.content.get(session)?;
        let Shown { ticked, line } = shown(&self.workspace, session, now())?;
        // Core offers it only for the turn the limit ended, so no box means that has passed.
        if brief && ticked.is_none() {
            return None;
        }
        let turn = content.turn_key.clone();
        let (id, host) = (session.to_owned(), host.map(str::to_owned));
        Some(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .children(ticked.map(|on| {
                    tick_box("continue-after-quota", on, t!("额度恢复后接着做").into()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.continue_after_quota(host.as_deref(), &id, &turn, !on, cx);
                        }),
                    )
                }))
                .children(line.map(|line| {
                    div()
                        .min_w_0()
                        .text_size(px(T::META))
                        .text_color(T::color(T::muted()))
                        .child(line)
                }))
                .id(gpui::SharedString::from(format!("continue-{session}")))
                .into_any_element(),
        )
    }
    /// Ticks or unticks it on the machine that owns the session.
    pub(super) fn continue_after_quota(
        &mut self,
        host: Option<&str>,
        session: &str,
        turn: &str,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        let (session, turn) = (session.to_owned(), turn.to_owned());
        self.on_sidebar_owner(host, cx, |owner, cx| {
            owner.edit(Edit::ContinueAfterQuota { session, turn, on }, cx)
        });
    }
}

#[cfg(all(test, feature = "visual-test"))]
pub(super) use tests::stopped;
#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::content::Turn;

    const LIMIT: &str = "You've hit your 5-hour limit · resets 3pm (UTC)";

    /// The sample's failed session, stopped by its limit in a live terminal.
    pub(in crate::workbench) fn stopped() -> (Workspace, String) {
        let mut w = fibo_core::sample::every_state();
        w.scheduled = Some(Default::default());
        let live = |w: &Workspace, s: &AgentSession| live_terminal(w, s).is_some();
        let i = (w.agent_sessions.iter())
            .position(|s| s.current && live(&w, s))
            .expect("a live session in the sample");
        let mut s = (*w.agent_sessions[i]).clone();
        s.runtime = Agent::Claude;
        s.transcript = "/log.jsonl".into();
        let id = s.id.clone();
        w.agent_sessions[i] = s.into();
        let mut c = w
            .content
            .get(&id)
            .map(|c| (**c).clone())
            .unwrap_or_default();
        c.turn = Turn::Error;
        c.turn_key = "k".into();
        c.error = LIMIT.into();
        c.signal_at = 1_797_000_000;
        w.content.insert(id.clone(), c.into());
        (w, id)
    }

    #[test]
    fn the_box_starts_unticked_and_says_when() {
        let (mut w, id) = stopped();
        let at = w.continue_offer(&id).unwrap();
        let before = shown(&w, &id, at - 60).unwrap();
        assert_eq!(before.ticked, Some(false));
        assert!(before.line.unwrap().contains("恢复"));
        w.edit(Edit::ContinueAfterQuota {
            session: id.clone(),
            turn: "k".into(),
            on: true,
        })
        .unwrap();
        assert_eq!(shown(&w, &id, at - 60).unwrap().ticked, Some(true));
        // Settled: the outcome stays readable, and a turn still standing can be ticked again.
        let entry = w.scheduled.as_mut().unwrap().get_mut(&id).unwrap();
        entry.step = Step::Dropped {
            at,
            why: fibo_core::model::Dropped::GaveUp,
        };
        let after = shown(&w, &id, at + 60).unwrap();
        assert_eq!(after.ticked, Some(false));
        assert!(after.line.unwrap().starts_with("没有自动发"));
    }

    #[test]
    fn nothing_is_shown_for_other_failures_or_an_older_host() {
        let (mut w, id) = stopped();
        w.scheduled = None;
        assert_eq!(shown(&w, &id, 0), None);
        let (mut w, id) = stopped();
        let mut c = (*w.content[&id]).clone();
        c.error = "API Error: 529".into();
        w.content.insert(id.clone(), c.into());
        assert_eq!(shown(&w, &id, 0), None);
    }
}
