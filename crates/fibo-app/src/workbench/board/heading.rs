//! What the board's heading counts: 「N 个没收尾」, the number the status bar, the
//! sidebar's foot, the board's list page and the ⌘P palette say for this machine too
//! (#520). Each card's column is core's
//! (`status_group::column`, and the other host's for its cards), and which columns are
//! not wrapped up is core's too (`Column::unfinished`).
use super::remote::RemoteCard;
use super::*;

/// The sessions on the board, each with its column: every one core puts on it that is not
/// hidden as automation or put aside, and that `keep` lets through (the board's filters).
pub(in crate::workbench) fn board_sessions_in(
    w: &Workspace,
    now: u64,
    keep: impl Fn(&AgentSession) -> bool,
) -> Vec<(Column, &AgentSession)> {
    w.agent_sessions
        .iter()
        .map(|s| &**s)
        .filter(|s| sessions::session_hidden_in(w, s).is_none() && keep(s))
        .filter_map(|s| column_of(w, s, now).map(|c| (c, s)))
        .collect()
}

/// 没收尾 on the board: this machine's cards, then other machines' whose host is online.
/// 很久没动 has its own count beside the heading and 做完了 is wrapped up, so neither is in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::workbench) struct Unfinished {
    pub(in crate::workbench) here: usize,
    pub(in crate::workbench) elsewhere: usize,
}

pub(in crate::workbench) fn unfinished_on(
    sessions: &[(Column, &AgentSession)],
    remote: &[RemoteCard],
) -> Unfinished {
    Unfinished {
        here: sessions.iter().filter(|(c, _)| c.unfinished()).count(),
        elsewhere: remote
            .iter()
            .filter(|r| r.online && r.column.unfinished())
            .count(),
    }
}

/// The ⌘P palette's counts above an empty query: each column not wrapped up, in the
/// board's order, with how many sessions search can show are in it. They add up to the
/// board heading's number; a space put aside is searched but not counted.
pub(in crate::workbench) fn palette_counts(
    w: &Workspace,
    now: u64,
) -> Vec<(Column, &'static str, usize)> {
    let groups: Vec<Column> = (w.agent_sessions.iter())
        .filter(|s| sessions::automation_hidden_in(w, s).is_none())
        .filter_map(|s| fibo_core::status_group::unfinished_column(w, s, now))
        .collect();
    Column::ALL
        .into_iter()
        .filter(|c| c.unfinished())
        .map(|c| (c, c.label(), groups.iter().filter(|g| **g == c).count()))
        .collect()
}

/// The board's list page (稍后再看与已结束, 已隐藏): what it lists that is not wrapped
/// up, which is the board heading's number, though 很久没动 and 刚开 are listed too.
pub(in crate::workbench) fn list_words(w: &Workspace, open: &[&AgentSession], now: u64) -> String {
    let unfinished = (open.iter())
        .filter(|s| fibo_core::status_group::unfinished(w, s, now))
        .count();
    t!(
        "{unfinished} 个没收尾 · 按要你做什么分好了组 · Esc 回到工作区",
        unfinished
    )
}

/// The state whose color a column's mark takes, as its heading's icon does.
pub(in crate::workbench) fn column_tone(c: Column) -> Status {
    match c {
        Column::Running => Status::Running,
        Column::Needs => Status::Waiting,
        Column::Review => Status::Paused,
        Column::Done => Status::Closed,
        Column::Stale => Status::Stale,
        Column::Todo => Status::Fresh,
    }
}

/// The heading's words for those counts.
pub(in crate::workbench) fn heading_words(open: Unfinished) -> String {
    match open {
        Unfinished { here, elsewhere: 0 } => t!("{open} 个没收尾 · Esc 回到工作区", open = here),
        Unfinished { here, elsewhere } => t!(
            "本机 {here} 个没收尾 · 其他电脑 {elsewhere} 个 · Esc 回到工作区",
            here,
            elsewhere
        ),
    }
}

#[cfg(test)]
#[path = "heading_tests.rs"]
mod tests;
