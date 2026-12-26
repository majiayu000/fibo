//! One todo's boxes and the wires between them.
use super::grid::{Cell, GAP, GUTTER, Grid, NODE, PASS, ROW_GAP};
use super::*;
use crate::workbench::board::{agent_mark_in, card_frame};

/// A dash of a wire not walked yet, and the space after it.
const DASH: f32 = 3.;
/// The two lines of a box: its step, and what came of it or who has it.
const NAME_LINE: f32 = 18.;
const SAID_LINE: f32 = 17.;

/// How a step's box stands out: only what needs the user has a color.
struct Look {
    edge: gpui::Hsla,
    fill: Option<gpui::Hsla>,
    dashed: bool,
    name: u32,
    line: u32,
}
fn look(step: &FlowStep) -> Look {
    let plain = Look {
        edge: T::color(T::card_border()),
        fill: Some(T::color(T::popover())),
        dashed: false,
        name: T::primary(),
        line: T::secondary(),
    };
    let loud = |status: Status| {
        let (dot, _, wash) = status.colors();
        Look {
            edge: dot.opacity(0.55),
            fill: Some(wash.opacity(0.45)),
            ..plain
        }
    };
    let left = matches!(&step.at.mark, StepMark::Done { left: Some(_), .. });
    match step.state {
        StepState::Asks => loud(Status::Waiting),
        StepState::Session(status) if status.blocked() => loud(status),
        StepState::Done => Look {
            fill: None,
            name: T::secondary(),
            // What was not covered is the one thing to read in a finished step.
            line: if left { T::primary() } else { T::muted() },
            ..plain
        },
        StepState::Behind | StepState::Unassigned | StepState::Gone => Look {
            fill: None,
            dashed: true,
            name: T::secondary(),
            line: T::muted(),
            ..plain
        },
        StepState::Waits | StepState::Session(_) => plain,
    }
}

/// A box's two lines: a mark and a name, then an icon and what is said about it.
fn node_lines(
    glyph: gpui::AnyElement,
    name: String,
    clock: Option<gpui::Div>,
    icon: Option<gpui::AnyElement>,
    line: String,
    look: &Look,
) -> [gpui::Div; 2] {
    let slot = || {
        div()
            .w(px(SLOT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
    };
    let row = || div().flex().items_center().gap(px(T::S6)).min_w_0();
    [
        row()
            .text_size(px(T::BODY_SIZE))
            .line_height(px(NAME_LINE))
            .text_color(T::color(look.name))
            .child(slot().child(glyph))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .children(clock),
        row()
            .text_size(px(T::SMALL))
            .line_height(px(SAID_LINE))
            .text_color(T::color(look.line))
            .child(slot().children(icon))
            .child(div().flex_1().min_w_0().truncate().child(line)),
    ]
}

fn paint_wire(origin: gpui::Point<gpui::Pixels>, line: &grid::Line, window: &mut Window) {
    let hue = T::color(if line.walked {
        T::muted()
    } else {
        T::control()
    });
    let (x0, x1) = (line.from.0.min(line.to.0), line.from.0.max(line.to.0));
    let (y0, y1) = (line.from.1.min(line.to.1), line.from.1.max(line.to.1));
    let across = x1 > x0;
    // An upright's end covers the corner it turns.
    let length = if across { x1 - x0 } else { y1 - y0 + 1. };
    let (dash, every) = match line.walked {
        true => (length, length),
        false => (DASH, DASH * 2.),
    };
    let mut done = 0.;
    while done < length {
        let long = dash.min(length - done);
        let (at, size) = match across {
            true => ((x0 + done, y0), (long, 1.)),
            false => ((x0, y0 + done), (1., long)),
        };
        window.paint_quad(gpui::fill(
            gpui::Bounds::new(
                origin + gpui::point(px(at.0.floor()), px(at.1.floor())),
                gpui::size(px(size.0), px(size.1)),
            ),
            hue,
        ));
        done += every;
    }
}

impl Workbench {
    pub(super) fn flow_view(&self, f: &Flow, grid: Grid, at: u64, cx: &Context<Self>) -> gpui::Div {
        let mut view = div().relative().flex().flex_col().gap(px(ROW_GAP));
        let mut rows = vec![];
        for (r, row) in grid.rows().enumerate() {
            let spare = grid.per - row.len();
            let columns = row.into_iter().map(|cells| {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(GAP))
                    .children(cells.into_iter().map(|cell| self.cell(f, cell, at, cx)))
            });
            rows.push(
                div()
                    .h(px(grid.row_height(r)))
                    .flex()
                    .gap(px(GUTTER))
                    .children(columns)
                    .children((0..spare).map(|_| div().flex_1().min_w_0())),
            );
        }
        // Under the boxes.
        view = view.child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    for line in grid.lines(f32::from(bounds.size.width)) {
                        paint_wire(bounds.origin, &line, window);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
        view.children(rows)
    }

    fn cell(&self, f: &Flow, cell: &Cell, at: u64, cx: &Context<Self>) -> gpui::AnyElement {
        match cell {
            Cell::Pass => div().h(px(PASS)).flex_shrink_0().into_any_element(),
            Cell::Box(FlowBox::Step(i)) => self.step_box(f, &f.steps[*i], at, cx),
            Cell::Box(FlowBox::Elsewhere(on)) => self.elsewhere_box(f, on, cx),
            Cell::Folded(steps) => self.folded_box(f, steps, cx),
        }
    }
    fn node(&self, id: String, look: &Look) -> gpui::Stateful<gpui::Div> {
        let place = id.clone();
        card_frame(id.into())
            .debug_selector(move || place)
            .h(px(NODE))
            .py_0()
            .px(px(T::S10))
            .gap_0()
            .justify_center()
            .overflow_hidden()
            .border_color(look.edge)
            .bg(look.fill.unwrap_or(gpui::transparent_black()))
            .when(look.dashed, |d| d.border_dashed())
    }
    fn step_box(&self, f: &Flow, step: &FlowStep, at: u64, cx: &Context<Self>) -> gpui::AnyElement {
        let look = look(step);
        let (task, name) = (f.task.id.clone(), step.at.name.clone());
        let chosen = (self.overview.manager.selected.as_ref())
            .is_some_and(|(t, s)| *t == task && *s == name);
        // What it waits on stands under the flow in full; here only that it does.
        let line = match step.state {
            StepState::Waits => step.state.label().to_owned(),
            _ => step.line(&self.workspace),
        };
        let icon = step.agent().map(|agent| {
            let hue = agent.brand_color().map(T::color);
            agent_mark_in(
                agent,
                &self.host.agent_name(agent),
                hue.unwrap_or(T::color(T::muted())),
                SLOT,
            )
        });
        let [first, second] = node_lines(
            self.step_glyph(step.state, cx),
            name.clone(),
            self.step_clock(step, at, cx),
            icon,
            line.clone(),
            &look,
        );
        self.node(format!("manager-step-{task}-{name}"), &look)
            .aria_label(t!("{step}：{line}", step = name, line))
            .when(chosen, |d| d.border_color(T::color(T::secondary())))
            .child(first)
            .child(second)
            .on_click(cx.listener(move |this, _, _, cx| {
                let step = (task.clone(), name.clone());
                let page = &mut this.overview.manager;
                page.selected = (page.selected.as_ref() != Some(&step)).then_some(step);
                cx.notify();
            }))
            .into_any_element()
    }
    /// Something in another todo this one waits for; a click leads there.
    fn elsewhere_box(&self, f: &Flow, on: &StepRef, cx: &Context<Self>) -> gpui::AnyElement {
        let met = task_flow::met(&self.workspace, on);
        let title = (self.workspace.tasks.iter().find(|t| t.id == on.task))
            .map_or(t!("那个待办已经不在了").into(), |t| {
                t.title.clone()
            });
        let look = Look {
            edge: T::color(T::control()),
            fill: None,
            dashed: !met,
            name: T::secondary(),
            line: T::muted(),
        };
        let name = match met {
            true => t!("「{step}」好了", step = on.step),
            false => t!("等「{step}」", step = on.step),
        };
        let glyph = match met {
            true => StepState::Done,
            false => StepState::Behind,
        };
        let lines = node_lines(
            self.step_glyph(glyph, cx),
            name.clone(),
            None,
            None,
            title.clone(),
            &look,
        );
        let (task, step) = (on.task.clone(), on.step.clone());
        self.node(format!("manager-on-{}-{task}-{step}", f.task.id), &look)
            .aria_label(t!("{step}：{line}", step = name, line = title))
            .rounded(px(NODE / 2.))
            .px(px(T::S16))
            .children(lines)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_step(&task, Some(&step), cx);
            }))
            .into_any_element()
    }
    fn folded_box(&self, f: &Flow, steps: &[usize], cx: &Context<Self>) -> gpui::AnyElement {
        let names: Vec<&str> = (steps.iter())
            .map(|i| f.steps[*i].at.name.as_str())
            .collect();
        let look = Look {
            edge: T::color(T::card_border()),
            fill: None,
            dashed: false,
            name: T::secondary(),
            line: T::muted(),
        };
        let name = t!("前面做好的 {len} 步", len = steps.len());
        let lines = node_lines(
            self.step_glyph(StepState::Done, cx),
            name.clone(),
            None,
            None,
            names.join(t!("、")),
            &look,
        );
        let id = f.task.id.clone();
        self.node(format!("manager-folded-{id}"), &look)
            .aria_label(t!("展开 {title}", title = name))
            .children(lines)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.overview.manager.unfolded.insert(id.clone());
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn step_glyph(&self, state: StepState, cx: &Context<Self>) -> gpui::AnyElement {
        let icon = |path: &'static str, hue: u32| {
            gpui::svg()
                .path(path)
                .size(px(T::BOARD_CLOCK))
                .text_color(T::color(hue))
                .into_any_element()
        };
        match state {
            StepState::Done => icon("icons/check.svg", T::secondary()),
            StepState::Behind | StepState::Unassigned => icon("icons/dashed.svg", T::muted()),
            StepState::Waits => icon("icons/clock.svg", T::secondary()),
            StepState::Gone => {
                crate::ui::widgets::unknown_mark(T::BOARD_CLOCK, T::CHIP_SIZE, T::color(T::muted()))
                    .into_any_element()
            }
            StepState::Asks => self.session_mark(
                Status::Waiting,
                false,
                crate::workbench::redraw::Layer::Frame,
                cx,
            ),
            StepState::Session(s) => {
                self.session_mark(s, false, crate::workbench::redraw::Layer::Frame, cx)
            }
        }
    }
    /// How long the turn on it has run.
    pub(super) fn step_clock(
        &self,
        step: &FlowStep,
        at: u64,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let since = step.since(&self.workspace, at)?;
        self.tick_turn(cx);
        let clock = crate::workbench::layout::turn_clock(at.saturating_sub(since));
        Some(
            div()
                .flex_shrink_0()
                .text_size(px(T::META))
                .font_features(T::tabular())
                .text_color(T::color(T::secondary()))
                .child(clock),
        )
    }
}
