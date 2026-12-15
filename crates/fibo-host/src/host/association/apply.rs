//! Off-lock index query helpers for `Association::apply` and `Association::apply_removals`,
//! preventing `Host` lock -> `Index::gate` cascade blocking.
use super::*;

pub(super) fn apply_removals(shared: &Shared, index: &crate::log_index::Index) -> io::Result<()> {
    index.publish_removals(|paths| {
        let paths: HashSet<&str> = paths.iter().map(String::as_str).collect();
        let candidates: Vec<(String, Agent, String, String)> = {
            let host = lock(shared)?;
            host.workspace
                .agent_sessions
                .iter()
                .filter(|s| paths.contains(s.transcript.as_str()))
                .map(|s| {
                    (
                        s.id.clone(),
                        s.runtime,
                        s.cli_session_id.clone(),
                        s.transcript.clone(),
                    )
                })
                .collect()
        };
        if candidates.is_empty() {
            return Ok(());
        }
        let mut stale = Vec::new();
        for (id, runtime, cli_session_id, transcript) in candidates {
            // The same path may already have been recreated for a different session.
            // Release the stale pointer so the previous session cannot read its records.
            if !index
                .paths_for(runtime, &cli_session_id)?
                .contains(&transcript)
            {
                stale.push((id, transcript));
            }
        }
        if stale.is_empty() {
            return Ok(());
        }
        let mut host = lock(shared)?;
        let mut next = None;
        for (id, stale_transcript) in stale {
            let Some(position) = host
                .workspace
                .agent_sessions
                .iter()
                .position(|s| s.id == id && s.transcript == stale_transcript)
            else {
                continue;
            };
            let workspace = next.get_or_insert_with(|| host.workspace.clone());
            workspace.agent_sessions[position].transcript.clear();
            workspace.content.remove(&id);
        }
        if let Some(next) = next {
            host.commit(next)?;
        }
        Ok(())
    })
}

pub(super) struct CardCache {
    pub(super) cards: HashMap<usize, Option<Content>>,
    prev_content: HashMap<usize, Option<Arc<Content>>>,
}

impl CardCache {
    /// Selects transcripts that will need cards fetched and snapshots each existing
    /// session's `Arc<Content>` pointer under the `Host` lock without doing index I/O.
    pub(super) fn plan(
        workspace: &Workspace,
        index: &crate::log_index::Index,
        transcripts: &[Transcript],
    ) -> Vec<(usize, Option<Arc<Content>>)> {
        let sessions = &workspace.agent_sessions;
        let large_batch = transcripts.len() >= INDEX_MIN_ROWS;
        let positions = (large_batch && sessions.len() >= INDEX_MIN_ROWS)
            .then(|| session_positions(transcripts, sessions));
        let mut planned = Vec::new();
        for (idx, t) in transcripts.iter().enumerate() {
            if let Some(pos) = session_position(positions.as_ref(), sessions, t) {
                let id = &sessions[pos].id;
                planned.push((idx, workspace.content.get(id).cloned()));
            } else if index.recent(t.updated) {
                planned.push((idx, None));
            }
        }
        planned
    }

    /// Reads all planned cards completely outside the global `Host` lock.
    pub(super) fn fetch(
        index: &crate::log_index::Index,
        transcripts: &[Transcript],
        planned: Vec<(usize, Option<Arc<Content>>)>,
    ) -> io::Result<Self> {
        let mut cards = HashMap::with_capacity(planned.len());
        let mut prev_content = HashMap::with_capacity(planned.len());
        for (idx, prev) in planned {
            let t = &transcripts[idx];
            cards.insert(idx, index.card_for(t.runtime, &t.cli_id, &t.path)?);
            prev_content.insert(idx, prev);
        }
        Ok(Self {
            cards,
            prev_content,
        })
    }

    /// Identifies any transcript whose session's content pointer changed concurrently
    /// (for instance via a hook or official poll) or that became newly relevant while
    /// the `Host` lock was released.
    pub(super) fn stale(
        &self,
        workspace: &Workspace,
        positions: Option<&SessionPositions<'_>>,
        index: &crate::log_index::Index,
        transcripts: &[Transcript],
    ) -> Vec<(usize, Option<Arc<Content>>)> {
        let mut out = Vec::new();
        for (idx, t) in transcripts.iter().enumerate() {
            let existing = session_position(positions, &workspace.agent_sessions, t);
            if existing.is_none() && !index.recent(t.updated) {
                continue;
            }
            let now_content = existing.and_then(|pos| {
                let id = &workspace.agent_sessions[pos].id;
                workspace.content.get(id).cloned()
            });
            let missing = !self.cards.contains_key(&idx);
            let changed =
                self.prev_content
                    .get(&idx)
                    .is_some_and(|prev| match (prev, &now_content) {
                        (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                        (None, None) => false,
                        _ => true,
                    });
            if missing || changed {
                out.push((idx, now_content));
            }
        }
        out
    }

    pub(super) fn refresh(
        &mut self,
        index: &crate::log_index::Index,
        transcripts: &[Transcript],
        stale: Vec<(usize, Option<Arc<Content>>)>,
    ) -> io::Result<()> {
        for (idx, now_content) in stale {
            let t = &transcripts[idx];
            self.cards
                .insert(idx, index.card_for(t.runtime, &t.cli_id, &t.path)?);
            self.prev_content.insert(idx, now_content);
        }
        Ok(())
    }
}
