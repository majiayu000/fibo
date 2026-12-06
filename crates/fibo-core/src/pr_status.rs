//! A branch's pull request and its checks, read from `gh pr view --json` (#602). Only the
//! host runs `gh`, in the session's folder with that computer's login; this file reads what
//! it printed. Anything missing or unreadable is no pull request, never an error.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The fields `gh pr view` is asked for; older `gh` may leave some out.
pub const GH_FIELDS: &str = "number,url,state,isDraft,reviewDecision,statusCheckRollup";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrStatus {
    pub number: u64,
    pub url: String,
    pub state: PrState,
    pub checks: Checks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
}

/// How many of the PR's checks passed, failed and have not finished.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checks {
    pub passed: u32,
    pub failed: u32,
    pub pending: u32,
}

/// The one mark a card shows for all the checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Passed,
    Failed,
    Pending,
}

impl Checks {
    /// A failure shows even while others run; no checks at all shows no mark.
    pub fn verdict(&self) -> Option<Verdict> {
        if self.failed > 0 {
            Some(Verdict::Failed)
        } else if self.pending > 0 {
            Some(Verdict::Pending)
        } else if self.passed > 0 {
            Some(Verdict::Passed)
        } else {
            None
        }
    }
}

/// `gh pr view --json GH_FIELDS` output; `None` when it is not a pull request.
pub fn parse(json: &str) -> Option<PrStatus> {
    let v: Value = serde_json::from_str(json).ok()?;
    let number = v.get("number")?.as_u64()?;
    let url = v.get("url")?.as_str()?.to_owned();
    let draft = v.get("isDraft").and_then(Value::as_bool) == Some(true);
    let state = match v.get("state").and_then(Value::as_str)? {
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        _ if draft => PrState::Draft,
        _ => PrState::Open,
    };
    let mut checks = Checks::default();
    for check in v
        .get("statusCheckRollup")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match outcome(check) {
            Some(Verdict::Passed) => checks.passed += 1,
            Some(Verdict::Failed) => checks.failed += 1,
            Some(Verdict::Pending) => checks.pending += 1,
            None => {}
        }
    }
    Some(PrStatus {
        number,
        url,
        state,
        checks,
    })
}

/// A check run (Actions) or a commit status (other services), as GitHub's PR page counts it:
/// skipped and neutral runs do not block, cancelled and timed-out ones do.
fn outcome(check: &Value) -> Option<Verdict> {
    let text = |k: &str| check.get(k).and_then(Value::as_str).unwrap_or("");
    if check.get("context").is_some() || text("__typename") == "StatusContext" {
        return match text("state") {
            "SUCCESS" => Some(Verdict::Passed),
            "FAILURE" | "ERROR" => Some(Verdict::Failed),
            "PENDING" | "EXPECTED" => Some(Verdict::Pending),
            _ => None,
        };
    }
    if text("status") != "COMPLETED" {
        return Some(Verdict::Pending);
    }
    match text("conclusion") {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" => Some(Verdict::Passed),
        "" => None,
        _ => Some(Verdict::Failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trimmed from `gh pr view 735 --json …` (gh 2.87.3, 2026-12-06).
    const MERGED: &str = r#"{"isDraft":false,"number":735,"reviewDecision":"","state":"MERGED",
      "url":"https://github.com/majiayu000/fibo/pull/735","statusCheckRollup":[
      {"__typename":"CheckRun","conclusion":"SUCCESS","name":"Select native checks","status":"COMPLETED","workflowName":"CI"},
      {"__typename":"CheckRun","conclusion":"SKIPPED","name":"Shared crates on Windows","status":"COMPLETED","workflowName":"Windows check"}]}"#;

    #[test]
    fn a_merged_pr_with_skipped_checks_reads_as_passed() {
        let pr = parse(MERGED).unwrap();
        assert_eq!(pr.number, 735);
        assert_eq!(pr.state, PrState::Merged);
        assert_eq!(pr.checks.passed, 2);
        assert_eq!(pr.checks.verdict(), Some(Verdict::Passed));
    }

    #[test]
    fn a_failure_outweighs_running_checks() {
        let pr = parse(
            r#"{"number":9,"url":"u","state":"OPEN","isDraft":true,"statusCheckRollup":[
            {"__typename":"CheckRun","status":"IN_PROGRESS","conclusion":""},
            {"__typename":"CheckRun","status":"COMPLETED","conclusion":"CANCELLED"},
            {"__typename":"StatusContext","context":"ci/x","state":"PENDING"}]}"#,
        )
        .unwrap();
        assert_eq!(pr.state, PrState::Draft);
        assert_eq!(
            pr.checks,
            Checks {
                passed: 0,
                failed: 1,
                pending: 2
            }
        );
        assert_eq!(pr.checks.verdict(), Some(Verdict::Failed));
    }

    #[test]
    fn old_gh_without_checks_or_garbage_is_not_an_error() {
        let pr = parse(r#"{"number":1,"url":"u","state":"OPEN"}"#).unwrap();
        assert_eq!(pr.checks.verdict(), None);
        assert_eq!(parse("no pull requests found for branch \"x\""), None);
        assert_eq!(parse(r#"{"url":"u"}"#), None);
    }
}
