//! Another machine's sessions in this column: listed from that machine's own workbench
//! here by the rules this machine's list uses, and drawn by `flat_row` as this machine's
//! rows are. What is added for the other machine (its mark, 断开, 先不管) and where its
//! clicks go is here.
use super::*;
use crate::model::session_state::resume_terminal;
use crate::workbench::diagnostics::TipLine;
use crate::workbench::sidebar_list::{End, Listed, RowDetail, SessionAction};
use fibo_core::status::live_terminal;

/// A machine decorates the rows already selected by its own workbench.
pub(in crate::workbench) struct MachineList<'a> {
    pub host: String,
    pub pinned: Vec<MachineRow<'a>>,
    pub open: Vec<MachineRow<'a>>,
    pub closed: Vec<MachineRow<'a>>,
    pub overflow: usize,
    pub recent_closed: usize,
}

/// One session of another machine, as its row is drawn and sorted.
pub(in crate::workbench) struct MachineRow<'a> {
    pub(in crate::workbench) index: usize,
    /// That machine's workbench here: what the row reads.
    pub(in crate::workbench) from: &'a Workbench,
    pub(in crate::workbench) l: Listed<'a>,
    /// The name you gave it in `machines.json`, for this column.
    pub(in crate::workbench) host: String,
    pub(in crate::workbench) online: bool,
    why: Option<String>,
    /// Keys its peek, folds and subagents' fold, unique across machines.
    key: String,
    pub(in crate::workbench) bucket: Bucket,
    /// When it last moved; a running turn's start, so running rows hold still.
    pub(in crate::workbench) when: u64,
    pub(in crate::workbench) shown: bool,
    /// Its machine is 先不管: gray, and links coming and going do not show.
    quiet: bool,
    pub(in crate::workbench) needs_you: bool,
}

impl MachineRow<'_> {
    pub(in crate::workbench) fn key(&self) -> &str {
        &self.key
    }
    #[cfg(feature = "visual-test")]
    pub(in crate::workbench) fn target(&self) -> &str {
        self.from.row_terminal(self.l.0).unwrap_or(&self.l.0.id)
    }
    pub(in crate::workbench) fn quiet(&self) -> bool {
        self.quiet
    }
    /// Dropped off: faded, says 断开, opens nothing.
    pub(in crate::workbench) fn dropped(&self) -> bool {
        !self.online && !self.quiet
    }
}

impl Workbench {
    pub(in crate::workbench) fn row_terminal(&self, session: &AgentSession) -> Option<&str> {
        live_terminal(&self.workspace, session)
            .or_else(|| resume_terminal(&self.workspace, &self.resuming.resumed, session))
            .map(|t| t.id.as_str())
    }
    /// The unfiltered rows, for a machine put aside and for the selection probes.
    pub(in crate::workbench) fn session_rows_of<'a>(
        &'a self,
        index: usize,
        cx: &'a gpui::App,
    ) -> Vec<MachineRow<'a>> {
        let Some(mut list) =
            self.machine_list(index, None, fibo_core::sidebar::Grouping::Recent, cx)
        else {
            return Vec::new();
        };
        list.pinned.append(&mut list.open);
        list.pinned.append(&mut list.closed);
        list.pinned
    }

    pub(in crate::workbench) fn machine_list<'a>(
        &'a self,
        index: usize,
        only: Option<&str>,
        group: fibo_core::sidebar::Grouping,
        cx: &'a gpui::App,
    ) -> Option<MachineList<'a>> {
        let remote = self.machines.get(index)?;
        let view = self.machine_view(index)?;
        let w: &'a Workbench = view.read(cx);
        let rows = w.sidebar_rows(only, group);
        // Before the lock: with a machine drawn here, what is in front is read under it.
        let here = self.in_front(cx);
        let front_route = self.front_listed_route();
        let v = crate::sync::lock(&remote.view);
        let online = v.link == Link::Online;
        let why = match &v.link {
            Link::Offline(why) => Some(why.clone()),
            _ => None,
        };
        let now = crate::model::time::now();
        let row = |l: Listed<'a>| {
            let s = l.0;
            let terminal = w.row_terminal(s);
            let bucket = w.row_bucket(&l);
            let key = remote_key(&v, terminal.unwrap_or(&s.id));
            let when = w.recent_time(s, bucket);
            MachineRow {
                index,
                from: w,
                l,
                host: v.spec.host.clone(),
                online,
                why: why.clone(),
                shown: super::super::machines::machine_row_shown(
                    front_route,
                    here.as_deref(),
                    index,
                    &key,
                ),
                key,
                bucket,
                when,
                quiet: v.spec.quiet,
                needs_you: w.workspace.needs_you(s, now),
            }
        };
        Some(MachineList {
            host: v.spec.host.clone(),
            overflow: rows.closed.total.saturating_sub(rows.closed.rows.len()),
            recent_closed: rows.recent_closed,
            pinned: rows.pinned.into_iter().map(row).collect(),
            open: rows.open.into_iter().map(row).collect(),
            closed: rows.closed.rows.into_iter().map(row).collect(),
        })
    }
    /// `r` drawn by `flat_row` from its machine's workbench, with `detail` its second line.
    pub(in crate::workbench) fn machine_row(
        &self,
        r: &MachineRow,
        detail: Option<RowDetail>,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        if !r.quiet() && self.sidebar.preset().group == fibo_core::sidebar::Grouping::Directory {
            self.dense_row(Some(r), r.l, None, detail, End::State, cx)
        } else {
            self.flat_row(r.from, Some(r), r.l, None, detail, End::State, cx)
        }
        .child(self.note_remote_row(r.key().to_owned(), r.bucket))
        .into_any_element()
    }
    /// Its second line as the chosen preset shows it.
    pub(in crate::workbench) fn machine_detail(&self, r: &MachineRow) -> Option<RowDetail> {
        self.listed_detail(r.from, &r.l, r.shown)
    }
    /// Its machine's square, when this list holds more than one machine.
    pub(in crate::workbench) fn there_mark(&self, r: &MachineRow) -> Option<gpui::Div> {
        (!r.quiet && self.machine_layout() == Machines::Mixed && self.machine_scope().is_none())
            .then(|| machine_mark(machine_letter(machine_label(&r.host)), !r.online))
    }
    /// The hover card while its machine is not connected.
    pub(in crate::workbench) fn there_tip(&self, r: &MachineRow) -> Option<Vec<TipLine>> {
        let text = match (&r.why, r.online) {
            (_, true) => return None,
            _ if r.quiet => t!("{machine} 现在没连上", machine = machine_label(&r.host)),
            (Some(why), _) => t!(
                "{machine} 没连上：{why}",
                machine = machine_label(&r.host),
                why
            ),
            (None, false) => t!("正在连 {machine}", machine = machine_label(&r.host)),
        };
        Some(vec![TipLine::Title(text)])
    }
    /// A click on its row or a branch under it: open it here, or rename it on a double
    /// click, both by its machine's workbench.
    pub(in crate::workbench) fn click_there(
        &mut self,
        index: usize,
        target: &str,
        rename: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = if rename {
            SessionAction::Rename
        } else {
            SessionAction::Open
        };
        self.remote_action(index, target, &action, window, cx);
    }
}

#[cfg(feature = "visual-test")]
impl Workbench {
    /// A plain click on machine `index`'s row for `terminal`, as its row's click does.
    pub fn visual_click_remote_row(
        &mut self,
        index: usize,
        terminal: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = (self.session_rows_of(index, cx).into_iter())
            .find(|r| r.target() == terminal)
            .map(|r| (r.host, r.l.0.clone()));
        if let Some((host, session)) = target {
            self.click_row(Some(&host), &session, None, window, cx);
        }
    }
    /// The sessions machine `index` lists in this column, by id.
    pub fn visual_machine_sessions(&self, index: usize, cx: &gpui::App) -> Vec<String> {
        (self.session_rows_of(index, cx).iter())
            .map(|r| r.l.0.id.clone())
            .collect()
    }
}
