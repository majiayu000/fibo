//! What a conversation's log becomes on 总管's page. Most of what its log calls the user's
//! words were typed by a program (a report from an Agent it started, the mailroom's knock),
//! and most of what it says is about what it is going to look at next. So: a program's words
//! are one quiet line, and everything between a question and its answer folds into one.
use crate::ui::markdown::{self, Block};
use fibo_core::model::Agent;
use fibo_core::protocol::{ChatMessage, ChatStop, ChatTools};
use std::collections::HashMap;
use std::sync::Arc;

/// One conversation of 总管's, as far as it is read in.
#[derive(Clone, Debug)]
pub(super) struct Segment {
    pub(super) session: String,
    pub(super) agent: Agent,
    pub(super) name: String,
    pub(super) generation: String,
    pub(super) messages: Vec<ChatMessage>,
    pub(super) stops: Vec<ChatStop>,
    /// Older ones are there to ask for.
    pub(super) more: bool,
    /// What it said, as blocks: one is read once, not each time another arrives.
    pub(super) read: HashMap<i64, Arc<Vec<Block>>>,
}
impl Segment {
    pub(super) fn new(session: &str, agent: Agent, name: String) -> Self {
        Self {
            session: session.to_owned(),
            agent,
            name,
            generation: String::new(),
            messages: vec![],
            stops: vec![],
            more: false,
            read: HashMap::new(),
        }
    }
    pub(super) fn read_new(&mut self) {
        for m in self.messages.iter().filter(|m| !m.user) {
            (self.read.entry(m.seq)).or_insert_with(|| Arc::new(markdown::parse(m.text.trim())));
        }
    }
    fn blocks(&self, m: &ChatMessage) -> Arc<Vec<Block>> {
        (self.read.get(&m.seq).cloned()).unwrap_or_else(|| Arc::new(markdown::parse(m.text.trim())))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Row {
    /// The first thing of a day, by when it was said.
    Day(u64),
    /// Another conversation starts here: it has not read the one above.
    Fresh(String),
    Mine {
        key: String,
        text: String,
    },
    /// Typed by a program.
    Auto {
        key: String,
        tag: String,
        /// Its first line; `whole` is all of it when there is more.
        text: String,
        whole: Option<String>,
        at: u64,
    },
    Turn(Turn),
    /// Sent from here and not in its log yet.
    Sending(super::Outgoing),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Turn {
    pub(super) key: String,
    pub(super) agent: Agent,
    pub(super) name: String,
    pub(super) at: u64,
    pub(super) work: Work,
    /// What it said that is worth reading, the answer last.
    pub(super) said: Vec<Arc<Vec<Block>>>,
    /// The answer as it was written, to copy.
    pub(super) source: String,
    /// The user stopped it here.
    pub(super) stopped: bool,
}
/// What a turn did before it answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Work {
    pub(super) commands: u32,
    pub(super) files: usize,
    pub(super) calls: u32,
    pub(super) took: u64,
    /// What it said on the way.
    pub(super) notes: Vec<String>,
}
impl Work {
    fn add(&mut self, tools: &ChatTools) {
        self.commands += tools.commands;
        self.files += tools.files.len();
        // A host from before `calls` counts only these two.
        self.calls += tools.calls.max(tools.commands + tools.files.len() as u32);
        self.took += tools.took;
    }
    pub(super) fn is_empty(&self) -> bool {
        self.calls == 0 && self.notes.is_empty()
    }
    /// 「运行了 6 条命令，改了 2 个文件」.
    pub(super) fn line(&self) -> String {
        let mut parts = vec![];
        if self.commands > 0 {
            parts.push(t!("运行了 {n} 条命令", n = self.commands));
        }
        if self.files > 0 {
            parts.push(t!("改了 {n} 个文件", n = self.files));
        }
        let rest = self.calls - self.commands.min(self.calls);
        if parts.is_empty() && rest > 0 {
            parts.push(t!("查了 {n} 次", n = rest));
        }
        match parts.is_empty() {
            true => t!("说了说进展").into(),
            false => parts.join(t!("，")),
        }
    }
}

/// Said on the way, this long is worth reading where it stands.
const WORTH_READING: usize = 160;
/// A program's words longer than this may not fit their line.
const LINE: usize = 40;
/// A tag in front of a program's words, 「[收件]」.
const TAG: usize = 8;

/// A message a program typed: what to call it, and what it says in a line. None: the user's.
pub(super) fn typed_by_program(text: &str) -> Option<(String, String)> {
    let text = text.trim_start();
    let first = |text: &str| {
        let line = text.lines().map(str::trim).find(|l| !l.is_empty());
        line.unwrap_or_default().to_owned()
    };
    if let Some(rest) = text.strip_prefix('[') {
        let (tag, rest) = rest.split_once(']')?;
        let fits = (1..=TAG).contains(&tag.chars().count())
            // `[x](y)` is a link and `[1]` or `[ ]` the user's own.
            && !rest.starts_with(['(', ':'])
            && tag.chars().all(char::is_alphabetic);
        return fits.then(|| (tag.to_owned(), first(rest)));
    }
    let rest = text.strip_prefix('<')?;
    let name = rest
        .split(|c: char| !(c.is_ascii_alphabetic() || c == '-'))
        .next()?;
    let (head, body) = rest.split_once('>')?;
    // Agents and what runs them write `<task-notification>`; `<div>` is the user's paste.
    if !(name == "fibo" || name.contains('-')) || !text.contains(&format!("</{name}")) {
        return None;
    }
    if name != "fibo" {
        let body = body.split("</").next().unwrap_or(body);
        return Some((t!("程序").into(), first(body).replace(['<', '>'], " ")));
    }
    let of = |key: &str| {
        let (_, after) = head.split_once(&format!("{key}=\""))?;
        Some(after.split_once('"')?.0.to_owned())
    };
    let agent = of("agent").unwrap_or_default();
    let body = first(body.split("</fibo").next().unwrap_or(body));
    Some((
        t!("回报").into(),
        match body.is_empty() {
            true => agent,
            false => t!("{agent}：{body}", agent, body),
        },
    ))
}

/// Its words without what marks them as a program's.
fn inside(text: &str) -> &str {
    let text = text.trim();
    let (close, body) = match text.strip_prefix('<') {
        Some(rest) => ("</", rest.split_once('>')),
        None => ("", text.split_once(']')),
    };
    let body = body.map_or(text, |(_, body)| body);
    let end = (!close.is_empty()).then(|| body.rfind(close)).flatten();
    body[..end.unwrap_or(body.len())].trim()
}

/// `day`: which local day a moment is in.
pub(super) fn rows(
    segments: &[Segment],
    outgoing: &[super::Outgoing],
    day: impl Fn(u64) -> i64,
) -> Vec<Row> {
    let mut out: Vec<Row> = vec![];
    let mut last_day = None;
    for (i, segment) in segments.iter().enumerate() {
        if i > 0 && !segment.messages.is_empty() && !out.is_empty() {
            out.push(Row::Fresh(segment.session.clone()));
        }
        let mut stops = segment.stops.iter().peekable();
        let mut turn: Option<Turn> = None;
        let close = |turn: &mut Option<Turn>, out: &mut Vec<Row>| {
            out.extend(turn.take().map(Row::Turn));
        };
        for m in &segment.messages {
            while let Some(stop) = stops.next_if(|s| s.seq < m.seq) {
                stopped(&mut turn, segment, stop);
                close(&mut turn, &mut out);
            }
            if last_day.replace(day(m.at)) != Some(day(m.at)) {
                close(&mut turn, &mut out);
                out.push(Row::Day(m.at));
            }
            let key = format!("{}-{}", segment.session, m.seq);
            if m.user {
                close(&mut turn, &mut out);
                out.push(match typed_by_program(&m.text) {
                    Some((tag, text)) => {
                        let all = inside(&m.text);
                        Row::Auto {
                            key,
                            tag,
                            whole: (all.lines().count() > 1 || all.chars().count() > LINE)
                                .then(|| all.to_owned()),
                            text,
                            at: m.at,
                        }
                    }
                    None => Row::Mine {
                        key,
                        text: m.text.trim().to_owned(),
                    },
                });
                continue;
            }
            let turn = turn.get_or_insert_with(|| blank(segment, key, m.at));
            // What came before this was said on the way to it.
            if !turn.source.is_empty() && turn.source.chars().count() <= WORTH_READING {
                turn.said.pop();
                turn.work.notes.push(std::mem::take(&mut turn.source));
            }
            if let Some(tools) = &m.tools {
                turn.work.add(tools);
            }
            turn.source = m.text.trim().to_owned();
            turn.said.push(segment.blocks(m));
        }
        for stop in stops {
            stopped(&mut turn, segment, stop);
            close(&mut turn, &mut out);
        }
        close(&mut turn, &mut out);
    }
    out.extend(outgoing.iter().cloned().map(Row::Sending));
    out
}
fn blank(segment: &Segment, key: String, at: u64) -> Turn {
    Turn {
        key,
        agent: segment.agent,
        name: segment.name.clone(),
        at,
        work: Work::default(),
        said: vec![],
        source: String::new(),
        stopped: false,
    }
}
fn stopped(turn: &mut Option<Turn>, segment: &Segment, stop: &ChatStop) {
    let key = format!("{}-{}", segment.session, stop.seq);
    let turn = turn.get_or_insert_with(|| blank(segment, key, stop.at));
    turn.work.add(&stop.tools);
    turn.stopped = true;
}

/// What of the list changed between two drawings: the rows in `.0` are replaced by `.1` new
/// ones, so what the user scrolled to stays where it is.
pub(super) fn changed(old: &[Row], new: &[Row]) -> Option<(std::ops::Range<usize>, usize)> {
    let front = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if front == old.len() && front == new.len() {
        return None;
    }
    let most = old.len().min(new.len()) - front;
    let back = (old.iter().rev().zip(new.iter().rev()))
        .take(most)
        .take_while(|(a, b)| a == b)
        .count();
    Some((front..old.len() - back, new.len() - front - back))
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
