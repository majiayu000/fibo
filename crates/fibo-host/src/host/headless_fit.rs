//! Pane sizes when no window lays a tab out. The window sizes every pane it shows from
//! the tab's layout; with none (`fibo serve` alone, a side tab never shown) nothing did,
//! so a split never shrank the pane it cut and a closed pane's room went to no one
//! (v0.1.6: a side tab kept handing out 25×15 after half its panes closed). The host
//! cuts the tab the same way here, and only where no viewer sizes a pane itself.
use super::*;
use fibo_core::layout::Layout;

/// Tabs whose layout this change moves: the tree before and after.
pub(super) fn changed(before: &Workspace, after: &Workspace) -> Vec<(Layout, Layout)> {
    (after.tabs.iter())
        .filter_map(|tab| {
            let new = tab.layout.as_ref()?;
            let old = before
                .tabs
                .iter()
                .find(|t| t.id == tab.id)?
                .layout
                .as_ref()?;
            (old != new).then(|| (old.clone(), new.clone()))
        })
        .collect()
}

pub(super) fn fit_all(host: &Host, changed: &[(Layout, Layout)]) {
    for (old, new) in changed {
        if let Err(e) = fit(host, old, new) {
            log::warn!("fit panes without a window: {e}");
        }
    }
}

/// Gives each pane of `new` its cut of the room the panes of `old` filled. Leaves the tab
/// alone when a viewer sizes one of its panes (the window, a phone that took over) or a
/// pane of `old` is not running here, whose size is then unknown.
fn fit(host: &Host, old: &Layout, new: &Layout) -> io::Result<()> {
    let mut panes = HashMap::new();
    for id in old.ids().into_iter().chain(new.ids()) {
        let Some(terminal) = host.terminals.get(&id) else {
            if old.contains(&id) {
                return Ok(());
            }
            continue;
        };
        let live = lock(terminal)?;
        if live.owner.is_some() {
            return Ok(());
        }
        panes.insert(id, (live.cols, live.rows));
    }
    let Some((cols, rows)) = old.measure(&|id| panes.get(id).copied()) else {
        return Ok(());
    };
    for (id, cols, rows) in new.cells(cols, rows) {
        let Some(terminal) = host.terminals.get(&id) else {
            continue;
        };
        if panes.get(&id) == Some(&(cols, rows)) || geometry(cols, rows).is_err() {
            continue;
        }
        let mut live = lock(terminal)?;
        if !live.exited {
            live.resize(cols, rows)?;
        }
    }
    Ok(())
}
