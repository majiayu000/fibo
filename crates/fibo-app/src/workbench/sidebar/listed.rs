//! Choose the same sessions before decorating a row with its machine and click target.
use super::*;
use crate::workbench::{
    sidebar_list::Listed,
    sidebar_wasm::{CLOSED_SHOWN, Closed},
};
use fibo_core::sidebar::Grouping;
use std::cmp::Reverse;

#[derive(Default)]
pub(in crate::workbench) struct SidebarRows<'a> {
    pub pinned: Vec<Listed<'a>>,
    pub open: Vec<Listed<'a>>,
    pub closed: Closed<'a>,
    pub recent_closed: usize,
}

impl Workbench {
    pub(in crate::workbench) fn sidebar_rows(
        &self,
        only: Option<&str>,
        group: Grouping,
    ) -> SidebarRows<'_> {
        select_rows(
            &self.workspace,
            &self.resuming.resumed,
            &self.attention.unseen,
            self.pins(),
            only,
            group,
        )
    }
}

fn select_rows<'a>(
    w: &'a Workspace,
    resumed: &std::collections::HashMap<String, String>,
    unseen: &std::collections::HashSet<String>,
    pins: &[String],
    only: Option<&str>,
    group: Grouping,
) -> SidebarRows<'a> {
    use crate::workbench::sessions::{session_hidden_in, session_open_in};
    let mut rows = SidebarRows::default();
    let mut ended = Vec::new();
    let mut open = Vec::new();
    let listed = |s: &'a AgentSession| {
        let (g, attention) = session_status(w, unseen, s);
        (s, g, attention)
    };
    for (i, s) in w.agent_sessions.iter().map(|s| &**s).enumerate() {
        if session_hidden_in(w, s).is_some()
            || only.is_some_and(|id| w.session_space(s) != Some(id))
        {
            continue;
        }
        if session_open_in(w, resumed, s) {
            let l = listed(s);
            let time = if l.1 == Status::Running {
                w.content.get(&s.id).and_then(|c| c.running_since())
            } else {
                None
            }
            .unwrap_or_else(|| w.session_updated(s));
            let pinned = s.terminal.as_ref().is_some_and(|id| pins.contains(id))
                && live_terminal(w, s).is_some();
            open.push((l, pinned, Reverse(time), Reverse(i)));
        } else if s.managed() {
            if group != Grouping::Recent && closed_recently(w, s) {
                rows.recent_closed += 1;
            }
            rows.closed.total += 1;
            if matches!(group, Grouping::Recent | Grouping::Wasm) {
                ended.push((Reverse(w.session_updated(s)), i, s));
            }
        }
    }
    // A pin removes the status tier. Both lists break a tie by the same workspace index.
    open.sort_unstable_by_key(|((_, g, attention), pin, time, index)| {
        ((!*pin).then(|| sidebar_rank(*g, *attention)), *time, *index)
    });
    for (l, pinned, ..) in open {
        if pinned {
            rows.pinned.push(l)
        } else {
            rows.open.push(l)
        }
    }
    // The cap applies within the chosen space. Only compute status for the rows we draw.
    let key = |(time, i, _): &(Reverse<u64>, usize, &AgentSession)| (*time, *i);
    if ended.len() > CLOSED_SHOWN {
        ended.select_nth_unstable_by_key(CLOSED_SHOWN, key);
        ended.truncate(CLOSED_SHOWN);
    }
    ended.sort_unstable_by_key(key);
    rows.closed.rows = ended.into_iter().map(|(_, _, s)| listed(s)).collect();
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn pin_time_beats_pin_order_and_ties_keep_the_latest_workspace_index() {
        let mut w = fibo_core::sample::every_state();
        let pins = [
            "pty-running".into(),
            "pty-split".into(),
            "pty-split-two".into(),
        ];
        Arc::make_mut(w.content.get_mut("split").unwrap()).turn_started -= 60;
        for group in [Grouping::Recent, Grouping::Directory] {
            let rows = select_rows(
                &w,
                &Default::default(),
                &Default::default(),
                &pins,
                None,
                group,
            );
            assert_eq!(
                rows.pinned
                    .iter()
                    .map(|r| r.0.id.as_str())
                    .collect::<Vec<_>>(),
                ["split-two", "running", "split"]
            );
            assert!(
                rows.open
                    .iter()
                    .all(|r| !pins.contains(r.0.terminal.as_ref().unwrap()))
            );
            let unpinned = select_rows(
                &w,
                &Default::default(),
                &Default::default(),
                &[],
                None,
                group,
            );
            assert_eq!(
                unpinned
                    .open
                    .iter()
                    .filter(|r| r.1 == Status::Running)
                    .map(|r| r.0.id.as_str())
                    .collect::<Vec<_>>(),
                ["split-two", "running", "split"]
            );
        }
    }

    #[test]
    fn a_space_gets_its_own_history_limit_and_directories_get_only_live_rows() {
        let mut w = fibo_core::sample::every_state();
        let mut s = (**w.agent_sessions.iter().find(|s| s.id == "exited").unwrap()).clone();
        w.terminals
            .iter_mut()
            .find(|t| t.id == "pty-exited")
            .unwrap()
            .space = "old".into();
        s.current = false;
        w.agent_sessions.clear();
        let content = w.content["review"].clone();
        for i in 0..=CLOSED_SHOWN + 1 {
            if i > 0 {
                s.terminal = Some("pty-running".into());
            }
            s.id = format!("ended-{i}");
            let mut c = content.clone();
            Arc::make_mut(&mut c).updated += i as u64;
            w.content.insert(s.id.clone(), c);
            w.agent_sessions.push(s.clone().into());
        }
        let rows = |only, group| {
            select_rows(
                &w,
                &Default::default(),
                &Default::default(),
                &[],
                only,
                group,
            )
        };
        let all = rows(None, Grouping::Recent);
        assert_eq!(all.closed.total, CLOSED_SHOWN + 2);
        assert_eq!(all.closed.rows.len(), CLOSED_SHOWN);
        assert_eq!(all.closed.rows.last().unwrap().0.id, "ended-2");
        let old = rows(Some("old"), Grouping::Recent);
        assert_eq!(old.closed.total, 1);
        assert_eq!(old.closed.rows[0].0.id, "ended-0");
        let dir = rows(None, Grouping::Directory);
        assert!(dir.open.is_empty() && dir.closed.rows.is_empty());
        assert_eq!(dir.recent_closed, CLOSED_SHOWN + 2);
    }
}
