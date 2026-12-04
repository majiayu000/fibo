//! Keep native frames bounded even when one workspace snapshot is larger than a frame.
use super::{CONTROL, MAJOR, MAX_FRAME, Reply, Request, read_frame, receive, write_frame};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

const WORKSPACE_PART: u8 = 9;
const PART_BYTES: usize = MAX_FRAME - 1;
const MAX_WORKSPACE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
enum ClientHello {
    Hello {
        major: u32,
        #[serde(default)]
        split_workspace: bool,
    },
}

/// Older hosts ignore the extra field and continue to write single-frame replies.
pub fn send_client_hello(w: &mut impl Write) -> io::Result<()> {
    super::send(
        w,
        CONTROL,
        &ClientHello::Hello {
            major: MAJOR,
            split_workspace: true,
        },
    )
}

/// Whether a client speaking this major accepts workspace reply parts.
pub fn receive_client_hello(r: &mut impl Read) -> io::Result<Option<bool>> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Opening {
        Hello(ClientHello),
        Other(Box<Request>),
    }
    Ok(match receive(r)? {
        Opening::Hello(ClientHello::Hello {
            major: MAJOR,
            split_workspace,
        }) => Some(split_workspace),
        Opening::Hello(_) => None,
        Opening::Other(request) => {
            drop(request);
            None
        }
    })
}

/// Serialize just one snapshot. Small replies have their original wire representation.
/// Peers that did not opt in still receive the original single-frame protocol.
pub fn send_reply(w: &mut impl Write, reply: &Reply, split_workspace: bool) -> io::Result<()> {
    let bytes = serde_json::to_vec(reply).map_err(io::Error::other)?;
    if !split_workspace
        || bytes.len() <= PART_BYTES
        || !matches!(reply, Reply::Workspace(_) | Reply::WorkspaceDelta(_))
    {
        return write_frame(w, CONTROL, &bytes);
    }
    if bytes.len() > MAX_WORKSPACE_BYTES {
        return Err(io::Error::other("workspace reply too large"));
    }
    let mut parts = bytes.chunks(PART_BYTES).peekable();
    while let Some(part) = parts.next() {
        let kind = if parts.peek().is_some() {
            WORKSPACE_PART
        } else {
            CONTROL
        };
        write_frame(w, kind, part)?;
    }
    Ok(())
}

/// The final control frame finishes the same JSON reply. Incomplete or oversized replies
/// never reach the workspace consumer, so a retry starts with an entirely new snapshot.
pub fn receive_reply(r: &mut impl Read) -> io::Result<Reply> {
    let (mut kind, mut bytes) = read_frame(r)?;
    while kind == WORKSPACE_PART {
        if !bytes.len().is_multiple_of(PART_BYTES) || bytes.is_empty() {
            return Err(invalid("invalid workspace reply part"));
        }
        let (next, part) = read_frame(r)?;
        if bytes.len() + part.len() > MAX_WORKSPACE_BYTES {
            return Err(invalid("workspace reply too large"));
        }
        bytes.extend(part);
        kind = next;
    }
    if kind != CONTROL {
        return Err(invalid("expected control frame"));
    }
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Space, Workspace};

    #[test]
    fn negotiated_hello_still_reads_as_the_legacy_request() {
        let mut wire = Vec::new();
        send_client_hello(&mut wire).unwrap();
        assert!(matches!(
            receive(&mut wire.as_slice()).unwrap(),
            Request::Hello { major: MAJOR }
        ));
        assert_eq!(
            receive_client_hello(&mut wire.as_slice()).unwrap(),
            Some(true)
        );

        wire.clear();
        super::super::send(&mut wire, CONTROL, &Request::Hello { major: MAJOR }).unwrap();
        assert_eq!(
            receive_client_hello(&mut wire.as_slice()).unwrap(),
            Some(false)
        );
    }

    #[test]
    fn large_workspace_preserves_data_and_next_reply() {
        let workspace = Workspace {
            spaces: vec![Space {
                id: "space".into(),
                name: "中".repeat(PART_BYTES / 3 + 1),
                cwd: "/fixture".into(),
            }],
            ..Default::default()
        };
        let mut wire = Vec::new();
        assert!(send_reply(&mut wire, &Reply::Workspace(workspace.clone()), false).is_err());
        assert!(wire.is_empty());
        send_reply(&mut wire, &Reply::Workspace(workspace.clone()), true).unwrap();
        let end = wire.len();
        send_reply(&mut wire, &Reply::Ok, true).unwrap();

        let mut read = wire.as_slice();
        let Reply::Workspace(delivered) = receive_reply(&mut read).unwrap() else {
            panic!("expected a workspace");
        };
        assert_eq!(delivered.spaces, workspace.spaces);
        assert!(matches!(receive_reply(&mut read).unwrap(), Reply::Ok));
        assert!(read.is_empty());
        assert_eq!(
            receive_reply(&mut &wire[..end - 1]).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn short_split_parts_fail_without_consuming_the_next_reply() {
        let mut wire = Vec::new();
        write_frame(&mut wire, WORKSPACE_PART, b"unfinished").unwrap();
        send_reply(&mut wire, &Reply::Ok, true).unwrap();
        let mut read = wire.as_slice();
        assert_eq!(
            receive_reply(&mut read).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(matches!(receive_reply(&mut read).unwrap(), Reply::Ok));
    }
}
