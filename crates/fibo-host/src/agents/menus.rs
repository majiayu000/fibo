//! Terminal menus whose keyboard semantics differ from Claude's. Match the
//! active footer and the rows together. Never turn a transcript into keys.
use crate::screen_rules::{Hit, Rule};
use fibo_core::model::Agent;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Approval {
        subject: String,
        allow: u8,
        deny: u8,
    },
    Choices(Vec<String>),
    Navigate,
    ViewOnly,
}

type Prompt = (String, Action);
pub(crate) type Reader = fn(&[&str]) -> Option<Prompt>;

pub(crate) fn reader(agent: Agent) -> Option<Reader> {
    Some(match agent {
        Agent::Grok => grok,
        Agent::Cursor => cursor,
        Agent::Gemini => gemini,
        Agent::Kimi => kimi,
        Agent::Hermes => hermes,
        Agent::Pi => pi,
        Agent::Dsh => dsh,
        _ => return None,
    })
}

pub(crate) fn read(reader: Reader, tail: &str, rules: &[Rule]) -> Option<Hit> {
    // Keep horizontal box edges for CLIs that put the command *above* the question.
    let mut lines: Vec<_> = tail
        .lines()
        .rev()
        .map(|line| match line.trim() {
            "┃" => "┃", // Grok frames the command and the options separately.
            line => line.trim_matches(['│', '┃', '║']).trim(),
        })
        .filter(|l| !l.is_empty())
        .take(48)
        .collect();
    lines.reverse();
    let (question, action) = reader(&lines)?;
    // Only the live dialog belongs in the diagnostic and the action identity.
    // Some CLIs put the command above the title; it is already in Approval.
    let start = lines.iter().rposition(|line| {
        *line == question
            || line.strip_prefix("▸ ") == Some(&question)
            || line.strip_prefix("1. ") == Some(&question)
    })?;
    let id = if matches!(action, Action::Approval { .. }) {
        "approval"
    } else {
        "choice"
    };
    Some(Hit {
        rule: rules.iter().position(|r| r.id == id)?,
        question,
        evidence: lines[start..].iter().map(|s| s.to_string()).collect(),
        action: Some(action),
    })
}

fn edge(line: &str) -> bool {
    line.chars().all(|c| ('\u{2500}'..='\u{257f}').contains(&c))
}

fn bottom<'a>(lines: &[&'a str]) -> Option<&'a str> {
    lines.iter().rev().copied().find(|s| !edge(s))
}

fn approval(title: &str, body: &[&str], allow: u8, deny: u8) -> Prompt {
    let subject = body
        .iter()
        .copied()
        .filter(|s| !edge(s))
        .collect::<Vec<_>>()
        .join("\n");
    if subject.is_empty() || subject.contains('…') || subject.lines().any(|s| s.ends_with("..."))
    {
        return (title.to_owned(), Action::ViewOnly);
    }
    (
        title.to_owned(),
        Action::Approval {
            subject,
            allow,
            deny,
        },
    )
}

fn choices(question: &str, labels: Vec<String>) -> Prompt {
    let action = if (2..=9).contains(&labels.len())
        && labels
            .iter()
            .all(|s| !s.is_empty() && !s.ends_with(['…', '⋯']))
    {
        Action::Choices(labels)
    } else {
        Action::ViewOnly
    };
    (question.to_owned(), action)
}

// A digit must still mean the same row after dropping descriptions and a
// final custom-input row. Never compact gaps or wrap 10 back to 1.
fn numbered(lines: &[&str], cursor: char) -> Option<(usize, Vec<String>)> {
    let mut first = None;
    let mut labels = Vec::new();
    let mut focused = 0;
    for (i, line) in lines.iter().enumerate() {
        let row = line.trim_start_matches(cursor).trim_start();
        let Some((n, label)) = row.split_once(". ") else {
            continue;
        };
        let Ok(n) = n.parse::<usize>() else { continue };
        if n == 1 {
            first = Some(i);
            labels.clear();
            focused = 0;
        }
        if first.is_none() {
            continue;
        }
        if n != labels.len() + 1 {
            return None;
        }
        focused += usize::from(line.starts_with(cursor));
        labels.push(label.trim().to_owned());
    }
    (focused == 1).then_some((first?, labels))
}

/// Synchronous Codex questions have a notes editor and a separate item for
/// entering free text. A focused row alone doesn't identify a single question.
pub(crate) fn codex_question(lines: &[&str], ask: usize) -> Action {
    if !matches!(
        lines[..ask].last(),
        Some(&"Question 1/1" | &"Question 1/1 (1 unanswered)")
    ) {
        return Action::ViewOnly;
    }
    let Some((0, mut labels)) = numbered(&lines[ask + 1..], '›') else {
        return Action::ViewOnly;
    };
    for label in &mut labels {
        if let Some(col) = label.find("  ") {
            label.truncate(col);
        }
    }
    if labels.last().is_some_and(|s| s == "None of the above") {
        labels.pop();
    }
    choices(lines[ask], labels).1
}

fn grok(lines: &[&str]) -> Option<Prompt> {
    let footer = bottom(lines)?;
    let permission = footer.contains("Tab:next option");
    if !permission && !footer.contains("Tab:next answer") {
        return None;
    }
    let radio = |line: &str| {
        ["(○) ", "(●) ", "(•) "]
            .iter()
            .any(|mark| line.starts_with(mark))
    };
    let first = lines.iter().rposition(|s| {
        s.strip_prefix("1 ")
            .is_some_and(|s| radio(s) || s.starts_with("[ ] ") || s.starts_with("[x] "))
    })?;
    if !permission && !radio(lines[first].strip_prefix("1 ")?) {
        return Some((bottom(&lines[..first])?.into(), Action::ViewOnly));
    }
    let mut labels = Vec::new();
    for row in &lines[first..] {
        let Some((key, value)) = row.split_once(' ') else {
            continue;
        };
        if key == "z" {
            break;
        }
        if !radio(value) {
            continue;
        }
        if key.parse::<usize>().ok()? != labels.len() + 1 {
            return None;
        }
        labels.push(value.split_once(") ")?.1.to_owned());
    }
    if permission {
        // The command description replaces "Allow ..." on a normal shell call.
        // Only accept free-form titles when both frame separators are visible.
        let end = first.checked_sub(1)?;
        let framed = lines[end] == "┃";
        let title = if framed {
            lines[..end].iter().rposition(|s| *s == "┃")? + 1
        } else {
            lines[..first].iter().rposition(|s| {
                matches!(*s, "Allow command?" | "Allow Execute?")
                    || (s.starts_with("Allow `") && s.ends_with("`?"))
            })?
        };
        let reject = labels
            .iter()
            .position(|s| s == "No, reject (type to add feedback)")?;
        if labels.first()? != "Yes, proceed" || !(1..=8).contains(&reject) {
            return None;
        }
        let mut body = &lines[title + 1..first];
        if framed {
            body = body.strip_suffix(&["┃"])?;
        }
        if body
            .last()
            .is_some_and(|l| l.starts_with("← → narrow scope") || *l == "e edit pattern")
        {
            body = &body[..body.len() - 1];
        }
        if body.contains(&"... Ctrl-F to expand") {
            return Some((lines[title].to_owned(), Action::ViewOnly));
        }
        return Some(approval(lines[title], body, b'1', b'1' + reject as u8));
    }
    let question = bottom(&lines[..first])?;
    Some(choices(question, labels))
}

fn cursor(lines: &[&str]) -> Option<Prompt> {
    let footer = bottom(lines)?;
    // A hard wrap can even split “next/submit”. Match every character
    // of the shortcut line, starting from the very bottom.
    let mut keys = "↑/↓ option · ←/→ question · Space select · Enter next/submit · Esc to skip";
    for &line in lines.iter().rev() {
        let Some(prefix) = keys.strip_suffix(line) else {
            break;
        };
        keys = prefix.trim_end();
        if keys.is_empty() {
            break;
        }
    }
    if keys.is_empty() {
        let first = lines.iter().rposition(|s| *s == "Question 1 of 1")?;
        let title = lines.get(first + 1)?.strip_prefix("1. ")?;
        let items = &lines[first + 2..];
        if !items.iter().any(|s| s.starts_with("› [")) {
            return None;
        }
        let action = if title.ends_with("(multi-select)")
            || items
                .iter()
                .any(|s| s.starts_with("› [") && s.contains("] Other:"))
        {
            Action::ViewOnly
        } else {
            Action::Navigate
        };
        return Some((title.to_owned(), action));
    }
    if footer.trim_start_matches("→ ") != "Skip & tell the agent what to do instead (esc or n)"
        || lines.iter().any(|s| {
            s.contains("←/→ to switch approval")
                || (s.starts_with("Approval ") && s.contains(" of "))
        })
    {
        return None;
    }
    let title = lines.iter().rposition(|s| {
        matches!(
            *s,
            "Run this command?" | "Run this command outside the sandbox?"
        )
    })?;
    let once = if lines[title] == "Run this command?" {
        "Run (once) (y)"
    } else {
        "Run outside sandbox (once) (y)"
    };
    if !lines[title + 1..]
        .iter()
        .any(|s| s.trim_start_matches("→ ") == once)
        || !lines[title + 1..].iter().any(|s| s.starts_with("→ "))
    {
        return None;
    }
    let start = lines[..title].iter().rposition(|s| s.starts_with("$ "))?;
    if lines[start..title].iter().any(|s| edge(s)) {
        return None;
    }
    // Cursor's n/Esc begins a feedback prompt. Ctrl+C rejects the active decision.
    Some(approval(lines[title], &lines[start..title], b'y', b'\x03'))
}

fn gemini(lines: &[&str]) -> Option<Prompt> {
    let footer = bottom(lines)?;
    let (first, mut labels) = numbered(lines, '●')?;
    let title = bottom(&lines[..first])?;
    if footer == "Enter to select · ↑/↓ to navigate · Esc to cancel" {
        if lines.iter().any(|s| matches!(*s, "▲" | "▼")) {
            return Some((title.into(), Action::ViewOnly));
        }
        if labels.last().is_some_and(|s| s == "Enter a custom value") {
            labels.pop();
        }
        return Some(choices(title, labels));
    }
    if title != "Allow execution of [Shell]?"
        || labels.first()? != "Allow once"
        || labels.last()? != "No, suggest changes (esc)"
        || !footer.ends_with("No, suggest changes (esc)")
    {
        return None;
    }
    let menu = first.checked_sub(1)?;
    let end = menu.checked_sub(1)?;
    if !lines[end].starts_with('╰') || !lines[menu].starts_with("Allow execution") {
        return None;
    }
    let start = lines[..end].iter().rposition(|s| s.starts_with('╭'))?;
    Some(approval(title, &lines[start + 1..end], b'1', b'\x1b'))
}

fn kimi(lines: &[&str]) -> Option<Prompt> {
    let footer = bottom(lines)?;
    if footer.starts_with("↑/↓ select · ") && footer.contains(" choose · ↵ confirm") {
        let (first, labels) = numbered(lines, '▶')?;
        let title = lines[..first]
            .iter()
            .rposition(|s| s.starts_with("▶ Run this command?"))?;
        let deny = labels.iter().position(|s| s == "Reject")?;
        if labels.first()? != "Approve once" || !(1..=8).contains(&deny) {
            return None;
        }
        if !footer.ends_with("↵ confirm") {
            return Some((lines[title].to_owned(), Action::ViewOnly));
        }
        return Some(approval(
            lines[title],
            &lines[title + 1..first],
            b'1',
            b'1' + deny as u8,
        ));
    }
    if !footer.starts_with("↑↓ select") || !footer.ends_with("esc cancel") {
        return None;
    }
    let first = lines
        .iter()
        .rposition(|s| s.trim_start_matches("→ ").starts_with("[1] "))?;
    let question = bottom(&lines[..first])?;
    if !footer.contains("/ ↵ choose") || footer.contains("tab switch") {
        return Some((question.to_owned(), Action::ViewOnly));
    }
    let mut labels = Vec::new();
    let mut focus = false;
    for line in &lines[first..] {
        let Some((n, label)) = line
            .trim_start_matches("→ ")
            .strip_prefix('[')
            .and_then(|s| s.split_once("] "))
        else {
            continue;
        };
        if n.parse::<usize>().ok()? != labels.len() + 1 {
            return None;
        }
        focus |= line.starts_with("→ ");
        if label == "Other" || label.starts_with("Other:") {
            break;
        }
        labels.push(label.to_owned());
    }
    focus.then(|| choices(question, labels))
}

fn hermes(lines: &[&str]) -> Option<Prompt> {
    let footer = bottom(lines)?;
    let (first, mut labels) = numbered(lines, '▸')?;
    if footer.starts_with("↑/↓ select · Enter confirm · 1-")
        && footer.ends_with("quick pick · Esc/Ctrl+C deny")
    {
        let title = lines[..first]
            .iter()
            .rposition(|s| s.starts_with("⚠ approval required · "))?;
        if labels.first()? != "Allow once" || !labels.iter().any(|s| s == "Deny") {
            return None;
        }
        if lines[title..first]
            .iter()
            .any(|s| s.contains("press v to "))
        {
            return Some((lines[title].to_owned(), Action::ViewOnly));
        }
        return Some(approval(
            lines[title],
            &lines[title + 1..first],
            b'1',
            b'\x1b',
        ));
    }
    if !footer.starts_with("0/1 answered · ↑/↓ select · Enter ")
        || !footer.ends_with("Esc/Ctrl+C cancel")
    {
        return None;
    }
    let title = bottom(&lines[..first])?.strip_prefix("▸ ")?;
    if labels.last()? == "Other (type your answer)" {
        labels.pop();
    }
    Some(choices(title, labels))
}

fn pi(lines: &[&str]) -> Option<Prompt> {
    // Pi draws its working directory and context usage below the selector.
    // A matching hint further back in the transcript is not a live selector.
    let [panel @ .., footer, border, _cwd, usage] = lines else {
        return None;
    };
    if !edge(border)
        || !(usage.contains("%/") || usage.contains("?/"))
        || !footer.split_whitespace().eq([
            "↑↓",
            "navigate",
            "enter",
            "select",
            "escape/ctrl+c",
            "cancel",
        ])
    {
        return None;
    }
    let top = panel.iter().rposition(|s| edge(s))?;
    let (title, options) = panel[top + 1..].split_first()?;
    if !title.ends_with(['?', '？']) || !options.iter().any(|s| s.starts_with("→ ")) {
        return None;
    }
    Some((title.to_string(), Action::Navigate))
}

// DeepSeek Harness has separate terminal front ends. The audit event alone
// is not an actionable request, even if it names the same tool.
fn dsh(lines: &[&str]) -> Option<Prompt> {
    let lines = match lines.split_last()? {
        (&"dsh >", rest) => rest,
        _ => lines,
    };
    let footer = bottom(lines)?;
    if footer == "↑↓ select · enter confirm · y allow · n/esc reject" {
        let title = lines.iter().rposition(|s| *s == "Approval requested")?;
        let [tool, body @ .., yes, no, _] = &lines[title + 1..] else {
            return None;
        };
        if !tool.starts_with("Tool: ")
            || !matches!(
                (*yes, *no),
                ("› Allow once", "Reject") | ("Allow once", "› Reject")
            )
        {
            return None;
        }
        if body.is_empty() {
            return Some((tool.to_string(), Action::ViewOnly));
        }
        return Some(approval(
            lines[title],
            &lines[title + 1..lines.len() - 3],
            b'y',
            b'n',
        ));
    }
    if footer == "↑↓ move · enter select · \"Other…\" for free text · esc skip"
        || footer == "↑/↓ • Tab custom • Enter • Esc interrupt"
        || footer == "↑↓ Tab ↵ Esc"
    {
        let row = lines.iter().rposition(|s| s.starts_with("› "))?;
        let title = lines[..row]
            .iter()
            .rev()
            .find(|s| s.ends_with(['?', '？']))?;
        return Some((title.to_string(), Action::Navigate));
    }
    None
}
