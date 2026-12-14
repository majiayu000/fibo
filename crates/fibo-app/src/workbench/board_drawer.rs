//! The board's moving parts: a card's detail drawer, dragging a card where dropping it is
//! an action, and the note at the bottom that says what happened, with 撤销.
use super::board::Column;
use super::*;
use fibo_core::model::SeenSession;
use gpui::{Animation, AnimationExt};
use std::borrow::Cow;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

mod drawer;

#[cfg(test)]
mod drag_tests;

/// The rendered card supplies the target and preconditions, even if the board changes
/// before GPUI delivers the drop. `id` only identifies the drawing and its flight.
#[derive(Clone)]
pub(super) struct DraggedCard {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) from: Column,
    target: DragTarget,
}

#[derive(Clone)]
enum DragTarget {
    Todo {
        space: String,
        outcome: Outcome,
        instance: Option<String>,
    },
    Session(SessionTarget),
    Remote(RemoteTarget),
}

#[derive(Clone)]
struct RemoteTarget {
    machine: Weak<Mutex<crate::machines::View>>,
    name: String,
    session: SessionTarget,
}

#[derive(Clone)]
pub(super) struct SessionTarget {
    pub(super) id: String,
    pub(super) seen: SeenSession,
    pub(super) terminal: Option<String>,
    pub(super) instance: Option<String>,
}

impl SessionTarget {
    fn current(&self, workspace: &Workspace, instance: Option<&str>, column: Column) -> bool {
        let Some(session) = workspace.agent_sessions.iter().find(|s| s.id == self.id) else {
            return false;
        };
        let SeenSession { turn, outcome, .. } = &self.seen;
        self.instance.as_deref() == instance
            && &session.outcome == outcome
            && workspace.current_turn(&self.id).unwrap_or_default() == turn
            && live_terminal(workspace, session).map(|t| t.id.as_str()) == self.terminal.as_deref()
            && super::board::column_of(workspace, session, now()) == Some(column)
    }

    pub(super) fn edit(&self, outcome: Outcome) -> Edit {
        Edit::SetOutcome {
            id: self.id.clone(),
            outcome,
            seen: Some(self.seen.clone()),
        }
    }
}

fn attached_index(
    machines: &[crate::machines::Remote],
    machine: &Weak<Mutex<crate::machines::View>>,
) -> Option<usize> {
    machines
        .iter()
        .position(|current| machine.ptr_eq(&Arc::downgrade(&current.view)))
}

impl DraggedCard {
    pub(super) fn todo(w: &Workbench, task: &Task) -> Self {
        Self {
            id: task.id.clone(),
            title: task.title.clone(),
            from: Column::Todo,
            target: DragTarget::Todo {
                space: task.space.clone(),
                outcome: w
                    .workspace
                    .task_outcomes
                    .get(&task.id)
                    .cloned()
                    .unwrap_or_default(),
                instance: w.store.instance().map(str::to_owned),
            },
        }
    }

    pub(super) fn local(
        w: &Workbench,
        session: &AgentSession,
        title: String,
        from: Column,
    ) -> Self {
        Self {
            id: session.id.clone(),
            title,
            from,
            target: DragTarget::Session(SessionTarget {
                id: session.id.clone(),
                seen: SeenSession {
                    outcome: session.outcome.clone(),
                    turn: w
                        .workspace
                        .current_turn(&session.id)
                        .unwrap_or_default()
                        .into(),
                },
                terminal: live_terminal(&w.workspace, session).map(|t| t.id.clone()),
                instance: w.store.instance().map(str::to_owned),
            }),
        }
    }

    pub(super) fn remote(
        machine: &crate::machines::Remote,
        name: String,
        id: String,
        title: String,
        from: Column,
        session: SessionTarget,
    ) -> Self {
        Self {
            id,
            title,
            from,
            target: DragTarget::Remote(RemoteTarget {
                machine: Arc::downgrade(&machine.view),
                name,
                session,
            }),
        }
    }
}
impl gpui::Render for DraggedCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // GPUI's own drag image stays empty: the board draws the lifted card itself
        // (Workbench::lift_view), whole and at the card's width, so it can also fly it
        // into its slot or back home.
        div()
    }
}

/// A card picked up off the board, in window coordinates: where the cursor holds it,
/// where it came from, and, once let go, where it is flying.
#[derive(Clone)]
pub(super) struct Lift {
    card: DraggedCard,
    /// The cursor's offset inside the card.
    pub(super) offset: gpui::Point<gpui::Pixels>,
    /// The card's top-left when it was picked up; a refused drop flies back here.
    pub(super) origin: gpui::Point<gpui::Pixels>,
    pub(super) width: gpui::Pixels,
    pub(super) cursor: gpui::Point<gpui::Pixels>,
    pub(super) landing: Option<Landing>,
}
/// The flight after the drop: from where it was let go to its slot or back home.
#[derive(Clone)]
pub(super) struct Landing {
    pub(super) seq: u64,
    pub(super) from: gpui::Point<gpui::Pixels>,
    pub(super) to: gpui::Point<gpui::Pixels>,
}
/// The column whose slot is open, and where that slot was drawn.
type SlotSpot = (Column, gpui::Bounds<gpui::Pixels>);
/// Where the board and the open slot were drawn, written while painting.
#[derive(Clone, Default)]
pub(super) struct BoardSpots {
    pub(super) board: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    pub(super) slot: std::rc::Rc<std::cell::Cell<Option<SlotSpot>>>,
}
const LIFT_IN: Duration = Duration::from_millis(180);
const LANDING: Duration = Duration::from_millis(380);
const SHAKE: Duration = Duration::from_millis(380);

/// Starts a lift when GPUI starts dragging a card: the board notes which card, and
/// where the cursor holds it, so it can leave a hole and draw the card under the cursor.
pub(super) fn lift_card(
    entity: gpui::WeakEntity<Workbench>,
) -> impl Fn(&DraggedCard, gpui::Point<gpui::Pixels>, &mut Window, &mut gpui::App) -> Entity<DraggedCard>
+ 'static {
    move |card, offset, window, cx| {
        let cursor = window.mouse_position();
        entity
            .update(cx, |this, cx| {
                this.overview.lift = Some(Lift {
                    card: card.clone(),
                    offset,
                    origin: cursor - offset,
                    width: this
                        .overview
                        .column_width
                        .unwrap_or(px(T::BOARD_COLUMN_MIN)),
                    cursor,
                    landing: None,
                });
                cx.notify();
            })
            .ok();
        cx.new(|_| card.clone())
    }
}

/// Dropping is an action, so only these moves exist: start a todo, mark a stopped
/// session done, or send done work back.
pub(super) fn legal(from: Column, to: Column) -> bool {
    matches!(
        (from, to),
        (Column::Todo, Column::Running)
            | (Column::Needs, Column::Done)
            | (Column::Review, Column::Done)
            | (Column::Done, Column::Needs)
    )
}
/// Why a card cannot go where it was dropped, named by where it came from.
pub(super) fn refusal(from: Column) -> String {
    let (needs, done) = (fibo_core::status::needs_you_word(), Status::Closed.label());
    match from {
        Column::Needs => t!("{needs}只能拖到「{done}」，表示做完了", needs, done),
        Column::Running => t!(
            "{label}的状态由 Agent 自己决定",
            label = Status::Running.label()
        ),
        Column::Review => t!(
            "{label}只能拖到「{done}」",
            label = Status::Paused.label(),
            done
        ),
        Column::Todo => t!(
            "待办只能拖到「{label}」来开始",
            label = Status::Running.label()
        ),
        Column::Done => t!("{done}只能拖回「{needs}」", done, needs),
        Column::Stale => t!(
            "{label}的会话用「逐个清理」处理",
            label = Status::Stale.label()
        ),
    }
}

/// The note at the bottom of the board; `undo` puts that outcome back on that session.
#[derive(Clone)]
pub(super) struct Toast {
    pub(super) seq: u64,
    pub(super) text: String,
    pub(super) undo: Option<(String, Outcome)>,
    pub(super) refused: bool,
    /// Todos a 一起完成 button completes: the ones tied to a session just marked done.
    pub(super) todos: Vec<String>,
}
const TOAST_FOR: Duration = Duration::from_millis(4200);

/// Overshoots a little and settles, like a spring.
fn spring(t: f32) -> f32 {
    let (c1, c3) = (1.4_f32, 2.4_f32);
    1. + c3 * (t - 1.).powi(3) + c1 * (t - 1.).powi(2)
}

impl Workbench {
    pub(super) fn show_toast(
        &mut self,
        text: String,
        undo: Option<(String, Outcome)>,
        refused: bool,
        cx: &mut Context<Self>,
    ) {
        self.put_toast(text, undo, refused, Vec::new(), TOAST_FOR, cx);
    }
    pub(super) fn put_toast(
        &mut self,
        text: String,
        undo: Option<(String, Outcome)>,
        refused: bool,
        todos: Vec<String>,
        stay: Duration,
        cx: &mut Context<Self>,
    ) {
        self.overview.toast_seq += 1;
        let seq = self.overview.toast_seq;
        self.overview.toast = Some(Toast {
            seq,
            text,
            undo,
            refused,
            todos,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(stay).await;
            let _ = this.update(cx, |this, cx| {
                if this.overview.toast.as_ref().is_some_and(|t| t.seq == seq) {
                    this.overview.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn drop_card(&mut self, card: &DraggedCard, to: Column, cx: &mut Context<Self>) {
        self.overview.drop_over = None;
        if card.from == to {
            self.land(None, cx);
            cx.notify();
            return;
        }
        if !legal(card.from, to) {
            self.land(None, cx);
            self.shake(to, cx);
            self.show_toast(refusal(card.from), None, true, cx);
            return;
        }
        let (outcome, text) = match to {
            Column::Done => (
                Outcome::Completed,
                t!(
                    "「{title}」移到{label}",
                    title = card.title,
                    label = Status::Closed.label()
                ),
            ),
            _ => (
                Outcome::Open,
                t!(
                    "「{title}」退回{needs_you_word}",
                    title = card.title,
                    needs_you_word = fibo_core::status::needs_you_word()
                ),
            ),
        };

        let accepted = match &card.target {
            DragTarget::Todo {
                space,
                outcome,
                instance,
            } => {
                let current = self
                    .workspace
                    .task_outcomes
                    .get(&card.id)
                    .unwrap_or(&Outcome::Open);
                if instance.as_deref() != self.store.instance()
                    || current != outcome
                    || !fibo_core::status::unfinished_todos(&self.workspace, now())
                        .iter()
                        .any(|task| task.id == card.id && &task.space == space)
                {
                    false
                } else {
                    self.ask_agent(card.id.clone(), false, cx);
                    self.show_toast(
                        t!("选一个 Agent 开始「{title}」", title = card.title),
                        None,
                        false,
                        cx,
                    );
                    true
                }
            }
            DragTarget::Session(session) => {
                if session.current(&self.workspace, self.store.instance(), card.from) {
                    self.edit(session.edit(outcome), cx);
                    self.show_toast(
                        text,
                        Some((session.id.clone(), session.seen.outcome.clone())),
                        false,
                        cx,
                    );
                    true
                } else {
                    false
                }
            }
            DragTarget::Remote(target) => {
                self.apply_remote_drop(target, card.from, outcome, text, cx)
            }
        };
        let slot = self
            .overview
            .spots
            .slot
            .get()
            .filter(|(column, _)| accepted && *column == to && to != Column::Running)
            .map(|(_, bounds)| bounds.origin);
        self.land(slot, cx);
        if !accepted {
            self.shake(to, cx);
            self.show_toast(
                t!("卡片的会话或状态已变化，请查看后重新拖动").into(),
                None,
                true,
                cx,
            );
        }
    }

    fn apply_remote_drop(
        &mut self,
        target: &RemoteTarget,
        from: Column,
        outcome: Outcome,
        text: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = attached_index(&self.machines, &target.machine).filter(|&i| {
            let view = crate::sync::lock(&self.machines[i].view);
            view.link == crate::machines::Link::Online && !view.spec.quiet
        }) else {
            return false;
        };
        let Some(view) = self.machine_view(index) else {
            return false;
        };
        let session = &target.session;
        let id = view.update(cx, |w, cx| {
            if !session.current(&w.workspace, w.store.instance(), from) {
                return None;
            }
            let id = RequestId::fresh();
            w.request(
                Request::Edit {
                    request: Some(id.clone()),
                    edit: session.edit(outcome),
                },
                cx,
            );
            Some(id)
        });
        if let Some(id) = id {
            self.hosts
                .outcomes
                .push((id, t!("{text}（{machine}）", text, machine = target.name)));
            true
        } else {
            false
        }
    }
    /// Let go somewhere that is not a column: the card flies back home.
    pub(super) fn drop_off_board(&mut self, cx: &mut Context<Self>) {
        self.overview.drop_over = None;
        self.land(None, cx);
    }
    /// Flies the lifted card from under the cursor to `to`, or home, then lets it go.
    fn land(&mut self, to: Option<gpui::Point<gpui::Pixels>>, cx: &mut Context<Self>) {
        let Some(lift) = self.overview.lift.as_mut() else {
            return;
        };
        self.overview.lift_seq += 1;
        let seq = self.overview.lift_seq;
        lift.landing = Some(Landing {
            seq,
            from: lift.cursor - lift.offset,
            to: to.unwrap_or(lift.origin),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LANDING).await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .overview
                    .lift
                    .as_ref()
                    .and_then(|l| l.landing.as_ref())
                    .is_some_and(|l| l.seq == seq)
                {
                    this.overview.lift = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    /// The column that refused a card shakes its head.
    fn shake(&mut self, column: Column, cx: &mut Context<Self>) {
        self.overview.lift_seq += 1;
        let seq = self.overview.lift_seq;
        self.overview.shake = Some((column, seq));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SHAKE).await;
            let _ = this.update(cx, |this, cx| {
                if this.overview.shake.is_some_and(|(_, s)| s == seq) {
                    this.overview.shake = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    /// The card being dragged or flying after its drop: its hole stays open meanwhile.
    fn lifted(&self, cx: &gpui::App) -> Option<&Lift> {
        self.overview
            .lift
            .as_ref()
            .filter(|l| l.landing.is_some() || cx.has_active_drag())
    }
    /// The lifted card's current row, following a remote attachment across reorder.
    /// A terminal showing a replacement conversation has no hole for this lift.
    pub(super) fn lifted_id(&self, cx: &gpui::App) -> Option<Cow<'_, str>> {
        let card = &self.lifted(cx)?.card;
        let DragTarget::Remote(target) = &card.target else {
            return Some(Cow::Borrowed(&card.id));
        };
        let index = attached_index(&self.machines, &target.machine)?;
        let view = crate::sync::lock(&self.machines[index].view);
        if let Some(terminal) = target.session.terminal.as_deref() {
            view.terminals
                .iter()
                .any(|t| {
                    t.id == terminal && t.session.as_deref() == Some(target.session.id.as_str())
                })
                .then(|| Cow::Owned(super::board::remote::remote_id(index, terminal)))
        } else {
            view.board_history
                .iter()
                .any(|s| s.id == target.session.id)
                .then(|| {
                    Cow::Owned(super::board::remote::remote_session_id(
                        index,
                        &target.session.id,
                    ))
                })
        }
    }
    /// The column a card is being dragged out of, while the drag lasts.
    pub(super) fn dragging_from(&self, cx: &gpui::App) -> Option<Column> {
        self.lifted(cx)
            .filter(|l| l.landing.is_none())
            .map(|l| l.card.from)
    }
    /// Notes the cursor, and the width a lifted card is drawn at, on every drag move.
    pub(super) fn follow_lift(
        &mut self,
        cursor: gpui::Point<gpui::Pixels>,
        column: Column,
        width: gpui::Pixels,
        cx: &mut Context<Self>,
    ) {
        self.overview.column_width = Some(width);
        if let Some(lift) = self.overview.lift.as_mut().filter(|l| l.landing.is_none()) {
            if lift.card.from == column {
                lift.width = width;
            }
            if lift.cursor != cursor {
                lift.cursor = cursor;
                cx.notify();
            }
        }
    }
    /// The whole card, drawn above the board under the cursor or in flight.
    pub(super) fn lift_view(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let lift = self.lifted(cx)?;
        let id = self.lifted_id(cx)?;
        let card = if lift.card.from == Column::Todo {
            let task = self.workspace.tasks.iter().find(|t| t.id == id)?;
            self.todo_card(task, cx)
        } else if matches!(lift.card.target, DragTarget::Remote(_)) {
            self.remote_board_card(&id, cx)?
        } else {
            let session = (self.workspace.agent_sessions.iter()).find(|s| s.id == id)?;
            self.board_card(session, lift.card.from, now(), false, cx)
        };
        let board = self.overview.spots.board.get().origin;
        let card = card
            .w(lift.width)
            .bg(T::color(T::raised()))
            .border_color(T::color(T::control()))
            .shadow_lg();
        let ghost = div().id("board-lift").absolute().w(lift.width).child(card);
        Some(match lift.landing.clone() {
            None => {
                let at = lift.cursor - lift.offset - board;
                ghost
                    .left(at.x)
                    .top(at.y)
                    .with_animation(
                        gpui::SharedString::from(format!("board-lift-{}", lift.card.id)),
                        Animation::new(LIFT_IN).with_easing(spring),
                        |d, t| d.opacity(0.6 + 0.4 * t.clamp(0., 1.)),
                    )
                    .into_any_element()
            }
            Some(l) => {
                let (from, to) = (l.from - board, l.to - board);
                ghost
                    .with_animation(
                        gpui::SharedString::from(format!("board-land-{}", l.seq)),
                        Animation::new(LANDING).with_easing(spring),
                        move |d, t| {
                            d.left(from.x + (to.x - from.x) * t)
                                .top(from.y + (to.y - from.y) * t)
                        },
                    )
                    .into_any_element()
            }
        })
    }
    /// Wraps a column so it shakes after refusing a card.
    pub(super) fn shaking(
        &self,
        column: Column,
        element: gpui::Stateful<gpui::Div>,
    ) -> gpui::AnyElement {
        match self.overview.shake.filter(|(c, _)| *c == column) {
            Some((_, seq)) => element
                .relative()
                .with_animation(
                    gpui::SharedString::from(format!("board-shake-{seq}")),
                    Animation::new(SHAKE),
                    |d, t| {
                        let swing = (t * std::f32::consts::PI * 6.).sin() * (1. - t);
                        d.left(px(T::S6 * swing))
                    },
                )
                .into_any_element(),
            None => element.into_any_element(),
        }
    }
    pub(super) fn toast_view(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let toast = self.overview.toast.clone()?;
        let hue = if toast.refused {
            Tone::Warn.dot()
        } else {
            Tone::Ok.dot()
        };
        let note = div()
            .id(gpui::SharedString::from(format!(
                "board-toast-{}",
                toast.seq
            )))
            .role(gpui::accesskit::Role::Status)
            .relative()
            .h(px(T::ROW + T::S10))
            .pl(px(T::S14))
            .pr(px(T::S6))
            .flex()
            .items_center()
            .gap(px(T::S12))
            .rounded(px(T::CONTROL_RADIUS))
            .bg(T::color(T::raised()))
            .border(px(T::BORDER_WIDTH))
            .border_color(T::color(T::control()))
            .shadow_lg()
            .text_size(px(T::SMALL))
            .text_color(T::color(T::primary()))
            .child(div().size(px(T::DOT)).rounded_full().bg(hue))
            .child(toast.text.clone())
            .when_some(toast.undo.clone(), |d, (id, outcome)| {
                d.child(
                    button("board-undo", t!("撤销"))
                        .h(px(T::SEGMENT_HEIGHT))
                        .bg(T::color(T::button()))
                        .text_color(T::color(T::primary()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.overview.toast = None;
                            this.edit(
                                Edit::SetOutcome {
                                    seen: None,
                                    id: id.clone(),
                                    outcome: outcome.clone(),
                                },
                                cx,
                            );
                        })),
                )
            })
            .when(!toast.todos.is_empty(), |d| {
                let todos = toast.todos.clone();
                d.child(
                    button("toast-complete-todos", t!("一起完成"))
                        .h(px(T::SEGMENT_HEIGHT))
                        .bg(T::color(T::button()))
                        .text_color(T::color(T::primary()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.overview.toast = None;
                            for todo in &todos {
                                this.complete_todo(todo, cx);
                            }
                        })),
                )
            })
            .with_animation(
                gpui::SharedString::from(format!("board-toast-in-{}", toast.seq)),
                Animation::new(Duration::from_millis(420)).with_easing(spring),
                |d, t| d.top(px(T::S20 * (1. - t))).opacity(t.clamp(0., 1.)),
            );
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(T::S20))
                .flex()
                .justify_center()
                .child(note)
                .into_any_element(),
        )
    }

    /// The drawer's session, still on the board.
    fn drawer_session(&self) -> Option<(Column, &AgentSession)> {
        let id = self.overview.drawer.as_ref()?;
        let at = now();
        self.board_sessions(at)
            .into_iter()
            .find(|(_, s)| &s.id == id)
    }
    /// The next or previous card in the drawer's column, wrapping around.
    pub(super) fn step_drawer(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some((column, session)) = self.drawer_session() else {
            return;
        };
        let list = self.column_sessions(column, now());
        let Some(i) = list.iter().position(|s| s.id == session.id) else {
            return;
        };
        let n = list.len() as isize;
        let next = list[((i as isize + by) % n + n) as usize % list.len()]
            .id
            .clone();
        self.overview.drawer = Some(next);
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
