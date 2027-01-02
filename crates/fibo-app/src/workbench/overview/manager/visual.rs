//! Every state of the page for the screenshot harness, by name: `Manager`, then the state,
//! then `Light` for the light theme. How 总管 itself is (never started, ended, its limit used
//! up, asking to run something) is the fixture's: `MOORING_FIXTURE_MANAGER`.
use super::*;

impl Workbench {
    pub(in crate::workbench) fn visual_manager(
        &mut self,
        scene: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::appearance::{Mode, set_mode};
        let scene = scene.trim_start_matches("Manager");
        let light = scene.ends_with("Light");
        let _ = set_mode(if light { Mode::Light } else { Mode::Dark }, cx);
        self.show_manager(cx);
        // Pages are drawn one after another in one window.
        self.sidebar.progress_folded = false;
        self.overview.manager.asks.stop_writing();
        self.show_ask(None, cx);
        if let Some((field, _)) = &self.overview.manager.compose.field {
            field.update(cx, |f, _| f.set_text(""));
        }
        let at = now();
        let choice = {
            let flows = self.manager_flows(at);
            let asks = self.ask_queue(&flows, at);
            asks.iter().find(|a| a.has_ways()).map(|a| a.key.clone())
        };
        match scene.trim_end_matches("Light") {
            "" => self.show_ask(choice, cx),
            "Session" => {}
            "Step" => {
                self.overview.manager.open = Some("steps1".into());
                self.overview.manager.step = Some(not_ui!("节点尺寸").into());
            }
            "Folded" => {
                self.sidebar.progress_folded = true;
                self.show_ask(choice, cx);
            }
            "List" => self.overview.manager.peek = true,
            "Writing" => {
                self.show_ask(choice, cx);
                self.write_answer(window, cx);
            }
            "Tucked" => self.tuck_asks(),
            "Who" => self.overview.manager.compose.menu = Some(compose::Menu::Who),
            "More" => self.overview.manager.compose.menu = Some(compose::Menu::More),
            "Again" => {
                let Some(agent) = self.talk_session().map(|s| s.runtime) else {
                    return;
                };
                let terminal = "manager".to_owned();
                self.overview.manager.talk.again = Some(talk::Again { terminal, agent });
            }
            "Typed" => self.say(not_ui!("旧分支也清一下，先列清单给我看").into(), cx),
            "Answered" => {
                let Some(key) = choice else { return };
                self.answer(key, not_ui!("准，问三句").into(), cx);
            }
            "Terminal" => self.show_talk_terminal(true, cx),
            "Written" => {
                self.show_ask(choice, cx);
                self.write_to_manager(not_ui!("把旧分支也清一下\n先列清单给我看，别急着删"), cx);
            }
            other => panic!("unknown state of the page: {other}"),
        }
        cx.notify();
    }
}
