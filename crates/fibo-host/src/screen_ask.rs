//! What an approval on a terminal's screen asks about, read off the same lines
//! `screen_rules` decided are an approval. The one place that knows how each CLI lays the
//! subject out; a phone gets the result (`ask`) and never reads the screen itself.
//!
//! Three layouts, all from real screens:
//! - Claude Code today: title, tip, what it says it does, then the subject between two
//!   dashed rules, then the question.
//! - Claude Code before the rules, and its tool prompts: title, then the subject right
//!   under it, then the question.
//! - Codex: the question, then the subject under it (`$ cmd`, `file (+1 -1)`), then the menu.

use fibo_core::model::Agent;
use fibo_remote::protocol::Ask;
use std::io;

/// Read the question and its subject from the same terminal snapshot.
pub fn approval_details(tail: &str) -> io::Result<Ask> {
    let seen = super::screen_rules::explain(super::screen_rules::default_rules(), tail);
    described_approval(&seen, tail)
}

/// Use the same approval from which the input path chooses its key.
pub(crate) fn described_approval(
    seen: &super::screen_rules::Explained,
    tail: &str,
) -> io::Result<Ask> {
    let question = seen
        .approval()
        .ok_or_else(|| io::Error::other(t!("画面上现在没有审批")))?
        .to_owned();
    let a = approval_ask(tail).unwrap_or_default();
    Ok(Ask {
        question,
        kind: a.kind,
        subject: a.subject,
        note: a.note,
        detail: a.detail,
        truncated: a.truncated,
        always: seen.always_option().map(|o| always_words(&o.text)),
    })
}

/// What an approval asks about. `subject` is empty when the screen shows none of the known
/// layouts: nothing is guessed, and the reader is told to look at the terminal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApprovalAsk {
    /// The title as the CLI writes it: "Bash command", "Edit file".
    pub kind: String,
    /// The command in full, one line per line on screen; a file; a tool call.
    pub subject: String,
    /// What the CLI says it does: "Create empty second.txt file".
    pub note: String,
    /// The lines under the subject: a file's new contents, a diff.
    pub detail: String,
    /// The subject ran off the top of what could be read: there is more than `subject`.
    pub truncated: bool,
}

const FRAME: &[char] = &['│', '┃', '║', '|'];
const RULE: &[char] = &['─', '━', '═', '╭', '╮', '╰', '╯', '┌', '┐', '└', '┘'];

/// A screen line without the box some versions draw around the prompt.
fn unbox(line: &str) -> &str {
    let t = line.trim_end();
    let inner = t.trim_start().trim_start_matches(FRAME);
    match inner.len() == t.trim_start().len() {
        // No box: the indent is the command's own.
        true => t,
        false => inner.trim_end_matches(FRAME).trim_end(),
    }
}
fn all_of(line: &str, chars: &[char]) -> bool {
    let t = line.trim();
    t.chars().count() >= 3 && t.chars().all(|c| chars.contains(&c))
}
/// The dashed rule around a subject: "╌╌╌╌" (Claude Code), never the solid frame.
fn dashed(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(|c| ['╌', '┄', '┈', '┅', '┉'].contains(&c))
}
/// Where the rule ending at `end` begins: one wider than the terminal wraps in two.
fn rule_start(lines: &[&str], end: usize) -> usize {
    let above = lines[..end].iter().rposition(|l| !dashed(l));
    above.map_or(0, |i| i + 1)
}
fn is_option(line: &str) -> bool {
    let rest = line.trim_start_matches(['❯', '›', '>', '▶', ' ']);
    rest.split_once(". ")
        .is_some_and(|(n, _)| n.len() == 1 && n.chars().all(|c| c.is_ascii_digit()))
}
fn opens_question(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("Do you want to ") || t.starts_with("Would you like to ")
}
/// The rows an approval question takes, first and last: a narrow pane wraps it, so it ends
/// with its 「?」 up to three rows down, never past a blank one.
fn question_at(lines: &[&str], start: usize) -> Option<(usize, usize)> {
    if !opens_question(lines[start]) {
        return None;
    }
    let rows = lines[start..]
        .iter()
        .take(4)
        .take_while(|l| !l.trim().is_empty());
    rows.enumerate()
        .find(|(_, l)| l.trim_end().ends_with('?'))
        .map(|(i, _)| (start, start + i))
}
/// The lowest approval question on screen.
fn last_question(lines: &[&str]) -> Option<(usize, usize)> {
    (0..lines.len()).rev().find_map(|i| question_at(lines, i))
}
fn is_tip(line: &str) -> bool {
    line.trim_start().starts_with("Tip:")
}
/// Whether `next` is the rest of `line`, wrapped by the CLI: its first word would not have
/// fit after `line` in a terminal `width` wide. A line already wider than `width` was not
/// wrapped at it, so the width says nothing. Nor does it when the tip's last row is nearly
/// full anyway: the CLI's own sentence after it starts with a capital ("Create empty test
/// file" under 「"switch to auto mode" below」 in 31 columns), the tip's rest never does.
fn wraps_into(line: &str, next: &str, width: usize) -> bool {
    let used = line.trim_end().chars().count();
    let word = next
        .split_whitespace()
        .next()
        .map_or(0, |w| w.chars().count());
    let capital = next
        .trim_start()
        .starts_with(|c: char| c.is_ascii_uppercase());
    word > 0 && !capital && used <= width && used + 1 + word > width
}
/// The head's lines without the tip, the tip's wrapped lines included: the dashed rule
/// spans the terminal, so it gives the width a wrap is measured against.
fn without_tip<'a>(lines: &[&'a str], width: Option<usize>) -> Vec<&'a str> {
    let mut out = vec![];
    let mut tip: Option<&str> = None;
    for &l in lines {
        if l.trim().is_empty() {
            tip = None;
            continue;
        }
        if is_tip(l) || tip.zip(width).is_some_and(|(t, w)| wraps_into(t, l, w)) {
            tip = Some(l);
            continue;
        }
        tip = None;
        out.push(l);
    }
    out
}
const TITLES: &[&str] = &[
    "Bash",
    "Run",
    "Edit",
    "Write",
    "Create",
    "Read",
    "Fetch",
    "WebFetch",
    "MCP",
    "Tool use",
    "Command",
    "Overwrite",
];
fn is_title(line: &str) -> bool {
    let t = line.trim();
    t.chars().count() < 40
        && TITLES.iter().any(|title| {
            t.strip_prefix(title)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
        })
}
/// Whether the title names a file rather than a command: its subject is the path.
fn names_a_file(kind: &str) -> bool {
    ["Edit", "Write", "Create", "Read", "Overwrite"]
        .iter()
        .any(|k| kind.starts_with(k))
}

/// Lines as a block: blank ends dropped, the common indent removed.
fn block(lines: &[&str]) -> String {
    let filled = |l: &&&str| !l.trim().is_empty();
    let start = lines.iter().position(|l| filled(&l)).unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|l| filled(&l))
        .map_or(start, |e| e + 1);
    let lines = &lines[start..end];
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let cut: Vec<&str> = lines
        .iter()
        .map(|l| l.get(indent..).unwrap_or(l.trim_start()).trim_end())
        .collect();
    cut.join("\n")
}
/// A paragraph's lines joined as one block, stopping at the first blank line.
fn paragraphs<'a>(lines: &[&'a str]) -> Vec<Vec<&'a str>> {
    let mut out: Vec<Vec<&'a str>> = vec![];
    let mut current: Vec<&'a str> = vec![];
    for l in lines {
        if l.trim().is_empty() {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        } else {
            current.push(l);
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// Reads the approval whose question is the lowest on `tail`. None without a question.
pub fn approval_ask(tail: &str) -> Option<ApprovalAsk> {
    let lines: Vec<&str> = tail.lines().map(unbox).collect();
    let (question, end) = last_question(&lines)?;
    let above = &lines[..question];
    // A rule right above, or with words from the CLI between it and the question
    // (「This command requires approval」, a tool's description).
    let near = (above.iter())
        .rposition(|l| is_option(l) || opens_question(l))
        .map_or(0, |i| i + 1);
    if let Some(bottom) = above[near..]
        .iter()
        .rposition(|l| dashed(l))
        .map(|i| near + i)
    {
        let mut ask = between_rules(above, bottom);
        let said = block(&above[bottom + 1..]);
        if !said.is_empty() {
            ask.note = [ask.note.as_str(), said.as_str()]
                .into_iter()
                .filter(|n| !n.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
        }
        return Some(ask);
    }
    if let Some(ask) = under_question(&lines, end) {
        return Some(ask);
    }
    Some(under_title(above))
}

/// Claude Code today: title, tip, note, rule, subject, rule, question.
fn between_rules(above: &[&str], bottom: usize) -> ApprovalAsk {
    let bottom = rule_start(above, bottom);
    let top = above[..bottom].iter().rposition(|l| dashed(l));
    let body = &above[top.map_or(0, |t| t + 1)..bottom];
    // Up to the solid rule that opens the prompt, or the blank before it.
    let head_end = top.map_or(0, |t| rule_start(above, t));
    let head_start = above[..head_end]
        .iter()
        .rposition(|l| all_of(l, RULE))
        .map_or(0, |r| r + 1);
    let width = top.map(|t| above[t].trim().chars().count());
    let head = without_tip(&above[head_start..head_end], width);
    let title = head.iter().position(|l| is_title(l));
    let kind = title.map_or("", |t| head[t].trim()).to_owned();
    let rest: Vec<&str> = match title {
        Some(t) => head[t + 1..].to_vec(),
        None => head,
    };
    let mut ask = ApprovalAsk {
        kind,
        truncated: top.is_none(),
        ..Default::default()
    };
    if names_a_file(&ask.kind) {
        // 「Create file / a.txt」: the path; what stands between the rules is its contents.
        ask.subject = block(&rest);
        ask.detail = block(body);
        if ask.subject.is_empty() {
            std::mem::swap(&mut ask.subject, &mut ask.detail);
        }
    } else if ask.kind.starts_with("Tool use") {
        // 「Tool use / server — tool (MCP)」: which tool, then the arguments it gets.
        let mut call = rest;
        call.extend_from_slice(body);
        ask.subject = block(&call);
    } else {
        ask.subject = block(body);
        ask.note = block(&rest);
    }
    ask
}

/// Codex: the subject stands between the question's last row and option 1.
fn under_question(lines: &[&str], question_end: usize) -> Option<ApprovalAsk> {
    let below = &lines[question_end + 1..];
    let first = below.iter().position(|l| is_option(l))?;
    let parts = paragraphs(&below[..first]);
    if parts.is_empty() {
        return None;
    }
    let (mut subject, mut note) = (vec![], vec![]);
    let mut destination = None;
    for part in &parts {
        let mut in_note = false;
        for line in part {
            let t = line.trim_start();
            if let Some(said) = t.strip_prefix("Reason:").or(t.strip_prefix("Description:")) {
                // A narrow pane puts the whole reason on the rows under 「Reason:」.
                if !said.trim().is_empty() {
                    note.push(said.trim());
                }
                in_note = true;
            } else if let Some(path) = t.strip_prefix("Destination:") {
                destination = Some(path.trim());
                in_note = false;
            } else if t.starts_with("Environment:") {
                in_note = false;
            } else if in_note {
                // A wrapped explanation stays a note until a blank line or field.
                note.push(t.trim_end());
            } else {
                subject.push(*line);
            }
        }
    }
    if let Some(path) = destination {
        subject = vec![path];
    }
    if subject.is_empty() {
        return None;
    }
    let text = block(&subject);
    let command = text.strip_prefix("$ ");
    Some(ApprovalAsk {
        kind: if command.is_some() { "Command" } else { "Edit" }.to_owned(),
        subject: command.unwrap_or(&text).to_owned(),
        note: note.join("\n"),
        ..Default::default()
    })
}

/// A title with the subject right under it, and what it says it does in its own paragraph.
fn under_title(above: &[&str]) -> ApprovalAsk {
    let Some(title) = above.iter().rposition(|l| is_title(l)) else {
        return ApprovalAsk::default();
    };
    let rest: Vec<&str> = above[title + 1..]
        .iter()
        .copied()
        .filter(|l| !is_tip(l))
        .collect();
    let parts = paragraphs(&rest);
    let mut parts = parts.iter();
    ApprovalAsk {
        kind: above[title].trim().to_owned(),
        subject: parts.next().map_or_else(String::new, |p| block(p)),
        note: parts.next().map_or_else(String::new, |p| block(p)),
        ..Default::default()
    }
}

/// What a menu's 「don't ask again」 option grants, in the person's words: its scope is
/// different on every menu, so a button must say which. The shapes are the real ones in
/// `tests/fixtures/screens`; an unknown one reads as the CLI wrote it, never as a guess.
pub fn always_words(option: &str) -> String {
    let text = option.replace('’', "'");
    let body = text.strip_suffix("(shift+tab)").unwrap_or(&text).trim_end();
    // Codex's key in brackets is for its own keyboard.
    let body = match body.rsplit_once(" (") {
        Some((head, key)) if key.len() == 2 && key.ends_with(')') => head,
        _ => body,
    };
    let Some(what) = (body.strip_prefix("Yes, and ")).or(body.strip_prefix("Yes, ")) else {
        return option.to_owned();
    };
    let session = what.ends_with(" in this session");
    if let Some(rest) = what.strip_prefix("always allow access to ") {
        if let Some(dir) = rest.strip_suffix(" from this project") {
            return format!("允许，这个项目以后都能访问 {dir}");
        }
    }
    if what.starts_with("switch to accept edits") {
        let when = if what.contains("session") {
            "这次会话里"
        } else {
            ""
        };
        return format!("允许，并切到自动接受编辑：{when}改文件和常用文件命令都不再询问");
    }
    if what == "allow all edits during this session" {
        return "允许，这次会话里的编辑都不再询问".into();
    }
    let Some(rest) =
        (what.strip_prefix("don't ask again for: ")).or(what.strip_prefix("don't ask again for "))
    else {
        return option.to_owned();
    };
    let rest = rest.strip_suffix(" in this session").unwrap_or(rest);
    let when = if session { "这次会话里" } else { "以后" };
    if rest == "this command" {
        return format!("允许，这条命令{when}不再询问");
    }
    if rest == "these files" {
        return format!("允许，这些文件{when}不再询问");
    }
    if let Some(prefix) = rest.strip_prefix("commands that start with ") {
        return format!("允许，{prefix} 开头的命令{when}不再询问");
    }
    if let Some((what, place)) = rest.rsplit_once(" commands in ") {
        return format!("允许，{place} 里的 {what} 命令{when}不再询问");
    }
    if let Some(what) = rest.strip_suffix(" commands") {
        return format!("允许，{what} 命令{when}不再询问");
    }
    format!("允许，{rest} {when}不再询问")
}

/// The menu Codex 0.166 puts over a running turn when it gets Ctrl-C.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CancelMenu {
    /// The cursor is on 「Cancel task」, so Enter cancels. Its neighbours leave the task
    /// running and quit Codex.
    pub on_cancel: bool,
}

/// That menu when it is what the bottom of the screen shows. Every part must be there.
pub fn cancel_menu(tail: &str) -> Option<CancelMenu> {
    let lines: Vec<&str> = (tail.lines().map(str::trim))
        .filter(|l| !l.is_empty())
        .collect();
    let lines = &lines[lines.len().saturating_sub(8)..];
    let title = lines.iter().position(|l| *l == "Task is still running")?;
    let options = &lines[title + 1..];
    let footer = options.last()?;
    if !(footer.starts_with("enter select") && footer.contains("esc back")) {
        return None;
    }
    let says = |word: &str| {
        options.iter().find(|l| {
            let rest = l.trim_start_matches(['›', '❯', '>', ' ']);
            rest.split_once(". ")
                .is_some_and(|(_, t)| t.starts_with(word))
        })
    };
    let cancel = says("Cancel task")?;
    says("Exit")?;
    Some(CancelMenu {
        on_cancel: cancel.starts_with(['›', '❯', '>']),
    })
}

/// An Agent's 「trust this folder?」 prompt, which comes before any conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustScreen {
    pub agent: Agent,
    pub question: String,
    pub folder: String,
    /// The cursor is on the option that trusts, so Enter trusts.
    pub on_yes: bool,
    /// The key that moves the cursor toward that option.
    pub toward_yes: &'static str,
}

/// A screen's last 20 filled lines, where a CLI draws what it asks before any conversation.
fn filled(tail: &str) -> Vec<&str> {
    let lines: Vec<&str> = (tail.lines().map(str::trim))
        .filter(|l| !l.is_empty())
        .collect();
    lines[lines.len().saturating_sub(20)..].to_vec()
}

/// That prompt when it fills the bottom of the screen, as the CLI that draws it says.
pub fn trust_screen(tail: &str) -> Option<TrustScreen> {
    let lines = &filled(tail)[..];
    Agent::all()
        .into_iter()
        .find_map(|agent| crate::agents::adapter(agent).trust_screen(lines))
}

/// An Agent asking whether to update itself, before any conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateScreen {
    pub agent: Agent,
    pub question: String,
}

/// That picker when it is the last thing on the screen, as the CLI that draws it says.
pub fn update_screen(tail: &str) -> Option<UpdateScreen> {
    let lines = &filled(tail)[..];
    Agent::all()
        .into_iter()
        .find_map(|agent| crate::agents::adapter(agent).update_screen(lines))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The screen a real phone showed the wrong card for, as it came.
    const TIP: &str = " Bash command
 Tip: auto mode handles these prompts for you — choose \"switch to auto mode\" below
 Create empty second.txt file
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 touch second.txt
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and always allow access to /Users/x/t from this project
   3. Yes, and switch to auto mode · auto mode handles these prompts for you
   4. No

 Esc to cancel · Tab to amend
";

    /// A real 63-column terminal (2026-11-17 phone walk): the tip wraps, and its second
    /// half read as what the command does.
    const WRAPPED_TIP: &str = " Bash command
 Tip: auto mode handles these prompts for you — choose \"switch
 to auto mode\" below
 Create empty guard marker file
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 touch phone-walk-guard.txt
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and always allow access to /private/var/folders/3_/
      987z6jz91l9_t8mpvflf73xm0000gp/T/phone-walk-w2vaqckm
      from this project
   3. Yes, and switch to auto mode · auto mode handles these
      prompts for you
   4. No
 Esc to cancel · Tab to amend
";

    #[test]
    fn a_wrapped_tip_stays_out_of_the_note() {
        let a = approval_ask(WRAPPED_TIP).unwrap();
        assert_eq!(a.kind, "Bash command");
        assert_eq!(a.subject, "touch phone-walk-guard.txt");
        assert_eq!(a.note, "Create empty guard marker file");
        // A note short enough to have fit after the tip is the CLI's own line, not the tip.
        let short = WRAPPED_TIP.replace(" — choose \"switch\n to auto mode\" below", ".");
        assert_eq!(
            approval_ask(&short).unwrap().note,
            "Create empty guard marker file"
        );
    }

    #[test]
    fn the_subject_is_between_the_rules_never_the_tip() {
        let a = approval_ask(TIP).unwrap();
        assert_eq!(a.subject, "touch second.txt");
        assert_eq!(a.kind, "Bash command");
        assert_eq!(a.note, "Create empty second.txt file");
        assert!(!a.truncated);
    }
    #[test]
    fn every_line_of_a_long_command_is_kept() {
        let screen = "\
 Bash command
 Push it
╌╌╌╌╌╌
 git add -A
 git commit -m x
   && git push origin main
╌╌╌╌╌╌
 Do you want to proceed?
 ❯ 1. Yes
   2. No
";
        let a = approval_ask(screen).unwrap();
        assert_eq!(
            a.subject,
            "git add -A\ngit commit -m x\n  && git push origin main"
        );
    }
    #[test]
    fn a_command_cut_off_at_the_top_says_so() {
        let screen =
            " the rest of it\n git push origin main\n╌╌╌╌╌╌\n Do you want to proceed?\n ❯ 1. Yes\n";
        let a = approval_ask(screen).unwrap();
        assert!(a.truncated);
        assert!(a.subject.contains("git push origin main"));
    }
    #[test]
    fn the_old_layout_still_reads_with_and_without_a_box() {
        let boxed = "╭──────╮\n│ Bash command │\n│              │\n│   git push origin main │\n│              │\n│ Do you want to proceed? │\n│ ❯ 1. Yes │\n│   2. No │\n╰──────╯\n";
        let a = approval_ask(boxed).unwrap();
        assert_eq!(
            (a.kind.as_str(), a.subject.as_str()),
            ("Bash command", "git push origin main")
        );
        let plain = "Bash command\n  git push origin main\n  Push the branch\n\nDo you want to proceed?\n> 1. Yes\n  2. No\n";
        let a = approval_ask(plain).unwrap();
        assert_eq!(a.subject, "git push origin main\nPush the branch");
    }
    #[test]
    fn codex_keeps_its_subject_under_the_question() {
        let screen = "• Running touch /tmp/x\n\n  Would you like to run the following command?\n\n  Environment: local\n\n  Reason: Allow it?\n\n  $ touch /tmp/x\n\n› 1. Yes, proceed (y)\n  2. Yes, and don't ask again (p)\n  3. No (esc)\n\n  Press enter to confirm or esc to cancel\n";
        let a = approval_ask(screen).unwrap();
        assert_eq!(a.subject, "touch /tmp/x");
        assert_eq!(a.note, "Allow it?");
        let edit = "  Would you like to make the following edits?\n\n  src/main.rs (+1 -1)\n\n› 1. Yes, proceed (y)\n  2. No (esc)\n";
        let a = approval_ask(edit).unwrap();
        assert_eq!(
            (a.kind.as_str(), a.subject.as_str()),
            ("Edit", "src/main.rs (+1 -1)")
        );
        let dest = "  Would you like to make the following edits?\n\n  Description: Apply proposed file edits\n  Destination: /r/edit.txt\n\n› 1. Yes, proceed (y)\n  2. Yes, and don't ask again for these files (a)\n";
        let a = approval_ask(dest).unwrap();
        assert_eq!(a.subject, "/r/edit.txt");
        assert_eq!(a.note, "Apply proposed file edits");
    }
    #[test]
    fn a_word_between_the_rule_and_the_question_is_not_the_subject() {
        let screen = " Bash command\n Push main\n╌╌╌╌\n git push origin main\n╌╌╌╌\n This command requires approval\n\n Do you want to proceed?\n ❯ 1. Yes\n";
        let a = approval_ask(screen).unwrap();
        assert_eq!(a.subject, "git push origin main");
        assert_eq!(a.note, "Push main\nThis command requires approval");
    }
    /// The screen a real stop stuck on: Codex 0.166 after Ctrl-C.
    const MENU: &str = "\
› Run this: sleep 60

  Task is still running
  Choose what happens to the current task.

› 1. Cancel task        Stop the current task and stay in Codex
  2. Run in background  Exit Codex and leave the task running
  3. Exit               Stop the current task and exit Codex

  enter select · esc back
";
    #[test]
    fn the_cancel_menu_says_where_the_cursor_is() {
        assert_eq!(cancel_menu(MENU), Some(CancelMenu { on_cancel: true }));
        let moved = MENU
            .replace("› 1. Cancel", "  1. Cancel")
            .replace("  3. Exit", "› 3. Exit");
        assert_eq!(cancel_menu(&moved), Some(CancelMenu { on_cancel: false }));
        // Without any one part it is not that menu.
        assert_eq!(cancel_menu(&MENU.replace("enter select", "enter")), None);
        assert_eq!(cancel_menu(&MENU.replace("3. Exit", "3. Quit")), None);
        assert_eq!(
            cancel_menu("• Working (4s • esc to interrupt)\n› Ask Codex\n"),
            None
        );
        // Scrolled up, with the composer back under it.
        let answered = format!("{MENU}\n• a\n• b\n• c\n• d\n• e\n• f\n• g\n• h\n");
        assert_eq!(cancel_menu(&answered), None);
    }
    #[test]
    fn a_trust_prompt_needs_all_its_parts() {
        let fixture = |cli: &str, name: &str| {
            let path = format!(
                "{}/tests/fixtures/screens/{cli}/{name}.txt",
                env!("CARGO_MANIFEST_DIR")
            );
            std::fs::read_to_string(path).unwrap()
        };
        let screen = |cli: &str| fixture(cli, "trust-real");
        let claude = screen("claude");
        let t = trust_screen(&claude).unwrap();
        assert_eq!(t.agent, Agent::Claude);
        assert_eq!(t.folder, "~/t/new-folder");
        assert!(t
            .question
            .starts_with("Quick safety check: Is this a project"));
        assert!(t.question.ends_with("this folder first."), "{}", t.question);
        assert!(!t.on_yes, "it starts on No, exit");
        let moved = claude
            .replace("❯ No, exit", "  No, exit")
            .replace("  Yes, I trust", "❯ Yes, I trust");
        assert!(trust_screen(&moved).unwrap().on_yes);
        // Claude Code 2.1.337 in a worktree of a repository not yet trusted (12-08 RC walk).
        let repo = fixture("claude", "trust-repository-real");
        let t = trust_screen(&repo).unwrap();
        assert_eq!(t.folder, "~/t/repo-worktrees/echo-walk");
        assert!(t.question.contains("this folder first. This folder is part of the repository at: ~/t/repo Saying yes trusts that whole repository"), "{}", t.question);
        assert!(t.question.ends_with("can run commands."), "{}", t.question);
        assert!(!t.on_yes);
        let moved = repo
            .replace("❯ No, exit", "  No, exit")
            .replace("  Yes, I trust", "❯ Yes, I trust");
        let t = trust_screen(&moved).unwrap();
        assert!(
            t.on_yes && t.question.ends_with("can run commands."),
            "{}",
            t.question
        );
        let codex = screen("codex");
        let t = trust_screen(&codex).unwrap();
        assert_eq!(
            (t.agent, t.folder.as_str()),
            (Agent::Codex, "~/t/new-folder")
        );
        assert!(t.question.starts_with("Trust this folder?"));
        assert!(t.question.ends_with("will be saved."), "{}", t.question);
        assert!(t.on_yes);
        // Windows 11, Codex 0.167: the first-run prompt read as 空闲 (11-24 walk).
        let windows = screen("codex").replace("~/t/new-folder", r"C:\Users\x\new");
        let windows = windows
            .replace("Back to Agent Command Center", "Quit")
            .replace(
                "enter continue · esc back",
                "enter continue and create sandbox · esc quit",
            );
        assert_eq!(
            trust_screen(&fixture("codex", "trust-windows-first-run")).map(|t| t.folder),
            Some(r"C:\Users\Administrator\fibo-walk2".to_owned())
        );
        let narrow = windows.replace(" · esc quit", " · esc\n  quit");
        for (name, screen) in [("windows", &windows), ("narrow", &narrow)] {
            let t = trust_screen(screen).unwrap_or_else(|| panic!("{name}: {screen}"));
            assert_eq!(
                (t.agent, t.folder.as_str()),
                (Agent::Codex, r"C:\Users\x\new")
            );
            assert!(t.on_yes);
        }
        assert!(trust_screen(&codex.replace("esc back", "esc cancel")).is_some());

        for broken in [
            codex.replace("esc back", "esc skip"),
            format!("{codex}\n  more\n  lines\n"),
            claude.replace("No, exit", "No"),
            claude.replace("Yes, I trust this folder", "Yes"),
            claude.replace("Accessing workspace:", "Workspace:"),
            codex.replace("Folder access", "Folder"),
            format!("{claude}\n$ ls\n"),
            // Prose in a conversation about the prompt is not the prompt.
            "Trust this folder? is what Codex asks\n› Ask Codex to do anything\n".to_owned(),
        ] {
            assert_eq!(trust_screen(&broken), None, "{broken}");
        }
    }
    /// Codex 0.167+ stops at 「Update available」 when a newer release is out, before any
    /// conversation; it read 空闲 (Windows walk 11-24, Mac too).
    #[test]
    fn codex_update_picker_is_read_and_ordinary_update_talk_is_not() {
        let fixture = |name: &str| {
            let path = format!(
                "{}/tests/fixtures/screens/codex/{name}.txt",
                env!("CARGO_MANIFEST_DIR")
            );
            std::fs::read_to_string(path).unwrap()
        };
        let wide = fixture("update-real");
        // Codex's own 28x12 snapshot (`update_picker_selected_28x12`): the footer wraps.
        let short = "  Update available · 0.0.0\n  → 9.9.9\n  Release notes:\n  https://github.com/opena\n  i/codex/releases/latest\n↑\n  1. Update now (runs `npm install -g @openai/codex`)\n  2. Skip\n› 3. Skip until next version\n\n  enter continue · esc\n  skip\n";
        // 27 columns (v0.1.4 RC1): the question breaks after 「·」 and option 3 wraps too.
        let narrow27 = fixture("update-narrow27-real");
        for screen in [
            wide.as_str(),
            &fixture("update-narrow40-real"),
            &narrow27,
            short,
        ] {
            let u = update_screen(screen).unwrap_or_else(|| panic!("{screen}"));
            assert_eq!(u.agent, Agent::Codex);
            assert!(
                u.question.starts_with("Update available · "),
                "{}",
                u.question
            );
            assert!(u.question.contains(" → "), "{}", u.question);
            assert_eq!(trust_screen(screen), None);
        }
        assert_eq!(
            update_screen(&wide).unwrap().question,
            "Update available · 0.169.0 → 0.172.0"
        );
        assert_eq!(
            update_screen(&narrow27).unwrap().question,
            "Update available · 0.169.0 → 0.172.0"
        );
        for ordinary in [
            // A conversation about updating, with the composer under it.
            "• Update available · 1.2 → 1.3 was printed by npm.\n  1. Update now\n  2. Skip\n  3. Skip until next version\n\n› Ask Codex to do anything\n  enter continue · esc skip to undo\n".to_owned(),
            "• I'll update the README and skip the tests.\n\n› update deps\n".to_owned(),
            // Answered: Codex carried on below it.
            format!("{wide}\n• Working (1s • esc to interrupt)\n› Ask Codex\n"),
            wide.replace("esc skip", "esc back"),
            wide.replace("3. Skip until next version", "3. Never"),
            wide.replace("Update available · ", "Update available: "),
            fixture("trust-real"),
        ] {
            assert_eq!(update_screen(&ordinary), None, "{ordinary}");
        }
    }
    #[test]
    fn no_known_layout_leaves_the_subject_empty() {
        let a = approval_ask("Do you want to proceed?\n❯ 1. Yes\n  2. No\n").unwrap();
        assert_eq!(a.subject, "");
        assert!(approval_ask("$ ls\n").is_none());
    }
}
