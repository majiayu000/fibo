//! What a restart does to the tabs it left without a process, through the store.
use super::*;
use fibo_core::model::ProcessState;

#[test]
fn a_restart_closes_the_tabs_with_nothing_to_pick_up() {
    let dir = std::env::temp_dir().join(format!("kl-dead-tabs-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    drop(Store::open(&dir).unwrap());
    let db = Connection::open(dir.join("workbench.sqlite")).unwrap();
    // `older` was lost by an earlier restart under a build that kept its tab.
    db.execute_batch(
        "INSERT INTO spaces VALUES('s','Space','/tmp');
         INSERT INTO terminals VALUES('shell','s','[\"/bin/zsh\",\"-l\"]','/tmp',11,'Running',NULL,NULL);
         INSERT INTO terminals VALUES('older','s','[\"/bin/zsh\",\"-l\"]','/tmp',NULL,'Interrupted',NULL,NULL);
         INSERT INTO terminals VALUES('open','s','[\"/bin/zsh\",\"-l\"]','/tmp',12,'Running',NULL,NULL);
         INSERT INTO terminals VALUES('done','s','[\"/bin/zsh\",\"-l\"]','/tmp',13,'Running',NULL,NULL);
         INSERT INTO terminals VALUES('handed','s','[\"/bin/zsh\",\"-l\"]','/tmp',14,'Running',NULL,NULL);
         INSERT INTO lost_agents VALUES('older',NULL);
         INSERT INTO lost_shell_since VALUES('older',unixepoch());
         INSERT INTO agent_sessions VALUES('talk','Claude','c1','open',1,NULL,'Open',NULL,NULL,1,'/tmp','');
         INSERT INTO agent_sessions VALUES('over','Claude','c2','done',1,NULL,'Completed',NULL,NULL,1,'/tmp','');
         INSERT INTO session_names VALUES('talk','接着做的事');",
    )
    .unwrap();
    for (i, id) in ["shell", "older", "open", "done", "handed"]
        .iter()
        .enumerate()
    {
        db.execute("INSERT INTO tabs VALUES(?1,'s',NULL,'',0)", [id])
            .unwrap();
        db.execute("INSERT INTO tab_order VALUES(?1,?2)", params![id, i as i64])
            .unwrap();
        db.execute(
            "INSERT INTO tab_layout_nodes VALUES(?1,'',?1,NULL,NULL)",
            [id],
        )
        .unwrap();
    }
    drop(db);
    let kept = ["handed".to_owned()].into_iter().collect();
    // The second start reads what the first one wrote.
    for _ in 0..2 {
        let (_, w) = Store::open_keeping(&dir, &kept).unwrap();
        let tabs: Vec<_> = w.tabs.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(tabs, ["open", "handed"]);
        assert_eq!(w.terminal_tab_title("open"), "接着做的事");
        let state = |id: &str| w.terminals.iter().find(|t| t.id == id).unwrap().state;
        assert_eq!(state("open"), ProcessState::Interrupted);
        assert_eq!(state("handed"), ProcessState::Running);
        assert!(w.agent_sessions.iter().any(|s| s.id == "over"));
        assert_eq!(w.lost_agents.len(), 1);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
