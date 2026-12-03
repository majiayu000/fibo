//! Versions of decisions in the current host. A restart invalidates older user actions.
use super::Workspace;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeVersions {
    epoch: String,
    tasks: Arc<BTreeMap<String, u64>>,
}

impl OutcomeVersions {
    pub fn begin(epoch: String) -> Self {
        Self {
            epoch,
            tasks: Default::default(),
        }
    }

    pub(super) fn task_changed(&mut self, id: &str) {
        if !self.epoch.is_empty() {
            *Arc::make_mut(&mut self.tasks)
                .entry(id.to_owned())
                .or_default() += 1;
        }
    }

    fn version(&self, kind: &str, id: &str, position: impl std::fmt::Display) -> Option<String> {
        (!self.epoch.is_empty()).then(|| format!("{}/{kind}/{id}/{position}", self.epoch))
    }
}

impl Workspace {
    pub fn session_outcome_version(&self, id: &str) -> Option<String> {
        self.outcome_versions
            .version("session", id, self.outcome_history.last_position(id))
    }

    pub fn task_outcome_version(&self, id: &str) -> Option<String> {
        self.outcome_versions.version(
            "task",
            id,
            self.outcome_versions.tasks.get(id).copied().unwrap_or(0),
        )
    }
}
