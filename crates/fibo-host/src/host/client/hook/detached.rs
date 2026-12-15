//! Allow a known daemon job to update its own indexed card without binding a terminal.
use crate::log_index::Index;
use fibo_core::{
    model::{Agent, Workspace},
    protocol::HookFacts,
};
use std::{io, path::Path, sync::Arc};

pub(super) const UNMANAGED: &str = "Hook process is not a descendant of a managed terminal";

pub(super) fn prepare(
    workspace: &Workspace,
    index: &Index,
    runtime: Agent,
    cli_id: &str,
    reported: &str,
    event: &str,
    facts: &HookFacts,
) -> io::Result<(String, fibo_core::content::Content)> {
    if !workspace
        .background_jobs
        .iter()
        .any(|job| job.runtime == runtime && job.cli_session_id == cli_id)
    {
        return Err(io::Error::other(UNMANAGED));
    }
    let paths = index.paths_for(runtime, cli_id)?;
    let [path] = paths.as_slice() else {
        return Err(io::Error::other(
            "Background hook transcript absent or ambiguous in index",
        ));
    };
    // Only touch the log already established for this job by the index. Do not
    // read an arbitrary transcript named by a hook or synthesize a terminal binding.
    if !reported.is_empty()
        && fibo_platform::file_watch::normalized(Path::new(reported))? != Path::new(path)
    {
        return Err(io::Error::other(
            "Background hook transcript disagrees with index",
        ));
    }
    if !workspace.agent_sessions.iter().any(|session| {
        session.runtime == runtime
            && session.cli_session_id == cli_id
            && session.transcript == *path
    }) {
        return Err(io::Error::other(
            "Background hook has no matching workspace session",
        ));
    }
    index.hook(runtime, cli_id, path, event, facts)?;
    let card = index
        .card_for(runtime, cli_id, path)?
        .ok_or_else(|| io::Error::other("Background hook card is no longer indexed"))?;
    Ok((path.clone(), card))
}

pub(super) fn commit_card(
    workspace: &mut Workspace,
    runtime: Agent,
    cli_id: &str,
    path: &str,
    card: fibo_core::content::Content,
) -> io::Result<()> {
    if !workspace
        .background_jobs
        .iter()
        .any(|job| job.runtime == runtime && job.cli_session_id == cli_id)
    {
        return Err(io::Error::other(UNMANAGED));
    }
    let session = workspace
        .agent_sessions
        .iter()
        .find(|session| {
            session.runtime == runtime
                && session.cli_session_id == cli_id
                && session.transcript == path
        })
        .ok_or_else(|| io::Error::other("Background hook has no matching workspace session"))?;
    let id = session.id.clone();
    workspace.content.insert(id, Arc::new(card));
    Ok(())
}

#[cfg(test)]
pub(super) fn apply(
    workspace: &mut Workspace,
    index: &Index,
    runtime: Agent,
    cli_id: &str,
    reported: &str,
    event: &str,
    facts: &HookFacts,
) -> io::Result<()> {
    let (path, card) = prepare(workspace, index, runtime, cli_id, reported, event, facts)?;
    commit_card(workspace, runtime, cli_id, &path, card)
}

#[cfg(test)]
mod tests;
