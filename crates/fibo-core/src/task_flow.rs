//! Where a todo's steps stand and how they follow each other: read from each step's
//! conversation and from the few things written down about it (`model/task_steps.rs`). The
//! one place that decides it; the window's 总管 page, `fibo step list` and the todo's own
//! state (`status::task_state`) ask here.
use crate::model::*;
use crate::status::{self, Status};
use rustc_hash::FxHashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    /// Written down as done.
    Done,
    /// Something before it is not done.
    Behind,
    /// Waits on somebody other than the user.
    Waits,
    /// The user has something to decide.
    Asks,
    /// Its turn, and nobody has it.
    Unassigned,
    /// Its conversation has not moved for so long that the host stopped listing it.
    Gone,
    /// What its conversation is doing.
    Session(Status),
}
impl StepState {
    /// The name in `fibo step list --json`; a conversation's own state keeps its name.
    pub fn key(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Behind => "behind",
            Self::Waits => "waits",
            Self::Asks => "asks",
            Self::Unassigned => "unassigned",
            Self::Gone => "gone",
            Self::Session(s) => s.key(),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Done => t!("做好了"),
            Self::Behind => t!("等前面"),
            Self::Waits => t!("等别人"),
            Self::Asks => t!("等你定"),
            Self::Unassigned => t!("还没交给谁"),
            Self::Gone => t!("会话太久没动，不在列表里了"),
            Self::Session(s) => s.label(),
        }
    }
    /// It cannot go on without the user. A finished turn is not that: whoever hands out the
    /// work reads it and writes down what came of it.
    pub fn needs_you(self) -> bool {
        match self {
            Self::Asks => true,
            Self::Session(s) => s.blocked(),
            _ => false,
        }
    }
    /// It has begun, or is what the todo waits on now.
    fn begun(self) -> bool {
        !matches!(self, Self::Behind | Self::Unassigned | Self::Gone)
            && self != Self::Session(Status::Fresh)
    }
}

pub struct FlowStep<'a> {
    pub at: &'a TaskStep,
    pub state: StepState,
    /// Its conversation, while the host lists it.
    pub session: Option<&'a AgentSession>,
}
impl FlowStep<'_> {
    pub fn begun(&self) -> bool {
        self.state.begun()
    }
    /// Who does it: the conversation's title now, else the one it had when written down.
    pub fn who(&self, w: &Workspace) -> Option<String> {
        match self.session {
            Some(s) => Some(w.session_title(s)),
            None => self.at.by.as_ref().map(|by| by.title.clone()),
        }
    }
    pub fn agent(&self) -> Option<Agent> {
        self.at.by.as_ref().map(|by| by.agent)
    }
    /// The one line under its name: what came of it, what it is doing, who it waits for.
    pub fn line(&self, w: &Workspace) -> String {
        match (&self.at.mark, self.state) {
            (StepMark::Done { said, left }, StepState::Done) => {
                left.as_ref().unwrap_or(said).clone()
            }
            (StepMark::Waits(text), StepState::Waits) => text.clone(),
            // What it will be: who has it says more than 「等前面」, which the box's look says.
            (_, StepState::Behind) => {
                (self.who(w)).unwrap_or_else(|| StepState::Unassigned.label().into())
            }
            (_, StepState::Session(Status::Running)) => (self.session)
                .and_then(|s| w.content.get(&s.id)?.doing())
                .map(|d| t!("正在{d}", d))
                .unwrap_or_else(|| self.state.label().into()),
            _ => self.state.label().into(),
        }
    }
    /// The first thing it waits for, for a line with no wire beside it to show it.
    pub fn behind<'s>(&'s self, w: &Workspace) -> Option<&'s StepRef> {
        (self.state == StepState::Behind)
            .then(|| self.at.after.iter().find(|on| !met(w, on)))
            .flatten()
    }
    /// When the turn it is running began.
    pub fn since(&self, w: &Workspace, now: u64) -> Option<u64> {
        let running = self.state == StepState::Session(Status::Running);
        status::running_since(w, self.session.filter(|_| running)?, now)
    }
}

/// One box of a flow: a step, or something in another todo a step waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlowBox {
    /// Its place in `Flow::steps`.
    Step(usize),
    Elsewhere(StepRef),
}
pub struct Flow<'a> {
    pub task: &'a Task,
    pub steps: Vec<FlowStep<'a>>,
    /// Boxes in the order they can be done: every one waits only for ones in columns before.
    pub columns: Vec<Vec<FlowBox>>,
    /// What each step (its place in `steps`) waits for directly.
    pub wires: Vec<(FlowBox, usize)>,
}
impl Flow<'_> {
    pub fn done(&self) -> usize {
        (self.steps.iter())
            .filter(|s| s.state == StepState::Done)
            .count()
    }
    /// Every step is done; whether the todo is, is the user's to say.
    pub fn finished(&self) -> bool {
        self.done() == self.steps.len()
    }
    pub fn needs_you(&self) -> bool {
        self.steps.iter().any(|s| s.state.needs_you())
    }
    /// What to show when there is room for one line.
    pub fn now(&self) -> Option<&FlowStep<'_>> {
        most_pressing(self.steps.iter())
    }
    /// Its place on the page: what needs the user, what is under way, what is finished.
    fn order(&self) -> u8 {
        match (self.needs_you(), self.finished()) {
            (true, _) => 0,
            (_, false) => 1,
            (_, true) => 2,
        }
    }
}

/// The step that needs the user, runs, waits on somebody, else the first not done.
pub fn most_pressing<'a, 'w: 'a>(
    steps: impl Iterator<Item = &'a FlowStep<'w>>,
) -> Option<&'a FlowStep<'w>> {
    let rank = |s: &&FlowStep| match s.state {
        s if s.needs_you() => 0,
        StepState::Session(s) if s.moving() => 1,
        StepState::Waits => 2,
        StepState::Session(_) => 3,
        StepState::Unassigned | StepState::Gone => 4,
        StepState::Behind => 5,
        StepState::Done | StepState::Asks => 6,
    };
    steps.min_by_key(rank)
}

/// Looking a session up by id for every step of every todo.
struct Sessions<'a>(FxHashMap<&'a str, &'a AgentSession>);
impl<'a> Sessions<'a> {
    fn of(w: &'a Workspace) -> Self {
        Self((w.agent_sessions.iter().map(|s| (s.id.as_str(), &**s))).collect())
    }
}

/// What `at` stands for has happened: the step is done, or the user closed its whole todo as
/// done. A step that is not there (one a newer build wrote) has not.
pub fn met(w: &Workspace, at: &StepRef) -> bool {
    w.task_outcomes.get(&at.task) == Some(&Outcome::Completed)
        || (w.step(at)).is_some_and(|s| matches!(s.mark, StepMark::Done { .. }))
}

fn step_state(
    w: &Workspace,
    step: &TaskStep,
    session: Option<&AgentSession>,
    now: u64,
) -> StepState {
    if matches!(step.mark, StepMark::Done { .. }) {
        return StepState::Done;
    }
    // One conversation often has several steps; what it does now is not the ones that
    // cannot start yet.
    if !step.after.iter().all(|on| met(w, on)) {
        return StepState::Behind;
    }
    let status = session.map(|s| status::of(w, s, now));
    match (&step.mark, status) {
        // Its conversation is stuck on the user: nothing it has goes on before the answer.
        (_, Some(status)) if status.blocked() => StepState::Session(status),
        (StepMark::Asks(_), _) => StepState::Asks,
        (StepMark::Waits(_), _) => StepState::Waits,
        (_, Some(status)) => StepState::Session(status),
        (_, None) if step.by.is_some() => StepState::Gone,
        (_, None) => StepState::Unassigned,
    }
}

fn flow_with<'a>(
    w: &'a Workspace,
    task: &'a Task,
    sessions: &Sessions<'a>,
    now: u64,
) -> Option<Flow<'a>> {
    let steps: Vec<FlowStep> = (w.steps(&task.id).iter())
        .map(|step| {
            let session = (step.by.as_ref()).and_then(|by| sessions.0.get(by.id.as_str()).copied());
            FlowStep {
                state: step_state(w, step, session, now),
                at: step,
                session,
            }
        })
        .collect();
    let (columns, wires) = arrange(&task.id, w.steps(&task.id));
    (!steps.is_empty()).then_some(Flow {
        task,
        steps,
        columns,
        wires,
    })
}

/// Where the boxes stand and which wait for which.
fn arrange(task: &str, steps: &[TaskStep]) -> (Vec<Vec<FlowBox>>, Vec<(FlowBox, usize)>) {
    let place: FxHashMap<&str, usize> = (steps.iter().enumerate())
        .map(|(i, s)| (s.name.as_str(), i))
        .collect();
    // What each step waits for. A step here that is not there (one a newer build wrote)
    // has no box; the step's state says it waits.
    let before: Vec<Vec<FlowBox>> = (steps.iter())
        .map(|step| {
            (step.after.iter())
                .filter_map(|on| match on.task == task {
                    true => (place.get(on.step.as_str())).map(|i| FlowBox::Step(*i)),
                    false => Some(FlowBox::Elsewhere(on.clone())),
                })
                .collect()
        })
        .collect();
    let inside = |i: usize| {
        before[i].iter().filter_map(|b| match b {
            FlowBox::Step(j) => Some(*j),
            FlowBox::Elsewhere(_) => None,
        })
    };
    // One column after the last it waits for. No step waits for itself
    // (`Workspace::checked_after`), so this settles within one pass a step.
    let mut column = vec![0; steps.len()];
    for _ in 0..steps.len() {
        for i in 0..steps.len() {
            let least = (before[i].iter())
                .map(|b| match b {
                    FlowBox::Step(j) => column[*j] + 1,
                    FlowBox::Elsewhere(_) => 1,
                })
                .max();
            column[i] = column[i].max(least.unwrap_or(0));
        }
    }
    // Then as late as what waits for it allows, so its wire is short.
    for _ in 0..steps.len() {
        for i in 0..steps.len() {
            let next = (0..steps.len())
                .filter(|j| inside(*j).any(|b| b == i))
                .map(|j| column[j] - 1)
                .min();
            column[i] = next.unwrap_or(column[i]);
        }
    }
    let mut columns = vec![vec![]; column.iter().max().map_or(0, |last| last + 1)];
    for (i, at) in column.iter().enumerate() {
        columns[*at].push(FlowBox::Step(i));
    }
    let mut elsewhere: Vec<(&FlowBox, usize)> = vec![];
    for (i, before) in before.iter().enumerate() {
        for on in (before.iter()).filter(|b| matches!(b, FlowBox::Elsewhere(_))) {
            match elsewhere.iter_mut().find(|(seen, _)| *seen == on) {
                Some((_, first)) => *first = (*first).min(column[i] - 1),
                None => elsewhere.push((on, column[i] - 1)),
            }
        }
    }
    for (on, at) in elsewhere {
        columns[at].push(on.clone());
    }
    // Beside what it waits for, so wires cross as little as they can.
    for at in 1..columns.len() {
        let (left, right) = columns.split_at_mut(at);
        let row = |b: &FlowBox| left[at - 1].iter().position(|seen| seen == b);
        right[0].sort_by_key(|b| {
            let rows: Vec<usize> = match b {
                FlowBox::Step(i) => before[*i].iter().filter_map(row).collect(),
                FlowBox::Elsewhere(_) => vec![],
            };
            match rows.is_empty() {
                true => usize::MAX,
                false => rows.iter().sum::<usize>() * 16 / rows.len(),
            }
        });
    }
    // A wire to something already waited for further back says nothing new.
    let reaches = |from: usize, to: usize| {
        let (mut seen, mut left) = (vec![false; steps.len()], vec![from]);
        while let Some(i) = left.pop() {
            if i == to {
                return true;
            }
            if !std::mem::replace(&mut seen[i], true) {
                left.extend(inside(i));
            }
        }
        false
    };
    let mut wires = vec![];
    for (i, waits) in before.iter().enumerate() {
        for on in waits {
            let again = match on {
                FlowBox::Step(j) => inside(i).any(|k| k != *j && reaches(k, *j)),
                FlowBox::Elsewhere(_) => false,
            };
            if !again {
                wires.push((on.clone(), i));
            }
        }
    }
    (columns, wires)
}

/// One todo's flow; None when it has no steps.
pub fn flow<'a>(w: &'a Workspace, task: &'a Task, now: u64) -> Option<Flow<'a>> {
    if w.steps(&task.id).is_empty() {
        return None;
    }
    flow_with(w, task, &Sessions::of(w), now)
}

/// Every open todo with steps: what needs the user first, then work under way, then what is
/// ready to be marked done; the newest first within each.
pub fn flows(w: &Workspace, now: u64) -> Vec<Flow<'_>> {
    if w.task_steps.as_ref().is_none_or(|all| all.is_empty()) {
        return vec![];
    }
    let sessions = Sessions::of(w);
    let mut flows: Vec<Flow> = (status::unfinished_todos(w, now).into_iter())
        .filter_map(|task| flow_with(w, task, &sessions, now))
        .collect();
    flows.sort_by_key(Flow::order);
    flows
}

/// Whether some step waits for the user to decide, for the mark every page shows.
pub fn asks_you(w: &Workspace, now: u64) -> bool {
    let Some(steps) = &w.task_steps else {
        return false;
    };
    let asks = |task: &str| {
        (steps.get(task)).is_some_and(|s| s.iter().any(|s| matches!(s.mark, StepMark::Asks(_))))
    };
    steps.keys().any(|task| asks(task))
        && (status::unfinished_todos(w, now).iter()).any(|task| asks(&task.id))
}

/// What a todo's steps say about it, for `status::task_state`; None when they say nothing.
pub(crate) fn state(w: &Workspace, task: &Task, now: u64) -> Option<status::TaskState> {
    use status::TaskState;
    let flow = flow(w, task, now)?;
    if flow.finished() {
        return Some(TaskState::Claimed);
    }
    let active = |s: &FlowStep| match s.state {
        StepState::Waits | StepState::Asks => true,
        StepState::Session(s) => !matches!(
            s,
            Status::Fresh | Status::Closed | Status::Stale | Status::Deferred
        ),
        _ => false,
    };
    (flow.steps.iter())
        .any(active)
        .then_some(TaskState::Working)
}

#[cfg(test)]
#[path = "task_flow_tests.rs"]
mod tests;
