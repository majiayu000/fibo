//! `diff` with `turn`: what this terminal's conversation changed in its current turn, with
//! patches, from the log the window's 看改动 reads (`TurnChanges`, then `TurnFile` for each
//! file). So it shows what was committed since, works outside Git, and leaves out what
//! another conversation did in the same folder. Only for a role that is given patches
//! (`diff` sends the others to `diff_summary`); what came from a log goes through `clean`,
//! as a tool call's text does.
use fibo_core::protocol::*;
use fibo_core::turn_diff::{words, FileSummary, LineKind, TurnFile};
use fibo_host::tool_text::clean;
use fibo_remote::protocol as rp;
use serde_json::{json, Value};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// As the work tree's diff: one file's patch, and all of them.
const FILE_PATCH: usize = 64 * 1024;
const ALL_PATCHES: usize = 512 * 1024;
/// Files named at most; the counts cover all of them.
const FILES: usize = 2000;
/// Reading patches stops here. The list itself took up to three seconds, and the phone gives
/// a request ten.
const READ_FOR: Duration = Duration::from_secs(4);

pub(super) fn diff(socket: &Path, request: &Value) -> io::Result<Value> {
    let Some(terminal) = request["terminal"].as_str() else {
        return Err(io::Error::other(t!("缺少 {key}", key = "terminal")));
    };
    let w = super::held::workspace(socket)?;
    let term = (w.terminals.iter().find(|x| x.id == terminal))
        .ok_or_else(|| io::Error::other(t!("终端不存在")))?;
    let cwd = w.terminal_cwd(term);
    let session = w.current_agent(terminal).map(|s| s.id.clone());
    let started = (session.as_ref())
        .and_then(|id| w.content.get(id))
        .map_or(0, |c| c.turn_started_at());
    let (log, listed) = match &session {
        Some(session) => {
            let asked = Request::TurnChanges {
                session: session.clone(),
            };
            match rpc(socket, &asked)? {
                Reply::TurnChanges(c) => (c.log, c.files),
                // A log that cannot be read is no turn without changes.
                _ => return Err(io::Error::other(t!("读不到这一轮的会话记录"))),
            }
        }
        None => (0, Vec::new()),
    };
    let mut diff = rp::Diff {
        cwd: cwd.clone(),
        branch: String::new(),
        added: listed.iter().map(|f| f.added).sum(),
        removed: listed.iter().map(|f| f.removed).sum(),
        files: Vec::new(),
        truncated: listed.len() > FILES,
        checks: super::diff::checks(&w, terminal),
        summary: false,
        turn_began: Some(started),
    };
    let until = Instant::now() + READ_FOR;
    let mut budget = ALL_PATCHES;
    for summary in listed.into_iter().take(FILES) {
        let mut file = rp::DiffFile {
            path: super::diff_summary::within(&cwd, &summary.path),
            added: summary.added,
            removed: summary.removed,
            status: if summary.created { "A" } else { "M" }.into(),
            patch: String::new(),
            truncated: false,
            note: None,
        };
        if super::file::is_secret(Path::new(&summary.path)) {
            file.note = Some(t!("可能有密码或密钥，手机上不显示").to_owned());
        } else if summary.edits == 0 {
            file.note = words::empty_words(&summary, None).map(str::to_owned);
        } else if budget == 0 || Instant::now() > until {
            file.truncated = true;
        } else {
            read(socket, &session, log, summary, &mut file, &mut budget);
        }
        diff.truncated |= file.truncated;
        diff.files.push(file);
    }
    super::diff::fit(&mut diff);
    Ok(json!(diff))
}

fn read(
    socket: &Path,
    session: &Option<String>,
    log: u64,
    summary: FileSummary,
    file: &mut rp::DiffFile,
    budget: &mut usize,
) {
    let asked = Request::TurnFile {
        session: session.clone().unwrap_or_default(),
        log,
        path: summary.path.clone(),
        lines: summary.lines.clone(),
    };
    let Ok(Reply::TurnFile(read)) = rpc(socket, &asked) else {
        file.note = Some(t!("读不到这个文件的改动").to_owned());
        return;
    };
    file.note = words::empty_words(&summary, Some(&read))
        .or_else(|| words::warning(&read))
        .map(str::to_owned);
    let (patch, cut) = cut_lines(clean(&patch(&read)), FILE_PATCH.min(*budget));
    // Out of room for all, not for this one alone: the files after it are only listed.
    *budget = if cut && *budget < FILE_PATCH {
        0
    } else {
        *budget - patch.len()
    };
    file.truncated = cut || read.cut;
    file.patch = patch;
}

/// The file's hunks as a unified diff.
fn patch(file: &TurnFile) -> String {
    let mut out = String::new();
    for hunk in &file.hunks {
        let side = |of: fn(&fibo_core::turn_diff::DiffLine) -> u32| {
            let mut on = hunk.lines.iter().map(of).filter(|n| *n > 0);
            let first = on.next();
            (first.unwrap_or(0), first.map_or(0, |_| 1 + on.count()))
        };
        let ((old, old_n), (new, new_n)) = (side(|l| l.old), side(|l| l.new));
        out += &format!("@@ -{old},{old_n} +{new},{new_n} @@\n");
        for line in &hunk.lines {
            out.push(match line.kind {
                LineKind::Same => ' ',
                LineKind::Removed => '-',
                LineKind::Added => '+',
            });
            // A lone carriage return would become a line of its own, without a sign.
            out.extend(line.text.chars().filter(|c| *c != '\r'));
            out.push('\n');
        }
    }
    out
}

/// `text` up to `most` bytes, whole lines only, and whether any went.
fn cut_lines(mut text: String, most: usize) -> (String, bool) {
    if text.len() <= most {
        return (text, false);
    }
    let end = text.as_bytes()[..most].iter().rposition(|b| *b == b'\n');
    text.truncate(end.map_or(0, |i| i + 1));
    (text, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fibo_core::turn_diff::{DiffLine, Hunk};

    #[test]
    fn hunks_become_a_unified_diff_whole_lines_at_a_time() {
        let line = |kind, old, new, text: &str| DiffLine {
            kind,
            old,
            new,
            text: text.into(),
        };
        let file = TurnFile {
            hunks: vec![
                Hunk {
                    lines: vec![
                        line(LineKind::Same, 6, 6, "same\r"),
                        line(LineKind::Removed, 7, 0, "old"),
                        line(LineKind::Added, 0, 7, "中文"),
                        line(LineKind::Added, 0, 8, "more"),
                    ],
                },
                Hunk {
                    lines: vec![line(LineKind::Added, 0, 20, "end")],
                },
            ],
            ..Default::default()
        };
        let text = patch(&file);
        assert_eq!(
            text,
            "@@ -6,2 +6,3 @@\n same\n-old\n+中文\n+more\n@@ -0,0 +20,1 @@\n+end\n"
        );
        assert_eq!(cut_lines(text.clone(), text.len()), (text.clone(), false));
        // Inside 中文: the whole line goes, never half a character.
        assert_eq!(
            cut_lines(text, 30),
            ("@@ -6,2 +6,3 @@\n same\n-old\n".into(), true)
        );
    }
}
