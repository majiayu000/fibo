//! Recover the current prompt and turn from the bounded gap before a recent log's first read.
use super::*;
use std::io::{BufRead, BufReader};

impl Index {
    pub(super) fn recover_before_tail(
        &mut self,
        runtime: Agent,
        file: &mut File,
        mut source: Source,
        read_to: u64,
        parser: &mut crate::content::Parser,
    ) -> io::Result<()> {
        use fibo_core::content::Turn;

        // A first prompt with a pasted image may itself span the whole tail.
        // Before the first reply, the prefix's turn start is the only evidence.
        let mid_turn = parser.records.iter().any(|r| {
            matches!(r.kind.as_str(), "assistant" | "tool_result")
                || (r.kind == "turn" && r.text == "Running" && r.source.offset < source.offset)
        });
        // The prefix found a prompt but the tail says nothing of a turn: a new Claude
        // writes over 128 KiB of request blobs within a second of its first prompt, so a
        // first read then has the prompt only in the prefix. Left Unknown with a prompt,
        // the card reads 等你验收 until a later record moves it (v0.1.6 `st.new`).
        let prompted = !parser.card.asks.is_empty();
        let mut need_turn = parser.card.turn == Turn::Unknown && (mid_turn || prompted);
        let mut need_ask = (mid_turn || prompted || parser.card.turn != Turn::Unknown)
            && parser
                .card
                .asks
                .last()
                .is_none_or(|q| q.source.offset < source.offset);
        // Some logs put the start before a large block of instructions and the
        // user message after it. The tail can already have both question and end.
        let mut need_start = parser.card.turn_start_source.is_none()
            && (need_ask
                || need_turn
                || mid_turn
                || !matches!(parser.card.turn, Turn::Unknown | Turn::Running));
        if !need_turn && !need_ask && !need_start {
            return Ok(());
        }

        // Start the probe just after the record cut by the tail boundary. The
        // preceding byte makes an already aligned boundary cost only one byte logically.
        file.seek(SeekFrom::Start(source.offset - 1))?;
        let limit = (read_to - source.offset + 1).min(128 * 1024 + 1);
        let mut reader = BufReader::new((&mut *file).take(limit));
        let tail = source.offset - 1 + reader.skip_until(b'\n')? as u64;
        self.counts.bytes += limit - reader.into_inner().limit();

        // A long reply can push its prompt outside the 128 KiB tail even when the
        // tail records a completed turn. The prefix still names the conversation.
        // Use the same lookback bounds as recovering a turn that is still running.
        for window in [1024 * 1024u64, 8 * 1024 * 1024] {
            let start = tail.saturating_sub(window + 1);
            file.seek(SeekFrom::Start(start))?;
            let mut body = Vec::new();
            (&mut *file).take(tail - start).read_to_end(&mut body)?;
            self.counts.bytes += body.len() as u64;
            let skip = if start == 0 {
                0
            } else {
                body.iter()
                    .position(|b| *b == b'\n')
                    .map_or(body.len(), |i| i + 1)
            };
            let mut probe = crate::content::Parser {
                file_mtime: parser.file_mtime.clone(),
                ..Default::default()
            };
            let mut offset = start + skip as u64;
            for line in body[skip..].split_inclusive(|b| *b == b'\n') {
                if let Some(record) = line.strip_suffix(b"\n") {
                    source.offset = offset;
                    probe.add(runtime, record, source.clone());
                }
                offset += line.len() as u64;
            }

            if let Some(ask) = probe.card.asks.pop().filter(|_| need_ask) {
                if parser
                    .card
                    .asks
                    .last()
                    .is_none_or(|q| q.source.offset < ask.source.offset)
                {
                    // The screen matcher reads the records, not the card excerpt.
                    // Keep the original row's order so a later history backfill
                    // writes the same (inode, offset, ordinal) keys.
                    parser
                        .records
                        .extend(probe.records.into_iter().filter(|r| r.source == ask.source));
                    parser.card.asks.push(ask);
                    parser.last_user = probe.last_user;
                    parser.last_user_turn = probe.last_user_turn;
                }
                need_ask = false;
            }
            // A tail can end a turn without containing its start. Recover the
            // identity independently of the end, never over a newer start in the tail.
            if let Some(start) = probe.card.turn_start_source.filter(|_| need_start) {
                if parser
                    .card
                    .asks
                    .last()
                    .is_some_and(|q| q.source.offset >= start.offset)
                {
                    parser.last_user_turn.clone_from(&probe.turn_id);
                }
                parser.card.turn_start_source = Some(start);
                parser.card.turn_started = probe.card.turn_started;
                parser.card.turn_key = probe.card.turn_key;
                parser.turn_id = probe.turn_id;
                need_start = false;
            }
            if need_turn && probe.card.turn != Turn::Unknown {
                // The prefix describes the first prompt. Restore the signal
                // with the state, or a completed turn inherits that prompt's time.
                parser.card.turn = probe.card.turn;
                parser.card.signal_at = probe.card.signal_at;
                parser.card.signal = probe.card.signal;
                parser.card.signal_detail = probe.card.signal_detail;
                parser.card.updated = parser.card.updated.max(probe.card.updated);
                parser.card.waited = probe.card.waited;
                need_turn = false;
            }
            if start == 0 || (!need_ask && !need_turn && !need_start) {
                break;
            }
        }
        Ok(())
    }
}

/// What only a hook said survives a rebuild from the log: the shells a Stop listed are in
/// no log record, so a rebuild would end a turn whose jobs still run until its next Stop.
/// Only for the same turn, the same last question, as the log now reads it.
pub(super) fn keep_hook_background(
    previous: &fibo_core::content::Content,
    card: &mut fibo_core::content::Content,
) {
    if card.background.is_none()
        && previous.background.is_some()
        && previous.turn == card.turn
        && !card.asks.is_empty()
        && previous.asks.last() == card.asks.last()
    {
        card.background = previous.background;
        card.shells = previous.shells.clone();
    }
}

/// A partial read has no full digest. An hourly touch then replays the prompt,
/// but the CLI's idle report that settled it is absent from the log. Replay
/// that report only for the same prompt with no later work in the transcript.
pub(super) fn keep_idle(old: &fibo_core::content::Content, parser: &mut crate::content::Parser) {
    use fibo_core::content::Turn;
    let card = &parser.card;
    let Some(ask) = card.asks.last() else { return };
    if old.turn == Turn::Interrupted
        && card.turn == Turn::Running
        && old.turn_key == card.turn_key
        && old.asks.last() == Some(ask)
        && !parser
            .records
            .iter()
            .any(|r| r.source.offset > ask.source.offset)
    {
        let source = Source {
            path: ask.source.path.clone(),
            offset: old.signal_at,
            ..Default::default()
        };
        parser.official(&crate::content::Official::Idle, old.signal_at, source);
    }
}
