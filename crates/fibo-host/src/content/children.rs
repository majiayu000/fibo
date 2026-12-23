//! Direct child-thread projections, shared by every adapter that names its parent.
use super::db::db_err;
use super::*;

/// What a parent's subagents are doing, from `subagent_links`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Children {
    pub running: u32,
    pub waiting: Option<ChildDialog>,
    pub subagents: Vec<fibo_core::content::Subagent>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildDialog {
    pub id: (String, u32),
    pub text: String,
}
/// A subagent whose log has not moved for this long no longer counts as running: its
/// process may have died mid-turn.
pub(super) const CHILD_FRESH: u64 = 900;
/// `Content::signal` of a dialog projected from a subagent's log.
pub const CHILD_SIGNAL: &str = "子 Agent";
impl Parser {
    /// The dialog on this card is a subagent's, not this session's own.
    pub fn waits_on_child(&self) -> bool {
        self.card.turn == Turn::Waiting && self.child_wait_from.is_some()
    }
    /// A poll's fresh view of the subagents, before `official`: nothing else notices one
    /// going silent, since `children` otherwise runs only when a log grows.
    pub fn recheck_children(
        &mut self,
        kids: &Children,
        status: Option<&Official>,
        at: u64,
        source: Source,
    ) {
        // Back to a Running the CLI says is over would be a turn nothing ends: let its Idle
        // settle the dialog instead, as it does any other.
        if kids.waiting.is_none()
            && self.child_wait_from == Some(Turn::Running)
            && matches!(status, Some(Official::Idle))
        {
            self.child_wait_from = None;
            self.child_wait = None;
        }
        self.children(kids, at, source);
    }
}
pub fn link_child(db: &Connection, path: &str, card: &Content) -> io::Result<()> {
    db.prepare_cached("INSERT INTO subagent_links VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(path) DO UPDATE SET parent=excluded.parent,name=excluded.name,turn=excluded.turn,waiting=excluded.waiting,updated=excluded.updated")
        .map_err(db_err)?
        .execute(params![
            path,
            card.parent,
            card.agent_name,
            format!("{:?}", card.turn),
            card.waiting,
            i64::try_from(card.updated).map_err(db_err)?
        ])
        .map_err(db_err)?;
    Ok(())
}
pub fn children(
    db: &Connection,
    runtime: Agent,
    parent: &str,
    now: u64,
    parser: &Parser,
) -> io::Result<Children> {
    // Reuse the indexed turn receipts: no second timeline or transcript scan.
    // Completed children remain visible for their parent's entire turn, even after 15 min.
    // Keep the active child while it still waits. A newer sibling must not steal the
    // parent's dialog, then leave the first one looking like a new question again.
    let current = parser.child_wait.as_ref().map(|(id, _)| id);
    let mut q = db.prepare_cached(
        "SELECT l.name,l.turn,l.waiting,l.updated,f.cli_id,
            (SELECT MAX(at) FROM session_records WHERE path=l.path AND kind='turn' AND text='Running'),
            CASE WHEN l.turn='Waiting' THEN
              (SELECT json_extract(projection,'$.waiting_episode') FROM session_content
                WHERE path=l.path AND json_valid(projection))
            END
         FROM subagent_links l JOIN log_files f ON f.path=l.path
         WHERE l.parent=?1 AND l.updated>=?2 AND f.runtime=?3
         ORDER BY f.cli_id=?4 DESC,l.updated DESC,l.path"
    ).map_err(db_err)?;
    let fresh = now.saturating_sub(CHILD_FRESH);
    let since = i64::try_from(parser.card.turn_started.min(fresh)).map_err(db_err)?;
    let mut rows = q
        .query(params![parent, since, runtime.executable(), current])
        .map_err(db_err)?;
    let mut kids = Children::default();
    while let Some(r) = rows.next().map_err(db_err)? {
        let name: String = r.get(0).map_err(db_err)?;
        let turn: String = r.get(1).map_err(db_err)?;
        let updated = u64::try_from(r.get::<_, i64>(3).map_err(db_err)?).map_err(db_err)?;
        let id: String = r.get(4).map_err(db_err)?;
        let running = matches!(turn.as_str(), "Running" | "Waiting") && updated >= fresh;
        if running {
            kids.running += 1;
            if turn == "Waiting" && kids.waiting.is_none() {
                let waiting: String = r.get(2).map_err(db_err)?;
                let label = if name.is_empty() {
                    "子 Agent".into()
                } else {
                    format!("子 Agent {name}")
                };
                let episode = r
                    .get::<_, Option<u32>>(6)
                    .map_err(db_err)?
                    .unwrap_or_default();
                kids.waiting = Some(ChildDialog {
                    id: (id.clone(), episode),
                    text: format!("{label}：{}", short(&waiting, 500)),
                });
            }
        }
        let started = r
            .get::<_, Option<i64>>(5)
            .map_err(db_err)?
            .map(u64::try_from)
            .transpose()
            .map_err(db_err)?
            .unwrap_or(updated);
        kids.subagents.push(fibo_core::content::Subagent {
            name: if name.is_empty() { id.clone() } else { name },
            id,
            started,
            ended: (!running).then_some(updated.max(started)),
            stopped: !running && turn != "Completed",
            foreground: false,
            workflow: None,
        });
    }
    kids.subagents
        .sort_by(|a, b| (a.started, &a.id).cmp(&(b.started, &b.id)));
    Ok(kids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_child_projection_can_gain_identity_and_wording_without_a_new_wait() {
        let mut parser = Parser::default();
        parser.card.turn = Turn::Running;
        parser.card.turn_started = 10;
        let mut kids = Children {
            running: 1,
            waiting: Some(ChildDialog {
                id: ("worker".into(), 1),
                text: "Allow?".into(),
            }),
            ..Default::default()
        };
        parser.children(&kids, 20, Source::default());
        let mut old = serde_json::to_value(&parser).unwrap();
        old.as_object_mut().unwrap().remove("child_wait");
        let mut parser: Parser = serde_json::from_value(old).unwrap();
        parser.children(&kids, 21, Source::default());
        kids.waiting.as_mut().unwrap().text = "Allow this read?".into();
        parser.children(&kids, 22, Source::default());
        assert_eq!(parser.card.waiting, "Allow this read?");
        assert_eq!(parser.card.active_wait(), Some(1));
        assert_eq!(parser.card.signal_at, 20);
        parser.card.answer(24);
        kids.waiting.as_mut().unwrap().id.1 += 1;
        parser.children(&kids, 25, Source::default());
        assert_eq!(parser.card.active_wait(), Some(2));
        assert_eq!(parser.card.signal_at, 25);
        assert_eq!(parser.card.clock_from(), 14);
        assert!(parser.card.waits_for_answer());
    }
}
