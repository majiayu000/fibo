//! Keyboard focus and the accessible name of a conversation's existing click target.
use super::*;

pub(in crate::workbench) struct Regions {
    pub(in crate::workbench) sidebar: gpui::FocusHandle,
    pub(in crate::workbench) settings: gpui::FocusHandle,
    pub(in crate::workbench) status: gpui::FocusHandle,
}

impl Regions {
    pub(in crate::workbench) fn new(cx: &gpui::App) -> Self {
        Self {
            sidebar: cx.focus_handle(),
            settings: cx.focus_handle().tab_stop(true),
            status: cx.focus_handle(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Region {
    Main,
    Sidebar,
    Footer,
}

impl Region {
    fn step(self, reverse: bool, folded: bool) -> Self {
        match (self, reverse) {
            (Self::Main, false) if !folded => Self::Sidebar,
            (Self::Main, _) | (Self::Sidebar, false) => Self::Footer,
            (Self::Footer, true) if !folded => Self::Sidebar,
            (Self::Footer, _) | (Self::Sidebar, true) => Self::Main,
        }
    }
}

pub(in crate::workbench) fn focus_ring(style: gpui::StyleRefinement) -> gpui::StyleRefinement {
    style.shadow(vec![gpui::BoxShadow {
        color: T::color(T::link()),
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(T::BORDER_WIDTH * 2.),
        inset: true,
    }])
}

/// The state mark is not text. Keep the same wording in the history grid, board and sidebar.
pub(in crate::workbench) fn session_name(title: &str, status: Status) -> String {
    format!("{title} · {}", status.label())
}

pub(in crate::workbench) fn session_control(
    element: gpui::Stateful<gpui::Div>,
    title: &str,
    status: Status,
) -> gpui::Stateful<gpui::Div> {
    element
        .role(gpui::accesskit::Role::Button)
        .aria_label(session_name(title, status))
        .tab_index(0)
        .focus_visible(focus_ring)
}

impl Workbench {
    pub(super) fn session_region_key(
        &mut self,
        key: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(
            key.key.as_str(),
            "tab" | "escape" | "up" | "down" | "left" | "right"
        ) || self.session_keys_blocked()
            || self
                .hosted_view()
                .is_some_and(|shown| shown.read(cx).session_keys_blocked())
        {
            return;
        }
        let modifiers = key.modifiers;
        if modifiers.alt || modifiers.platform || modifiers.function {
            return;
        }
        // The gear belongs to this window's sidebar. The rest of the footer
        // belongs to the workbench on screen, which may be a different machine.
        let status = self.hosted_view().map_or_else(
            || self.regions.status.clone(),
            |shown| shown.read(cx).regions.status.clone(),
        );
        let gear = self.regions.settings.is_focused(window);
        let region = if gear || status.contains_focused(window, cx) {
            Region::Footer
        } else if self.regions.sidebar.contains_focused(window, cx) {
            Region::Sidebar
        } else {
            Region::Main
        };
        let board = self.nav.overview
            && !self.overview.closed_only
            && !self.overview.show_closed
            && !self.overview.show_hidden
            && self.overview.focus.contains_focused(window, cx);
        if modifiers.control {
            if key.key != "tab" || self.hosts.embedded {
                return;
            }
            let folded = self.sidebar_folded();
            match region.step(modifiers.shift, folded) {
                Region::Main => self.restore_shown_focus(cx),
                Region::Sidebar => window.focus(&self.regions.sidebar, cx),
                Region::Footer if folded => window.focus(&status, cx),
                Region::Footer => window.focus(&self.regions.settings, cx),
            }
        } else {
            match key.key.as_str() {
                "escape" if region != Region::Main && !modifiers.shift => {
                    self.restore_shown_focus(cx)
                }
                "tab" | "left" | "right"
                    if region == Region::Footer && (!modifiers.shift || key.key == "tab") =>
                {
                    if modifiers.shift || key.key == "left" {
                        window.focus_prev(cx);
                    } else {
                        if gear {
                            window.focus(&status, cx);
                        }
                        window.focus_next(cx);
                    }
                    if !status.contains_focused(window, cx) {
                        window.focus(
                            if self.sidebar_folded() {
                                &status
                            } else {
                                &self.regions.settings
                            },
                            cx,
                        );
                    }
                }
                "tab" | "up" | "down"
                    if (region == Region::Sidebar || board)
                        && (!modifiers.shift || key.key == "tab") =>
                {
                    let previous = modifiers.shift || key.key == "up";
                    if board {
                        self.step_board_keyboard(previous, window, cx);
                    } else if previous {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                }
                _ => return,
            }
        }
        cx.stop_propagation();
        window.prevent_default();
        cx.notify();
    }

    fn session_keys_blocked(&self) -> bool {
        self.self_keyed_layer()
            || self.menu_open()
            || self.layout.confirm_close.is_some()
            || self.tasks.form.is_some()
            || self.tasks.board_quick.is_some()
            || self.tasks.picking.is_some()
            || self.nav.task_detail.is_some()
            || self.layout.renaming_tab.is_some()
            || self.layout.renaming_session.is_some()
            || self.layout.renaming_space.is_some()
            || !self.overview.cleanup.is_empty()
            || self.overview.drawer.is_some()
            || self.overview.card_menu.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        Element,
        accesskit::{Node, Role},
    };

    #[test]
    fn spoken_names_keep_the_full_title_and_each_core_status() {
        let title = "Build · fix/window";
        assert_eq!(
            Status::ALL.map(|state| session_name(title, state)),
            Status::ALL.map(|state| format!("Build · fix/window · {}", state.label())),
        );
    }

    #[test]
    fn a_session_control_exposes_its_title_and_every_session_status() {
        let title = "Keep the pane focused";
        for status in Status::ALL {
            let control = session_control(div().id("session"), title, status);
            let role = control
                .a11y_role()
                .expect("a session is an accessibility node");
            assert_eq!(role, Role::Button);
            let mut node = Node::new(role);
            control.write_a11y_info(&mut node);
            assert_eq!(
                node.label(),
                Some(format!("{title} · {}", status.label()).as_str())
            );
        }
    }

    #[test]
    fn ctrl_tab_visits_each_visible_region_in_both_directions() {
        use Region::*;
        for (folded, reverse, expected) in [
            (false, false, [Sidebar, Footer, Main]),
            (false, true, [Footer, Sidebar, Main]),
            (true, false, [Footer, Main, Footer]),
            (true, true, [Footer, Main, Footer]),
        ] {
            let mut current = Main;
            let actual: [Region; 3] = std::array::from_fn(|_| {
                current = current.step(reverse, folded);
                current
            });
            assert_eq!(actual, expected);
        }
    }
}
