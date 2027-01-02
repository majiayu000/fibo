//! A todo cut into steps: who does each one and which wait for which, written with
//! `fibo step` by the conversation that hands the work out (docs/decisions/
//! 2026-12-25-todo-steps.md). Where a step stands is read from its conversation
//! (`crate::task_flow`). Kept here is only what no conversation's log can say: that a step
//! is done and with what, that it waits on somebody else, or what the user has to decide.
use super::*;
use std::collections::BTreeMap;

/// Todo id -> its steps, in the order they were added. None in `Workspace::task_steps`: a
/// host from before it, whose windows then show none and whose `fibo step` says so.
pub type TaskSteps = BTreeMap<String, Vec<TaskStep>>;

/// A step's name has to fit a box about 15 Chinese characters wide.
pub const STEP_NAME_LIMIT: usize = 24;
/// Its words are one line there and one paragraph below, not a report.
pub const STEP_WORDS_LIMIT: usize = 200;
pub const STEPS_LIMIT: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStep {
    /// Its key within the todo: `after` and the command name a step by it.
    pub name: String,
    #[serde(default)]
    pub by: Option<StepSession>,
    /// What has to be done first, here or in another todo.
    #[serde(default)]
    pub after: Vec<StepRef>,
    #[serde(default)]
    pub mark: StepMark,
    /// The answers its question offers, one click each (`crate::task_ask`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ways: Vec<String>,
    /// The conversation that last wrote it: where a question to the user is answered.
    #[serde(default)]
    pub from: Option<String>,
    /// When it was last written.
    pub at: u64,
}
/// The conversation doing a step. Its state and title are read from it while the host lists
/// it; `agent` and `title` are what it was when written down, for after it is archived.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepSession {
    pub id: String,
    pub agent: Agent,
    pub title: String,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct StepRef {
    pub task: String,
    pub step: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepMark {
    /// Nothing written: its conversation says where it stands.
    #[default]
    Open,
    /// Somebody other than the user has to do this first.
    Waits(String),
    /// What the user has to decide.
    Asks(String),
    Done {
        /// The result.
        said: String,
        /// What was not covered; shown brighter than the result.
        left: Option<String>,
    },
}
/// One part of a step to write; the parts not named stay, so two conversations writing
/// different parts of a step do not undo each other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepChange {
    By(Option<String>),
    After(Vec<StepRef>),
    Mark(StepMark),
}

fn words(text: String) -> Result<String, String> {
    let text = text.trim().to_owned();
    if text.is_empty() {
        return Err(t!("要写一句话，不能为空").into());
    }
    if text.chars().count() > STEP_WORDS_LIMIT {
        return Err(t!(
            "这句话超过 {limit} 字，没有写入；只写结论",
            limit = STEP_WORDS_LIMIT
        ));
    }
    Ok(text)
}
fn step_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(t!("步骤名不能为空").into());
    }
    if name.chars().count() > STEP_NAME_LIMIT {
        return Err(t!(
            "步骤名超过 {limit} 字：只写做什么，细节写在 --done 或给它的任务里",
            limit = STEP_NAME_LIMIT
        ));
    }
    // `--after` lists names with commas and reaches another todo's with a slash.
    if name.contains([',', '，', '/', '\n']) || name.eq_ignore_ascii_case("none") {
        return Err(t!(
            "步骤名不能有逗号、斜杠或换行，也不能叫 none：{name}",
            name
        ));
    }
    Ok(name.to_owned())
}

impl Workspace {
    pub fn steps(&self, task: &str) -> &[TaskStep] {
        (self.task_steps.as_ref())
            .and_then(|all| all.get(task))
            .map_or(&[], Vec::as_slice)
    }
    pub fn step(&self, at: &StepRef) -> Option<&TaskStep> {
        self.steps(&at.task).iter().find(|s| s.name == at.step)
    }
    /// Writes the step's named parts; one with a new name is added after the others.
    pub(super) fn set_task_step(
        &mut self,
        task: String,
        step: &str,
        from: Option<String>,
        changes: Vec<StepChange>,
        ways: Vec<String>,
    ) -> Result<(), String> {
        if !self.tasks.iter().any(|t| t.id == task) {
            return Err(t!("待办不存在").into());
        }
        let here = StepRef {
            task,
            step: step_name(step)?,
        };
        let now = crate::time::now();
        let mut next = match self.step(&here) {
            Some(step) => step.clone(),
            None if self.steps(&here.task).len() >= STEPS_LIMIT => {
                return Err(t!(
                    "一个待办最多 {limit} 步，拆成几个待办",
                    limit = STEPS_LIMIT
                ));
            }
            None => TaskStep {
                name: here.step.clone(),
                by: None,
                after: vec![],
                mark: StepMark::Open,
                ways: vec![],
                from: None,
                at: now,
            },
        };
        for change in changes {
            match change {
                StepChange::By(None) => next.by = None,
                StepChange::By(Some(id)) => {
                    let session = (self.agent_sessions.iter())
                        .find(|s| s.id == id)
                        .ok_or_else(|| t!("会话不存在"))?;
                    next.by = Some(StepSession {
                        agent: session.runtime,
                        title: self.session_title(session),
                        id,
                    });
                }
                StepChange::After(after) => next.after = self.checked_after(&here, after)?,
                StepChange::Mark(mark) => {
                    // They answer the question they were written with, not the next one.
                    next.ways = vec![];
                    next.mark = match mark {
                        StepMark::Open => StepMark::Open,
                        StepMark::Waits(text) => StepMark::Waits(words(text)?),
                        StepMark::Asks(text) => StepMark::Asks(words(text)?),
                        StepMark::Done { said, left } => StepMark::Done {
                            said: words(said)?,
                            left: left.map(words).transpose()?,
                        },
                    };
                }
            }
        }
        if !ways.is_empty() {
            next.ways = crate::task_ask::checked(ways, &next.mark)?;
        }
        next.at = now;
        if from.is_some() {
            next.from = from;
        }
        let steps = (self.task_steps.get_or_insert_default())
            .entry(here.task)
            .or_default();
        match steps.iter_mut().find(|s| s.name == here.step) {
            Some(step) => *step = next,
            None => steps.push(next),
        }
        Ok(())
    }
    /// `after` for `here`: each one there, none twice, and none that waits for `here`.
    fn checked_after(&self, here: &StepRef, after: Vec<StepRef>) -> Result<Vec<StepRef>, String> {
        let mut kept: Vec<StepRef> = vec![];
        for on in after {
            if self.step(&on).is_none() && on != *here {
                return Err(t!(
                    "没有步骤「{step}」：先用 fibo step set 加上它",
                    step = &on.step
                ));
            }
            // Everything `on` waits for, itself included.
            let (mut seen, mut left) = (std::collections::BTreeSet::new(), vec![on.clone()]);
            while let Some(at) = left.pop() {
                if at == *here {
                    return Err(t!(
                        "「{here}」和「{step}」会互相等，没有写入",
                        here = &here.step,
                        step = &on.step
                    ));
                }
                if seen.insert(at.clone()) {
                    left.extend(self.step(&at).into_iter().flat_map(|s| s.after.clone()));
                }
            }
            if !kept.contains(&on) {
                kept.push(on);
            }
        }
        Ok(kept)
    }
    /// Takes a step off its todo; what waited for it no longer does.
    pub(super) fn remove_task_step(&mut self, task: String, step: String) -> Result<(), String> {
        let gone = StepRef { task, step };
        if self.step(&gone).is_none() {
            return Err(t!("没有步骤「{step}」", step = &gone.step));
        }
        let Some(all) = &mut self.task_steps else {
            return Ok(());
        };
        if let Some(steps) = all.get_mut(&gone.task) {
            steps.retain(|s| s.name != gone.step);
            if steps.is_empty() {
                all.remove(&gone.task);
            }
        }
        for step in all.values_mut().flatten() {
            step.after.retain(|on| *on != gone);
        }
        Ok(())
    }
}

/// A step this build cannot read (a newer host's kind of mark) is left out, never a failed
/// refresh of the whole workspace.
pub(crate) fn read_steps<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<TaskSteps>, D::Error> {
    let all = Option::<BTreeMap<String, Vec<serde_json::Value>>>::deserialize(d)?;
    Ok(all.map(|all| {
        (all.into_iter())
            .map(|(task, steps)| {
                let steps = (steps.into_iter())
                    .filter_map(|s| serde_json::from_value(s).ok())
                    .collect();
                (task, steps)
            })
            .collect()
    }))
}

#[cfg(test)]
#[path = "task_steps_tests.rs"]
mod tests;
