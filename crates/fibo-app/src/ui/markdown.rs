//! An Agent's answer as blocks to draw (`view`). Agents write a small part of Markdown, and
//! not always to the letter: a list under 「1.」 is often two spaces in, a line break is meant
//! as one. What is not understood is kept as the words it was written with, never dropped.
use std::ops::Range;

pub mod view;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: bool,
}
/// Words with what stands out in them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    pub text: String,
    pub looks: Vec<(Range<usize>, Look)>,
    /// Where each link leads.
    pub links: Vec<(Range<usize>, String)>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Para(Text),
    Heading(Text),
    /// `from`: the first number of a numbered one.
    List {
        from: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Quote(Vec<Block>),
    Code(String),
    Table {
        head: Vec<Text>,
        rows: Vec<Vec<Text>>,
    },
    Rule,
}

pub fn parse(source: &str) -> Vec<Block> {
    blocks(&source.lines().collect::<Vec<_>>(), 0)
}

/// Deeper than this a quote in a list in a quote is drawn as it is written.
const DEEPEST: usize = 8;

fn indent(line: &str) -> usize {
    line.chars()
        .take_while(|c| c.is_whitespace())
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}
fn without_indent(line: &str, width: usize) -> &str {
    let mut left = width;
    let mut at = 0;
    for c in line.chars() {
        if left == 0 || !c.is_whitespace() {
            break;
        }
        left = left.saturating_sub(if c == '\t' { 4 } else { 1 });
        at += c.len_utf8();
    }
    &line[at..]
}
fn fence(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let length = line.chars().take_while(|c| *c == mark).count();
    // 「```git push``` 说明」 is code in a line, not the start of a block.
    let inline = mark == '`' && line[length..].contains('`');
    (length >= 3 && !inline).then(|| &line[..length])
}
fn heading(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let level = line.chars().take_while(|c| *c == '#').count();
    let rest = &line[level..];
    ((1..=6).contains(&level) && rest.starts_with(' ')).then(|| {
        // `## Words ##` closes what it opened; the one in C# is the word's.
        let words = rest.trim();
        let bare = words.trim_end_matches('#');
        match bare.is_empty() || bare.ends_with(' ') {
            true => bare.trim_end(),
            false => words,
        }
    })
}
fn rule(line: &str) -> bool {
    let line: Vec<char> = line.chars().filter(|c| !c.is_whitespace()).collect();
    line.len() >= 3 && matches!(line[0], '-' | '*' | '_') && line.iter().all(|c| *c == line[0])
}
/// A list item's number, and where its words start.
fn item(line: &str) -> Option<(Option<u64>, usize)> {
    let inset = line.len() - line.trim_start().len();
    let rest = &line[inset..];
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let (number, mark) = match digits {
        0 => (None, rest.starts_with(['-', '*', '+', '•']) && !rule(rest)),
        1..=9 => (
            rest[..digits].parse().ok(),
            rest[digits..].starts_with(['.', ')']),
        ),
        _ => return None,
    };
    let width = match digits {
        0 => rest.chars().next()?.len_utf8(),
        n => n + 1,
    };
    let after = rest.get(width..)?;
    (mark && (after.is_empty() || after.starts_with(' '))).then(|| {
        let spaces = after.bytes().take_while(|b| *b == b' ').count();
        (number, inset + width + spaces.min(4))
    })
}
fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = (line.strip_suffix('|'))
        .filter(|l| !l.ends_with('\\'))
        .unwrap_or(line);
    let (mut out, mut cell, mut code) = (vec![], String::new(), false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => cell.extend(chars.next()),
            '`' => {
                code = !code;
                cell.push(c);
            }
            '|' if !code => out.push(std::mem::take(&mut cell)),
            _ => cell.push(c),
        }
    }
    out.push(cell);
    out.iter().map(|c| c.trim().to_owned()).collect()
}
fn table_rule(line: &str) -> bool {
    line.contains('|')
        && line.contains('-')
        && cells(line).iter().all(|c| {
            let c = c.trim_start_matches(':').trim_end_matches(':');
            !c.is_empty() && c.chars().all(|c| c == '-')
        })
}
fn quoted(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}
/// What ends a paragraph without an empty line.
fn starts_block(lines: &[&str], at: usize) -> bool {
    let line = lines[at];
    fence(line).is_some()
        || heading(line).is_some()
        || rule(line)
        || quoted(line).is_some()
        || item(line).is_some()
        || (line.contains('|') && lines.get(at + 1).is_some_and(|l| table_rule(l)))
}

fn blocks(lines: &[&str], depth: usize) -> Vec<Block> {
    let mut out = vec![];
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        if line.trim().is_empty() {
            at += 1;
        } else if depth > DEEPEST {
            out.push(Block::Para(inline(&lines[at..].join("\n"))));
            break;
        } else if let Some(mark) = fence(line) {
            let inset = indent(line);
            let end = (at + 1..lines.len())
                .find(|i| {
                    lines[*i].trim().starts_with(mark) && lines[*i].trim().len() == mark.len()
                })
                .unwrap_or(lines.len());
            // Beside the mark stands a language. Words there are words.
            let beside = line.trim_start()[mark.len()..].trim();
            let code: Vec<&str> = (Some(beside).filter(|b| !b.is_ascii()).into_iter())
                .chain(lines[at + 1..end].iter().map(|l| without_indent(l, inset)))
                .collect();
            out.push(Block::Code(code.join("\n")));
            at = end + 1;
        } else if let Some(words) = heading(line) {
            out.push(Block::Heading(inline(words)));
            at += 1;
        } else if quoted(line).is_some() {
            let end = (at..lines.len())
                .find(|i| quoted(lines[*i]).is_none())
                .unwrap_or(lines.len());
            let inner: Vec<&str> = lines[at..end].iter().filter_map(|l| quoted(l)).collect();
            out.push(Block::Quote(blocks(&inner, depth + 1)));
            at = end;
        } else if rule(line) {
            out.push(Block::Rule);
            at += 1;
        } else if item(line).is_some() {
            let (list, end) = list(lines, at, depth);
            out.push(list);
            at = end;
        } else if line.contains('|') && lines.get(at + 1).is_some_and(|l| table_rule(l)) {
            let mut head: Vec<Text> = cells(line).iter().map(|c| inline(c)).collect();
            let end = (at + 2..lines.len())
                .find(|i| !lines[*i].contains('|'))
                .unwrap_or(lines.len());
            let mut rows: Vec<Vec<Text>> = (lines[at + 2..end].iter())
                .map(|l| cells(l).iter().map(|c| inline(c)).collect())
                .collect();
            // A cell too many is a column without a name.
            let wide = (rows.iter().map(Vec::len)).fold(head.len(), usize::max);
            (rows.iter_mut().chain([&mut head])).for_each(|r| r.resize(wide, Text::default()));
            out.push(Block::Table { head, rows });
            at = end;
        } else {
            let end = (at + 1..lines.len())
                .find(|i| lines[*i].trim().is_empty() || starts_block(lines, *i))
                .unwrap_or(lines.len());
            let words: Vec<&str> = lines[at..end].iter().map(|l| l.trim()).collect();
            out.push(Block::Para(inline(&words.join("\n"))));
            at = end;
        }
    }
    out
}

fn list(lines: &[&str], start: usize, depth: usize) -> (Block, usize) {
    let (from, _) = item(lines[start]).expect("starts at an item");
    let outer = indent(lines[start]);
    let (mut items, mut at) = (vec![], start);
    while at < lines.len() {
        let Some((number, words)) = item(lines[at]) else {
            break;
        };
        // One further in belongs to the item before; the other kind is another list.
        if indent(lines[at]) < outer || number.is_some() != from.is_some() {
            break;
        }
        // Two spaces in is in, whatever the marker's width.
        let inner = outer + 2;
        let mut own = vec![&lines[at][words..]];
        at += 1;
        while at < lines.len() {
            let line = lines[at];
            if line.trim().is_empty() {
                let goes_on = (lines[at..].iter())
                    .find(|l| !l.trim().is_empty())
                    .is_some_and(|l| indent(l) >= inner);
                if !goes_on {
                    break;
                }
                own.push("");
            } else if indent(line) >= inner {
                own.push(without_indent(line, (words).min(indent(line))));
            } else if starts_block(lines, at) || lines[at - 1].trim().is_empty() {
                break;
            } else {
                own.push(line.trim());
            }
            at += 1;
        }
        items.push(blocks(&own, depth + 1));
        // An empty line between items does not end the list.
        let next = (at..lines.len()).find(|i| !lines[*i].trim().is_empty());
        if let Some(next) = next
            && item(lines[next]).is_some_and(|(n, _)| n.is_some() == from.is_some())
            && indent(lines[next]) >= outer
        {
            at = next;
        }
    }
    (Block::List { from, items }, at)
}

pub fn inline(source: &str) -> Text {
    let mut out = Text::default();
    span(source, Look::default(), &mut out);
    out
}
impl Text {
    fn push(&mut self, words: &str, look: Look) {
        if words.is_empty() {
            return;
        }
        let from = self.text.len();
        self.text.push_str(words);
        if look == Look::default() {
            return;
        }
        match self.looks.last_mut() {
            Some((range, last)) if range.end == from && *last == look => {
                range.end = self.text.len()
            }
            _ => self.looks.push((from..self.text.len(), look)),
        }
    }
    fn link(&mut self, words: &str, to: &str, look: Look) {
        let from = self.text.len();
        span(words, Look { link: true, ..look }, self);
        self.links.push((from..self.text.len(), to.to_owned()));
    }
}

/// Where `mark` closes what it opened at the start of `rest`. Marks are read a run at a time:
/// one that is not as long belongs to what stands inside (`*a **b** c*`), and a run of three
/// closes two at once (`**a *b***`).
fn closes(rest: &str, mark: &str) -> Option<usize> {
    let c = mark.chars().next()?;
    let (mut from, mut inner) = (0, 0);
    while let Some(at) = rest[from..].find(c).map(|i| i + from) {
        let run = rest[at..].chars().take_while(|m| *m == c).count();
        let (before, after) = (
            rest[..at].chars().next_back(),
            rest[at + run..].chars().next(),
        );
        let fits = before.is_some_and(|b| !b.is_whitespace())
            && !(c == '_' && after.is_some_and(char::is_alphanumeric));
        if fits && run == mark.len() {
            return Some(at);
        }
        if fits && inner > 0 && run == inner + mark.len() {
            return Some(at + inner);
        }
        inner = if inner == run { 0 } else { run };
        from = at + run;
    }
    None
}
fn address(rest: &str) -> Option<&str> {
    if !(rest.starts_with("https://") || rest.starts_with("http://")) {
        return None;
    }
    let end = rest
        .find(|c: char| c.is_whitespace() || !c.is_ascii() || matches!(c, '<' | '>' | '"' | '`'))
        .unwrap_or(rest.len());
    // The sentence's own punctuation is not the address's.
    let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '\'']);
    let open = url.contains('(');
    let url = if open { url } else { url.trim_end_matches(')') };
    (url.len() > "https://".len()).then_some(url)
}

fn span(source: &str, look: Look, out: &mut Text) {
    let (mut at, mut plain) = (0, 0);
    let mut before: Option<char> = None;
    while let Some(c) = source[at..].chars().next() {
        let rest = &source[at..];
        let took = match c {
            '\\' => (rest[1..].chars().next())
                .filter(char::is_ascii_punctuation)
                .map(|escaped| {
                    out.push(&source[plain..at], look);
                    out.push(&rest[1..1 + escaped.len_utf8()], look);
                    1 + escaped.len_utf8()
                }),
            '`' => {
                let length = rest.chars().take_while(|c| *c == '`').count();
                let mark = &rest[..length];
                (rest[length..].find(mark)).map(|end| {
                    out.push(&source[plain..at], look);
                    let code = &rest[length..length + end];
                    let trimmed = code.trim();
                    out.push(
                        if trimmed.is_empty() { code } else { trimmed },
                        Look { code: true, ..look },
                    );
                    length * 2 + end
                })
            }
            '*' | '_' | '~' => {
                let word = c == '_' && before.is_some_and(char::is_alphanumeric);
                let marks: &[(&str, Look)] = match c {
                    '*' => &[
                        ("**", Look { bold: true, ..look }),
                        (
                            "*",
                            Look {
                                italic: true,
                                ..look
                            },
                        ),
                    ],
                    '_' => &[
                        ("__", Look { bold: true, ..look }),
                        (
                            "_",
                            Look {
                                italic: true,
                                ..look
                            },
                        ),
                    ],
                    _ => &[(
                        "~~",
                        Look {
                            strike: true,
                            ..look
                        },
                    )],
                };
                (marks.iter().filter(|_| !word))
                    .filter(|(mark, _)| rest.starts_with(mark))
                    .find_map(|(mark, inner)| {
                        let body = &rest[mark.len()..];
                        if body.starts_with(char::is_whitespace) {
                            return None;
                        }
                        let end = closes(body, mark)?;
                        out.push(&source[plain..at], look);
                        span(&body[..end], *inner, out);
                        Some(mark.len() * 2 + end)
                    })
            }
            '[' => (rest.find("](")).and_then(|mid| {
                let end = rest[mid..].find(')')? + mid;
                let (words, to) = (&rest[1..mid], rest[mid + 2..end].trim());
                // `[x](path "title")`. Anything else with a space in it is no address.
                let to = to.split_once(" \"").map_or(to, |(to, _)| to.trim_end());
                if words.contains('\n') || to.is_empty() || to.contains(char::is_whitespace) {
                    return None;
                }
                out.push(&source[plain..at], look);
                out.link(words, to.trim_matches(['<', '>']), look);
                Some(end + 1)
            }),
            'h' if !before.is_some_and(|c| c.is_ascii_alphanumeric()) => address(rest).map(|url| {
                out.push(&source[plain..at], look);
                let from = out.text.len();
                out.push(url, Look { link: true, ..look });
                out.links.push((from..out.text.len(), url.to_owned()));
                url.len()
            }),
            _ => None,
        };
        match took {
            Some(length) => {
                before = source[..at + length].chars().next_back();
                at += length;
                plain = at;
            }
            // A mark that opens nothing is skipped whole: `**` is not two `*`.
            None => {
                let length = match c {
                    '*' | '_' | '~' | '`' => rest.chars().take_while(|m| *m == c).count(),
                    _ => c.len_utf8(),
                };
                before = Some(c);
                at += length;
            }
        }
    }
    out.push(&source[plain..], look);
}

/// The words alone, for copying a passage or a one-line summary.
pub fn words(blocks: &[Block]) -> String {
    let mut out: Vec<String> = vec![];
    for block in blocks {
        match block {
            Block::Para(t) | Block::Heading(t) => out.push(t.text.clone()),
            Block::List { items, .. } => out.extend(items.iter().map(|i| words(i))),
            Block::Quote(inner) => out.push(words(inner)),
            Block::Code(code) => out.push(code.clone()),
            Block::Table { head, rows } => {
                for row in std::iter::once(head).chain(rows) {
                    let cells: Vec<&str> = row.iter().map(|c| c.text.as_str()).collect();
                    out.push(cells.join("  "));
                }
            }
            Block::Rule => {}
        }
    }
    out.join("\n")
}

#[cfg(test)]
#[path = "markdown/tests.rs"]
mod tests;
