//! 会话优先's list: what needs you, what runs, then 今天 and 更早. With other machines
//! configured their rows sort into the same sections by the same rule; each machine's own
//! host said what state they are in.
use super::sidebar_list::{
    End, Listed, RecentOrder, RowDetail, Unlinked, recent_order, split_today,
};
use super::sidebar_machines::{MachineList, MachineRow};
use super::sidebar_wasm::Closed;
use super::*;
use fibo_core::sidebar::Bucket;

mod one_line_row;
use one_line_row::OutOfSight;

#[derive(Clone, Copy)]
enum Item<'a> {
    Here(Listed<'a>),
    There(&'a MachineRow<'a>),
}

impl Workbench {
    pub(super) fn recent_time(&self, s: &AgentSession, bucket: Bucket) -> u64 {
        match bucket {
            Bucket::Running => self.turn_started(s),
            _ => None,
        }
        .unwrap_or_else(|| self.session_updated(s))
    }

    /// A group of what no longer moves, moving with its fold. The session in front stays
    /// when the group closes.
    fn history_rows(
        &self,
        key: &str,
        default: bool,
        items: Vec<Item>,
        current: Option<&str>,
        out: &mut Vec<gpui::AnyElement>,
        cx: &Context<Self>,
    ) {
        let open = self.sidebar.open(key, default);
        let showing = self.sidebar.showing(key, default);
        let (start, mut keep) = (out.len(), Vec::new());
        for item in items {
            let stays = match item {
                Item::Here(l) => current == Some(l.0.id.as_str()),
                Item::There(r) => r.shown,
            };
            if !showing && !stays {
                continue;
            }
            if !open && stays {
                keep.push(out.len());
            }
            out.push(match item {
                Item::Here(l) => {
                    self.note_row(out.len(), &l);
                    self.one_line_row(l, current, OutOfSight::Place, cx)
                }
                Item::There(r) => self.machine_row(r, None, cx),
            });
        }
        self.sidebar.reveal(key, start, &keep, out);
    }

    /// One grouping and detail rule for the combined list and every machine section.
    /// A section only changes where its fold state is kept.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn recent_rows(
        &self,
        host: Option<&str>,
        sessions: Vec<Listed>,
        remote: &[MachineList],
        terminals: &[Unlinked],
        closed: Option<&Closed>,
        current: Option<&str>,
        out: &mut Vec<gpui::AnyElement>,
        cx: &Context<Self>,
    ) {
        let fold_key = |key: &str| match host {
            Some(h) => format!(
                "{}:{}",
                Self::machine_section_key(h),
                key.trim_start_matches("recent:")
            ),
            None => key.to_owned(),
        };
        // Recent is unbounded. Only the local rows need a scroll marker here.
        let push = |out: &mut Vec<gpui::AnyElement>, l: Listed, d, e| {
            self.note_row(out.len(), &l);
            out.push(self.session_row(l, current, d, e, cx));
        };
        let rows: Vec<(Item, Bucket, Status, u64)> = sessions
            .iter()
            .map(|l| {
                let bucket = self.row_bucket(l);
                (Item::Here(*l), bucket, l.1, self.recent_time(l.0, bucket))
            })
            .chain(
                remote
                    .iter()
                    .flat_map(|m| &m.open)
                    .map(|r| (Item::There(r), r.bucket, r.l.1, r.when)),
            )
            .collect();
        let RecentOrder {
            fresh,
            need,
            running,
            stopped,
            quiet,
        } = recent_order(&rows);
        // What it asks or why it failed; with neither to show, what it is at now.
        let second = |from: &Workbench, l: &Listed| {
            from.row_detail(l.0, l.1).or_else(|| {
                from.workspace
                    .content
                    .get(&l.0.id)
                    .map(|c| fibo_core::content::short(&c.headline(), 100))
                    .filter(|h| !h.trim().is_empty())
                    .map(RowDetail::Text)
            })
        };
        // No second source of "new": the frontmost shell, then its recognised
        // Agent, then its fresh conversation occupy the same place in this list.
        let here = self.in_front(cx);
        let route = self.front_listed_route();
        let mut pending = Vec::new();
        let mut asking = Vec::new();
        let mut working = Vec::new();
        let mut other = Vec::new();
        for t in terminals {
            let focused = t.focused(here.as_deref(), route);
            let group = match t.section(focused) {
                Some(Bucket::Fresh) => &mut pending,
                Some(Bucket::Attention) => &mut asking,
                Some(Bucket::Running) => &mut working,
                _ => &mut other,
            };
            group.push((t, focused));
        }
        let count = fresh.len() + pending.len();
        if count > 0 {
            out.push(Self::flat_group(Status::Fresh.label(), count).into_any_element());
        }
        // Keep the selected pane first across the binding handoff.
        let linked = |item: &Item| match item {
            Item::Here(l) => current == Some(l.0.id.as_str()),
            Item::There(r) => r.shown,
        };
        let (front, fresh): (Vec<_>, Vec<_>) = fresh.into_iter().partition(linked);
        let render_fresh = |item: Item, out: &mut Vec<gpui::AnyElement>| match item {
            Item::Here(l) => push(out, l, None, End::State),
            Item::There(r) => out.push(self.machine_row(r, None, cx)),
        };
        for item in front {
            render_fresh(item, out);
        }
        pending.sort_by_key(|(_, focused)| !focused);
        for (row, focused) in pending {
            out.extend(self.unlinked_row(row, focused, true, cx));
        }
        for item in fresh {
            render_fresh(item, out);
        }
        for (key, title, rows, loose, default) in [
            (
                "recent:need",
                fibo_core::status::needs_you_word(),
                need,
                asking,
                true,
            ),
            (
                "recent:running",
                Status::Running.label(),
                running,
                working,
                true,
            ),
            ("recent:terminals", t!("其他终端"), Vec::new(), other, false),
        ] {
            let count = rows.len() + loose.len();
            if count == 0 {
                continue;
            }
            let part = key;
            let key = &fold_key(part);
            out.push(self.flat_fold(key, title, count, default, cx));
            let open = self.sidebar.open(key, default);
            let showing = self.sidebar.showing(key, default);
            let (start, mut keep) = (out.len(), Vec::new());
            for (row, focused) in loose {
                if !open && focused {
                    keep.push(out.len());
                }
                if showing || focused {
                    out.extend(self.unlinked_row(row, focused, true, cx));
                }
            }
            for item in rows {
                let stays = linked(&item);
                if !showing && !stays {
                    continue;
                }
                if !open && stays {
                    keep.push(out.len());
                }
                // 等后台 says what will wake it, and a finished turn what it left
                // running: both are worth the second line.
                let asks = |from: &Workbench, l: &Listed| {
                    l.1.blocked()
                        || l.1 == Status::Background
                        || fibo_core::status::left_behind_detail(&from.workspace, l.0).is_some()
                };
                let detail = |from: &Workbench, l: &Listed| {
                    let ask = || asks(from, l).then(|| second(from, l)).flatten();
                    // 等后台 sits in 在跑 with its turn over (12-03): it says what will
                    // wake it, not a turn's latest record.
                    if l.1 == Status::Background {
                        return ask();
                    }
                    recent_detail_in(&from.workspace, l.0, part, ask)
                };
                match item {
                    Item::Here(l) => match detail(self, &l) {
                        // Every finished or cut-off turn sits here, and most are below the
                        // window: as many rows as history has, so built the same way.
                        None if part == "recent:need" => {
                            self.note_row(out.len(), &l);
                            out.push(self.one_line_row(l, current, OutOfSight::Keys, cx));
                        }
                        second => push(out, l, second, End::State),
                    },
                    Item::There(r) => out.push(self.machine_row(r, detail(r.from, &r.l), cx)),
                }
            }
            self.sidebar.reveal(key, start, &keep, out);
        }
        // What is no longer moving, open in a tab or closed: today's in full, the
        // rest folded into one line, as flat.html has it.
        let history: Vec<(Item, u64)> = stopped
            .into_iter()
            .chain(quiet)
            .chain(remote.iter().flat_map(|m| m.closed.iter().map(Item::There)))
            .chain(
                closed
                    .into_iter()
                    .flat_map(|c| c.rows.iter().copied().map(Item::Here)),
            )
            .map(|item| {
                let at = match item {
                    Item::Here(l) => self.session_updated(l.0),
                    Item::There(r) => r.from.session_updated(r.l.0),
                };
                (item, at)
            })
            .collect();
        let (today, older) = split_today(history, crate::model::time::now());
        if !today.is_empty() {
            let today_key = fold_key("recent:today");
            out.push(self.flat_fold(&today_key, t!("最近 24 小时"), today.len(), true, cx));
            self.history_rows(&today_key, true, today, current, out, cx);
        }
        // Older ones a module was not handed are still counted, and open in 鸟瞰.
        let unlisted = closed.map_or(0, |c| c.total.saturating_sub(c.rows.len()));
        let overflow = unlisted + remote.iter().map(|m| m.overflow).sum::<usize>();
        if !older.is_empty() || overflow > 0 {
            // A heading beside 今天, not a line under it: as a quiet line it hung under a
            // folded 今天 as if it were one of its rows. Narrowed to one space the list is
            // short, so it opens by itself.
            let older_key = fold_key("recent:older");
            let default = self.sidebar.filtered_space(host).is_some()
                || (host.is_none()
                    && self
                        .machine_scope()
                        .and_then(|i| self.machine_space_of(i))
                        .is_some());
            let open = self.sidebar.open(&older_key, default);
            let count = older.len() + overflow;
            out.push(self.flat_fold(&older_key, t!("历史会话"), count, default, cx));
            self.history_rows(&older_key, default, older, current, out, cx);
            if open && unlisted > 0 {
                out.push(self.flat_closed_more(None, unlisted, cx));
            }
            for machine in remote.iter().filter(|m| open && m.overflow > 0) {
                out.push(self.flat_closed_more(Some(machine.host.clone()), machine.overflow, cx));
            }
        }
    }
}

/// A row's second line in 要你处理 or 在跑. What asks you or failed gets one (`ask`): the
/// question is what you act on. A running one gets one only once its log names a tool or
/// command this turn (`正在改 tabs.rs`), never the ask its title already says, so a list of
/// fresh turns still reads one line each (#516). A finished turn reads from its mark.
fn recent_detail_in(
    w: &Workspace,
    s: &AgentSession,
    section: &str,
    ask: impl FnOnce() -> Option<RowDetail>,
) -> Option<RowDetail> {
    match section {
        "recent:need" => ask(),
        "recent:running" => super::sessions::running_line_in(w, s).map(RowDetail::Text),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    /// 「这个排列位置有很大的问题」: 更早 drawn as a quiet indented line hung under a folded
    /// 今天 as if it were one of its rows. It is a heading like 今天, beside it.
    #[test]
    fn earlier_is_a_heading_beside_today() {
        let src = include_str!("sidebar_recent.rs");
        let body = &src[..src.find("#[cfg(test)]").unwrap()];
        assert!(body.contains("self.flat_fold(&older_key"));
        assert!(body.contains("self.flat_fold(&today_key"));
    }

    /// 在跑's rows said nothing of what the Agent was doing (#516). Here and on another
    /// machine they say its latest record this turn; 要你处理 still says only what it asks.
    #[test]
    fn a_running_row_says_what_its_turn_is_at() {
        use super::super::sidebar_list::RowDetail;
        let mut w = super::super::tests::fixture();
        let s = w.agent_sessions[0].clone();
        w.content.insert(
            s.id.clone(),
            std::sync::Arc::new(super::super::sessions::running_turn(
                "crates/app/src/tabs.rs",
            )),
        );
        let running = super::recent_detail_in(&w, &s, "recent:running", || {
            panic!("a running row has no question to show")
        });
        assert!(matches!(running, Some(RowDetail::Text(t)) if t == "正在改 tabs.rs"));
        assert!(super::recent_detail_in(&w, &s, "recent:need", || None).is_none());
        // Both kinds of row take their second line from it.
        let src = include_str!("sidebar_recent.rs");
        let body = &src[..src.find("#[cfg(test)]").unwrap()];
        assert!(body.contains("Item::Here(l) => match detail(self, &l) {"));
        assert!(body.contains("second => push(out, l, second, End::State)"));
        assert!(body.contains("self.machine_row(r, detail(r.from, &r.l), cx)"));
    }
}
