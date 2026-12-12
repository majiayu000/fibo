//! The old native and phone diffs contain display text only. In particular,
//! a new file's displayed lines cannot tell CRLF from LF or a final newline
//! from its absence. Bind desktop previews to separately inspected bytes.
use super::{review_id, stale, worktree, Path, Shared, State, LIMIT};
use fibo_core::protocol::{Reply, Request};
use fibo_remote::protocol::DiffFile;
use sha2::{Digest, Sha256};
use std::io;

pub(super) fn fingerprint(branch: &str, file: &DiffFile, state: &State) -> String {
    let image = state.image.as_ref().map(|image| {
        let digest: [u8; 32] = Sha256::digest(&image.contents.bytes).into();
        (
            image.id.device,
            image.id.inode,
            image.modified.duration_since(std::time::UNIX_EPOCH).ok(),
            image.contents.mode,
            digest,
        )
    });
    review_id(&(branch, file, state.parent.device, state.parent.inode, image))
}

pub(in crate::host::client) fn read(shared: &Shared, terminal: String) -> io::Result<Reply> {
    let Reply::GitChanges(diff) = super::super::dispatch(shared, Request::GitChanges { terminal })?
    else {
        return Err(stale());
    };
    let Some(diff) = diff else {
        return Ok(Reply::GitChanges(None));
    };
    let root = Path::new(&diff.cwd);
    // Keep opening a very large worktree bounded. Unverified rows still
    // display their diff and counts, with no write action.
    let mut budget = 32 << 20;
    let proofs: Vec<_> = diff
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            if index >= 2048 || budget == 0 || file.truncated || !worktree::SUPPORTED {
                return None;
            }
            let state = worktree::inspect(root, &file.path, LIMIT.min(budget)).ok()?;
            if let Some(image) = &state.image {
                budget -= image.contents.bytes.len();
            }
            Some(fingerprint(&diff.branch, file, &state))
        })
        .collect();
    Ok(Reply::GitReview { diff, proofs })
}
