//! Handoff data comes from the conversation's host, even when its cwd exists here too.
use super::*;
use fibo_core::{
    content::Source,
    protocol::{RepositoryLocation, SessionLocation},
};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

fn git(cwd: &Path, args: &[&str]) -> Option<String> {
    let out = fibo_core::git::command(cwd).args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.strip_suffix('\n').unwrap_or(&text);
    (out.status.success() && !text.is_empty()).then(|| text.to_owned())
}

fn repository(cwd: &Path) -> Option<RepositoryLocation> {
    if !cwd.is_absolute() || !cwd.is_dir() {
        return None;
    }
    let root = git(cwd, &["rev-parse", "--show-toplevel"])?;
    let dir = git(cwd, &["rev-parse", "--absolute-git-dir"])?;
    let common = git(
        cwd,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    Some(RepositoryLocation {
        root,
        linked_worktree: dir != common,
        branch: git(cwd, &["symbolic-ref", "--short", "-q", "HEAD"]),
        head: git(cwd, &["rev-parse", "--verify", "-q", "HEAD"]),
    })
}

pub(super) fn read(shared: &Shared, id: &str) -> io::Result<Reply> {
    let (cwd, transcript, commit) = {
        let host = lock(shared)?;
        let session = host
            .workspace
            .agent_sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| io::Error::other(t!("会话不存在")))?;
        let commit = host
            .workspace
            .content
            .get(id)
            .and_then(|c| c.turn_commit())
            .map(str::to_owned);
        (session.cwd.clone(), session.transcript.clone(), commit)
    };
    let repository = repository(Path::new(&cwd));
    let turn_commit = commit
        .filter(|_| repository.is_some())
        .and_then(|id| {
            git(
                Path::new(&cwd),
                &["rev-parse", "--verify", &format!("{id}^{{commit}}")],
            )
        })
        .filter(|hash| {
            matches!(hash.len(), 40 | 64) && hash.bytes().all(|b| b.is_ascii_hexdigit())
        });
    Ok(Reply::SessionLocation(SessionLocation {
        turn_commit,
        repository,
        cwd,
        transcript,
    }))
}

pub(super) fn record(shared: &Shared, id: &str, source: &Source) -> io::Result<Reply> {
    let path = {
        let host = lock(shared)?;
        let session = host
            .workspace
            .agent_sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| io::Error::other(t!("会话不存在")))?;
        session.transcript.clone()
    };
    if path != source.path || source.inode == 0 {
        return Err(io::Error::other(t!("记录文件已经换了")));
    }
    let file = std::fs::File::open(path)?;
    if fibo_platform::fs::open_file_id(&file)?.inode != source.inode {
        return Err(io::Error::other(t!("记录文件已经换了")));
    }
    let mut reader = BufReader::new(file);
    reader.seek(SeekFrom::Start(source.offset))?;
    let mut line = Vec::new();
    if reader.take(16 * 1024).read_until(b'\n', &mut line)? == 0 {
        return Err(io::Error::other(t!("记录文件已经换了")));
    }
    let mut text = String::from_utf8_lossy(&line).into_owned();
    if !text.ends_with('\n') {
        text.push('…');
    }
    Ok(Reply::Text(text))
}
