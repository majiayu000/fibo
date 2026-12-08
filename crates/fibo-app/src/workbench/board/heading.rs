//! What the board's heading counts: 「N 个没收尾」, the number the status bar and the
//! sidebar's foot say for this machine too (#520). Each card's column is core's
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
