//! What a PermissionRequest hook asks the person when it is not to run something,
//! plus shared question/sleep tool classification for transcript parsing.
use super::{short, Content, Parser, Source, Turn};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// Non-blocking user-input tools whose immediate tool output only confirms delivery;
/// the turn stays waiting until the user replies, real work resumes, or the turn ends.
pub(super) fn is_async_question_tool(name: &str) -> bool {
    name.ends_with("request_user_input_async")
}

/// A tool that asks the person a question with options, rather than asking to run something.
pub(super) fn is_question_tool(name: &str) -> bool {
    name == "AskUserQuestion"
        || name.ends_with("request_user_input")
        || is_async_question_tool(name)
}

/// Codex may run a code-mode helper and sleep while the follow-up is still
/// queued. Neither call is an answer to the question.
pub(super) fn keeps_async_question(name: &str) -> bool {
    name == "exec"
        || name == "clock.sleep"
        || name.ends_with(".clock.sleep")
        || name.ends_with(":clock.sleep")
        || name.ends_with("__clock.sleep")
        || name == "clock_sleep"
        || name.ends_with(".clock_sleep")
        || name == "clock__sleep"
}

/// The option labels, in order, of a question tool asking one single-choice question. Several
/// questions, or one taking several answers, are a form: a number key ticks one item there
/// and sends nothing, so buttons that each send a number would answer wrong. None then: a
/// phone shows the terminal and the keys instead.
pub(super) fn question_choices(v: &Value) -> Vec<String> {
    single_choice(v)
        .map(|(label, _)| label.to_owned())
        .collect()
}

/// What the tool wrote under each of [`question_choices`], in the same order: how one
/// option differs from another is often only there.
pub(super) fn choice_notes(v: &Value) -> Vec<String> {
    single_choice(v).map(|(_, note)| note.to_owned()).collect()
}

fn single_choice(v: &Value) -> impl Iterator<Item = (&str, &str)> {
    v.get("questions")
        .and_then(Value::as_array)
        .filter(|q| q.len() == 1)
        .and_then(|q| q.first())
        .filter(|q| !q["multiSelect"].as_bool().unwrap_or(false))
        .and_then(|q| q["options"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|o| {
            let label = o.as_str().or_else(|| o["label"].as_str())?;
            Some((label, o["description"].as_str().unwrap_or_default()))
        })
}

/// A logged question on the card: its words, the options a phone can press, their notes.
pub(crate) fn show_question(card: &mut Content, v: &Value) {
    card.waiting = question_summary(v);
    card.choices = question_choices(v);
    card.explain_choices(choice_notes(v));
}

pub(super) fn question_summary(v: &Value) -> String {
    let questions = v.get("questions").and_then(Value::as_array);
    if let Some(questions) = questions {
        return short(
            &questions
                .iter()
                .filter_map(|q| {
                    let prompt = q["question"].as_str().or_else(|| q["title"].as_str())?;
                    let options = q["options"]
                        .as_array()
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|o| {
                                    o.as_str()
                                        .or_else(|| o["label"].as_str())
                                        .map(str::to_owned)
                                })
                                .collect::<Vec<_>>()
                                .join(" / ")
                        })
                        .unwrap_or_default();
                    // The question's short title leads, 【范围】, for the status chip's phrase
                    // (fibo-core reasons rule `question-header`).
                    let title = q["header"]
                        .as_str()
                        .map(str::trim)
                        .filter(|h| !h.is_empty() && !h.contains(['【', '】', '\n']))
                        .map(|h| format!("【{h}】"))
                        .unwrap_or_default();
                    Some(if options.is_empty() {
                        format!("{title}{prompt}")
                    } else {
                        format!("{title}{prompt}（{options}）")
                    })
                })
                .collect::<Vec<_>>()
                .join("\n"),
            600,
        );
    }
    short(
        v["question"]
            .as_str()
            .or_else(|| v["message"].as_str())
            .or_else(|| v["reason"].as_str())
            .unwrap_or("需要在原终端回答问题或审批"),
        600,
    )
}

/// What a PermissionRequest asks when it is not an approval to run something: a question
/// tool's question and options, or a plan to start on. Its menu's words change between
/// Claude versions and modes, so a plan gets no buttons: a phone shows the terminal and keys.
static PLAN_STEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)(\d+)[.)]\s+").unwrap());
/// A plan is markdown, and a phone shows the card as plain words: `# 计划` and `**要点**`
/// read as their marks (2026-11-10 walk), so the heading marks and bold go; and the
/// backticks round inline code (`` `epsilon` ``, 2026-11-12 walk). A fence line stays.
static PLAN_HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)#{1,6}\s+").unwrap());
static PLAN_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").unwrap());
/// How much of a plan the card carries. A real plan runs 1–4k characters with its Context
/// first, so 600 ended it before its steps (2026-11-26 walk); the phone scrolls the rest.
const PLAN_CHARS: usize = 4000;
pub(super) fn hook_question(v: &Value) -> Option<(String, Vec<String>)> {
    let name = v["tool_name"].as_str()?;
    let input = &v["tool_input"];
    if name == "ExitPlanMode" {
        let plan = input["plan"].as_str().unwrap_or_default().trim();
        if plan.is_empty() {
            // Still a plan: as a plain approval, its menu's 「Yes」 would be offered.
            return Some((PLAN_UNREAD.into(), Vec::new()));
        }
        // Its steps are no options: `1.` would be offered as a button pressing 1 on the menu.
        let plan = plan
            .lines()
            .map(|l| PLAN_HEADING.replace(l, "${1}").replace("**", ""))
            .map(|l| PLAN_CODE.replace_all(&l, "${1}").into_owned())
            .map(|l| PLAN_STEP.replace(&l, "${1}${2}、").into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        return Some((
            short(&format!("{PLAN_ASKED}\n{plan}"), PLAN_CHARS),
            Vec::new(),
        ));
    }
    let q = Some(question_summary(input)).filter(|q| is_question_tool(name) && !q.is_empty())?;
    Some((q, question_choices(input)))
}

/// The card's words while a plan waits: its text, or a pointer to the terminal until it is read.
pub(super) fn plan_waiting(args: &Value) -> String {
    hook_question(&serde_json::json!({"tool_name": "ExitPlanMode", "tool_input": args}))
        .map(|q| q.0)
        .unwrap_or_else(|| PLAN_UNREAD.into())
}

const PLAN_ASKED: &str = "【计划】按这个计划开始做吗？";
pub(super) const PLAN_UNREAD: &str = "【计划】计划正文暂未读到，请点「看终端」核对";

/// The log or a hook says the call waiting now is ExitPlanMode. Read off the words those
/// two alone write, so a card stored by an older build answers it too.
pub fn waits_on_plan(c: &Content) -> bool {
    c.turn == Turn::Waiting && (c.waiting.starts_with(PLAN_ASKED) || c.waiting == PLAN_UNREAD)
}

pub(super) const PLAN_PATH: &str = "_mooring_plan_path";

/// The live card `c` says what the stored one does, a plan, and offers no approval.
pub(crate) fn show_logged_plan(c: &mut Content, log: &Content) {
    c.approval.clear();
    c.permission_prompt = false;
    c.turn = log.turn;
    c.waiting.clone_from(&log.waiting);
    c.choices.clear();
}

/// Claude 2.1.322 can log ExitPlanMode {}. Its own slug names the plan beside the
/// transcript's projects directory, including a custom CLAUDE_CONFIG_DIR. Never use a
/// path supplied in arbitrary tool arguments, or a slug containing path components.
pub(crate) fn claude_plan_args(record: &Value, input: &Value, source: &Source) -> Value {
    use std::path::{Component, Path};
    let mut input = input.clone();
    let Some(args) = input.as_object_mut() else {
        return input;
    };
    args.remove(PLAN_PATH);
    let Some(slug) = record["slug"].as_str() else {
        return input;
    };
    let mut parts = Path::new(slug).components();
    if !matches!(parts.next(), Some(Component::Normal(_))) || parts.next().is_some() {
        return input;
    }
    if let Some(config) = claude_config(&source.path) {
        args.insert(
            PLAN_PATH.into(),
            Value::String(
                config
                    .join("plans")
                    .join(format!("{slug}.md"))
                    .to_string_lossy()
                    .into_owned(),
            ),
        );
    }
    input
}

/// The Claude config directory a transcript lives in: `<config>/projects/<dir>/<id>.jsonl`.
fn claude_config(log: &str) -> Option<&std::path::Path> {
    std::path::Path::new(log)
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "projects"))
        .and_then(std::path::Path::parent)
}

/// The plan Claude writes in plan mode, `<config>/plans/<slug>.md`: its own note, not a
/// change to the work. A turn's 「改了 N 个文件」 counted it (2026-12-08 walk: 2 files,
/// +10 −0, for a one-line edit to notes.txt).
pub(crate) fn is_plan_file(log: &str, path: &str) -> bool {
    let path = std::path::Path::new(path);
    path.extension().is_some_and(|e| e == "md")
        && claude_config(log).is_some_and(|c| path.parent() == Some(c.join("plans").as_path()))
}

impl Parser {
    /// Read only while a plan approval is pending. A Write result or its permission
    /// notification can arrive after ExitPlanMode was logged, when the file now exists.
    pub(super) fn refresh_plan(&mut self) {
        use std::io::Read;
        if matches!(
            self.card.turn,
            Turn::Interrupted | Turn::Completed | Turn::Error
        ) {
            return;
        }
        let Some(call) = self
            .calls
            .values()
            .filter(|c| c.name == "ExitPlanMode" && c.at >= self.card.turn_started)
            .max_by_key(|c| c.source.offset)
        else {
            return;
        };
        let path = call.input[PLAN_PATH].as_str();
        // The result of a call made beside it says nothing of the plan, which still waits.
        if !waits_on_plan(&self.card) {
            self.card.turn = Turn::Waiting;
            self.card.waiting = PLAN_UNREAD.into();
            self.card.choices.clear();
        }
        let Some(mut file) = path.and_then(|p| std::fs::File::open(p).ok()) else {
            return;
        };
        let mut bytes = Vec::new();
        if file.by_ref().take(8192).read_to_end(&mut bytes).is_err() {
            return;
        }
        let plan = String::from_utf8_lossy(&bytes);
        if plan.trim().is_empty() {
            return;
        }
        if let Some((question, choices)) = hook_question(
            &serde_json::json!({"tool_name":"ExitPlanMode","tool_input":{"plan":plan}}),
        ) {
            self.card.turn = Turn::Waiting;
            self.card.waiting = question;
            self.card.choices = choices;
        }
    }
}

impl Parser {
    pub(super) fn wait(&mut self, reason: &str, at: u64, source: &Source) {
        // A dialog already known from the transcript or screen keeps its richer text.
        if self.card.turn != Turn::Waiting {
            self.card.waiting = reason.into();
            self.phase(Turn::Waiting, "", at, source);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{hook_facts, HookFacts};
    use super::*;
    use fibo_core::model::Agent;
    use serde_json::json;

    fn call(p: &mut Parser, name: &str, id: &str, input: Value) {
        let row = json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "name": name, "id": id, "input": input}]}});
        p.add(Agent::Claude, row.to_string().as_bytes(), Source::default());
    }

    #[test]
    fn a_hook_with_an_empty_plan_still_says_it_is_a_plan() {
        let facts = hook_facts(&json!({"tool_name": "ExitPlanMode", "tool_input": {}}));
        let mut p = Parser::default();
        p.hook("PermissionRequest", &facts, 1, Source::default());
        assert!(waits_on_plan(&p.card), "{}", p.card.waiting);
        // It comes after a log that held the plan's text: that text stays.
        let mut p = Parser::default();
        call(
            &mut p,
            "ExitPlanMode",
            "exit",
            json!({"plan": "Add a line"}),
        );
        p.hook("PermissionRequest", &facts, 1, Source::default());
        assert!(p.card.waiting.contains("Add a line"), "{}", p.card.waiting);
        let bash = hook_facts(&json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}));
        let mut p = Parser::default();
        p.hook("PermissionRequest", &bash, 1, Source::default());
        assert!(p.card.waits_for_answer() && !waits_on_plan(&p.card));
    }

    #[test]
    fn a_plan_waits_until_its_own_result() {
        let mut p = Parser::default();
        call(&mut p, "Bash", "ls", json!({"command": "ls"}));
        call(
            &mut p,
            "ExitPlanMode",
            "exit",
            json!({"plan": "Add a line"}),
        );
        let source = Source::default();
        p.result("ls", &json!("notes.txt"), Some(0), true, 2, &source);
        assert!(waits_on_plan(&p.card), "{:?}", p.card.waiting);
        p.result("exit", &json!("User approved"), None, true, 3, &source);
        assert!(!waits_on_plan(&p.card));
        assert_eq!(p.card.turn, Turn::Running);
        p.hook("PreToolUse", &HookFacts::default(), 4, source);
        assert!(!waits_on_plan(&p.card));
    }
}
