//! An explicit end can arrive again without an intervening prompt, for
//! example after a background wakeup. A later tool result is not an end.
use super::*;

pub(super) const LOG_SIGNAL: &str = "日志";

fn ended(turn: Turn) -> bool {
    matches!(turn, Turn::Completed | Turn::Error | Turn::Interrupted)
}

fn advance(card: &mut Content, at: u64, signal: &str) {
    if at > card.signal_at && at >= card.turn_started {
        card.signal_at = at;
        card.updated = card.updated.max(at);
        card.signal = signal.into();
        card.signal_detail.clear();
    }
}

impl Parser {
    pub(super) fn repeated_end(&mut self, before: Turn, from: usize, signal: &str) {
        if before == self.card.turn && ended(before) {
            if let Some(r) = self.records[from..].iter().rev().find(|r| r.kind == "turn") {
                advance(&mut self.card, r.at, signal);
            }
        }
    }
}

// Old cards can still have the first prompt's time after a partial read,
// or the first stop's time after a second stop. Look up only inconsistent
// cards, by the current file's primary key, before resuming or displaying.
pub(super) fn restore(db: &Connection, path: &str, card: &mut Content) -> io::Result<()> {
    if !ended(card.turn) {
        return Ok(());
    }
    let start = card.turn_started.max(card.asks.last().map_or(0, |q| q.at));
    // Older tail reads can leave the prompt itself as the apparent end.
    if card.signal_at > start && card.signal_at >= card.updated {
        return Ok(());
    }
    let last = db
        .prepare_cached(
            "SELECT text,at FROM session_records WHERE path=?1
             AND inode=(SELECT inode FROM log_files WHERE path=?1)
             AND kind='turn' ORDER BY offset DESC,ordinal DESC LIMIT 1",
        )
        .map_err(db::db_err)?
        .query_row([path], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .optional()
        .map_err(db::db_err)?;
    if let Some((state, at)) = last {
        let at = at.max(0) as u64;
        if state == format!("{:?}", card.turn) && at >= start {
            advance(card, at, LOG_SIGNAL);
        }
    }
    Ok(())
}
