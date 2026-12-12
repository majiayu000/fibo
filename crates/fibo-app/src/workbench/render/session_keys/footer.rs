//! The settings gear is painted in the sidebar, the other footer buttons in
//! the active workbench. The set of buttons changes with the window width.
use super::*;
use gpui::FocusHandle;

#[derive(Clone)]
pub(in crate::workbench) struct Footer {
    pub(in crate::workbench) group: FocusHandle,
    pub(in crate::workbench) first: FocusHandle,
}

impl Footer {
    pub(super) fn new(cx: &gpui::App) -> Self {
        Self {
            // A non-stop after all index-zero buttons: focus_prev from here
            // reaches whichever button was actually drawn last.
            group: cx.focus_handle().tab_index(1),
            first: cx.focus_handle().tab_stop(true),
        }
    }

    pub(in crate::workbench) fn bar(
        &self,
        view: gpui::Stateful<gpui::Div>,
    ) -> gpui::Stateful<gpui::Div> {
        view.tab_index(1)
            .tab_group()
            .track_focus(&self.group)
            .focus_visible(focus_ring)
    }

    pub(super) fn step(
        &self,
        gear: Option<&FocusHandle>,
        previous: bool,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let entering = self.group.is_focused(window) || gear.is_some_and(|g| g.is_focused(window));
        if !entering {
            if previous {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            if self.group.contains_focused(window, cx) {
                return;
            }
            if let Some(gear) = gear {
                window.focus(gear, cx);
                return;
            }
        }
        if previous {
            window.focus(&self.group, cx);
            window.focus_prev(cx);
        } else {
            window.focus(&self.first, cx);
        }
    }
}

#[cfg(all(test, debug_assertions, feature = "visual-test"))]
mod tests {
    use super::*;

    struct Fixture {
        outside: FocusHandle,
        gear: Option<FocusHandle>,
        footer: Footer,
        quota: FocusHandle,
        palette: Option<FocusHandle>,
    }

    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let button = |id: &'static str, focus: &FocusHandle| div().id(id).track_focus(focus);
            div()
                .child(button("outside", &self.outside))
                .children(self.gear.as_ref().map(|f| button("gear", f)))
                .child(
                    self.footer
                        .bar(div().id("footer"))
                        .child(button("first", &self.footer.first))
                        .child(button("quota", &self.quota))
                        .children(self.palette.as_ref().map(|f| button("palette", f))),
                )
        }
    }

    #[gpui::test]
    fn footer_wraps_over_rendered_buttons_with_or_without_the_sidebar(
        cx: &mut gpui::TestAppContext,
    ) {
        for (folded, wide) in [(false, true), (false, false), (true, true), (true, false)] {
            let (view, cx) = cx.add_window_view(|_, cx| Fixture {
                outside: cx.focus_handle().tab_stop(true),
                gear: (!folded).then(|| cx.focus_handle().tab_stop(true)),
                footer: Footer::new(cx),
                quota: cx.focus_handle().tab_stop(true),
                palette: wide.then(|| cx.focus_handle().tab_stop(true)),
            });
            cx.run_until_parked();
            view.update_in(cx, |v, window, cx| {
                let gear = v.gear.as_ref();
                for previous in [false, true] {
                    window.focus(gear.unwrap_or(&v.footer.group), cx);
                    let mut expected = vec![v.footer.first.clone(), v.quota.clone()];
                    expected.extend(v.palette.clone());
                    if previous {
                        expected.reverse();
                    }
                    expected.extend(v.gear.clone());
                    // Two full circuits also check the second boundary with no gear.
                    expected.extend_from_within(..);
                    let actual = (0..expected.len())
                        .map(|_| {
                            v.footer.step(gear, previous, window, cx);
                            window.focused(cx).expect("footer focus")
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(
                        actual, expected,
                        "folded={folded}, wide={wide}, previous={previous}"
                    );
                }
            });
        }
    }
}
