//! Independent live host failures. Send stable sources, never process output, paths,
//! or an error message from an Agent. Windows supply their own localized explanations.
use super::RecognitionStatus;
use serde::{Deserialize, Serialize};

impl RecognitionStatus {
    /// A host can keep recognizing logs while a different job has failed. Derive
    /// this on either side of the RPC so older frames work without a second flag.
    pub fn host_degraded(&self) -> bool {
        self.host_state_interrupted
            || self.workspace_write_error.is_some()
            || !self.failed_workers.is_empty()
    }
    /// What the window's own strips say of a host that runs with something broken, one line
    /// each, for a phone that would otherwise show old states as if they were current.
    pub fn warnings(&self) -> Vec<String> {
        let mut all = Vec::new();
        if self.host_state_interrupted {
            let why = t!("后台仍在运行。请核对刚才的操作是否完成。");
            all.push(t!("后台处理意外中断：{why}", why));
        }
        all.extend(self.failed_workers.iter().map(|w| w.warning().to_owned()));
        if let Some(error) = &self.workspace_write_error {
            let why = crate::redact::redact(error);
            all.push(t!("工作区保存失败：{why}", why));
        }
        all
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum HostWorker {
    RegistryWatch,
    RegistryEvents,
    RegistryRefresh,
    ClientListener,
    HookListener,
    ClientDispatch,
    HookDispatch,
    ExitWrites,
    BackgroundJobs,
    Archive,
    CommandLookup,
    ShellScan,
    #[serde(other)]
    Other,
}

impl HostWorker {
    pub fn warning(self) -> &'static str {
        match self {
            Self::RegistryWatch => t!("无法监听 Agent 注册目录，正在重试。"),
            Self::RegistryEvents => t!("Agent 注册事件接收中断，等待新的事件。"),
            Self::RegistryRefresh => t!("无法更新 Agent 注册信息，部分会话可能尚未关联。"),
            Self::ClientListener => t!("无法接收新的工作台连接，正在重试。"),
            Self::HookListener => t!("无法接收新的 Hook 连接，部分会话状态可能过时。"),
            Self::ClientDispatch => t!("无法处理新的工作台连接。"),
            Self::HookDispatch => t!("无法处理新的 Hook 连接，部分会话状态可能过时。"),
            Self::ExitWrites => t!("无法更新退出或到期状态，正在重试。"),
            Self::BackgroundJobs => t!("无法更新后台会话列表。"),
            Self::Archive => t!("无法归档旧会话。"),
            Self::CommandLookup => t!("无法识别 Agent 留下的后台命令。"),
            Self::ShellScan => t!("无法更新后台命令的运行状态。"),
            Self::Other => t!("后台报告了当前版本无法识别的故障。"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{RecognitionPhase, RecognitionStatus};
    use super::HostWorker;
    use serde_json::json;

    #[test]
    fn each_host_fault_degrades_independently_of_the_recognition_phase() {
        use RecognitionPhase::{Healthy, Interrupted, Recovering, Starting};
        let cases = [Starting, Healthy, Interrupted, Recovering].map(|phase| {
            let mut status = RecognitionStatus {
                phase,
                ..Default::default()
            };
            let clean = status.host_degraded();
            status.failed_workers.insert(HostWorker::ClientListener);
            let listener = status.host_degraded();
            status.workspace_write_error = Some("fixture".into());
            status.failed_workers.clear();
            let write = status.host_degraded();
            status.host_state_interrupted = true;
            status.workspace_write_error = None;
            [clean, listener, write, status.host_degraded()]
        });
        assert_eq!(cases, [[false, true, true, true]; 4]);
    }

    #[test]
    fn an_old_status_and_an_unknown_worker_keep_other_host_warnings() {
        let original = RecognitionStatus {
            detail: "fixture".into(),
            host_state_interrupted: true,
            workspace_write_error: Some("fixture".into()),
            workspace_revision: 42,
            ..RecognitionStatus::default()
        };
        let mut old = json!({
            "phase": "Starting", "detail": "fixture", "scopes": [], "terminal_hints": {},
            "metrics": {"ps_spawns": 0, "lsof_spawns": 0, "directories": 0, "log_opens": 0,
                        "log_bytes": 0, "index_writes": 0},
            "workspace_revision": 42, "host_state_interrupted": true, "workspace_write_error": "fixture"
        });
        assert_eq!(
            serde_json::from_value::<RecognitionStatus>(old.clone()).unwrap(),
            original
        );
        let mut wire = serde_json::to_value(&original).unwrap();
        assert_eq!(wire.as_object_mut().unwrap().remove("failed_workers"), None);
        old["failed_workers"] = json!(["RegistryWatch", "NewerWorker"]);
        let expected = RecognitionStatus {
            failed_workers: [HostWorker::RegistryWatch, HostWorker::Other].into(),
            ..original
        };
        assert_eq!(
            serde_json::from_value::<RecognitionStatus>(old).unwrap(),
            expected
        );
        wire["failed_workers"] = json!(["RegistryWatch", "Other"]);
        assert_eq!(serde_json::to_value(&expected).unwrap(), wire);
    }

    #[test]
    fn every_strip_of_the_window_has_its_line_for_a_phone() {
        let mut status = RecognitionStatus::default();
        assert!(status.warnings().is_empty());
        status.failed_workers.insert(HostWorker::HookListener);
        status.workspace_write_error = Some("disk full".into());
        status.host_state_interrupted = true;
        assert_eq!(
            status.warnings(),
            [
                "后台处理意外中断：后台仍在运行。请核对刚才的操作是否完成。",
                HostWorker::HookListener.warning(),
                "工作区保存失败：disk full",
            ]
        );
        assert_eq!(status.warnings().is_empty(), !status.host_degraded());
    }
}
