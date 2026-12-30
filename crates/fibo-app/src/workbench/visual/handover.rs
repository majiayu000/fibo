//! The pages of 换人 for a look (`scripts/visual-fixture.py`), over the fixture's 总管 and
//! todos. In this order: from ManagerTaking on, the fixture's own host does it.
use super::handover::{Changing, Step};
use super::*;
use fibo_core::content::Turn;
use fibo_core::handover::{DeskAsk, Sheet, Why};
use fibo_core::model::Manager;

const ID: &str = "3f2a9c";
const TAKING: &str = "taking";

impl Workbench {
    pub fn visual_handover(&mut self, scene: &str, cx: &mut Context<Self>) {
        self.visual_manager(None, cx);
        let Manager::Up { terminal, .. } = self.workspace.manager() else {
            return;
        };
        let from = terminal.id.clone();
        let sheet = Sheet {
            id: ID,
            from: Agent::Claude,
            to: Agent::Codex,
            holds: true,
            why: Why::Asked,
            said: vec![
                "三项修复一起上线，上完把图片和视频各实测一遍".into(),
                "旧分支也清一下，先列清单，别急着删".into(),
            ],
            more: false,
            last: Some("记成另一条待办了，先派人列清单。删之前我把清单给你看，你点头才删。".into()),
            unread: false,
            log: Some("/Users/me/.claude/projects/manager/8c1d.jsonl"),
        }
        .text(&self.workspace, now());
        let talk = &mut self.overview.manager.talk;
        (talk.again, talk.changing) = (None, None);
        match scene {
            "ManagerPick" => talk.again = Some(from),
            "ManagerSheet" => {
                talk.changing = Some(Changing {
                    id: ID.into(),
                    from: Some(from),
                    agent: Agent::Codex,
                    terminal: TAKING.into(),
                    step: Step::Read(Ok(sheet)),
                })
            }
            "ManagerTaking" => self.settle_desk(
                DeskAsk::Start {
                    id: ID.into(),
                    from: Some(from),
                    agent: Agent::Codex,
                    text: sheet,
                    terminal: TAKING.into(),
                },
                cx,
            ),
            // Its receipt names nothing, twice.
            "ManagerStuck" => {
                for _ in 0..2 {
                    let ask = DeskAsk::Accept {
                        id: ID.into(),
                        tasks: vec!["steps0".into(), "steps2".into(), "steps3".into()],
                        by: Some(TAKING.into()),
                    };
                    self.ask_desk(ask, cx, |_, _| ());
                }
            }
            _ => {
                self.settle_desk(DeskAsk::Cancel { id: ID.into() }, cx);
                let w = &self.workspace;
                let asks = |s: &&fibo_core::model::SharedRow<AgentSession>| {
                    let turn = w.content.get(&s.id).map(|c| c.turn);
                    s.current && s.terminal.is_some() && turn == Some(Turn::Waiting)
                };
                let Some(s) = w.agent_sessions.iter().find(asks) else {
                    return;
                };
                let ask = DeskAsk::AskAnswer {
                    by: from,
                    terminal: s.terminal.clone().unwrap_or_default(),
                    session: s.id.clone(),
                    text: "保留。退出后还叫原来的名字，别按目录重新起".into(),
                };
                self.settle_desk(ask, cx);
            }
        }
        cx.notify();
    }
}
