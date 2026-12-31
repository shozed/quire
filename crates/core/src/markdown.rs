//! Blocks to Markdown and back without loss. What Markdown cannot say goes in an HTML comment
//! at the end of a block's first line, which other apps hide.
//!
//! `patch` changes only the lines of blocks that did change, so that a file written in another
//! app keeps the look its maker gave it.

use serde_json::{Map, Value};

use crate::block::{Block, BlockKind, Table, normalize, ordinal, subtree, written};
use crate::text::{Color, RichText, Style};

const STEP: &str = "    ";
const COLUMNS: &str = "<!--columns-->";
const COLUMNS_END: &str = "<!--/columns-->";
/// What a comment starts with.
const COMMENT: &str = "<!--";
/// An empty line where the space between two blocks cannot say that there is one.
const EMPTY: &str = "<!--{}-->";

/// The width of a page in Obsidian, which gives the width of a picture in pixels.
const PAGE_WIDTH: f32 = 700.;

/// The kinds of callout Obsidian has, and what stands for them here.
const CALLOUTS: [(&str, &str); 13] = [
    ("tip", "💡"),
    ("info", "ℹ️"),
    ("success", "✅"),
    ("warning", "⚠️"),
    ("danger", "❗️"),
    ("question", "❓"),
    ("note", "📝"),
    ("abstract", "📋"),
    ("todo", "☑️"),
    ("failure", "❌"),
    ("bug", "🐞"),
    ("example", "🧪"),
    ("quote", "💬"),
];

/// The picture to show beside a callout. One made in Obsidian has a name for an icon, perhaps
/// with a sign after it that says whether it folds.
pub fn callout_icon(icon: &str) -> &str {
    let name = icon.trim_end_matches(['\n', '+', '-']);
    if !name.is_ascii() {
        return name;
    }
    let name = name.split('|').next().unwrap_or(name).trim().to_lowercase();
    let name = match name.as_str() {
        "hint" | "important" => "tip",
        "summary" | "tldr" => "abstract",
        "check" | "done" => "success",
        "help" | "faq" => "question",
        "caution" | "attention" => "warning",
        "fail" | "missing" => "failure",
        "error" => "danger",
        "cite" => "quote",
        name => name,
    };
    let known = CALLOUTS.iter().find(|(known, _)| *known == name);
    known.map_or("📝", |(_, icon)| icon)
}

// ---------------------------------------------------------------- writing

pub fn write(blocks: &[Block]) -> String {
    let mut out = String::new();
    // The indents of the column lists being written: what they hold is not indented for them.
    let mut columns: Vec<usize> = Vec::new();
    let mut previous: Option<&Block> = None;
    for (index, block) in blocks.iter().enumerate() {
        while columns.last().is_some_and(|&indent| block.indent <= indent) {
            let indent = columns.pop().unwrap_or(0);
            let indent = indent.saturating_sub(2 * columns.len());
            out.push_str(&format!("\n{}{COLUMNS_END}\n", STEP.repeat(indent)));
        }
        let tight = previous.is_some_and(|previous| is_tight(previous, block));
        if index > 0 && !tight {
            out.push('\n');
        }
        let prefix = STEP.repeat(block.indent.saturating_sub(2 * columns.len()));
        if let BlockKind::Column { share } = block.kind {
            // One level in, which its list's own two levels already allow for.
            let prefix = STEP.repeat((block.indent + 1).saturating_sub(2 * columns.len()));
            out.push_str(&format!("{prefix}<!--column {share}-->\n"));
        } else {
            for line in lines_of(blocks, index) {
                if !line.is_empty() {
                    out.push_str(&prefix);
                    out.push_str(&line);
                }
                out.push('\n');
            }
        }
        if block.kind == BlockKind::Columns {
            columns.push(block.indent);
        }
        previous = Some(block);
    }
    while let Some(indent) = columns.pop() {
        let indent = indent.saturating_sub(2 * columns.len());
        out.push_str(&format!("\n{}{COLUMNS_END}\n", STEP.repeat(indent)));
    }
    out
}

/// Whether a block is an empty line and no more than that.
fn is_empty(block: &Block) -> bool {
    block.kind == BlockKind::Paragraph
        && block.text.is_empty()
        && block.color.is_none()
        && block.background.is_none()
}

/// Whether the empty line at `index` can be one in the file as well: together with the space around it
/// that makes three, which is how it is known. It is read as being as deep as what comes after it.
fn is_space(blocks: &[Block], index: usize) -> bool {
    let filled = |block: &&Block| !is_empty(block);
    let above = blocks[..index].iter().rev().find(filled);
    let run = index - blocks[..index].iter().rev().take_while(|block| is_empty(block)).count();
    let below = blocks[index..].iter().find(filled);
    is_empty(&blocks[index])
        && above.is_some_and(|above| !above.kind.is_layout())
        && below.is_some_and(|below| {
            let mut run = blocks[run..].iter().take_while(|block| is_empty(block));
            !below.kind.is_layout() && run.all(|block| block.indent == below.indent)
        })
}

/// Whether nothing is left between a block and the one before it.
fn is_tight(previous: &Block, block: &Block) -> bool {
    block.kind.is_list() && (previous.kind.is_list() || previous.indent < block.indent)
}

/// `old` changed to hold `blocks`. The lines of blocks it already holds stay as they are.
pub fn patch(old: &str, blocks: &[Block]) -> String {
    renew(old, blocks, false)
}

/// With `tags`, even if nothing is changed but how older versions wrote an empty line.
fn renew(old: &str, blocks: &[Block], tags: bool) -> String {
    let (mut before, starts) = parse(old);
    let count = before.len();
    normalize(&mut before);
    let alike = |a: &Block, b: &Block| {
        // What is shown for another page is its title now, whatever the file says.
        let titled = matches!(a.kind, BlockKind::Page { .. } | BlockKind::Database { .. });
        a.same_as(b)
            || (titled
                && a.kind == b.kind
                && (a.indent, a.color, a.background) == (b.indent, b.color, b.background))
    };
    let same =
        |a: &[Block], b: &[Block]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| alike(a, b));
    if same(&before, blocks) && !tags {
        return old.to_owned();
    }
    let layout = |blocks: &[Block]| blocks.iter().any(|block| block.kind.is_layout());
    if count == 0 || blocks.is_empty() || layout(&before) || layout(blocks) || before.len() != count
    {
        return write(blocks);
    }
    let patch = Patch {
        lines: old.split_inclusive('\n').collect(),
        origins: matches(&before, blocks, alike),
        before: &before,
        starts: &starts,
        blocks,
    };
    [true, false]
        .into_iter()
        .map(|keep| patch.write(keep))
        .find(|new| same(&read(new), blocks))
        .unwrap_or_else(|| write(blocks))
}

/// For each block now, the one of before that it is: the longest run of them in order.
fn matches(
    before: &[Block],
    after: &[Block],
    alike: impl Fn(&Block, &Block) -> bool,
) -> Vec<Option<usize>> {
    /// Beyond this many comparisons only the two ends are looked at.
    const MOST: usize = 1_000_000;
    let mut out = vec![None; after.len()];
    let head = before
        .iter()
        .zip(after)
        .take_while(|(a, b)| alike(a, b))
        .count();
    let ends = before.iter().rev().zip(after.iter().rev());
    let tail = ends
        .take(before.len().min(after.len()) - head)
        .take_while(|(a, b)| alike(a, b))
        .count();
    for (index, origin) in out[..head].iter_mut().enumerate() {
        *origin = Some(index);
    }
    let rest = (before.len() - tail, after.len() - tail);
    for index in 0..tail {
        out[rest.1 + index] = Some(rest.0 + index);
    }
    let (old, new) = (&before[head..rest.0], &after[head..rest.1]);
    if old.len() * new.len() > MOST {
        return out;
    }
    let width = new.len() + 1;
    let mut longest = vec![0u32; (old.len() + 1) * width];
    for (a, old) in old.iter().enumerate().rev() {
        for (b, new) in new.iter().enumerate().rev() {
            longest[a * width + b] = if alike(old, new) {
                longest[(a + 1) * width + b + 1] + 1
            } else {
                longest[(a + 1) * width + b].max(longest[a * width + b + 1])
            };
        }
    }
    let (mut a, mut b) = (0, 0);
    while a < old.len() && b < new.len() {
        if alike(&old[a], &new[b]) {
            out[head + b] = Some(head + a);
            (a, b) = (a + 1, b + 1);
        } else if longest[(a + 1) * width + b] >= longest[a * width + b + 1] {
            a += 1;
        } else {
            b += 1;
        }
    }
    out
}

struct Patch<'a> {
    lines: Vec<&'a str>,
    before: &'a [Block],
    starts: &'a [usize],
    blocks: &'a [Block],
    /// Which block of before each one is, if it has not changed.
    origins: Vec<Option<usize>>,
}

impl Patch<'_> {
    /// A block's lines as they were, and the empty ones after it.
    fn old(&self, index: usize) -> (String, String) {
        let end = self
            .starts
            .get(index + 1)
            .copied()
            .unwrap_or(self.lines.len());
        let lines = &self.lines[self.starts[index]..end];
        let filled = lines
            .iter()
            .rposition(|line| !line.trim().is_empty())
            .map_or(0, |at| at + 1);
        let body = lines[..filled].concat();
        let text = body.trim_end_matches(['\n', '\r']);
        (
            text.to_owned(),
            body[text.len()..].to_owned() + &lines[filled..].concat(),
        )
    }

    /// The space that a new block at a level starts with, as its neighbours do.
    fn inset(&self, index: usize, level: usize) -> String {
        if level == 0 {
            return String::new();
        }
        let above = self.origins[..index].iter().rev().flatten();
        let near = above.chain(self.origins[index..].iter().flatten()).copied();
        let space = |index: usize| {
            let line = self.lines[self.starts[index]];
            line[..line.len() - line.trim_start().len()].to_owned()
        };
        let found = { near }.find(|&index| {
            self.before[index].indent == level && !self.lines[self.starts[index]].trim().is_empty()
        });
        found.map(space).unwrap_or_else(|| {
            let tabs = self.lines.iter().any(|line| line.starts_with('\t'));
            self.inset(index, level - 1) + if tabs { "\t" } else { STEP }
        })
    }

    fn text(&self, index: usize) -> String {
        let block = &self.blocks[index];
        let origin = self.origins[index].filter(|_| !is_empty(block));
        let Some(origin) = origin else {
            let inset = self.inset(index, block.indent);
            let mut out = String::new();
            for (at, line) in lines_of(self.blocks, index).into_iter().enumerate() {
                if at > 0 {
                    out.push('\n');
                }
                if !line.is_empty() {
                    out.push_str(&inset);
                    out.push_str(&line);
                }
            }
            return out;
        };
        let text = self.old(origin).0;
        if block.kind == BlockKind::Numbered {
            // The list may have grown above it. One numbered in some other way stays so.
            let (was, is) = (ordinal(self.before, origin), ordinal(self.blocks, index));
            let start = text.len() - text.trim_start().len();
            if let Some(rest) = text[start..].strip_prefix(&was.to_string())
                && rest.starts_with(['.', ')'])
            {
                return format!("{}{is}{rest}", &text[..start]);
            }
        }
        text
    }

    /// With `keep`, the space around what changed stays as it was too.
    fn write(&self, keep: bool) -> String {
        let last = self.blocks.len() - 1;
        let mut out = self.lines[..self.starts[0]].concat();
        for index in 0..=last {
            out.push_str(&self.text(index));
            let origin = self.origins[index];
            if index == last {
                let end = self.old(self.before.len() - 1).1;
                out.push_str(if origin.is_some() || keep { &end } else { "\n" });
                break;
            }
            let next = self.origins[index + 1];
            // An empty line is known by the space around it, so that has to be right.
            let mut both = [index, index + 1].into_iter();
            if both.any(|at| {
                let was = self.origins[at].map(|origin| self.old(origin).0);
                is_empty(&self.blocks[at]) && was.is_none_or(|was| was != self.text(at))
            }) {
                out.push_str("\n\n");
                continue;
            }
            let after =
                |origin: usize| (origin + 1 < self.before.len()).then(|| self.old(origin).1);
            if let (Some(this), Some(next)) = (origin, next)
                && this + 1 == next
            {
                out.push_str(&self.old(this).1);
                continue;
            }
            let tight = is_tight(&self.blocks[index], &self.blocks[index + 1]);
            let same_count = self.before.len() == self.blocks.len();
            let old = next
                .and_then(|next| next.checked_sub(1))
                .or(origin.filter(|_| !tight))
                .or((same_count && !tight).then_some(index))
                .and_then(after)
                .filter(|_| keep);
            let usual = if tight { "\n" } else { "\n\n" };
            out.push_str(old.as_deref().unwrap_or(usual));
        }
        out
    }
}

fn lines_of(blocks: &[Block], index: usize) -> Vec<String> {
    let block = &blocks[index];
    let mut extra = Map::new();
    if let Some(color) = block.color {
        extra.insert("color".into(), color.name().into());
    }
    if let Some(color) = block.background {
        extra.insert("background".into(), color.name().into());
    }
    let text = guard_edges(&write_inline(&block.text));
    let mut rest = Vec::new();
    let first = match &block.kind {
        BlockKind::Paragraph if block.text.is_empty() => {
            let plain = is_empty(block) && !is_space(blocks, index);
            if plain { EMPTY.into() } else { String::new() }
        }
        BlockKind::Paragraph => {
            rest = flow(&block.text);
            guard(&rest.remove(0))
        }
        BlockKind::Heading { level, toggle } => {
            if let Some(open) = toggle {
                extra.insert("toggle".into(), (*open).into());
            }
            format!("{} {text}", "#".repeat((*level).clamp(1, 6) as usize))
        }
        BlockKind::Bullet
        | BlockKind::Numbered
        | BlockKind::Todo { .. }
        | BlockKind::Toggle { .. } => {
            let mark = match &block.kind {
                BlockKind::Numbered => format!("{}.", ordinal(blocks, index)),
                BlockKind::Todo { checked: true } => "- [x]".into(),
                BlockKind::Todo { .. } => "- [ ]".into(),
                _ => "-".into(),
            };
            if let BlockKind::Toggle { open } = block.kind {
                extra.insert("toggle".into(), open.into());
            }
            let mut lines = flow(&block.text).into_iter();
            let mut first = lines.next().unwrap_or_default();
            // `- [/] half done` is a to-do as well in Obsidian.
            if let Some(state) = first
                .strip_prefix("\\[")
                .and_then(|rest| rest.chars().next())
                && !matches!(state, ' ' | 'x' | 'X' | '\\')
                && first[2 + state.len_utf8()..].starts_with("\\] ")
            {
                first = format!("[{state}]{}", &first[4 + state.len_utf8()..]);
            }
            let inset = " ".repeat(if mark.starts_with('-') {
                2
            } else {
                mark.len() + 1
            });
            rest.extend(lines.map(|line| format!("{inset}{line}")));
            format!("{mark} {first}")
        }
        BlockKind::Quote => {
            let mut lines = quoted(&block.text);
            let first = lines.remove(0);
            rest = lines;
            format!("> {first}")
        }
        BlockKind::Callout { icon } => {
            let (icon, untitled) = match icon.strip_suffix('\n') {
                Some(icon) => (icon, true),
                None => (icon.as_str(), false),
            };
            let (icon, fold) = match icon.strip_suffix(['+', '-']) {
                Some(name) => (name, &icon[name.len()..]),
                None => (icon, ""),
            };
            let name = CALLOUTS.iter().find(|(_, known)| *known == icon);
            let head = format!("> [!{}]{fold}", name.map_or(icon, |(name, _)| name));
            let mut lines = quoted(&block.text);
            let first = lines.remove(0);
            if untitled {
                rest = vec![format!("> {first}").trim_end().to_owned()];
                rest.extend(lines);
                head
            } else {
                rest = lines;
                // An empty title would leave the next line to be the start.
                let first = if first.is_empty() && !rest.is_empty() {
                    "<br>"
                } else {
                    &first
                };
                let first = match first {
                    "<br>" => format!("<br>{}", rest.remove(0).trim_start_matches(['>', ' '])),
                    first => first.to_owned(),
                };
                format!("{head} {first}").trim_end().to_owned()
            }
        }
        BlockKind::Code { language } => {
            let body = block.text.as_str();
            let fence = fence_for(body);
            rest.extend(body.split('\n').map(str::to_owned));
            rest.push(fence.clone());
            format!("{fence}{language}")
        }
        BlockKind::Equation => {
            rest.extend(block.text.as_str().split('\n').map(str::to_owned));
            rest.push("$$".into());
            "$$".into()
        }
        BlockKind::Divider => "---".into(),
        BlockKind::Image { source, width } => {
            let label = match (width, split_size(&text).1) {
                (Some(width), _) => format!("{text}|{}", (width * PAGE_WIDTH).round()),
                // A caption that ends as if in a size.
                (None, Some(_)) => {
                    let at = text.rfind('|').unwrap_or_default();
                    format!("{}\\{}", &text[..at], &text[at..])
                }
                (None, None) => text,
            };
            format!("![{label}]({})", write_target(source))
        }
        BlockKind::File { source } => {
            extra.insert("file".into(), true.into());
            format!("[{text}]({})", write_target(source))
        }
        BlockKind::Bookmark { url, description } => {
            extra.insert("bookmark".into(), description.clone().into());
            format!("[{text}]({})", write_target(url))
        }
        BlockKind::Page { id } => {
            extra.insert("page".into(), true.into());
            format!("[{text}](page:{id})")
        }
        BlockKind::Database { id, view } => {
            extra.insert(
                "database".into(),
                view.clone().map_or(Value::Null, Value::from),
            );
            format!("[{text}](page:{id})")
        }
        BlockKind::Table(table) => {
            if !table.header_row {
                extra.insert("header_row".into(), false.into());
            }
            if table.header_column {
                extra.insert("header_column".into(), true.into());
            }
            if !table.widths.is_empty() {
                // As text, for which 33.3 is just that.
                let widths = table
                    .widths
                    .iter()
                    .map(|width| width.to_string().parse::<f64>().unwrap_or(0.));
                extra.insert("widths".into(), widths.collect::<Vec<f64>>().into());
            }
            let mut rows = table.rows.iter().map(|row| {
                let cells: Vec<_> = row
                    .iter()
                    .map(|cell| write_inline(cell).replace('|', "\\|"))
                    .collect();
                format!("| {} |", cells.join(" | "))
            });
            let first = rows.next().unwrap_or_default();
            rest.push(format!("|{}", " --- |".repeat(table.columns())));
            rest.extend(rows);
            first
        }
        BlockKind::Contents => "[TOC]".into(),
        BlockKind::Columns => COLUMNS.into(),
        BlockKind::Column { .. } => String::new(),
    };
    let first = if extra.is_empty() {
        first
    } else {
        // `--` may not appear inside a comment; JSON lets it be escaped.
        let extra = Value::Object(extra).to_string().replace("--", "-\\u002d");
        format!("{first} <!--{extra}-->").trim_start().to_owned()
    };
    let mut lines = vec![first];
    lines.extend(rest);
    lines
}

/// The lines a text is written on, all of them read as one text again.
fn flow(text: &RichText) -> Vec<String> {
    let mut parts = Vec::new();
    let mut start = 0;
    let whole = text.as_str();
    for (end, _) in whole.match_indices('\n').chain([(whole.len(), "")]) {
        parts.push((&whole[start..end], write_inline(&text.slice(start..end))));
        start = (end + 1).min(whole.len());
    }
    let mut out = String::new();
    for (index, (text, line)) in parts.iter().enumerate() {
        if index > 0 {
            let before = parts[index - 1].0;
            let edges = [before.chars().next_back(), text.chars().next()];
            let apart = edges.iter().all(|c| c.is_some_and(|c| !c.is_whitespace()));
            out.push_str(if apart { "\n" } else { "<br>" });
        }
        if index > 0 && out.ends_with('\n') {
            // A comment would no longer be of this text. At its start it is one, and stays so.
            if line.starts_with(COMMENT) {
                out.push('\\');
            }
            out.push_str(&guard(line));
        } else {
            out.push_str(line);
        }
    }
    guard_edges(&out).split('\n').map(str::to_owned).collect()
}

/// The lines of a text in a quote, where a line may be empty.
fn quoted(text: &RichText) -> Vec<String> {
    let mut lines = Vec::new();
    let mut start = 0;
    let whole = text.as_str();
    for (end, _) in whole.match_indices('\n').chain([(whole.len(), "")]) {
        let line = guard_edges(&write_inline(&text.slice(start..end)));
        lines.push(if lines.is_empty() {
            line
        } else {
            format!("> {line}").trim_end().to_owned()
        });
        start = (end + 1).min(whole.len());
    }
    lines
}

/// Whether `label` is a picture's size in pixels: `300` or `300x200`.
pub(crate) fn is_size(label: &str) -> bool {
    let number = |text: &str| {
        (1..=5).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    match label.split_once('x') {
        Some((width, height)) => number(width) && number(height),
        None => number(label),
    }
}

/// A picture's caption and its width.
fn split_size(label: &str) -> (&str, Option<f32>) {
    let split = label.rsplit_once('|').and_then(|(text, size)| {
        let slashes = text.bytes().rev().take_while(|&byte| byte == b'\\').count();
        let width = size.split('x').next()?.parse().ok()?;
        (is_size(size) && slashes % 2 == 0).then_some((text, Some(width)))
    });
    split.unwrap_or((label, None))
}

fn fence_for(body: &str) -> String {
    let longest = body
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    "`".repeat(longest.max(2) + 1)
}

/// Keeps a line that looks like another block from being read as one.
fn guard(text: &str) -> String {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let other = || classify(text, &Map::new()).is_some();
    match text.as_bytes().first() {
        Some(b'0'..=b'9') if other() => format!("{}\\{}", &text[..digits], &text[digits..]),
        Some(b'>' | b'|') => format!("\\{text}"),
        Some(b'!') if text.starts_with("![") => format!("\\{text}"),
        Some(b'#' | b'-' | b'+') if other() => format!("\\{text}"),
        // A line of these under another makes that one a heading.
        Some(b'=') if text.bytes().all(|byte| byte == b'=') => format!("\\{text}"),
        _ => text.to_owned(),
    }
}

/// Space at either end of a line would be trimmed, or read as nesting.
fn guard_edges(text: &str) -> String {
    let entity =
        |space: &str| -> String { space.chars().map(|c| format!("&#{};", c as u32)).collect() };
    let body = text.trim_start();
    let start = &text[..text.len() - body.len()];
    let core = body.trim_end();
    let end = &body[core.len()..];
    format!("{}{core}{}", entity(start), entity(end))
}

pub(crate) fn write_target(target: &str) -> String {
    let mut out = String::with_capacity(target.len());
    for c in target.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '%' => out.push_str("%25"),
            '\n' => out.push_str("%0A"),
            _ => out.push(c),
        }
    }
    out
}

/// Undoes every escape in a path, as another app may have written it.
pub(crate) fn percent_decode(target: &str) -> String {
    let bytes = target.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| target.get(at + 1..at + 3))
            .flatten();
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(code) => {
                out.push(code);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| target.to_owned())
}

pub(crate) fn read_target(target: &str) -> String {
    let bytes = target.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| target.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        // Only what `write_target` encodes: a web address keeps its own escapes.
        match code {
            Some(code @ (b' ' | b'(' | b')' | b'%' | b'\n')) => {
                out.push(code);
                at += 3;
            }
            _ => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| target.to_owned())
}

/// Takes away what older versions wrote for empty lines and for space after a text.
pub(crate) fn tidy(body: &mut String) {
    if body.contains("&#") || body.contains("<br>") {
        *body = renew(body, &written(&read(body)), true);
    }
}

/// `body` as other apps and websites can take it. A line that ends within a title or a cell is a `<br>` in
/// a file of Quire's, which some of them show and others stumble over.
pub fn portable(body: &str) -> String {
    if !body.contains("<br") && !body.contains(COMMENT) {
        return body.to_owned();
    }
    let mut blocks = read(body);
    for block in &mut blocks {
        // Only these can go on in another line.
        let holds = matches!(
            block.kind,
            BlockKind::Paragraph
                | BlockKind::Bullet
                | BlockKind::Numbered
                | BlockKind::Todo { .. }
                | BlockKind::Toggle { .. }
                | BlockKind::Quote
                | BlockKind::Callout { .. }
        );
        match &mut block.kind {
            BlockKind::Table(table) => {
                let cells = table.rows.iter_mut().flatten();
                cells.for_each(|cell| *cell = without_breaks(cell, " "));
            }
            kind if kind.is_verbatim() => {}
            _ => block.text = without_breaks(&block.text, if holds { "\n" } else { " " }),
        }
    }
    let odd = |blocks: &[Block], at: usize| {
        let block = &blocks[at];
        block.kind == BlockKind::Paragraph && block.text.is_empty() && !is_space(blocks, at)
    };
    while let Some(at) = (0..blocks.len()).find(|&at| odd(&blocks, at)) {
        // What was below it is now where it was.
        for below in subtree(&blocks, at) {
            blocks[below].indent = blocks[below].indent.saturating_sub(1);
        }
        blocks.remove(at);
    }
    normalize(&mut blocks);
    renew(body, &blocks, true)
}

/// A text of which no line is empty, with `between` where one ends.
fn without_breaks(text: &RichText, between: &str) -> RichText {
    let whole = text.as_str();
    if !whole.contains('\n') {
        return text.clone();
    }
    let mut out = RichText::new();
    let mut start = 0;
    for line in whole.split('\n') {
        let from = start + line.len() - line.trim_start().len();
        let to = start + line.trim_end().len();
        start += line.len() + 1;
        if from < to {
            if !out.is_empty() {
                out.push_str(between, Style::default());
            }
            out.push(&text.slice(from..to));
        }
    }
    out
}

pub fn write_inline(text: &RichText) -> String {
    let mut out = String::new();
    wrap(&pieces(text), 0, &mut out);
    out
}

/// The runs of a text, with the space at their ends apart. Other apps only read emphasis that
/// touches its words, so such space is emphasized only between two words that both are.
fn pieces(text: &RichText) -> Vec<(&str, Style)> {
    let mut pieces: Vec<(&str, Style)> = Vec::new();
    for (range, style) in text.ranges() {
        let run = &text.as_str()[range];
        if style.code || style.math {
            pieces.push((run, style.clone()));
            continue;
        }
        let start = run.len() - run.trim_start().len();
        let end = run.trim_end().len().max(start);
        let parts = [&run[..start], &run[start..end], &run[end..]];
        let parts = parts.into_iter().filter(|part| !part.is_empty());
        pieces.extend(parts.map(|part| (part, style.clone())));
    }
    let is_space =
        |(text, style): &(&str, Style)| text.trim().is_empty() && !style.code && !style.math;
    let outer = |style: &Style| {
        (
            style.link.clone(),
            style.color,
            style.background,
            style.underline,
        )
    };
    let words = pieces.clone();
    for (index, piece) in pieces.iter_mut().enumerate() {
        if !is_space(piece) {
            continue;
        }
        // A word past the edge of a link or colour is no neighbour: emphasis stops there.
        let near = |word: Option<&(&str, Style)>| {
            word.filter(|word| !is_space(word) && outer(&word.1) == outer(&piece.1))
                .map(|word| word.1.clone())
                .unwrap_or_default()
        };
        let before = near(words[..index].last());
        let after = near(words.get(index + 1));
        let style = &mut piece.1;
        style.bold &= before.bold && after.bold;
        style.italic &= before.italic && after.italic;
        style.strike &= before.strike && after.strike;
    }
    pieces
}

/// Where among the marks below the background is.
const HIGHLIGHT: usize = 2;

/// Whether `==` can stand around a text: it must touch the words, and not be met inside.
fn can_highlight(pieces: &[(&str, Style)]) -> bool {
    let text: String = pieces.iter().map(|(text, _)| *text).collect();
    let edges = [text.chars().next(), text.chars().next_back()];
    !text.contains(['=', '\n']) && edges.iter().all(|c| c.is_some_and(|c| !c.is_whitespace()))
}

/// Nests the marks that need a closing tag, outermost first, then writes the emphasis inside.
fn wrap(pieces: &[(&str, Style)], depth: usize, out: &mut String) {
    type Tag = fn(&Style) -> Option<(String, String)>;
    const TAGS: [Tag; 4] = [
        |style| {
            let target = write_target(style.link.as_ref()?);
            Some(("[".into(), format!("]({target})")))
        },
        |style| {
            let name = style.color?.name();
            Some((format!("<span data-color=\"{name}\">"), "</span>".into()))
        },
        |style| {
            let name = style.background?.name();
            Some((format!("<mark data-color=\"{name}\">"), "</mark>".into()))
        },
        |style| style.underline.then(|| ("<u>".into(), "</u>".into())),
    ];
    let Some(tag) = TAGS.get(depth) else {
        return emphasize(pieces, out);
    };
    let mut start = 0;
    while start < pieces.len() {
        let mut marks = tag(&pieces[start].1);
        let end = pieces[start..]
            .iter()
            .position(|(_, style)| tag(style) != marks)
            .map_or(pieces.len(), |offset| start + offset);
        if pieces[start].1.background == Some(Color::Yellow)
            && depth == HIGHLIGHT
            && can_highlight(&pieces[start..end])
        {
            marks = Some(("==".into(), "==".into()));
        }
        if let Some((open, _)) = &marks {
            out.push_str(open);
        }
        wrap(&pieces[start..end], depth + 1, out);
        if let Some((_, close)) = &marks {
            out.push_str(close);
        }
        start = end;
    }
}

fn emphasize(pieces: &[(&str, Style)], out: &mut String) {
    let marks = |style: &Style| {
        [
            (style.strike, "~~"),
            (style.bold, "**"),
            (style.italic, "*"),
        ]
    };
    let mut open = [false; 3];
    for (text, style) in pieces {
        turn(&mut open, marks(style), out);
        if style.math {
            out.push_str(&format!("${text}$"));
        } else if style.code {
            out.push_str(&code_span(text));
        } else {
            escape(text, out);
        }
    }
    turn(&mut open, marks(&Style::default()), out);
}

fn turn(open: &mut [bool; 3], wanted: [(bool, &str); 3], out: &mut String) {
    for (index, (on, mark)) in wanted.iter().enumerate().rev() {
        if open[index] && !on {
            out.push_str(mark);
            open[index] = false;
        }
    }
    for (index, (on, mark)) in wanted.iter().enumerate() {
        if *on && !open[index] {
            out.push_str(mark);
            open[index] = true;
        }
    }
}

fn code_span(text: &str) -> String {
    let text = text.replace('\n', " ");
    // Reading takes one space off each end, unless there is nothing but space.
    let padded = text.starts_with(' ') && text.ends_with(' ') && !text.trim().is_empty();
    if text.contains('`') || padded {
        let fence = "`".repeat(
            1 + text
                .split(|c| c != '`')
                .map(str::len)
                .max()
                .unwrap_or_default(),
        );
        format!("{fence} {text} {fence}")
    } else {
        format!("`{text}`")
    }
}

fn escape(text: &str, out: &mut String) {
    let mut before: Option<char> = None;
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let next = rest[c.len_utf8()..].chars().next();
        if c == '['
            && let Some(end) = footnote(rest)
        {
            out.push_str(&rest[..end]);
            before = Some(']');
            at += end;
            continue;
        }
        let special = match c {
            '\\' | '`' | '*' | '$' | '[' | ']' => true,
            '_' => {
                !(before.is_some_and(char::is_alphanumeric)
                    && next.is_some_and(char::is_alphanumeric))
            }
            '~' | '=' => before == Some(c) || next == Some(c),
            '<' => is_tag(rest),
            '&' => entity(rest).is_some(),
            _ => false,
        };
        if c == '\n' {
            out.push_str("<br>");
        } else {
            if special {
                out.push('\\');
            }
            out.push(c);
        }
        before = Some(c);
        at += c.len_utf8();
    }
}

/// The length of the footnote mark, `[^1]`, that starts `rest`.
fn footnote(rest: &str) -> Option<usize> {
    let end = rest.strip_prefix("[^")?.find(']')? + 2;
    let name = &rest[2..end];
    let plain = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '-');
    (plain && !rest[end + 1..].starts_with('(')).then_some(end + 1)
}

/// Whether what starts `rest` would vanish as a tag. Tags that only other apps know are shown as
/// text here, and must stay as they are for them.
fn is_tag(rest: &str) -> bool {
    const FOREIGN: [&str; 27] = [
        "kbd", "sub", "sup", "small", "div", "p", "details", "summary", "center", "iframe", "img",
        "video", "audio", "a", "s", "del", "ins", "b", "i", "em", "strong", "cite", "q", "font",
        "table", "tr", "td",
    ];
    let Some(rest) = rest.strip_prefix('<') else {
        return false;
    };
    if rest.starts_with('!') {
        return ["!--{", "!--col", "!--/col"]
            .iter()
            .any(|start| rest.starts_with(start));
    }
    let name = rest.strip_prefix('/').unwrap_or(rest);
    let end = name
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(name.len());
    let known = FOREIGN.contains(&name[..end].to_ascii_lowercase().as_str())
        && name[end..].starts_with(['>', ' ', '/']);
    !known && name.starts_with(char::is_alphabetic)
}

// ---------------------------------------------------------------- reading

pub fn read(source: &str) -> Vec<Block> {
    let mut blocks = parse(source).0;
    normalize(&mut blocks);
    blocks
}

/// The blocks as they stand, and the line that each starts on.
fn parse(source: &str) -> (Vec<Block>, Vec<usize>) {
    let lines: Vec<&str> = source.lines().collect();
    let mut starts: Vec<usize> = Vec::new();
    let mut begun = 0;
    let mut blocks: Vec<Block> = Vec::new();
    // Columns of leading space that opened each level now open.
    let mut levels: Vec<usize> = vec![0];
    // For each column list now open, its own indent.
    let mut columns: Vec<usize> = Vec::new();
    let mut fresh = true;
    // How many empty lines there are right above.
    let mut space_above = 0;
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        starts.resize(blocks.len(), begun);
        begun = at;
        let space = leading_space(line);
        let body = line.trim();
        at += 1;
        if body.is_empty() {
            fresh = true;
            space_above += 1;
            continue;
        }
        let above = std::mem::take(&mut space_above);
        if body == COLUMNS_END {
            columns.pop();
            fresh = true;
            continue;
        }

        let nested = blocks
            .last()
            .is_some_and(|last| !joins(last, body) || fresh);
        if nested || blocks.is_empty() {
            while levels.len() > 1 && levels.last().is_some_and(|&level| level > space) {
                levels.pop();
            }
            if levels.last().is_some_and(|&level| space > level + 1) && !blocks.is_empty() {
                levels.push(space);
            }
        }
        let base = columns.last().map_or(0, |indent| indent + 2);
        let own = columns.iter().rev().skip(1).fold(0, |sum, _| sum + 2);
        let indent = if columns.is_empty() {
            levels.len() - 1
        } else {
            (levels.len() - 1 + own + 2).max(base)
        };

        if body == COLUMNS {
            blocks.push(Block::new(BlockKind::Columns, "").indented(indent));
            columns.push(indent);
            fresh = true;
            continue;
        }
        if let Some(share) = body
            .strip_prefix("<!--column ")
            .and_then(|rest| rest.strip_suffix("-->"))
            && let Some(&list) = columns.last()
        {
            let share = share.trim().parse().unwrap_or(1.);
            blocks.push(Block::new(BlockKind::Column { share }, "").indented(list + 1));
            fresh = true;
            continue;
        }

        // One line apart is what blocks are anyway, and each two more are an empty one.
        if above > 2 && blocks.last().is_some_and(|last| !last.kind.is_layout()) {
            for line in (begun - above + 1..begun - 1).step_by(2) {
                blocks.push(Block::paragraph("").indented(indent));
                starts.push(line);
            }
        }

        let (body, extra) = split_extra(body);
        let color = |key: &str| {
            extra
                .get(key)
                .and_then(Value::as_str)
                .and_then(Color::parse)
        };
        let finish = |mut block: Block| {
            block.indent = indent;
            block.color = color("color");
            block.background = color("background");
            block
        };

        let ticks = body.bytes().take_while(|&byte| byte == b'`').count();
        if ticks >= 3 && !body[ticks..].contains('`') {
            let text = verbatim(&lines, &mut at, space, |line| {
                line.len() >= ticks && line.bytes().all(|byte| byte == b'`')
            });
            let language = body[ticks..].trim().to_owned();
            blocks.push(finish(Block::new(BlockKind::Code { language }, text)));
            fresh = true;
            continue;
        }
        if let Some(inner) = body
            .strip_prefix("$$")
            .and_then(|rest| rest.strip_suffix("$$"))
            && !inner.trim().is_empty()
            && !inner.contains("$$")
        {
            blocks.push(finish(Block::new(BlockKind::Equation, inner.trim())));
            fresh = true;
            continue;
        }
        if body == "$$" {
            let text = verbatim(&lines, &mut at, space, |line| line == "$$");
            blocks.push(finish(Block::new(BlockKind::Equation, text)));
            fresh = true;
            continue;
        }
        if body.starts_with('|') && lines.get(at).is_some_and(|line| is_table_rule(line)) {
            let mut rows = vec![table_row(body)];
            at += 1;
            while let Some(line) = lines.get(at).filter(|line| line.trim().starts_with('|')) {
                rows.push(table_row(line.trim()));
                at += 1;
            }
            let width = rows.iter().map(Vec::len).max().unwrap_or(1);
            for row in &mut rows {
                row.resize(width, RichText::new());
            }
            let flag = |key: &str| extra.get(key).and_then(Value::as_bool);
            let widths = extra.get("widths").and_then(Value::as_array);
            let widths: Vec<f32> = widths
                .into_iter()
                .flatten()
                .filter_map(|share| {
                    share
                        .as_f64()
                        .map(|share| share as f32)
                        .filter(|share| *share > 0.)
                })
                .collect();
            let table = Table {
                // Someone may have added a column elsewhere, where nobody knows of these.
                widths: if widths.len() == width {
                    widths
                } else {
                    Vec::new()
                },
                rows,
                header_row: flag("header_row").unwrap_or(true),
                header_column: flag("header_column").unwrap_or(false),
            };
            blocks.push(finish(Block::new(BlockKind::Table(table), "")));
            fresh = true;
            continue;
        }

        if !fresh && let Some(last) = blocks.last_mut() {
            // Lines of one quote belong together.
            if let Some(line) = body.strip_prefix('>')
                && let BlockKind::Quote | BlockKind::Callout { .. } = &last.kind
            {
                let line = read_inline(line.trim());
                match &mut last.kind {
                    BlockKind::Callout { icon }
                        if last.text.is_empty() && !icon.ends_with('\n') =>
                    {
                        let name = CALLOUTS.iter().find(|(_, known)| *known == icon.as_str());
                        *icon = format!("{}\n", name.map_or(icon.as_str(), |(name, _)| name));
                    }
                    _ => last.text.push_str("\n", Style::default()),
                }
                last.text.push(&line);
                continue;
            }
            // A heading underlined.
            if last.kind == BlockKind::Paragraph && !last.text.as_str().contains('\n') {
                let level = match body.as_bytes() {
                    line if line.iter().all(|&byte| byte == b'=') => Some(1),
                    line if line.len() > 2 && line.iter().all(|&byte| byte == b'-') => Some(2),
                    _ => None,
                };
                if let Some(level) = level {
                    last.kind = BlockKind::Heading {
                        level,
                        toggle: None,
                    };
                    fresh = true;
                    continue;
                }
            }
        }

        match classify(body, &extra) {
            Some((kind, text)) => {
                blocks.push(finish(Block::new(kind, text)));
                fresh = false;
            }
            None if !fresh && blocks.last().is_some_and(|last| joins(last, body)) => {
                if let Some(last) = blocks.last_mut() {
                    last.text.push_str("\n", Style::default());
                    last.text.push(&read_inline(body));
                }
            }
            None => {
                let text = if body == "<br>" {
                    RichText::new()
                } else {
                    read_inline(body)
                };
                // An empty paragraph is whole: the next line is not more of it.
                fresh = text.is_empty();
                blocks.push(finish(Block::paragraph(text)));
            }
        }
    }
    starts.resize(blocks.len(), begun);
    (blocks, starts)
}

fn leading_space(line: &str) -> usize {
    line.chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

/// Whether `body`, on the line right after `last`, is more of the same text.
fn joins(last: &Block, body: &str) -> bool {
    let holds = matches!(
        last.kind,
        BlockKind::Paragraph
            | BlockKind::Bullet
            | BlockKind::Numbered
            | BlockKind::Todo { .. }
            | BlockKind::Toggle { .. }
            | BlockKind::Quote
    );
    holds
        && !last.text.is_empty()
        && body != "<br>"
        // Such as what a tool leaves around a list to find it by, which is not of its last item.
        && !body.starts_with(COMMENT)
        && classify(body, &Map::new()).is_none()
}

fn verbatim(lines: &[&str], at: &mut usize, space: usize, ends: impl Fn(&str) -> bool) -> String {
    let mut body = Vec::new();
    while let Some(line) = lines.get(*at) {
        *at += 1;
        if ends(line.trim()) {
            break;
        }
        let own = line
            .bytes()
            .take(space)
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        body.push(&line[own..]);
    }
    body.join("\n")
}

fn split_extra(body: &str) -> (&str, Map<String, Value>) {
    let parsed = body.strip_suffix("-->").and_then(|rest| {
        let start = rest.rfind("<!--{")?;
        // Text that only looks like a comment was written with a backslash before it.
        let slashes = rest[..start]
            .bytes()
            .rev()
            .take_while(|&b| b == b'\\')
            .count();
        if slashes % 2 == 1 {
            return None;
        }
        match serde_json::from_str(&rest[start + 4..]) {
            Ok(Value::Object(extra)) => Some((rest[..start].trim_end(), extra)),
            _ => None,
        }
    });
    parsed.unwrap_or((body, Map::new()))
}

fn is_table_rule(line: &str) -> bool {
    let line = line.trim();
    line.contains('-')
        && line.contains('|')
        && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

fn table_row(line: &str) -> Vec<RichText> {
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut cells = vec![String::new()];
    let mut escaped = false;
    for c in line.chars() {
        match c {
            '|' if escaped => {
                // Drop the backslash that guarded the bar.
                if let Some(cell) = cells.last_mut() {
                    cell.pop();
                    cell.push('|');
                }
            }
            '|' => cells.push(String::new()),
            _ => cells.last_mut().expect("never empty").push(c),
        }
        escaped = c == '\\' && !escaped;
    }
    if cells.len() > 1 && cells.last().is_some_and(|cell| cell.trim().is_empty()) {
        cells.pop();
    }
    cells.iter().map(|cell| read_inline(cell.trim())).collect()
}

fn classify(body: &str, extra: &Map<String, Value>) -> Option<(BlockKind, RichText)> {
    let toggle = extra.get("toggle").and_then(Value::as_bool);
    let hashes = body.bytes().take_while(|&byte| byte == b'#').count();
    if (1..=6).contains(&hashes) && matches!(body.as_bytes().get(hashes), None | Some(b' ')) {
        let level = hashes as u8;
        let text = read_inline(body[hashes..].trim());
        return Some((BlockKind::Heading { level, toggle }, text));
    }
    let rule = |mark: char| {
        body.chars().filter(|&c| c == mark).count() >= 3
            && body.chars().all(|c| c == mark || c == ' ')
    };
    if rule('-') || rule('*') || rule('_') {
        return Some((BlockKind::Divider, RichText::new()));
    }
    if body == "[TOC]" {
        return Some((BlockKind::Contents, RichText::new()));
    }
    if let Some(rest) = item(body) {
        for (mark, checked) in [("[ ]", false), ("[x]", true), ("[X]", true)] {
            if let Some(text) = rest.strip_prefix(mark)
                && (text.is_empty() || text.starts_with(' '))
            {
                return Some((BlockKind::Todo { checked }, read_inline(text.trim())));
            }
        }
        let kind = toggle.map_or(BlockKind::Bullet, |open| BlockKind::Toggle { open });
        return Some((kind, read_inline(rest.trim())));
    }
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits)
        && let Some(rest) = body[digits..].strip_prefix(['.', ')'])
        && (rest.is_empty() || rest.starts_with(' '))
    {
        return Some((BlockKind::Numbered, read_inline(rest.trim())));
    }
    if let Some(rest) = body.strip_prefix('>') {
        let rest = rest.trim();
        if let Some((icon, text)) = rest
            .strip_prefix("[!")
            .and_then(|rest| rest.split_once(']'))
        {
            let (fold, text) = match text.strip_prefix(['+', '-']) {
                Some(rest) => (&text[..1], rest),
                None => ("", text),
            };
            let known = CALLOUTS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(icon));
            let icon = match known {
                Some((_, icon)) if fold.is_empty() => (*icon).to_owned(),
                _ => format!("{icon}{fold}"),
            };
            return Some((BlockKind::Callout { icon }, read_inline(text.trim())));
        }
        return Some((BlockKind::Quote, read_inline(rest)));
    }
    if let Some((label, target)) = body.strip_prefix('!').and_then(whole_link) {
        let (label, pixels) = split_size(label);
        let width = extra
            .get("width")
            .and_then(Value::as_f64)
            .map(|width| width as f32);
        let width = width.or(pixels.map(|pixels| pixels / PAGE_WIDTH));
        let source = read_target(target);
        return Some((BlockKind::Image { source, width }, read_inline(label)));
    }
    let (label, target) = whole_link(body)?;
    let kind = if extra.contains_key("file") {
        BlockKind::File {
            source: read_target(target),
        }
    } else if let Some(description) = extra.get("bookmark") {
        BlockKind::Bookmark {
            url: read_target(target),
            description: description.as_str().unwrap_or_default().to_owned(),
        }
    } else if extra.contains_key("page") {
        BlockKind::Page {
            id: target.strip_prefix("page:")?.to_owned(),
        }
    } else {
        BlockKind::Database {
            id: target.strip_prefix("page:")?.to_owned(),
            view: extra.get("database")?.as_str().map(str::to_owned),
        }
    };
    Some((kind, read_inline(label)))
}

fn item(body: &str) -> Option<&str> {
    let rest = body.strip_prefix(['-', '*', '+'])?;
    (rest.is_empty() || rest.starts_with(' ')).then(|| rest.trim_start())
}

/// `[label](target)` when that is all there is.
fn whole_link(body: &str) -> Option<(&str, &str)> {
    let (label, target, rest) = link(body)?;
    rest.is_empty().then_some((label, target))
}

/// The label, the target and what follows the link that starts `source`.
pub(crate) fn link(source: &str) -> Option<(&str, &str, &str)> {
    let inner = source.strip_prefix('[')?;
    let mut depth = 0;
    let mut escaped = false;
    for (at, c) in inner.char_indices() {
        match c {
            _ if escaped => {
                escaped = false;
                continue;
            }
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            ']' => {
                let target = inner[at + 1..].strip_prefix('(')?;
                let end = target.find(')')?;
                return Some((&inner[..at], &target[..end], &target[end + 1..]));
            }
            _ => {}
        }
    }
    None
}

pub fn read_inline(source: &str) -> RichText {
    let mut out = RichText::new();
    inline(source, &Style::default(), &mut out);
    out
}

fn inline(source: &str, outer: &Style, out: &mut RichText) {
    let mut style = outer.clone();
    let mut rest = source;
    let mut before: Option<char> = None;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let next = after.chars().next();
        // Each arm that matches something says how much of `rest` it used.
        let used = match c {
            '\\' if next.is_some_and(|next| next.is_ascii_punctuation()) => {
                out.push_str(&after[..1], style.clone());
                Some(2)
            }
            '<' => tag(rest, &style, out),
            '&' => entity(rest).map(|(text, len)| {
                out.push_str(&text, style.clone());
                len
            }),
            '[' => link(rest).map(|(label, target, tail)| {
                let style = Style {
                    link: Some(read_target(target)),
                    ..style.clone()
                };
                inline(label, &style, out);
                rest.len() - tail.len()
            }),
            '`' => {
                let ticks = rest.bytes().take_while(|&byte| byte == b'`').count();
                closing_ticks(&rest[ticks..], ticks).map(|end| {
                    let body = &rest[ticks..ticks + end];
                    let body = body
                        .strip_prefix(' ')
                        .and_then(|body| body.strip_suffix(' '))
                        .filter(|body| !body.trim().is_empty())
                        .unwrap_or(body);
                    let style = Style {
                        code: true,
                        ..style.clone()
                    };
                    out.push_str(body, style);
                    end + 2 * ticks
                })
            }
            '$' if next.is_some_and(|next| !next.is_whitespace() && next != '$') => {
                after.find('$').and_then(|end| {
                    let body = &after[..end];
                    let digit = after[end + 1..].starts_with(|c: char| c.is_ascii_digit());
                    (!body.ends_with(char::is_whitespace) && !digit).then(|| {
                        let style = Style {
                            math: true,
                            ..style.clone()
                        };
                        out.push_str(body, style);
                        end + 2
                    })
                })
            }
            '=' if style.background.is_none() => highlight(rest, &style, out),
            '*' | '_' | '~' => emphasis(rest, before, &mut style),
            _ => None,
        };
        let used = used.unwrap_or_else(|| {
            out.push_str(&rest[..c.len_utf8()], style.clone());
            c.len_utf8()
        });
        before = rest[..used].chars().next_back();
        rest = &rest[used..];
    }
}

/// Turns a mark on or off, if it is one. A mark with no partner ahead is only a character.
fn emphasis(rest: &str, before: Option<char>, style: &mut Style) -> Option<usize> {
    type Flag = fn(&mut Style) -> &mut bool;
    const MARKS: [(&str, Flag); 5] = [
        ("**", |style| &mut style.bold),
        ("~~", |style| &mut style.strike),
        ("*", |style| &mut style.italic),
        ("__", |style| &mut style.bold),
        ("_", |style| &mut style.italic),
    ];
    let (mark, flag) = MARKS.iter().find(|(mark, _)| rest.starts_with(mark))?;
    let after = &rest[mark.len()..];
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let on = flag(style);
    let turns = if *on {
        !mark.starts_with('_') || !word(after.chars().next())
    } else {
        after.starts_with(|c: char| !c.is_whitespace())
            && !(mark.starts_with('_') && word(before))
            && has_partner(after, mark)
    };
    turns.then(|| {
        *on = !*on;
        mark.len()
    })
}

/// `==marked==`, which is yellow. Says how long it was.
fn highlight(rest: &str, style: &Style, out: &mut RichText) -> Option<usize> {
    let inner = rest.strip_prefix("==")?;
    let mut escaped = false;
    let end = inner.char_indices().find_map(|(at, c)| {
        let found = !escaped && inner[at..].starts_with("==");
        escaped = c == '\\' && !escaped;
        found.then_some(at)
    })?;
    let inner = &inner[..end];
    if inner.is_empty() || inner.trim() != inner {
        return None;
    }
    let style = Style {
        background: Some(Color::Yellow),
        ..style.clone()
    };
    inline(inner, &style, out);
    Some(end + 4)
}

fn has_partner(source: &str, mark: &str) -> bool {
    let mut escaped = false;
    source.char_indices().any(|(at, c)| {
        let found = !escaped && at > 0 && source[at..].starts_with(mark);
        escaped = c == '\\' && !escaped;
        found
    })
}

pub(crate) fn closing_ticks(source: &str, ticks: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let run = bytes[at..].iter().take_while(|&&byte| byte == b'`').count();
        if run == ticks {
            return Some(at);
        }
        at += run.max(1);
    }
    None
}

fn entity(rest: &str) -> Option<(String, usize)> {
    let end = rest.bytes().take(10).position(|byte| byte == b';')?;
    let text = match &rest[1..end] {
        "nbsp" => '\u{a0}',
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        name => char::from_u32(name.strip_prefix('#')?.parse().ok()?)?,
    };
    Some((text.into(), end + 1))
}

fn tag(rest: &str, style: &Style, out: &mut RichText) -> Option<usize> {
    for line_break in ["<br>", "<br/>", "<br />"] {
        if rest.starts_with(line_break) {
            out.push_str("\n", style.clone());
            return Some(line_break.len());
        }
    }
    let open = rest.find('>')? + 1;
    let head = &rest[..open];
    let named = |prefix: &str| {
        head.strip_prefix(prefix)
            .and_then(|name| name.strip_suffix("\">"))
            .and_then(Color::parse)
    };
    let mut inner = style.clone();
    let name = if head == "<u>" {
        inner.underline = true;
        "u"
    } else if let Some(color) = named("<span data-color=\"") {
        inner.color = Some(color);
        "span"
    } else {
        inner.background = Some(named("<mark data-color=\"")?);
        "mark"
    };
    let close = format!("</{name}>");
    let end = open + rest[open..].find(&close)?;
    inline(&rest[open..end], &inner, out);
    Some(end + close.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(blocks: Vec<Block>) -> String {
        let source = write(&blocks);
        let back = read(&source);
        let same =
            back.len() == blocks.len() && back.iter().zip(&blocks).all(|(a, b)| a.same_as(b));
        assert!(
            same,
            "wrote:\n{source}\nread back:\n{back:#?}\nexpected:\n{blocks:#?}"
        );
        assert_eq!(write(&back), source, "a second write differs");
        source
    }

    fn style(change: impl Fn(&mut Style)) -> Style {
        let mut style = Style::default();
        change(&mut style);
        style
    }

    #[test]
    fn every_kind_of_block_survives() {
        let mut table = Table::new(2, 2);
        table.rows[0][0] = "a | b".into();
        table.rows[1][1] = RichText::styled("bold", style(|style| style.bold = true));
        table.header_column = true;
        table.widths = vec![33.3, 66.7];
        round_trip(vec![
            Block::new(
                BlockKind::Heading {
                    level: 1,
                    toggle: None,
                },
                "Title",
            ),
            Block::new(
                BlockKind::Heading {
                    level: 2,
                    toggle: Some(false),
                },
                "Folded",
            ),
            Block::paragraph("inside").indented(1),
            Block::paragraph("text"),
            Block::default(),
            Block::default(),
            Block::paragraph("two\nlines"),
            Block::new(BlockKind::Bullet, "one"),
            Block::new(BlockKind::Numbered, "nested").indented(1),
            Block::new(BlockKind::Numbered, "again").indented(1),
            Block::new(BlockKind::Bullet, ""),
            Block::new(BlockKind::Todo { checked: true }, "done"),
            Block::new(BlockKind::Todo { checked: false }, "not done"),
            Block::new(BlockKind::Toggle { open: true }, "more"),
            Block::paragraph("held").indented(1),
            Block::new(BlockKind::Quote, "said"),
            Block::new(BlockKind::Quote, "said next"),
            Block::new(
                BlockKind::Callout {
                    icon: "💡".into()
                },
                "note",
            ),
            Block::new(
                BlockKind::Code {
                    language: "rust".into(),
                },
                "fn main() {\n    let a = \"```\";\n\n}",
            ),
            Block::new(BlockKind::Equation, "e = mc^2"),
            Block::new(BlockKind::Divider, ""),
            Block::new(
                BlockKind::Image {
                    source: "assets/my pic (1).png".into(),
                    width: Some(0.5),
                },
                "caption",
            ),
            Block::new(
                BlockKind::File {
                    source: "assets/a.pdf".into(),
                },
                "a.pdf",
            ),
            Block::new(
                BlockKind::Bookmark {
                    url: "https://example.com/a%20b".into(),
                    description: "x --> y".into(),
                },
                "Example",
            ),
            Block::new(BlockKind::Table(table), ""),
            Block::new(BlockKind::Page { id: "abc".into() }, "Child"),
            Block::new(
                BlockKind::Database {
                    id: "def".into(),
                    view: None,
                },
                "Tasks",
            ),
            Block::new(
                BlockKind::Database {
                    id: "def".into(),
                    view: Some("Board".into()),
                },
                "Tasks",
            ),
            Block::new(BlockKind::Contents, ""),
        ]);
    }

    #[test]
    fn block_colors_survive() {
        let mut block = Block::paragraph("warm");
        block.color = Some(Color::Red);
        block.background = Some(Color::Yellow);
        round_trip(vec![block]);
    }

    #[test]
    fn text_that_looks_like_markdown_stays_text() {
        for text in [
            "# not a heading",
            "- not a bullet",
            "1. not a number",
            "1) nor this",
            "> not a quote",
            "| not | a table |",
            "--- ",
            "[TOC]",
            "a * b * c",
            "snake_case and _this_",
            "$5 and $10",
            "a ~~ b ~~",
            "`tick`",
            "[label](target)",
            "![label](target)",
            "<u>tag</u> <br> &amp; &#32;",
            "<!--{\"color\":\"red\"}-->",
            "back\\slash \\* end\\",
            "  leading space",
            "trailing space  ",
            "\ttab\t",
            " ",
            "***",
            "```",
            "$$",
        ] {
            round_trip(vec![Block::paragraph(text)]);
        }
        for text in [
            "[ ] not a todo",
            "[x] nor this",
            "- dash",
            "# hash",
            "[!x] y",
            " both ",
        ] {
            round_trip(vec![Block::new(BlockKind::Bullet, text)]);
            round_trip(vec![Block::new(BlockKind::Quote, text)]);
        }
    }

    #[test]
    fn every_mix_of_styles_survives() {
        // Every pair of neighbouring styles, over all combinations of six marks.
        let styles: Vec<Style> = (0..64u32)
            .map(|bits| Style {
                bold: bits & 1 != 0,
                italic: bits & 2 != 0,
                strike: bits & 4 != 0,
                underline: bits & 8 != 0,
                code: bits & 16 != 0,
                link: (bits & 32 != 0).then(|| "https://example.com/(x)".to_owned()),
                ..Style::default()
            })
            .collect();
        for first in &styles {
            for second in &styles {
                let mut text = RichText::from("a ");
                text.push_str("one", first.clone());
                text.push_str("two", second.clone());
                text.push_str(" z", Style::default());
                let source = write_inline(&text);
                assert_eq!(read_inline(&source), text, "through {source}");
            }
        }
    }

    #[test]
    fn emphasis_holds_across_the_spaces_inside_it() {
        assert_eq!(write_inline(&read_inline("**a *b* c** d")), "**a *b* c** d");
        assert_eq!(write_inline(&read_inline("*a ~~b~~ c*")), "*a ~~b~~ c*");
        // Whatever the mix, the words keep their styles and all of the text is there.
        let styles: Vec<Style> = (0..32u32)
            .map(|bits| Style {
                bold: bits & 1 != 0,
                italic: bits & 2 != 0,
                strike: bits & 4 != 0,
                code: bits & 8 != 0,
                link: (bits & 16 != 0).then(|| "u".to_owned()),
                ..Style::default()
            })
            .collect();
        for first in &styles {
            for second in &styles {
                for (one, two) in [
                    ("a ", "b"),
                    ("a", " b"),
                    (" a ", " b "),
                    ("a", " "),
                    (" ", "b"),
                ] {
                    let mut text = RichText::styled(one, first.clone());
                    text.push_str(two, second.clone());
                    let source = write_inline(&text);
                    let back = read_inline(&source);
                    assert_eq!(back.as_str(), text.as_str(), "through {source}");
                    for (at, c) in text.as_str().char_indices() {
                        if !c.is_whitespace() {
                            let styles = (back.style_of(at), text.style_of(at));
                            let (Some((_, back)), Some((_, was))) = styles else {
                                panic!("no style at {at} of {source}");
                            };
                            assert_eq!(back, was, "through {source}");
                        }
                    }
                    assert_eq!(write_inline(&back), source);
                }
            }
        }
    }

    #[test]
    fn colors_math_and_mentions_survive() {
        let mut text = RichText::from("see ");
        text.push_str("Plan", style(|style| style.link = Some("page:123".into())));
        text.push_str(" ", Style::default());
        text.push_str("x^2", style(|style| style.math = true));
        text.push_str("red", style(|style| style.color = Some(Color::Red)));
        text.push_str(
            "both",
            style(|style| {
                style.color = Some(Color::Red);
                style.background = Some(Color::Blue);
                style.bold = true;
            }),
        );
        let source = write_inline(&text);
        assert_eq!(read_inline(&source), text, "through {source}");
    }

    #[test]
    fn columns_survive_nested_in_a_toggle_and_beside_text() {
        let column = |share, indent| Block::new(BlockKind::Column { share }, "").indented(indent);
        round_trip(vec![
            Block::new(BlockKind::Columns, ""),
            column(1., 1),
            Block::paragraph("left").indented(2),
            Block::new(BlockKind::Bullet, "item").indented(2),
            Block::new(BlockKind::Bullet, "deeper").indented(3),
            column(2., 1),
            Block::paragraph("right").indented(2),
            Block::paragraph("after"),
            Block::new(BlockKind::Toggle { open: true }, "holds"),
            Block::new(BlockKind::Columns, "").indented(1),
            column(1., 2),
            Block::paragraph("inner").indented(3),
            column(1., 2),
            Block::paragraph("inner too").indented(3),
            Block::paragraph("still in the toggle").indented(1),
            Block::paragraph("end"),
        ]);
    }

    #[test]
    fn markdown_from_other_apps_reads_sensibly() {
        let blocks = read(
            "Intro line\nsecond line\n\n* star\n  * two spaces in\n- [X] done\n\n\
             #### Deep\n\n***\n\nSome __bold__ and _italic_ 2 * 3 * 4\n",
        );
        let kinds: Vec<_> = blocks.iter().map(|block| block.kind.clone()).collect();
        assert_eq!(
            kinds,
            [
                BlockKind::Paragraph,
                BlockKind::Bullet,
                BlockKind::Bullet,
                BlockKind::Todo { checked: true },
                BlockKind::Heading {
                    level: 4,
                    toggle: None
                },
                BlockKind::Divider,
                BlockKind::Paragraph,
            ]
        );
        assert_eq!(blocks[0].text.as_str(), "Intro line\nsecond line");
        assert_eq!(blocks[2].indent, 1);
        assert_eq!(blocks[6].text.as_str(), "Some bold and italic 2 * 3 * 4");
    }

    #[test]
    fn what_obsidian_adds_to_markdown_is_kept() {
        let source = "\
Some ==marked *text*== and a note[^1] with #tag, <kbd>K</kbd> and AT&T.
Second line -- 3.5 kg

[^1]: The note.

> [!warning] Careful
> - one
>
> two

> [!FAQ]- Folded
> away

> [!tip]
> Untitled

> said
> more

![cap|350](a.png)

##### Deep

- [/] half
- [x] done
  more of it
";
        let blocks = read(source);
        let texts: Vec<&str> = blocks.iter().map(|block| block.text.as_str()).collect();
        assert_eq!(
            texts[0],
            "Some marked text and a note[^1] with #tag, <kbd>K</kbd> and AT&T.\nSecond line -- 3.5 kg"
        );
        assert_eq!(
            texts[2..6],
            [
                "Careful\n- one\n\ntwo",
                "Folded\naway",
                "Untitled",
                "said\nmore"
            ]
        );
        assert_eq!(texts[6..], ["cap", "Deep", "[/] half", "done\nmore of it"]);
        let icons = [&blocks[2], &blocks[3], &blocks[4]].map(|block| match &block.kind {
            BlockKind::Callout { icon } => callout_icon(icon),
            other => panic!("{other:?}"),
        });
        assert_eq!(icons, ["⚠️", "❓", "💡"]);
        assert_eq!(
            blocks[6].kind,
            BlockKind::Image {
                source: "a.png".into(),
                width: Some(0.5)
            }
        );
        assert_eq!(write(&blocks), source);
        let kinds = |source: &str| -> Vec<BlockKind> {
            read(source).into_iter().map(|block| block.kind).collect()
        };
        let heading = |level| BlockKind::Heading {
            level,
            toggle: None,
        };
        assert_eq!(
            kinds("One\n===\nTwo\n---\n$$x^2$$\n"),
            [heading(1), heading(2), BlockKind::Equation]
        );
    }

    #[test]
    fn breaks_and_marks_in_odd_places_survive() {
        for text in [
            "a\n\nb",
            "a \nb",
            "a\n- b\n# c\n1. d\n> e\n===\n---",
            "\na",
            "a\n[TOC]\n```",
            "x==y== z",
            "==",
        ] {
            round_trip(vec![Block::paragraph(text)]);
            round_trip(vec![Block::new(BlockKind::Bullet, text)]);
            round_trip(vec![Block::new(BlockKind::Quote, text)]);
            round_trip(vec![Block::new(
                BlockKind::Callout {
                    icon: "💡".into()
                },
                text,
            )]);
            round_trip(vec![Block::new(
                BlockKind::Heading {
                    level: 2,
                    toggle: None,
                },
                text,
            )]);
        }
        for text in ["cap|300", "a\\|20x30", "|1"] {
            let kind = |width| BlockKind::Image {
                source: "a.png".into(),
                width,
            };
            round_trip(vec![Block::new(kind(None), text)]);
            round_trip(vec![Block::new(kind(Some(0.5)), text)]);
        }
        for text in ["one", " one", "a=b", "two words"] {
            let text =
                RichText::styled(text, style(|style| style.background = Some(Color::Yellow)));
            round_trip(vec![Block::paragraph(text)]);
        }
    }

    #[test]
    fn only_what_changed_is_written_anew() {
        let old =
            "# Title\nIntro *here*  \nline\n\n\n* star\n\t* tab\n* last\n\n3) c\n1) d\n\nEnd __b__";
        let blocks = read(old);
        assert_eq!(patch(old, &blocks), old);
        let change = |index: usize, text: &str| {
            let mut blocks = blocks.clone();
            blocks[index].text = text.into();
            patch(old, &blocks)
        };
        assert_eq!(change(1, "New"), old.replace("Intro *here*  \nline", "New"));
        assert_eq!(change(3, "new"), old.replace("\t* tab", "\t- new"));
        assert_eq!(change(7, "Fin"), old.replace("End __b__", "Fin"));
        let mut more = blocks.clone();
        more.insert(5, Block::new(BlockKind::Bullet, "extra"));
        assert_eq!(
            patch(old, &more),
            old.replace("* last\n", "* last\n- extra\n")
        );
        more.insert(3, Block::new(BlockKind::Bullet, "deep").indented(1));
        assert_eq!(
            patch(old, &more),
            old.replace(
                "* star\n\t* tab\n* last\n",
                "* star\n\t- deep\n\t* tab\n* last\n- extra\n"
            )
        );
        let mut fewer = blocks.clone();
        fewer.remove(0);
        fewer.truncate(3);
        assert_eq!(
            patch(old, &fewer),
            "Intro *here*  \nline\n\n\n* star\n\t* tab"
        );
        // A number typed in order moves on; the rest of the line does not change.
        let list = "1. *a*\n2. __b__\n";
        let mut blocks = read(list);
        blocks.insert(0, Block::new(BlockKind::Numbered, "new"));
        assert_eq!(patch(list, &blocks), "1. new\n2. *a*\n3. __b__\n");
    }

    #[test]
    fn a_comment_on_its_own_line_is_not_of_the_item_before() {
        let source = "- [ ] a\n<!-- end -->\n";
        let mut blocks = read(source);
        let texts: Vec<_> = blocks.iter().map(|block| block.text.as_str()).collect();
        assert_eq!(texts, ["a", "<!-- end -->"]);
        blocks[0].kind = BlockKind::Todo { checked: true };
        assert_eq!(patch(source, &blocks), "- [x] a\n<!-- end -->\n");
        assert_eq!(write(&blocks), "- [x] a\n\n<!-- end -->\n");
        // But for one that was written into the text itself.
        let own = vec![Block::new(BlockKind::Bullet, "a\n<!-- b -->")];
        assert_eq!(read(&write(&own))[0].text.as_str(), "a\n<!-- b -->");
    }

    #[test]
    fn an_empty_line_is_one_in_the_file() {
        let texts = |source: &str| -> Vec<String> {
            let blocks = read(source);
            let show = |block: &Block| format!("{}{}", block.indent, block.text.as_str());
            blocks.iter().map(show).collect()
        };
        assert_eq!(texts("a\n\nb\n"), ["0a", "0b"]);
        // Someone may leave two of them between any blocks.
        assert_eq!(texts("a\n\n\nb\n"), ["0a", "0b"]);
        assert_eq!(texts("a\n\n\n\nb\n"), ["0a", "0", "0b"]);
        assert_eq!(texts("a\n\n\n\n\nb\n"), ["0a", "0", "0b"]);
        assert_eq!(texts("a\n\n\n\n\n\nb\n"), ["0a", "0", "0", "0b"]);
        assert_eq!(texts("\n\n\n\na\n\n\n\n\n"), ["0a"]);
        assert_eq!(texts("- a\n\n\n\n    - b\n"), ["0a", "1", "1b"]);
        assert_eq!(texts("```\na\n\n\n\nb\n```\n"), ["0a\n\n\n\nb"]);

        let empty = |indent| Block::paragraph("").indented(indent);
        let word = |indent| Block::paragraph("a").indented(indent);
        let column = || Block::new(BlockKind::Column { share: 1. }, "").indented(1);
        let columns = || Block::new(BlockKind::Columns, "");
        for (blocks, comments) in [
            (vec![word(0), empty(0), word(0)], 0),
            (vec![empty(0), word(0)], 1),
            (vec![word(0), word(1), empty(1), word(0)], 1),
            (vec![word(0), empty(0), word(1)], 1),
            (
                vec![
                    columns(),
                    column(),
                    word(2),
                    empty(2),
                    word(2),
                    column(),
                    empty(2),
                    empty(0),
                    word(0),
                ],
                2,
            ),
        ] {
            let source = write(&blocks);
            let back = read(&source);
            assert!(back.len() == blocks.len() && back.iter().zip(&blocks).all(|(a, b)| a.same_as(b)), "{source}");
            assert_eq!(source.matches(EMPTY).count(), comments, "{source}");
        }
        // What is around one stays as it was when something else changes.
        let old = "*  a\n\n\n\n\n__b__\n\nc\n";
        let mut blocks = read(old);
        blocks[3].text = "d".into();
        assert_eq!(patch(old, &blocks), "*  a\n\n\n\n\n__b__\n\nd\n");
        blocks.remove(1);
        assert_eq!(read(&patch(old, &blocks)).len(), 3);
    }

    #[test]
    fn space_before_a_new_line_is_not_written() {
        let block = Block::paragraph("a  \nb \n`").trimmed();
        assert_eq!(block.text.as_str(), "a\nb\n`");
        assert_eq!(write(&[Block::paragraph("one \ntwo").trimmed()]), "one\ntwo\n");
    }

    #[test]
    fn what_goes_to_other_apps_has_no_tags_for_lines() {
        for (own, wanted) in [
            ("one\n\n<br>\n\n<br>\n\n*two*\n", "one\n\n\n\n\n\n*two*\n"),
            ("<br>\n\none\n\n<br>\n", "one\n"),
            ("<br>\n", ""),
            ("one\n\n<br> <!--{\"color\":\"red\"}-->\n\ntwo\n", "one\n\ntwo\n"),
            ("<!--{}-->\n\none\n", "one\n"),
            ("<!-- theirs -->\n\none\n", "<!-- theirs -->\n\none\n"),
            ("a <br>b<br><br/>c<br />\n", "a\nb\nc\n"),
            ("# One<br>two\n", "# One two\n"),
            ("- a<br><br>b\n- c\n", "- a\n  b\n- c\n"),
            ("| a<br>b | c |\n| --- | --- |\n| d | <br> |\n", "| a b | c |\n| --- | --- |\n| d |  |\n"),
            ("> [!note] <br>words\n", "> [!note] words\n"),
            // Someone wrote about it.
            ("`<br>`\n\n```\n<br>\n```\n", "`<br>`\n\n```\n<br>\n```\n"),
            ("*  as it was\n\n<br>\n\n__kept__\n", "*  as it was\n\n\n\n__kept__\n"),
        ] {
            assert_eq!(portable(own), wanted, "{own}");
        }
    }

    #[test]
    fn a_patch_always_says_what_it_should() {
        let mut old =
            "- a\n  - b\n  c\n\n> q\n\n1. x\ntext\n\n```\ncode\n\n```\n| a |\n|---|\n| b |\n"
                .to_owned();
        // A small generator that needs no crate.
        let mut seed = 7u64;
        let mut next = |below: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % below
        };
        let kinds = [
            BlockKind::Paragraph,
            BlockKind::Bullet,
            BlockKind::Numbered,
            BlockKind::Quote,
            BlockKind::Todo { checked: false },
            BlockKind::Heading {
                level: 2,
                toggle: None,
            },
            BlockKind::Divider,
            BlockKind::Toggle { open: true },
            BlockKind::Callout {
                icon: "💡".into()
            },
        ];
        for round in 0..4000 {
            let mut blocks = read(&old);
            for _ in 0..=next(2) {
                let at = next(blocks.len() + 1);
                let kind = kinds[next(kinds.len())].clone();
                let text = if kind.has_text() {
                    ["", "one", "- two", "a\nb", "a\n<!-- b -->"][next(5)]
                } else {
                    ""
                };
                match next(3) {
                    0 if at < blocks.len() && blocks.len() > 3 => {
                        blocks.remove(at);
                    }
                    1 if at < blocks.len() => blocks[at] = Block::new(kind, text).indented(next(3)),
                    _ if blocks.len() < 14 => {
                        blocks.insert(at, Block::new(kind, text).indented(next(3)))
                    }
                    _ => {}
                }
            }
            normalize(&mut blocks);
            let new = patch(&old, &blocks);
            let back = read(&new);
            let show = |blocks: &[Block]| -> Vec<String> {
                let show = |block: &Block| {
                    format!(
                        "{} {:?} {:?}",
                        block.indent,
                        block.kind,
                        block.text.as_str()
                    )
                };
                blocks.iter().map(show).collect()
            };
            assert_eq!(
                show(&back),
                show(&blocks),
                "round {round}, from:\n{old}\nto:\n{new}"
            );
            let said = |blocks: &[Block]| -> Vec<String> {
                // A heading has but one line.
                let texts = blocks.iter().map(|block| block.text.as_str().replace('\n', " "));
                texts.filter(|text| !text.is_empty()).collect()
            };
            let sent = portable(&new);
            assert!(!sent.contains("<br"), "round {round}, from:\n{new}\nto:\n{sent}");
            assert_eq!(said(&read(&sent)), said(&blocks), "round {round}, from:\n{new}\nto:\n{sent}");
            old = new;
        }
    }
}
