//! Take input over the remote pane's existing, read-only stream. Only a
//! WRITABLE grant on this stream releases the keys in Pane::recover.
use super::{Connection, OUTBOX_LIMIT, Request, State};

impl Connection {
    pub(crate) fn claim_input(&self, bytes: Vec<u8>) -> Result<(), String> {
        let mut state = crate::sync::lock(&self.state);
        if !self.watch || state.ended || state.dropped || state.error.is_some() {
            return Err(t!("连接已断开，这次的输入没发；未自动重试").into());
        }
        if state.claim.as_ref().map_or(0, Vec::len) + bytes.len() > OUTBOX_LIMIT {
            return Err(t!("还有 1 MiB 输入没送到终端，这次的没发；未自动重试").into());
        }
        if state.claim.is_none() && !state.writable {
            self.outbox
                .push(Request::ClaimInput)
                .map_err(|_| t!("连接已断开，这次的输入没发；未自动重试").to_string())?;
        }
        state.claim.get_or_insert_default().extend(bytes);
        Ok(())
    }
}

impl State {
    pub(crate) fn set_writable(&mut self, writable: bool) {
        // A viewer receives repeated false frames before its own grant. Only
        // losing an actual grant invalidates keys still waiting for the UI.
        if self.writable && !writable {
            self.cancel_claim();
        }
        self.writable = writable && !self.ended && self.error.is_none();
    }

    pub(super) fn cancel_claim(&mut self) {
        if self.claim.take().is_some_and(|keys| !keys.is_empty()) {
            self.request_error =
                Some(t!("当前为只读，请先点击「接管输入」；这次的输入没发").into());
        }
    }
}
