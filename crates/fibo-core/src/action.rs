//! Commands a plugin adds to a pane's right-click menu and to ⌘P (`actions.json`).
//!
//! An action is a command template run for one pane: `{cwd}`, `{session_id}`,
//! `{transcript}`, `{task}` and `{agent}` stand for that pane's directory, its Agent
//! session, transcript file, the tab's task and the Agent's name; `{plugin_dir}` and
//! `{plugin_data}` for the plugin's directory (the scripts it ships) and its data directory.
//! Every value is shell-quoted where it lands, so a title or path can never become part of
//! the command.
use crate::agent::Loaded;
use crate::model::shell_quote;
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The `actions.json` format's major version.
pub const API: u32 = 1;

const VARS: [&str; 7] = [
    "cwd",
    "session_id",
    "transcript",
    "task",
    "agent",
    "plugin_dir",
    "plugin_data",
];

/// How the command runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Run {
    /// In a new pane split off this one; the default.
    #[default]
    Split,
    /// In a new tab.
    Tab,
    /// Typed into this pane without Enter, for you to read and send.
    Paste,
}

/// When the action is offered for a pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum When {
    #[default]
    Always,
    /// The pane runs an Agent session Fibo has bound.
    Agent,
    /// No Agent session in the pane: a plain shell.
    Shell,
    /// The pane's tab carries a task.
    Task,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub id: String,
    pub title: String,
    pub command: String,
    #[serde(default)]
    pub run: Run,
    #[serde(default)]
    pub when: When,
    /// Only in panes of this Agent (its executable or name): a command that means one CLI
    /// must not be offered in another's pane.
    #[serde(default)]
    pub agent: Option<String>,
    /// The file it came from, for the settings page.
    #[serde(skip)]
    pub file: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    api: u32,
    actions: Vec<Action>,
}

/// What a pane offers an action's template.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub cwd: String,
    pub session_id: Option<String>,
    pub transcript: Option<String>,
    pub task: Option<String>,
    pub agent: Option<String>,
}
impl Context {
    fn var(&self, name: &str) -> Option<&str> {
        match name {
            "cwd" => Some(&self.cwd),
            "session_id" => self.session_id.as_deref(),
            "transcript" => self.transcript.as_deref(),
            "task" => self.task.as_deref(),
            "agent" => self.agent.as_deref(),
            _ => None,
        }
    }
}

impl Action {
    /// Whether the action is offered for a pane with this context.
    pub fn offered(&self, ctx: &Context) -> bool {
        let when = match self.when {
            When::Always => true,
            When::Agent => ctx.session_id.is_some(),
            When::Shell => ctx.session_id.is_none(),
            When::Task => ctx.task.is_some(),
        };
        when && self.agent.as_deref().is_none_or(|want| {
            ctx.agent.as_deref().is_some_and(|name| {
                let this = crate::agent::Agent::all()
                    .into_iter()
                    .find(|a| a.name() == name);
                name.eq_ignore_ascii_case(want)
                    || this.is_some_and(|a| {
                        a.executable() == want || a.key().eq_ignore_ascii_case(want)
                    })
            })
        })
    }
    /// `{plugin_dir}` and `{plugin_data}`: the plugin it came from.
    fn plugin_var(&self, name: &str) -> Option<String> {
        let dir = self.file.parent()?;
        let env = || crate::plugin_context::env(dir);
        let var = |key: &str| env().into_iter().find(|(k, _)| k == key).map(|(_, v)| v);
        match name {
            "plugin_dir" => var("MOORING_PLUGIN_DIR"),
            "plugin_data" => var("MOORING_PLUGIN_DATA"),
            _ => None,
        }
    }
    /// The command for one pane, each value single-quoted for where it stands: bare, it
    /// is quoted; inside `"…"` the double quotes close around it; inside `'…'` its own
    /// quotes become `'\''` (plugins.md says not to add quotes, and some do anyway). A
    /// value the pane lacks is an error naming it, never an empty argument.
    pub fn command(&self, ctx: &Context) -> Result<String, String> {
        let mut out = String::new();
        let mut rest = self.command.as_str();
        let mut quote = Quote::None;
        while let Some(start) = rest.find('{') {
            quote = quote.after(&rest[..start]);
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            match after.find('}') {
                Some(end) if VARS.contains(&&after[..end]) => {
                    let name = &after[..end];
                    let own = self.plugin_var(name);
                    let value = own
                        .as_deref()
                        .or_else(|| ctx.var(name))
                        .ok_or_else(|| t!("这个画面没有 {{{name}}}", name))?;
                    out.push_str(&match quote {
                        Quote::None => shell_quote(value),
                        // Out of the double quotes, the value in single ones, and back:
                        // only single-quote escaping, everywhere (plan stage 4).
                        Quote::Double => format!("\"{}\"", shell_quote(value)),
                        Quote::Single => value.replace('\'', "'\\''"),
                    });
                    rest = &after[end + 1..];
                }
                _ => {
                    quote = quote.after("{");
                    out.push('{');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        Ok(out)
    }
}

/// Which quotes a point in a shell command sits inside.
#[derive(Clone, Copy, PartialEq)]
enum Quote {
    None,
    Single,
    Double,
}
impl Quote {
    fn after(mut self, text: &str) -> Self {
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            self = match (self, c) {
                (Self::None | Self::Double, '\\') => {
                    chars.next();
                    self
                }
                (Self::None, '\'') => Self::Single,
                (Self::Single, '\'') => Self::None,
                (Self::None, '"') => Self::Double,
                (Self::Double, '"') => Self::None,
                _ => self,
            };
        }
        self
    }
}

/// Reads one `actions.json`: every action, or why none of it loads.
fn read(file: &Path) -> Result<Vec<Action>, String> {
    let bytes = std::fs::read(file).map_err(|e| t!("读不了：{e}", e))?;
    let f: File = serde_json::from_slice(&bytes).map_err(|e| crate::plugin::bad_format(&e))?;
    if f.api != API {
        return Err(t!(
            "动作格式是 api {got}，这个版本只认 api {API}",
            got = f.api,
            API
        ));
    }
    if f.actions.is_empty() {
        return Err(t!("actions 至少写一条").into());
    }
    let mut actions = f.actions;
    for a in &mut actions {
        if !crate::plugin::valid_id(&a.id) {
            return Err(t!(
                "动作 id \"{id}\" 只能用小写字母、数字和 -，不超过 40 个字",
                id = a.id
            ));
        }
        if a.title.trim().is_empty() || a.command.trim().is_empty() {
            return Err(t!("动作 {id} 的 title 和 command 都要写", id = a.id));
        }
        // A brace that reads like a placeholder but names none is a typo, not text.
        for (i, _) in a.command.match_indices('{') {
            let tail = &a.command[i + 1..];
            if let Some(end) = tail.find('}') {
                let name = &tail[..end];
                let looks_like_var =
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '_');
                if looks_like_var && !VARS.contains(&name) {
                    return Err(t!(
                        "动作 {id} 用了不认识的 {{{name}}}，能用的有 {vars}",
                        id = a.id,
                        name,
                        vars = VARS.map(|v| format!("{{{v}}}")).join(t!("、"))
                    ));
                }
            }
        }
        a.file = file.to_owned();
    }
    Ok(actions)
}

/// Each file in order; an id already taken by an earlier file is refused.
pub fn load(files: Vec<PathBuf>) -> (Vec<Action>, Vec<Loaded>) {
    let mut actions: Vec<Action> = Vec::new();
    let mut report = Vec::new();
    for file in files {
        let result = read(&file).and_then(|found| {
            if let Some(dup) = found.iter().find(|a| actions.iter().any(|b| b.id == a.id)) {
                return Err(t!("动作 id \"{id}\" 和前面的插件重名", id = dup.id));
            }
            Ok(found)
        });
        report.push(Loaded {
            file: file.clone(),
            result: result
                .as_ref()
                .map(|found| {
                    found
                        .iter()
                        .map(|a| a.title.as_str())
                        .collect::<Vec<_>>()
                        .join(t!("、"))
                })
                .map_err(Clone::clone),
        });
        if let Ok(found) = result {
            actions.extend(found);
        }
    }
    (actions, report)
}

static ACTIONS: crate::plugin::Slot<(Vec<Action>, Vec<Loaded>)> = crate::plugin::Slot::new();

/// Loads the installed plugins' actions once (after `plugin::install`).
pub fn install() {
    ACTIONS.get_or_init(|| load(crate::plugin::files(crate::plugin::Kind::Actions)));
}
/// Loads them again after plugins changed (`plugin::reload`).
pub(crate) fn reload() {
    ACTIONS.set(load(crate::plugin::files(crate::plugin::Kind::Actions)));
}
/// Actions turned off one by one in settings (`<config>/actions-off.json`, a JSON list of
/// ids): still loaded and listed there, never offered in the menu or ⌘P.
static OFF: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);

fn off_path() -> Option<PathBuf> {
    crate::agent::config_dir().map(|d| d.join("actions-off.json"))
}
fn with_off<R>(f: impl FnOnce(&mut Vec<String>) -> R) -> R {
    let mut off = OFF.lock().unwrap_or_else(|e| e.into_inner());
    let list = off.get_or_insert_with(|| {
        off_path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    });
    f(list)
}
impl Action {
    /// Whether settings leaves it on.
    pub fn enabled(&self) -> bool {
        with_off(|off| !off.contains(&self.id))
    }
}
/// Turns one action on or off from now on, and keeps it for the next start.
pub fn set_enabled(id: &str, on: bool) -> Result<(), String> {
    let path = off_path().ok_or(t!("找不到配置目录"))?;
    let mut off = OFF.lock().unwrap_or_else(|e| e.into_inner());
    let list = set_enabled_at(&path, id, on)?;
    *off = Some(list);
    Ok(())
}

fn set_enabled_at(path: &Path, id: &str, on: bool) -> Result<Vec<String>, String> {
    let mut list: Vec<String> =
        crate::state_file::read_for_update(path).map_err(|e| e.to_string())?;
    list.retain(|d| d != id);
    if !on {
        list.push(id.to_owned());
    }
    let bytes = serde_json::to_vec_pretty(&list)
        .map_err(|e| t!("无法保存 {path}：{e}", path = path.display(), e))?;
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| fibo_platform::fs::write_atomic(path, &bytes))
        .map_err(|e| t!("无法保存 {path}：{e}", path = path.display(), e))?;
    Ok(list)
}
/// Every loaded action, plugin by plugin.
pub fn all() -> &'static [Action] {
    ACTIONS.get().map_or(&[], |(a, _)| a.as_slice())
}
/// Each `actions.json` file's outcome.
pub fn report() -> &'static [Loaded] {
    ACTIONS.get().map_or(&[], |(_, r)| r.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, body: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        p
    }

    #[test]
    fn templates_quote_every_value_and_name_what_is_missing() {
        let a = Action {
            id: "open".into(),
            title: "t".into(),
            command: "codex exec --cd {cwd} \"看看 {task}\" {unknown}".into(),
            run: Run::Split,
            when: When::Always,
            agent: None,
            file: PathBuf::new(),
        };
        let ctx = Context {
            cwd: "/tmp/my dir".into(),
            task: Some("修 bug; rm -rf /".into()),
            ..Context::default()
        };
        assert_eq!(
            a.command(&ctx).unwrap(),
            "codex exec --cd '/tmp/my dir' \"看看 \"'修 bug; rm -rf /'\"\" {unknown}"
        );
        let needs = Action {
            command: "claude --resume {session_id}".into(),
            ..a.clone()
        };
        assert_eq!(
            needs.command(&ctx).unwrap_err(),
            "这个画面没有 {session_id}"
        );
    }

    #[test]
    fn when_decides_which_panes_offer_it() {
        let a = |when| Action {
            id: "x".into(),
            title: "x".into(),
            command: "x".into(),
            run: Run::Paste,
            when,
            agent: None,
            file: PathBuf::new(),
        };
        let shell = Context::default();
        let agent = Context {
            session_id: Some("s".into()),
            ..Context::default()
        };
        assert!(a(When::Always).offered(&shell));
        assert!(a(When::Shell).offered(&shell) && !a(When::Shell).offered(&agent));
        assert!(a(When::Agent).offered(&agent) && !a(When::Agent).offered(&shell));
        assert!(!a(When::Task).offered(&agent));
    }

    #[test]
    fn bad_files_are_reported_and_good_ones_load() {
        let d = std::env::temp_dir().join(format!("kl-actions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let good = write(
            &d,
            "a.json",
            r#"{"api":1,"actions":[{"id":"review","title":"审一下改动","command":"claude -p 'review' --cwd {cwd}","when":"agent"}]}"#,
        );
        let typo = write(
            &d,
            "b.json",
            r#"{"api":1,"actions":[{"id":"x","title":"x","command":"echo {sesion_id}"}]}"#,
        );
        let dup = write(
            &d,
            "c.json",
            r#"{"api":1,"actions":[{"id":"review","title":"又一个","command":"true"}]}"#,
        );
        let future = write(&d, "d.json", r#"{"api":2,"actions":[]}"#);
        let (actions, report) = load(vec![good, typo, dup, future]);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].when, When::Agent);
        assert_eq!(report[0].result, Ok("审一下改动".into()));
        assert!(
            report[1]
                .result
                .as_ref()
                .unwrap_err()
                .contains("{sesion_id}")
        );
        assert!(report[2].result.as_ref().unwrap_err().contains("重名"));
        assert!(report[3].result.as_ref().unwrap_err().contains("api 2"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A value inside quotes the template added is quoted for that context: shell
    /// syntax in a task title never runs, and the text arrives exactly as written.
    #[test]
    fn a_value_inside_the_templates_own_quotes_never_runs() {
        let marker = std::env::temp_dir().join(format!("kl-inject-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let task = format!(
            "it's \"$(touch {m})\" `touch {m}` \\ $HOME",
            m = marker.display()
        );
        for template in [
            "printf %s {task}",
            "printf %s \"{task}\"",
            "printf %s '{task}'",
            "printf %s \"看看 {task}\"",
            "printf %s \"a\\\"{task}\"",
        ] {
            let a = Action {
                id: "t".into(),
                title: "t".into(),
                command: template.into(),
                run: Run::Split,
                when: When::Always,
                agent: None,
                file: PathBuf::new(),
            };
            let ctx = Context {
                cwd: "/tmp".into(),
                task: Some(task.clone()),
                ..Context::default()
            };
            let command = a.command(&ctx).unwrap();
            let out = std::process::Command::new(fibo_platform::shell::sh())
                .arg("-c")
                .arg(&command)
                .output()
                .unwrap();
            assert!(!marker.exists(), "{template} ran the title: {command}");
            let shown = String::from_utf8(out.stdout).unwrap();
            assert!(
                shown.ends_with(&task),
                "{template}: {shown:?} from {command}"
            );
        }
    }

    /// A command meant for one CLI stays out of another's pane.
    #[test]
    fn an_action_for_one_agent_is_not_offered_in_anothers_pane() {
        let action: Action = serde_json::from_str(
            r#"{"id":"r","title":"t","command":"claude --resume {session_id}","when":"agent","agent":"claude"}"#,
        )
        .unwrap();
        let pane = |agent: &str| Context {
            cwd: "/".into(),
            session_id: Some("s".into()),
            agent: Some(agent.into()),
            ..Default::default()
        };
        assert!(action.offered(&pane("Claude Code")));
        assert!(!action.offered(&pane("Codex")));
        assert!(!action.offered(&Context {
            cwd: "/".into(),
            ..Default::default()
        }));
    }

    /// An action finds the script its plugin ships, wherever the plugin is installed.
    #[test]
    fn an_action_reaches_its_plugins_directory_and_data() {
        let root = std::env::temp_dir().join(format!("kl-action-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("plugins/with space");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            r#"{"api":1,"id":"p","name":"p","provides":["actions"]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("actions.json"),
            r#"{"api":1,"actions":[{"id":"x","title":"t","command":"sh {plugin_dir}/run.sh {plugin_data}"}]}"#,
        )
        .unwrap();
        let (actions, report) = load(vec![dir.join("actions.json")]);
        assert!(report[0].result.is_ok(), "{report:?}");
        let cmd = actions[0]
            .command(&Context {
                cwd: "/".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            cmd,
            format!(
                "sh {}/run.sh {}",
                shell_quote(&dir.display().to_string()),
                shell_quote(&root.join("plugin-data").join("p").display().to_string())
            )
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn set_enabled_preserves_disk_entries_writes_atomically_and_refuses_corrupt_files() {
        let dir = std::env::temp_dir().join(format!(
            "kl-action-off-{}-{}",
            std::process::id(),
            crate::content::now()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("actions-off.json");

        // Fresh file: disables one action atomically without leaving temporaries.
        assert_eq!(set_enabled_at(&path, "a", false).unwrap(), ["a"]);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        // External edit on disk is preserved rather than overwritten by stale memory.
        std::fs::write(&path, r#"["external"]"#).unwrap();
        assert_eq!(
            set_enabled_at(&path, "b", false).unwrap(),
            ["external", "b"]
        );
        assert_eq!(set_enabled_at(&path, "external", true).unwrap(), ["b"]);

        // Corrupt file is refused and left untouched.
        let corrupt = r#"["unclosed"#;
        std::fs::write(&path, corrupt).unwrap();
        assert!(set_enabled_at(&path, "c", false).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), corrupt);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
