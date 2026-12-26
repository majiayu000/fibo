//! A desktop pane can request ownership on the stream that already has its VT.
//! An ordinary observer (including a phone watch) never can.
use super::{clipboard, io, Live, Request};

pub(in crate::host) enum ViewMode {
    Writer { clipboard: bool },
    Watch,
    Pane { clipboard: bool },
}

impl ViewMode {
    pub(in crate::host) fn opening(request: &Request) -> Option<(&String, bool, Self)> {
        match request {
            Request::WatchPane { id, clipboard } => Some((
                id,
                false,
                Self::Pane {
                    clipboard: *clipboard,
                },
            )),
            Request::Attach {
                id, watch: true, ..
            } => Some((id, false, Self::Watch)),
            Request::Attach {
                id,
                takeover,
                clipboard,
                ..
            } => Some((
                id,
                *takeover,
                Self::Writer {
                    clipboard: *clipboard,
                },
            )),
            _ => None,
        }
    }

    pub(super) fn claim(&self, live: &mut Live, connection: u64) -> io::Result<()> {
        let Self::Pane { clipboard } = self else {
            return Err(io::Error::other("only a desktop pane may claim input"));
        };
        if live.exited
            || !live
                .subscribers
                .get(&connection)
                .is_some_and(|s| s.socket.is_open())
        {
            return Err(io::Error::other("terminal or viewer gone"));
        }
        // A later takeover must not leave this pane in the automatic handoff
        // queue. It stays in watchers: only another explicit claim can win it back.
        live.owner = Some(connection);
        live.reconcile_owner();
        if *clipboard && live.owner == Some(connection) {
            clipboard::asked(connection);
        }
        Ok(())
    }
}
