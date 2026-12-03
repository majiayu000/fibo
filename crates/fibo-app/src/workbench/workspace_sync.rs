//! Background workspace refreshes driven by the host status.
use super::*;

impl Workbench {
    /// Background refresh after the host publishes a newer revision. Runs beside user
    /// actions and coalesces bursts into one follow-up fetch.
    pub(super) fn sync(&mut self, cx: &mut Context<Self>) {
        if !self.store.begin_sync() {
            return;
        }
        // Resent while the host is away for a moment (a newer one taking over drops the
        // replies in flight), as a read safely is; fetched once with the menu bar.
        let started = std::time::Instant::now();
        let instance = self.store.instance().map(str::to_owned);
        let task = cx.background_spawn(self.store.refresh());
        cx.spawn(async move |this, cx| {
            let reply = task.await;
            let rest = this.update(cx, |this, cx| {
                if !this.store.current_instance(instance.as_deref()) {
                    return Duration::ZERO;
                }
                let failure = match reply {
                    Ok(Reply::Workspace(w)) => {
                        this.apply_host_workspace(instance.as_deref(), w, cx);
                        None
                    }
                    Ok(_) => None,
                    Err(e) => Some(e.to_string()),
                };
                this.store.settle_sync(&mut this.error, failure);
                cx.notify();
                this.store.rest_after(started.elapsed())
            });
            // Still syncing while it rests: changes meanwhile wait for the one after.
            if let Ok(rest) = rest
                && !rest.is_zero()
            {
                cx.background_executor().timer(rest).await;
            }
            let _ = this.update(cx, |this, cx| {
                let again = this.store.end_sync();
                if again || this.store.behind(this.workspace.revision) {
                    this.sync(cx);
                }
            });
        })
        .detach();
    }
}
