use super::*;
use crate::workbench::tests::{bench, fixture};

#[gpui::test]
fn both_pickers_find_the_displayed_home_path_and_keep_id_search(cx: &mut gpui::TestAppContext) {
    let mut workspace = fixture();
    let home = crate::attach::Host::default().home().unwrap();
    let path = format!("{home}/项目/Build A");
    let session = &mut workspace.agent_sessions[0];
    session.name = "Same title".into();
    session.cwd = path.clone();
    session.cli_session_id = "01abcdef-1234-5678-1234-000011112222".into();
    let mut sibling = session.clone();
    sibling.id = "sibling".into();
    sibling.cli_session_id = "01abcdef-1234-5678-1234-000033334444".into();
    let mut other = session.clone();
    other.id = "elsewhere".into();
    other.cwd = "/elsewhere/项目/Build A".into();
    other.name = "Literal ~/sibling".into();
    other.cli_session_id = "elsewhere-cli".into();
    workspace.agent_sessions.extend([sibling, other]);
    for s in &workspace.agent_sessions {
        workspace.content.insert(
            s.id.clone(),
            fibo_core::content::Content {
                interactive: true,
                ..Default::default()
            }
            .into(),
        );
    }

    let cx = cx.add_empty_window();
    let local = bench(cx, "session-search", workspace);
    local.update(cx, |w, _| {
        let displayed = home_relative(&w.host, &path);
        assert_eq!(displayed, "~/项目/Build A");
        for parent in [None, Some("parent".into())] {
            w.search.branch_parent = parent;
            let ids = |query: &str| {
                w.session_sections(query)
                    .into_iter()
                    .flat_map(|s| s.hits)
                    .filter_map(|hit| match hit {
                        Hit::Session { id, .. } => Some(id),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(ids(&path), ["history", "sibling"]);
            assert_eq!(ids("01abcdef"), ["history", "sibling"]);
            assert_eq!(ids("33334444"), ["sibling"]);
            assert_eq!(ids("01abcdef-1234-5678-1234-000011112222"), ["history"]);
            assert_eq!(ids("~/sibling"), ["elsewhere"]);
            assert_eq!(ids(&displayed), ["history", "sibling"]);
            assert_eq!(ids("~/项目/build"), ["history", "sibling"]);
        }
    });
}
