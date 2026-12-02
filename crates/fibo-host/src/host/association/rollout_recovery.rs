//! Recover logs a shared writer kept open while the host was away.
use super::*;
use fibo_platform::{file_watch::normalized, inspect};

pub(super) fn restore(
    shared: &Shared,
    index: &mut crate::log_index::Index,
    association: &mut Association,
) -> io::Result<()> {
    let (panes, bound) = {
        let host = lock(shared)?;
        let panes = host
            .unbound_pids
            .iter()
            .filter(|(_, (id, runtime))| {
                crate::agents::adapter(*runtime).outside_pty()
                    && host.workspace.current_agent(id).is_none()
            })
            .map(|(pid, (id, runtime))| (*pid, id.clone(), *runtime))
            .collect::<Vec<_>>();
        if panes.is_empty() {
            return Ok(());
        }
        let mut bound = HashMap::<_, Vec<_>>::new();
        for session in host.workspace.agent_sessions.iter().filter(|s| s.current) {
            bound
                .entry(session.runtime)
                .or_default()
                .push(session.cli_session_id.clone());
        }
        (panes, bound)
    };
    let mut directories = HashMap::<_, Vec<_>>::new();
    for (pid, _, runtime) in &panes {
        if let (Some(cwd), Some(started)) = (inspect::cwd(*pid), inspect::started(*pid)) {
            directories
                .entry(*runtime)
                .or_default()
                .push((cwd, started));
        }
    }
    let mut recovered = vec![];
    for (runtime, dirs) in directories {
        let bound_ids = bound.get(&runtime).map(Vec::as_slice).unwrap_or_default();
        recovered.extend(read_logs(index, runtime, &dirs, bound_ids)?);
    }
    if recovered.is_empty() {
        return Ok(());
    }
    association.apply(shared, index, &recovered)?;
    for (_, terminal, runtime) in panes {
        if recovered.iter().any(|t| t.runtime == runtime) {
            super::super::screen_match::associate_pane(shared, &terminal)?;
        }
    }
    Ok(())
}

fn read_logs(
    index: &mut crate::log_index::Index,
    runtime: Agent,
    directories: &[(String, u64)],
    bound_ids: &[String],
) -> io::Result<Vec<Transcript>> {
    let Some((_, root)) = index.roots.iter().find(|(agent, _)| *agent == runtime) else {
        return Ok(vec![]);
    };
    let paths = crate::agents::adapter(runtime).live_rollouts(root, directories, bound_ids);
    let mut recovered = vec![];
    for path in paths {
        let Ok(path) = normalized(&path) else {
            continue;
        };
        if index.runtime(&path) != Some(runtime) {
            continue;
        }
        if let Some(t) = index.update(runtime, &path, true)? {
            index.backfill_for_association(&t)?;
            recovered.push(t);
        }
    }
    Ok(recovered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_finds_a_missed_rollout_and_reads_its_image_prompt() {
        let root = std::env::temp_dir().join(format!("fb-recovery-{}", uuid::Uuid::new_v4()));
        let logs = root.join("sessions");
        std::fs::create_dir_all(&logs).unwrap();
        let mut index =
            crate::log_index::Index::open(&root, vec![(Agent::Codex, logs.clone())]).unwrap();
        index.initialize().unwrap();
        index.bootstrap().unwrap();

        let log = logs.join("missed.jsonl");
        let outside = root.join("elsewhere.jsonl");
        let now = fibo_core::content::now();
        let prompt = "这张图里的旧会话恢复到原来的终端";
        let header = serde_json::json!({"type":"session_meta","payload":{"id":"missed","cwd":"/project","source":"vscode","originator":"codex-tui","thread_source":"user"}});
        let context = serde_json::json!({"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"X".repeat(255*1024)}]}});
        let ask = serde_json::json!({"timestamp":now,"type":"response_item","payload":{"type":"message","role":"user","content":[
            {"type":"input_image","image_url":format!("data:image/png;base64,{}", "A".repeat(195*1024))},
            {"type":"input_text","text":prompt}
        ]}});
        // More than one backfill page of assistant output follows the unread image.
        let output = serde_json::json!({"timestamp":now,"type":"response_item","padding":"X".repeat(120*1024),"payload":{
            "type":"message","role":"assistant","content":[{"type":"output_text","text":"进展"}]
        }});
        let data = format!(
            "{header}\n{context}\n{ask}\n{}",
            format!("{output}\n").repeat(80)
        );
        std::fs::write(&log, &data).unwrap();
        std::fs::write(&outside, format!("{header}\n")).unwrap();
        let state = rusqlite::Connection::open(root.join("state_5.sqlite")).unwrap();
        state
            .execute_batch("CREATE TABLE threads (id TEXT PRIMARY KEY, rollout_path TEXT, cwd TEXT, updated_at INTEGER, archived INTEGER, source TEXT)")
            .unwrap();
        let insert = |id: &str, file: &std::path::Path, updated: u64| {
            state
                .execute(
                    "INSERT INTO threads VALUES (?1,?2,'/project',?3,0,'vscode')",
                    rusqlite::params![id, file.to_str(), updated as i64],
                )
                .unwrap();
        };
        insert("missed", &log, now);
        insert("outside", &outside, now);
        let bound_ids = (0..16).map(|n| format!("bound-{n}")).collect::<Vec<_>>();
        for id in &bound_ids {
            insert(id, &logs.join(format!("{id}.jsonl")), now + 1);
        }
        assert!(index.cached().unwrap().is_empty());
        assert!(read_logs(
            &mut index,
            Agent::Codex,
            &[("/other".into(), now - 60)],
            &bound_ids,
        )
        .unwrap()
        .is_empty());
        assert!(read_logs(
            &mut index,
            Agent::Codex,
            &[("/project".into(), now + 1)],
            &bound_ids,
        )
        .unwrap()
        .is_empty());
        let directories_before = index.counts.directories;
        let imported = read_logs(
            &mut index,
            Agent::Codex,
            &[("/project".into(), now - 60), ("/project".into(), now - 30)],
            &bound_ids,
        )
        .unwrap();
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].cli_id, "missed");
        assert_eq!(
            index.latest_user(&imported[0].path).unwrap(),
            Some((prompt.into(), now))
        );
        assert_eq!(index.counts.directories, directories_before);
        // A changed schema releases the cached read-only connection before teardown.
        state.execute_batch("DROP TABLE threads").unwrap();
        assert!(crate::agents::adapter(Agent::Codex)
            .live_rollouts(
                &index.roots[0].1,
                &[("/project".into(), now - 60)],
                &bound_ids
            )
            .is_empty());
        drop(index);
        drop(state);
        std::fs::remove_dir_all(root).unwrap();
    }
}
