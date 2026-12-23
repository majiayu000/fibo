//! Which models a new conversation can start with, before any terminal runs the CLI. Both CLIs
//! keep the list their own `/model` shows on disk and refresh it as they run: Claude Code under
//! `cache/model-catalog`, one file per account, Codex in `models_cache.json`. A running one is
//! asked by its menu instead (`modes_drive`); an Agent with no such list offers none.
use fibo_core::agent::shell_word;
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    /// As the CLI's `--model` takes it.
    pub key: String,
    pub label: String,
    pub detail: String,
    /// The levels it can think at, in the CLI's words; none when it has no such setting.
    pub efforts: Vec<String>,
    /// The CLI keeps it behind 「More models」.
    pub older: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Models {
    pub list: Vec<Model>,
    /// What it starts with when nothing is said: a `key` above, or the CLI's own setting as
    /// written when that is not listed. None: its settings do not say.
    pub default: Option<String>,
}

/// What `agent` (its label) can be started with here; empty when it cannot be told.
pub fn models(agent: &str) -> Models {
    let Some(home) = fibo_platform::dirs::home() else {
        return Models::default();
    };
    match agent {
        "claude" => claude(&home),
        "codex" => codex(&home),
        _ => Models::default(),
    }
}

/// The flags that start `agent` with `model` and `effort`, shell-quoted, with a space before
/// each. Only what `models` lists goes on a command line: a phone names it, the CLI said it.
pub fn flags(agent: &str, model: Option<&str>, effort: Option<&str>) -> io::Result<String> {
    if model.is_none() && effort.is_none() {
        return Ok(String::new());
    }
    flags_of(agent, &models(agent), model, effort)
}

fn flags_of(
    agent: &str,
    known: &Models,
    model: Option<&str>,
    effort: Option<&str>,
) -> io::Result<String> {
    let find = |key: &str| known.list.iter().find(|m| m.key == key);
    let runs = match model {
        Some(key) => Some(find(key).ok_or_else(|| {
            io::Error::other(t!("这台电脑上现在没有模型「{key}」，请重新选", key))
        })?),
        None => known.default.as_deref().and_then(find),
    };
    let mut out = String::new();
    if let Some(key) = model {
        out.push_str(&format!(" --model {}", shell_word(key)));
    }
    if let Some(level) = effort {
        if !runs.is_some_and(|m| m.efforts.iter().any(|e| e == level)) {
            return Err(io::Error::other(t!(
                "这个模型没有强度「{level}」，请重新选",
                level
            )));
        }
        out.push_str(&match agent {
            // Codex has no flag of its own for it. Unquoted, it reads the word as a string.
            "codex" => format!(
                " -c {}",
                shell_word(&format!("model_reasoning_effort={level}"))
            ),
            _ => format!(" --effort {}", shell_word(level)),
        });
    }
    Ok(out)
}

fn json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn words(value: &Value) -> Vec<String> {
    let all = value.as_array().into_iter().flatten();
    all.filter_map(Value::as_str).map(str::to_owned).collect()
}

fn claude(home: &Path) -> Models {
    let dir = super::home_dir(home, "CLAUDE_CONFIG_DIR", ".claude");
    // Beside the default directory, inside one that was moved.
    let account = if std::env::var_os("CLAUDE_CONFIG_DIR").is_some() {
        dir.join(".claude.json")
    } else {
        home.join(".claude.json")
    };
    claude_in(&dir, &account)
}

fn claude_in(dir: &Path, account: &Path) -> Models {
    let said = json(&dir.join("settings.json"))
        .and_then(|s| s["model"].as_str().map(str::to_owned))
        .filter(|m| !m.is_empty() && m != "default");
    let organization = json(account).and_then(|a| {
        a["oauthAccount"]["organizationUuid"]
            .as_str()
            .map(str::to_owned)
    });
    let Some(catalog) = claude_catalog(&dir.join("cache/model-catalog"), organization.as_deref())
    else {
        return Models {
            list: claude_aliases(),
            default: said.map(|m| plain(&m).to_owned()),
        };
    };
    let config = &catalog["config"];
    let list: Vec<Model> = (config["models"].as_array().into_iter().flatten())
        .filter_map(|m| {
            let key = m["id"].as_str()?;
            Some(Model {
                key: key.to_owned(),
                label: m["name"].as_str().unwrap_or(key).to_owned(),
                detail: m["description"].as_str().unwrap_or_default().to_owned(),
                efforts: words(&m["runtime"]["effort_levels"]),
                older: m["section"].as_str().is_some_and(|s| s != "main"),
            })
        })
        .collect();
    // The settings are newer than what the catalog says was in use when it was fetched.
    let default = match said {
        Some(m) => {
            let target = &config["provider_alias_targets"][plain(&m)]["default"];
            Some(target.as_str().unwrap_or(plain(&m)).to_owned())
        }
        None => catalog["state"]["model"]
            .as_str()
            .map(|m| plain(m).to_owned()),
    };
    Models { list, default }
}

/// `opus[1m]` asks for a longer context of the same model.
fn plain(model: &str) -> &str {
    model.strip_suffix("[1m]").unwrap_or(model)
}

/// The newest list the terminal's Claude Code (`-cc`) keeps for the account signed in, or for
/// any when none is: another account's may name models this one is refused.
fn claude_catalog(dir: &Path, organization: Option<&str>) -> Option<Value> {
    let files = std::fs::read_dir(dir).ok()?;
    let files = files
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p: &PathBuf| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.ends_with("-cc.json") && organization.is_none_or(|o| n.starts_with(o))
            })
        });
    files
        .filter_map(|p| json(&p))
        .filter(|c| {
            (c["catalog"]["config"]["models"].as_array()).is_some_and(|models| !models.is_empty())
        })
        .max_by_key(|c| c["fetchedAt"].as_u64())
        .map(|mut c| c["catalog"].take())
}

/// What every Claude Code takes, for one that keeps no list yet: each the newest of its kind.
fn claude_aliases() -> Vec<Model> {
    [
        ("opus", "Opus"),
        ("sonnet", "Sonnet"),
        ("haiku", "Haiku"),
        ("fable", "Fable"),
    ]
    .map(|(key, label)| Model {
        key: key.into(),
        label: label.into(),
        detail: String::new(),
        efforts: vec![],
        older: false,
    })
    .into()
}

fn codex(home: &Path) -> Models {
    codex_in(&super::home_dir(home, "CODEX_HOME", ".codex"))
}

fn codex_in(dir: &Path) -> Models {
    let Some(cache) = json(&dir.join("models_cache.json")) else {
        return Models::default();
    };
    let mut shown: Vec<&Value> = (cache["models"].as_array().into_iter().flatten())
        .filter(|m| m["visibility"] == "list")
        .collect();
    shown.sort_by_key(|m| m["priority"].as_i64().unwrap_or(i64::MAX));
    let list = shown.into_iter().filter_map(|m| {
        let key = m["slug"].as_str()?;
        let levels = m["supported_reasoning_levels"].as_array();
        Some(Model {
            key: key.to_owned(),
            label: m["display_name"].as_str().unwrap_or(key).to_owned(),
            detail: m["description"].as_str().unwrap_or_default().to_owned(),
            efforts: (levels.into_iter().flatten())
                .filter_map(|l| l["effort"].as_str().map(str::to_owned))
                .collect(),
            older: false,
        })
    });
    Models {
        list: list.collect(),
        default: std::fs::read_to_string(dir.join("config.toml"))
            .ok()
            .and_then(|text| codex_default(&text)),
    }
}

/// `model = "…"` above the first table of its config.
fn codex_default(config: &str) -> Option<String> {
    let top = config
        .lines()
        .map(str::trim)
        .take_while(|l| !l.starts_with('['));
    top.filter_map(|l| l.split_once('='))
        .find(|(name, _)| name.trim() == "model")
        .and_then(|(_, value)| {
            let value = value.trim();
            let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            value[1..].split(quote).next().map(str::to_owned)
        })
        .filter(|m| !m.is_empty())
}

#[cfg(test)]
#[path = "models_tests.rs"]
mod tests;
