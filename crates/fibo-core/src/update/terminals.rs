//! Compare the local PTYs across an app update. A restored tab or an equal count does
//! not tell us whether the original shell is still running.
use crate::model::{ProcessState, Workspace};
use crate::protocol::{Reply, Request, rpc};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io, path::Path};

#[derive(Debug, Serialize, Deserialize)]
pub struct RunningTerminals(BTreeMap<String, u32>);

impl RunningTerminals {
    const FILE: &'static str = "update-terminals.json";

    /// The window is about to quit. Save only IDs and PIDs in the private local runtime.
    pub(super) fn record(root: &Path) -> io::Result<()> {
        let before = Self::read(root)?;
        let bytes = serde_json::to_vec(&before)?;
        fibo_platform::fs::write_private(&root.join(Self::FILE), &bytes)
    }

    pub(super) fn discard(root: &Path) {
        if let Err(e) = std::fs::remove_file(root.join(Self::FILE))
            && e.kind() != io::ErrorKind::NotFound
        {
            log::warn!("discard update snapshot: {e}");
        }
    }

    /// Called only after a successful first workspace load, never on a window reopen.
    pub fn check_record(root: &Path, workspace: &Workspace) -> io::Result<Option<usize>> {
        let bytes = match std::fs::read(root.join(Self::FILE)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        Self::discard(root);
        let before: Self = serde_json::from_slice(&bytes)?;
        before.verify(&Self::from_workspace(workspace)?).map(Some)
    }

    fn read(root: &Path) -> io::Result<Self> {
        match rpc(&root.join("workbench.sock"), &Request::Workspace)? {
            Reply::Workspace(w) => Self::from_workspace(&w),
            Reply::Error(e) => Err(io::Error::other(e)),
            _ => Err(io::Error::other("expected workspace")),
        }
    }

    pub fn from_workspace(w: &Workspace) -> io::Result<Self> {
        let mut running = BTreeMap::new();
        for t in &w.terminals {
            if t.state == ProcessState::Running {
                let pid = t
                    .pid
                    .filter(|&p| p != 0)
                    .ok_or_else(|| io::Error::other(t!("运行中的终端缺少进程号，无法核对交接")))?;
                running.insert(t.id.clone(), pid);
            }
        }
        Ok(Self(running))
    }

    /// Additional terminals do not cancel a match, nor compensate for a lost one.
    pub fn verify(&self, after: &Self) -> io::Result<usize> {
        let total = self.0.len();
        let changed = self
            .0
            .iter()
            .filter(|(id, pid)| after.0.get(*id) != Some(*pid))
            .count();
        if changed != 0 {
            return Err(io::Error::other(t!(
                "更新前的 {total} 个终端中，{changed} 个已停止或进程号发生变化",
                total,
                changed
            )));
        }
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Terminal;

    fn shell(id: &str, pid: u32) -> Terminal {
        Terminal {
            id: id.into(),
            pid: Some(pid),
            state: ProcessState::Running,
            space: String::new(),
            argv: vec![],
            cwd: String::new(),
            exit_code: None,
            error: None,
        }
    }

    #[test]
    fn only_original_running_ids_with_their_own_pids_count() {
        let mut w = Workspace::default();
        let mut old = shell("old", 3);
        old.state = ProcessState::Interrupted;
        old.pid = None;
        w.terminals = vec![shell("a", 1), shell("b", 2), old];
        let before = RunningTerminals::from_workspace(&w).unwrap();
        let check = |w: &Workspace| before.verify(&RunningTerminals::from_workspace(w).unwrap());
        w.terminals.swap(0, 1);
        w.terminals.push(shell("new", 42));
        assert_eq!(check(&w).unwrap(), 2);
        w.terminals[0].pid = Some(99);
        assert!(check(&w).is_err());
        w.terminals[0] = shell("replacement", 2);
        assert!(check(&w).is_err());
        w.terminals[0] = shell("b", 2);
        w.terminals[1].state = ProcessState::Interrupted;
        assert!(check(&w).is_err());
    }

    #[test]
    fn startup_consumes_one_snapshot_even_after_a_mismatch() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&root).unwrap();
        let file = root.join(RunningTerminals::FILE);
        let mut w = Workspace::default();
        w.terminals.push(shell("local", 1));
        let check = || RunningTerminals::check_record(&root, &w);
        assert_eq!(check().unwrap(), None);
        let bytes = serde_json::to_vec(&RunningTerminals::from_workspace(&w).unwrap()).unwrap();
        std::fs::write(&file, &bytes).unwrap();
        assert_eq!(check().unwrap(), Some(1));
        assert_eq!(check().unwrap(), None);
        for bad in [br#"{"local":2}"#.as_slice(), b"{"] {
            std::fs::write(&file, bad).unwrap();
            assert!(check().is_err());
            assert_eq!(check().unwrap(), None);
        }
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn unavailable_data_is_not_a_successful_empty_snapshot() {
        let mut w = Workspace::default();
        w.terminals.push(shell("no-pid", 0));
        for pid in [None, Some(0)] {
            w.terminals[0].pid = pid;
            assert!(RunningTerminals::from_workspace(&w).is_err());
        }
        assert!(
            RunningTerminals::read(&std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()))
                .is_err()
        );
    }
}
