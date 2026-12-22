//! What a session's Claude Code logs say its background tasks run. A host that restarted
//! has lost the commands its last Stop hooks listed, and that hook will not run again while
//! the shell works. The logs keep them, so nothing new is stored.
use crate::background_shells::contains;
use std::collections::HashMap;
use std::io;
use std::path::Path;

/// The words Claude Code answers a started background task with, right before its id:
/// asked for or moved by hand ("with ID: "), a Monitor, and a foreground command it moved
/// itself after 600 s ("Command was moved to the background (ID: …) after running for 600s").
const STARTED: [&str; 3] = ["with ID: ", "Monitor started (task ", "background (ID: "];

/// `(task id, command)` for each of `ids` that this session started. A subagent's tasks are
/// listed with the session's but logged only in its own file, so those files are read for
/// whatever the session's own log does not have. Keep confirmed matches in `out` even on
/// error: only missing ids need another look.
pub fn commands_in_session(
    log: &Path,
    ids: &[String],
    out: &mut Vec<(String, String)>,
) -> io::Result<()> {
    commands_in_log(log, ids, out)?;
    if out.len() == ids.len() {
        return Ok(());
    }
    match std::fs::read_dir(log.with_extension("").join("subagents")) {
        Ok(entries) => subagent_commands(entries, ids, out),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// A workflow has its own folder. Keep looking at siblings if any one file is unreadable.
fn subagent_commands(
    entries: std::fs::ReadDir,
    ids: &[String],
    out: &mut Vec<(String, String)>,
) -> io::Result<()> {
    let mut result = Ok(());
    for entry in entries {
        let read = entry.and_then(|entry| {
            let path = entry.path();
            if std::fs::metadata(&path)?.is_dir() {
                subagent_commands(std::fs::read_dir(path)?, ids, out)
            } else if path.extension().is_some_and(|x| x == "jsonl") {
                commands_in_log(&path, ids, out)
            } else {
                Ok(())
            }
        });
        if out.len() == ids.len() {
            return Ok(());
        }
        result = result.and(read);
    }
    result
}

fn commands_in_log(log: &Path, ids: &[String], out: &mut Vec<(String, String)>) -> io::Result<()> {
    let mut reader = io::BufReader::new(std::fs::File::open(log)?);
    let mut commands: HashMap<String, String> = HashMap::new();
    let mut line = Vec::new();
    while io::BufRead::read_until(&mut reader, b'\n', &mut line)? > 0 {
        // Most lines are neither: don't parse them.
        let used =
            contains(&line, b"\"name\":\"Bash\"") || contains(&line, b"\"name\":\"Monitor\"");
        let started = STARTED.iter().any(|s| contains(&line, s.as_bytes()));
        if used || started {
            let value: serde_json::Value = serde_json::from_slice(&line).unwrap_or_default();
            let blocks = value.pointer("/message/content").and_then(|c| c.as_array());
            for block in blocks.into_iter().flatten() {
                if let (Some(id), Some(command)) = (
                    block["id"].as_str(),
                    block.pointer("/input/command").and_then(|c| c.as_str()),
                ) {
                    commands.insert(id.to_owned(), command.to_owned());
                }
                let Some(used_by) = block["tool_use_id"].as_str() else {
                    continue;
                };
                let text = block["content"].to_string();
                let task = ids.iter().find(|id| {
                    STARTED.iter().any(|s| {
                        text.split(s)
                            .skip(1)
                            .any(|rest| rest.starts_with(id.as_str()))
                    })
                });
                // The first mention is the start; later ones are output quoting the id.
                if let (Some(task), Some(command)) = (task, commands.get(used_by)) {
                    if !out.iter().any(|(id, _)| id == task) {
                        out.push((task.clone(), command.clone()));
                    }
                }
            }
        }
        line.clear();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kl-shells-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }
    fn pairs(names: &[(&str, &str)]) -> Vec<(String, String)> {
        names
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }
    /// One tool call and its answer, as Claude Code 2.1.319 writes them.
    fn call(tool: &str, use_id: &str, command: &str, answer: &str) -> String {
        let used = serde_json::json!({"type":"assistant","message":{"content":[
            {"type":"tool_use","id":use_id,"name":tool,"input":{"command":command}}]}});
        let got = serde_json::json!({"type":"user","message":{"content":[
            {"tool_use_id":use_id,"type":"tool_result","content":answer}]}});
        format!("{used}\n{got}\n")
    }

    #[test]
    fn a_log_gives_back_the_command_of_each_background_task() {
        // Shaped as Claude Code 2.1.318 writes them, including a shell moved to the
        // background by hand and a task another session started.
        let rows = [
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"sleep 1; echo 'one'","run_in_background":true}}]}}"#,
            r#"{"type":"user","message":{"content":[{"tool_use_id":"t1","type":"tool_result","content":"Command running in background with ID: aaa. Output is being written to: /x"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"cargo test"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"tool_use_id":"t2","type":"tool_result","content":[{"type":"text","text":"Command was manually backgrounded with ID: bbb"}]}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t3","name":"Bash","input":{"command":"not asked for"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"tool_use_id":"t3","type":"tool_result","content":"Command running in background with ID: ccc."}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t4","name":"Bash","input":{"command":"grep aaa log"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"tool_use_id":"t4","type":"tool_result","content":"log: running in background with ID: aaa."}]}}"#,
            "not json with ID: aaa",
        ];
        let dir = temp();
        let log = dir.join("s.jsonl");
        fs::write(&log, rows.join("\n")).unwrap();
        let mut got = Vec::new();
        commands_in_session(&log, &ids(&["aaa", "bbb"]), &mut got).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            got,
            pairs(&[("aaa", "sleep 1; echo 'one'"), ("bbb", "cargo test")])
        );
    }

    /// A foreground command Claude Code moved to the background itself, at its 600 s limit,
    /// as 2.1.351 writes it: its output can come first, in the same answer.
    #[test]
    fn a_command_moved_to_the_background_at_the_time_limit_is_found() {
        let dir = temp();
        let log = dir.join("s.jsonl");
        fs::write(
            &log,
            call(
                "Bash",
                "t1",
                "until done; do sleep 30; done",
                "Command was moved to the background (ID: bojf) after running for 600s, \
                 the maximum for a foreground command. Output is being written to: /x",
            ) + &call(
                "Bash",
                "t2",
                "cleanup; wait for rollout",
                "cleaned\nCommand was moved to the background (ID: bg6h) after running for 600s",
            ),
        )
        .unwrap();
        let mut got = Vec::new();
        commands_in_session(&log, &ids(&["bojf", "bg6h"]), &mut got).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        got.sort();
        assert_eq!(
            got,
            pairs(&[
                ("bg6h", "cleanup; wait for rollout"),
                ("bojf", "until done; do sleep 30; done"),
            ])
        );
    }

    /// Undoing the walk of `subagents/` fails this, and so does stopping at its first level
    /// (a workflow's agents) or forgetting that a Monitor answers in other words.
    #[test]
    fn a_task_a_subagent_started_is_found_in_its_own_log() {
        let dir = temp();
        let log = dir.join("s.jsonl");
        fs::write(
            &log,
            call(
                "Bash",
                "m1",
                "main job",
                "Command running in background with ID: main.",
            ),
        )
        .unwrap();
        let subs = dir.join("s/subagents");
        let nested = subs.join("workflows/wf_1");
        fs::create_dir_all(&nested).unwrap();
        fs::write(
            subs.join("agent-a.jsonl"),
            call(
                "Bash",
                "a1",
                "queue job",
                "Command running in background with ID: sub. Output",
            ) + &call(
                "Monitor",
                "a2",
                "until done; do sleep 15; done",
                "Monitor started (task mon, expires in 30m",
            ),
        )
        .unwrap();
        fs::write(
            nested.join("agent-b.jsonl"),
            call(
                "Bash",
                "b1",
                "workflow job",
                "Command running in background with ID: wf.",
            ),
        )
        .unwrap();
        // Not a log, even with the words in it.
        fs::write(subs.join("agent-a.meta.json"), "with ID: other").unwrap();
        let mut got = Vec::new();
        commands_in_session(&log, &ids(&["main", "sub", "mon", "wf", "other"]), &mut got).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        got.sort();
        assert_eq!(
            got,
            pairs(&[
                ("main", "main job"),
                ("mon", "until done; do sleep 15; done"),
                ("sub", "queue job"),
                ("wf", "workflow job"),
            ])
        );
    }

    #[test]
    fn an_unreadable_subagent_directory_is_not_an_empty_search() {
        let dir = temp();
        let log = dir.join("s.jsonl");
        fs::write(&log, "").unwrap();
        fs::create_dir(dir.join("s")).unwrap();
        fs::write(dir.join("s/subagents"), "not a directory").unwrap();
        assert!(commands_in_session(&log, &ids(&["a"]), &mut vec![]).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The session's own log is what a restart cannot do without; its subagents are extra.
    #[test]
    fn a_session_without_a_log_is_an_error_and_without_subagents_is_not() {
        let dir = temp();
        let log = dir.join("s.jsonl");
        assert!(commands_in_session(&log, &ids(&["a"]), &mut vec![]).is_err());
        fs::write(&log, "").unwrap();
        let mut got = Vec::new();
        commands_in_session(&log, &ids(&["a"]), &mut got).unwrap();
        assert!(got.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}
