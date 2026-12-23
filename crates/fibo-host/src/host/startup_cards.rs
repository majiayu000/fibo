//! The cards a host shows from its first moment, read inside the startup transaction.
use super::*;

pub(super) fn load(
    store: &Store,
    index: &crate::log_index::Index,
    workspace: &mut Workspace,
) -> io::Result<()> {
    let db = store.startup_connection();
    for s in &workspace.agent_sessions {
        // None as well for a row that does not parse: the index says so in the log and
        // reads that conversation again once it runs.
        if let Some(card) = index.startup_card(db, s.runtime, &s.cli_session_id, &s.transcript)? {
            workspace
                .content
                .insert(s.id.clone(), std::sync::Arc::new(card));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_damaged_card_does_not_keep_the_workbench_from_opening() {
        let (mut host, root) = super::super::tests::fixture();
        let logs = root.join("logs");
        fs::create_dir_all(&logs).unwrap();
        let logs = logs.canonicalize().unwrap();
        let mut index =
            crate::log_index::Index::open(&root, vec![(Agent::Codex, logs.clone())]).unwrap();
        for id in ["fine", "spoilt"] {
            let log = logs.join(format!("{id}.jsonl"));
            let meta = format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"/tmp\"}}}}\n"
            );
            fs::write(&log, meta).unwrap();
            index.update(Agent::Codex, &log, true).unwrap();
            let mut s = super::super::tests::session(id, 100, None, false);
            s.runtime = Agent::Codex;
            s.cli_session_id = id.into();
            s.transcript = log.to_str().unwrap().into();
            host.workspace.agent_sessions.push(s.into());
        }
        rusqlite::Connection::open(root.join("workbench.sqlite"))
            .unwrap()
            .execute(
                "UPDATE session_content SET projection='{' WHERE path LIKE '%spoilt.jsonl'",
                [],
            )
            .unwrap();
        let mut workspace = host.workspace.clone();
        workspace.content.clear();
        load(&host.store, &index, &mut workspace).unwrap();
        assert_eq!(workspace.content.keys().collect::<Vec<_>>(), ["fine"]);
        let due = index.unread_due().unwrap();
        assert_eq!(due, [logs.join("spoilt.jsonl")]);
        drop((host, index));
        fs::remove_dir_all(root).unwrap();
    }
}
