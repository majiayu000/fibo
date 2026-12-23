//! 交给另一个 Agent 接着做: a turn its usage limit ended, handed to an Agent of another
//! provider. What the new conversation is told is written here, from what the host read of
//! the old one; the user sees it before anything starts, and only their click starts it.
//! Tried on real stopped conversations first: the text alone was never enough, the log it
//! names was (docs/decisions/2026-12-22-pass-on.md).
use crate::model::{Agent, Outcome, Workspace};
use crate::protocol::{ChatMessage, RequestId};
use crate::reason::fit;
use crate::redact::redact;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PassOn {
    /// What the new conversation would be told, as `Reply::Text`. Starts nothing.
    Read { session: String, turn: String },
    /// The user read `text` and wants `agent` to go on. One terminal id never starts twice.
    Start {
        session: String,
        turn: String,
        agent: Agent,
        text: String,
        terminal: String,
    },
    /// The same from a phone, as `Reply::RemoteOpened`. `request` starts it once and gets the
    /// first reply again. Refused when `text` is no longer what `Read` says: it was read a
    /// link away, perhaps minutes ago.
    StartNamed {
        request: RequestId,
        session: String,
        turn: String,
        agent: Agent,
        text: String,
    },
}

/// The user's words kept: the first says what it was for, the last what it came to.
const ASKS: usize = 6;
const SAID: usize = 6;
const FILES: usize = 20;
/// Characters of one message; the last thing it said gets twice that.
const EACH: usize = 600;

/// What the host read of the old conversation.
pub struct Before<'a> {
    pub agent: Agent,
    pub log: &'a str,
    /// Its todo, as a new conversation on it is told.
    pub todo: Option<String>,
    /// The first thing asked, when it is older than `messages`.
    pub first: Option<ChatMessage>,
    /// Its newest messages, oldest first, with the files each stretch changed.
    pub messages: Vec<ChatMessage>,
}

impl Workspace {
    /// The Agents a conversation can be passed to: its turn stands at a usage limit, and
    /// theirs is another one. Empty where it is not offered.
    pub fn pass_on_to(&self, session: &str) -> Vec<Agent> {
        let Some(s) = self.agent_sessions.iter().find(|s| s.id == session) else {
            return vec![];
        };
        let asks = |a: &Agent| a.spec().is_some_and(|spec| spec.asks_limits);
        if self.scheduled.is_none()
            || matches!(s.outcome, Outcome::Completed | Outcome::Abandoned)
            || s.transcript.is_empty()
            || !asks(&s.runtime)
            || self.current_turn(session).is_none()
            || (self.content.get(session))
                .is_none_or(|c| crate::quota_limit::renews_at(c).is_none())
        {
            return vec![];
        }
        (Agent::all().into_iter())
            .filter(|a| *a != s.runtime && asks(a))
            .collect()
    }
}

impl Before<'_> {
    pub fn text(&self) -> String {
        let mut out = t!(
            "接手一段对话：原来是 {agent} 在做，额度用完停在半路。你在同一台电脑上接着做。",
            agent = self.agent.name()
        );
        let mut part = |title: String, body: String| {
            let _ = write!(out, "\n\n{title}\n{body}");
        };
        if let Some(todo) = &self.todo {
            part(t!("它在做的待办：").into(), redact(todo).into_owned());
        }
        let asks: Vec<_> = self.messages.iter().filter(|m| m.user).collect();
        let recent = &asks[asks.len().saturating_sub(ASKS)..];
        let first = (self.first.as_ref())
            .or(asks.first().copied())
            .filter(|f| recent.iter().all(|m| m.seq != f.seq));
        let bullets = |all: &mut dyn Iterator<Item = &ChatMessage>| {
            let lines: Vec<_> = all
                .map(|m| format!("- {}", fit(&redact(m.text.trim()), EACH)))
                .collect();
            lines.join("\n")
        };
        if let Some(first) = first {
            let first = bullets(&mut std::iter::once(first));
            part(t!("用户最早说的：").into(), first);
        }
        if !recent.is_empty() {
            let said = bullets(&mut recent.iter().copied());
            part(t!("用户最近说的，从旧到新：").into(), said);
        }
        let said: Vec<_> = (self.messages.iter()).filter(|m| !m.user).collect();
        if let Some((last, before)) = said.split_last() {
            let before = &before[before.len().saturating_sub(SAID)..];
            if !before.is_empty() {
                let before = bullets(&mut before.iter().copied());
                part(t!("它最近的进展，从旧到新：").into(), before);
            }
            part(
                t!("它停下前最后说的：").into(),
                fit(&redact(last.text.trim()), EACH * 2),
            );
        }
        let files = self.files();
        if !files.is_empty() {
            let shown: Vec<_> = (files.iter().take(FILES))
                .map(|f| format!("- {f}"))
                .collect();
            let mut shown = shown.join("\n");
            if files.len() > FILES {
                let more = t!("- 还有 {n} 个", n = files.len() - FILES);
                let _ = write!(shown, "\n{more}");
            }
            part(t!("它改过的文件，最近的在前：").into(), shown);
        }
        part(
            t!("原来的完整记录：").into(),
            t!(
                "{log}\n每行一条 JSON，末尾是停下的地方。可能很大，只看末尾或搜关键词。",
                log = self.log
            ),
        );
        let _ = write!(
            out,
            "\n\n{}",
            t!(
                "先读那份记录的末尾，再核对现状，然后接着做；用户没叫停的就直接做下去，不必先问要不要开始。发消息、部署、合并、付费这类动作可能已经做过，先查清楚，不要重做。"
            )
        );
        // Each message was already read whole above: cut first, a key loses the end that says
        // where it stops, and the rest of this text would be hidden with it.
        redact(&out).into_owned()
    }
    /// Newest change first, each file once.
    fn files(&self) -> Vec<&str> {
        let mut seen = std::collections::HashSet::new();
        (self.messages.iter().rev())
            .filter_map(|m| m.tools.as_ref())
            .flat_map(|t| t.files.iter().rev())
            .map(|(path, ..)| path.as_str())
            .filter(|path| seen.insert(*path))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ChatTools;

    fn message(seq: i64, user: bool, text: &str, files: &[&str]) -> ChatMessage {
        ChatMessage {
            seq,
            at: 0,
            user,
            text: text.into(),
            tools: (!files.is_empty()).then(|| ChatTools {
                files: files.iter().map(|f| ((*f).into(), 1, 0)).collect(),
                ..Default::default()
            }),
        }
    }

    #[test]
    fn it_says_the_goal_where_it_stopped_the_files_and_where_the_rest_is() {
        let mut messages = vec![];
        for n in 0..10 {
            messages.push(message(n * 2 + 10, true, &format!("ask{n};"), &[]));
            messages.push(message(
                n * 2 + 11,
                false,
                &format!("said{n};"),
                &["/r/a", "/r/b"],
            ));
        }
        messages.push(message(
            90,
            false,
            "token ghp_0123456789abcdefghijABCDEFGHIJ",
            &["/r/a"],
        ));
        let text = Before {
            agent: Agent::Codex,
            log: "/logs/x.jsonl",
            todo: None,
            first: Some(message(1, true, "the goal", &[])),
            messages,
        }
        .text();
        let at = |s: &str| {
            text.find(s)
                .unwrap_or_else(|| panic!("{s} missing in {text}"))
        };
        assert!(at("the goal") < at("ask4;") && at("ask9;") < at("said4;"));
        assert!(!text.contains("ask3;") && !text.contains("said3;"));
        // Each file once, the last changed first.
        assert_eq!(text.matches("/r/a").count(), 1);
        assert!(at("/r/a") < at("/r/b"));
        assert!(at("/logs/x.jsonl") > at("said9;"));
        // It goes to another provider: what looks like a secret does not.
        assert!(!text.contains("ghp_"), "{text}");
    }

    #[test]
    fn only_a_turn_its_limit_ended_is_offered_and_only_to_others() {
        let mut w = crate::sample::every_state();
        w.scheduled = Some(Default::default());
        let id = w.agent_sessions[0].id.clone();
        let mut s = (*w.agent_sessions[0]).clone();
        s.runtime = Agent::Codex;
        s.outcome = Outcome::Open;
        s.transcript = "/logs/x.jsonl".into();
        w.agent_sessions[0] = s.into();
        let mut c = (w.content.get(&id)).map_or_else(Default::default, |c| (**c).clone());
        c.turn = crate::content::Turn::Error;
        c.turn_key = "k".into();
        c.signal_at = 1_797_000_000;
        c.error = "You've hit your 5-hour limit · resets 3pm (UTC)".into();
        w.content.insert(id.clone(), c.clone().into());
        assert_eq!(w.pass_on_to(&id), [Agent::Claude]);
        let mut old = w.clone();
        old.scheduled = None;
        assert!(old.pass_on_to(&id).is_empty(), "a host that cannot");
        c.error = "API Error: 529".into();
        w.content.insert(id.clone(), c.into());
        assert!(w.pass_on_to(&id).is_empty());
    }

    /// Cut first, a key block has lost its END and the redactor hides all that follows it.
    #[test]
    fn a_key_in_a_long_message_hides_only_itself() {
        let body = "MIIEvQIBADANBgkq\n".repeat(100);
        let key = format!("-----BEGIN PRIVATE KEY-----\n{body}-----END PRIVATE KEY-----");
        for asked in [
            key.as_str(),
            "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkq",
        ] {
            let text = Before {
                agent: Agent::Claude,
                log: "/logs/old.jsonl",
                todo: None,
                first: None,
                messages: vec![
                    message(1, true, asked, &[]),
                    message(2, false, "what it said last", &[]),
                ],
            }
            .text();
            assert!(!text.contains("MIIEvQ"), "{text}");
            assert!(text.contains("what it said last") && text.contains("/logs/old.jsonl"));
        }
    }
}
