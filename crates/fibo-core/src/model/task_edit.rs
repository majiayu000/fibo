//! The task form edits what it saw. Evidence changes address an exact record and criterion.
use super::*;

fn conflicting_task() -> String {
    t!("待办刚被改过，请核对最新内容后再保存").into()
}

fn merge<T: Eq>(current: &mut T, before: &T, after: T) -> Result<(), String> {
    if &after != before {
        if current != before && *current != after {
            return Err(conflicting_task());
        }
        *current = after;
    }
    Ok(())
}

fn same_criteria(a: &[AcceptanceCriterion], b: &[AcceptanceCriterion]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.id == b.id && a.description == b.description)
}

fn edit_criteria(
    current: &mut Vec<AcceptanceCriterion>,
    before: &[AcceptanceCriterion],
    mut draft: Vec<AcceptanceCriterion>,
) -> Result<(), String> {
    draft.retain(|c| !c.description.trim().is_empty());
    if same_criteria(before, &draft) {
        return Ok(());
    }
    // A deletion can take away the evidence the form showed, but not proof that was
    // added or removed by another window after the user opened it.
    let removed_proof = current.iter().zip(before).any(|(actual, seen)| {
        actual.evidence != seen.evidence && !draft.iter().any(|c| c.id == actual.id)
    });
    // The form never owns evidence. Take it from the authoritative rows before folding
    // duplicate criteria, so an intentional merge keeps the proof on both original rows.
    for c in &mut draft {
        c.evidence = current
            .iter()
            .find(|old| old.id == c.id)
            .map_or_else(Vec::new, |old| old.evidence.clone());
    }
    let desired = merge_criteria(draft);
    if same_criteria(current, &desired) {
        return Ok(());
    }
    if !same_criteria(current, before) || removed_proof {
        return Err(conflicting_task());
    }
    *current = desired;
    Ok(())
}

impl Workspace {
    pub(super) fn check_task(&self, task: &Task) -> Result<(), String> {
        if !self.spaces.iter().any(|s| s.id == task.space) {
            return Err(t!("空间不存在").into());
        }
        if task.space == MANAGER_SPACE {
            return Err(t!("总管自己的空间不放待办，记到那件事所在的空间").into());
        }
        if task.title.trim().is_empty() {
            return Err(t!("待办标题不能为空").into());
        }
        for (i, criterion) in task.acceptance.iter().enumerate() {
            if criterion.description.trim().is_empty()
                || criterion.id.is_empty()
                || task.acceptance[..i].iter().any(|c| c.id == criterion.id)
            {
                return Err(t!("验收条目需要独立 ID 和非空说明").into());
            }
            if !criterion.evidence.iter().all(|e| e.record.attachable()) {
                return Err(t!("证据只认测试、提交和文件改动").into());
            }
        }
        Ok(())
    }

    pub(super) fn replace_task(&mut self, task: Task) -> Result<(), String> {
        let index = self
            .tasks
            .iter()
            .position(|t| t.id == task.id)
            .ok_or(t!("待办不存在"))?;
        self.check_task(&task)?;
        self.tasks[index] = task;
        Ok(())
    }

    pub(super) fn edit_task(&mut self, before: &Task, after: Task) -> Result<(), String> {
        if before.id != after.id {
            return Err(conflicting_task());
        }
        let mut current = self
            .tasks
            .iter()
            .find(|t| t.id == after.id)
            .ok_or(t!("待办不存在"))?
            .clone();
        merge(&mut current.space, &before.space, after.space)?;
        merge(&mut current.title, &before.title, after.title)?;
        merge(
            &mut current.description,
            &before.description,
            after.description,
        )?;
        merge(&mut current.agent, &before.agent, after.agent)?;
        edit_criteria(
            &mut current.acceptance,
            &before.acceptance,
            after.acceptance,
        )?;
        self.replace_task(current)
    }

    pub(super) fn edit_task_evidence(
        &mut self,
        task: &str,
        criterion: &str,
        evidence: CriterionEvidence,
        attach: bool,
    ) -> Result<(), String> {
        let task = self
            .tasks
            .iter_mut()
            .find(|t| t.id == task)
            .ok_or(t!("待办不存在"))?;
        let row = task
            .acceptance
            .iter_mut()
            .find(|c| c.id == criterion)
            .ok_or(t!("验收条目已不存在"))?;
        if attach {
            if !evidence.record.attachable() {
                return Err(t!("证据只认测试、提交和文件改动").into());
            }
            if !row.evidence.contains(&evidence) {
                row.evidence.push(evidence);
            }
        } else {
            row.evidence.retain(|e| e != &evidence);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merging_duplicate_criteria_keeps_their_current_evidence() {
        let row = |id: &str, description: &str| AcceptanceCriterion {
            id: id.into(),
            description: description.into(),
            evidence: vec![],
        };
        let before = vec![row("first", "First check"), row("second", "Second check")];
        let proof = |summary: &str| CriterionEvidence {
            session: "session".into(),
            record: crate::content::Evidence {
                kind: "test".into(),
                summary: summary.into(),
                exit_code: Some(0),
                at: 42,
                source: Default::default(),
            },
        };
        let a = proof("first passed");
        let b = proof("second passed");
        let mut current = before.clone();
        current[0].evidence.push(a.clone());
        current[1].evidence.push(b.clone());
        let mut draft = before.clone();
        draft[1].description = "First check".into();
        edit_criteria(&mut current, &before, draft).unwrap();
        assert_eq!(
            current,
            [AcceptanceCriterion {
                evidence: vec![a, b],
                ..before[0].clone()
            }]
        );
    }
}
