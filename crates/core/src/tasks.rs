//! The to-do lines of notes that a query of Dataview's `TASK` kind asks for.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::block::{Block, BlockKind};
use crate::database::{self, Database, Library, Row, Value, compare_plain};
use crate::date::Stamp;
use crate::facts::{FileField, guess, tags_in};
use crate::formula;
use crate::store::Todo;
use crate::text::RichText;

/// What is done with what was found, in the order in which Dataview nearly always has it.
#[derive(Debug, Default)]
pub(crate) struct Stage {
    pub tests: Vec<String>,
    /// Each with whether it is the other way round.
    pub sorts: Vec<(String, bool)>,
    pub limit: Option<usize>,
}

/// A question about tasks, all of it as formulas.
#[derive(Debug, Default)]
pub(crate) struct TaskQuery {
    /// Which notes they are from.
    pub from: Vec<String>,
    pub lines: Stage,
    pub group: Option<String>,
    /// What is asked of the groups.
    pub groups: Stage,
}

/// Names that say something of a task itself, whatever notes have.
pub(crate) const OWN: [&str; 14] = [
    "text",
    "visual",
    "status",
    "checked",
    "completed",
    "fullycompleted",
    "line",
    "path",
    "section",
    "header",
    "tags",
    "children",
    "parent",
    "task",
];

/// The dates that a task can have, and what the Tasks plugin puts before them.
const DATES: [(&str, &[char]); 5] = [
    ("due", &['📅', '📆', '🗓']),
    ("completion", &['✅']),
    ("created", &['➕']),
    ("start", &['🛫']),
    ("scheduled", &['⏳', '⌛']),
];

/// A to-do line of a page.
#[derive(Debug)]
pub(crate) struct Line {
    /// Which of the to-do lines of the page it is, from the top.
    index: usize,
    text: RichText,
    done: bool,
    /// The heading that it is under.
    section: String,
    /// Whether it is within another line of a list.
    inner: bool,
    /// How many of the to-do lines that follow are within it.
    within: usize,
    depth: usize,
    /// Whether all that is within it is done as well.
    finished: bool,
    fields: Vec<(String, Value)>,
}

/// One of the lines that were found.
#[derive(Clone, Debug)]
pub struct Task {
    pub page: String,
    pub todo: Todo,
    pub text: RichText,
    /// How far it is within others that are shown.
    pub depth: usize,
    /// Whether it was found itself, and is not only there for being within one that was.
    pub found: bool,
}

#[derive(Clone, Debug, Default)]
pub struct TaskGroup {
    /// What they have in common, if they are grouped.
    pub title: Option<String>,
    /// The page that this is, if it is one.
    pub page: Option<String>,
    /// How many were found, without those that are only there for being within one that was.
    pub count: usize,
    pub tasks: Vec<Task>,
}

/// How a name is compared, which can be written with other marks in a query.
pub(crate) fn plain(name: &str) -> String {
    name.trim().to_lowercase().replace([' ', '_'], "-")
}

/// What a line says of itself: `[due:: 2026-01-31]`, or 📅 2026-01-31.
fn fields(text: &str) -> Vec<(String, Value)> {
    static WRITTEN: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"\[([^\[\]():]+)::([^\[\]]*)\]|\(([^\[\]():]+)::([^()]*)\)").ok()
    });
    static DAY: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"^\u{fe0f}?\s*(\d{4}-\d{2}-\d{2})").ok());
    let mut fields = Vec::new();
    if text.contains("::")
        && let Some(written) = &*WRITTEN
    {
        for found in written.captures_iter(text) {
            let part = |at| found.get(at).map(|part| part.as_str());
            let (Some(name), Some(value)) = (part(1).or(part(3)), part(2).or(part(4))) else {
                continue;
            };
            let value = value.trim();
            let read = match value.parse::<f64>() {
                Ok(number) => Value::Number(number),
                Err(_) => match value {
                    "" => Value::Empty,
                    "true" => Value::Checked(true),
                    "false" => Value::Checked(false),
                    text => guess(&text.into()),
                },
            };
            fields.push((plain(name), read));
        }
    }
    if !text.is_ascii()
        && let Some(day) = &*DAY
    {
        for (name, signs) in DATES {
            let after = text.find(signs).map(|at| &text[at..]);
            let after = after.map(|rest| rest.trim_start_matches(signs));
            let found = after.and_then(|rest| Some(day.captures(rest)?.get(1)?.as_str()));
            if let Some(stamp) = found.and_then(Stamp::parse) {
                fields.push((name.into(), Value::Date(crate::date::DateRange::on(stamp))));
            }
        }
    }
    fields
}

/// The to-do lines of a page.
pub(crate) fn lines(blocks: Vec<Block>) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut section = String::new();
    // What the block at hand is within: how far in each of these is, and which line it is if it is one.
    let mut above: Vec<(usize, Option<usize>)> = Vec::new();
    for block in blocks {
        let indent = block.indent;
        while above.last().is_some_and(|(outer, _)| *outer >= indent) {
            above.pop();
        }
        let at = match block.kind {
            BlockKind::Heading { .. } => {
                section = block.text.as_str().trim().to_owned();
                None
            }
            BlockKind::Todo { checked } => {
                let outer: Vec<usize> = above.iter().filter_map(|(_, line)| *line).collect();
                for line in &outer {
                    lines[*line].within += 1;
                    lines[*line].finished &= checked;
                }
                lines.push(Line {
                    index: lines.len(),
                    done: checked,
                    section: section.clone(),
                    inner: !above.is_empty(),
                    within: 0,
                    depth: outer.len(),
                    finished: checked,
                    fields: fields(block.text.as_str()),
                    text: block.text,
                });
                Some(lines.len() - 1)
            }
            _ => None,
        };
        above.push((indent, at));
    }
    lines
}

/// One of them, and the page that it is on.
#[derive(Clone, Copy)]
struct Found<'a> {
    row: &'a Row,
    lines: &'a [Line],
    at: usize,
}

impl Found<'_> {
    /// What a name stands for that the line has something to say to.
    fn known(self, library: &dyn Library, name: &str) -> Option<Value> {
        let line = &self.lines[self.at];
        let text = || line.text.as_str().trim().to_owned();
        let path = || {
            let path = library.about(&self.row.id, FileField::Path);
            path.unwrap_or_default().plain()
        };
        let name = plain(name);
        if name.contains([':', '.']) {
            return None;
        }
        Some(match name.as_str() {
            "text" | "visual" => Value::Text(text()),
            "status" => Value::Text(if line.done { "x" } else { " " }.into()),
            "checked" | "completed" => Value::Checked(line.done),
            "fullycompleted" => Value::Checked(line.finished),
            "task" => Value::Checked(true),
            "line" => Value::Number(line.index as f64),
            "path" => Value::Text(path()),
            "section" | "header" if line.section.is_empty() => {
                Value::Text(format!("[[{}]]", path()))
            }
            "section" | "header" => Value::Text(format!("[[{}#{}]]", path(), line.section)),
            "tags" => {
                let mut tags = Vec::new();
                tags_in(line.text.as_str(), &mut tags);
                Value::Choices(tags.iter().map(|tag| format!("#{tag}")).collect())
            }
            "children" => {
                let within = &self.lines[self.at + 1..=self.at + line.within];
                let next = within.iter().filter(|one| one.depth == line.depth + 1);
                Value::Choices(next.map(|one| one.text.as_str().trim().to_owned()).collect())
            }
            "parent" if line.inner => Value::Checked(true),
            "parent" => Value::Empty,
            name => {
                let own = line.fields.iter().find(|(own, _)| own == name)?;
                own.1.clone()
            }
        })
    }

    fn ask(self, library: &dyn Library, database: &Database, source: &str) -> Value {
        let look_up = |name: &str| {
            self.known(library, name)
                .or_else(|| database::look_up(library, database, self.row, name))
                .or(Some(Value::Empty))
        };
        formula::evaluate_foreign(source, &look_up).unwrap_or_default()
    }
}

impl Stage {
    fn run<T>(&self, mut found: Vec<T>, ask: impl Fn(&T, &str) -> Value) -> Vec<T> {
        found.retain(|one| {
            let mut tests = self.tests.iter();
            tests.all(|test| formula::holds(&ask(one, test)))
        });
        if !self.sorts.is_empty() {
            let keys = |one: &T| -> Vec<Value> {
                let sorts = self.sorts.iter();
                sorts.map(|(source, _)| ask(one, source)).collect()
            };
            let mut keyed: Vec<(Vec<Value>, T)> =
                found.into_iter().map(|one| (keys(&one), one)).collect();
            keyed.sort_by(|(a, _), (b, _)| {
                let each = a.iter().zip(b).zip(&self.sorts);
                let each = each.map(|((a, b), (_, down))| in_order(a, b, *down));
                each.fold(Ordering::Equal, Ordering::then)
            });
            found = keyed.into_iter().map(|(_, one)| one).collect();
        }
        found.truncate(self.limit.unwrap_or(usize::MAX));
        found
    }
}

/// Nothing goes last either way, as in tables.
fn in_order(a: &Value, b: &Value, down: bool) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (false, false) if down => compare_plain(b, a),
        (false, false) => compare_plain(a, b),
        (a, b) => a.cmp(&b),
    }
}

/// What a group is called, and the page that this leads to.
fn title(value: &Value, library: &dyn Library, from: &str) -> (String, Option<String>) {
    let text = match value {
        Value::Empty => return ("None".into(), None),
        Value::Checked(on) => return (if *on { "Yes" } else { "No" }.into(), None),
        Value::Date(_) => return (formula::show(value, Stamp::today().date), None),
        other => other.plain(),
    };
    let Some(link) = text
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_suffix("]]"))
    else {
        return (text, None);
    };
    let (path, heading) = link.split_once('#').unwrap_or((link, ""));
    let page = library.follow_link(from, path);
    let name = page.as_deref().and_then(|id| library.row(id));
    let name = name.map_or_else(|| path.to_owned(), |row| row.title.clone());
    match heading {
        "" => (name, page),
        heading => (format!("{name} › {heading}"), page),
    }
}

/// Goes through pages with their to-do lines for what a question asks for.
pub(crate) fn find(
    query: &TaskQuery,
    pages: &[(&Row, Vec<Line>)],
    library: &dyn Library,
) -> Vec<TaskGroup> {
    let database = Database {
        gathers: true,
        ..Database::default()
    };
    let ask = |one: &Found, source: &str| one.ask(library, &database, source);
    let mut found = Vec::new();
    for (row, lines) in pages {
        let all = (0..lines.len()).map(|at| Found { row, lines, at });
        // This is about the page, and so the same for each of them.
        let first = all.clone().next();
        let here = first.is_some_and(|first| {
            let mut from = query.from.iter();
            from.all(|test| formula::holds(&ask(&first, test)))
        });
        if here {
            found.extend(all);
        }
    }
    let found = query.lines.run(found, ask);
    let Some(source) = &query.group else {
        return vec![shown(None, &found)];
    };
    let mut groups: Vec<(Value, Vec<Found>)> = Vec::new();
    let mut places: HashMap<String, usize> = HashMap::new();
    for one in found {
        let key = ask(&one, source);
        let place = *places.entry(format!("{key:?}")).or_insert(groups.len());
        match groups.get_mut(place) {
            Some((_, list)) => list.push(one),
            None => groups.push((key, vec![one])),
        }
    }
    groups.sort_by(|(a, _), (b, _)| in_order(a, b, false));
    let of_group = |(key, list): &(Value, Vec<Found>), source: &str| {
        let Some(first) = list.first() else {
            return Value::Empty;
        };
        let look_up = |name: &str| match name {
            "key" => Some(key.clone()),
            "rows" => Some(Value::Choices(
                list.iter()
                    .map(|one| one.lines[one.at].text.as_str().to_owned())
                    .collect(),
            )),
            name => first
                .known(library, name)
                .or_else(|| database::look_up(library, &database, first.row, name))
                .or(Some(Value::Empty)),
        };
        formula::evaluate_foreign(source, &look_up).unwrap_or_default()
    };
    let groups = query.groups.run(groups, of_group);
    let groups = groups.into_iter().map(|(key, list)| {
        let from = list.first().map_or("", |one| one.row.id.as_str());
        shown(Some(title(&key, library, from)), &list)
    });
    groups.collect()
}

/// What was found as it is shown: what is within a line stays there, whether it was found or not.
fn shown(title: Option<(String, Option<String>)>, found: &[Found]) -> TaskGroup {
    let mut group = TaskGroup {
        count: found.len(),
        ..TaskGroup::default()
    };
    if let Some((title, page)) = title {
        (group.title, group.page) = (Some(title), page);
    }
    // The lines that one of them has with it, by the page.
    let mut covered: HashSet<(&str, usize)> = HashSet::new();
    for one in found {
        let within = one.at + 1..=one.at + one.lines[one.at].within;
        covered.extend(within.map(|at| (one.row.id.as_str(), at)));
    }
    let all: HashSet<(&str, usize)> =
        found.iter().map(|one| (one.row.id.as_str(), one.at)).collect();
    for one in found {
        if covered.contains(&(one.row.id.as_str(), one.at)) {
            continue;
        }
        let own = &one.lines[one.at];
        for (at, line) in one.lines.iter().enumerate().skip(one.at).take(own.within + 1) {
            group.tasks.push(Task {
                page: one.row.id.clone(),
                todo: Todo {
                    index: line.index,
                    text: line.text.as_str().trim().to_owned(),
                    done: line.done,
                },
                text: line.text.clone(),
                depth: line.depth - own.depth,
                found: all.contains(&(one.row.id.as_str(), at)),
            });
        }
    }
    group
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;

    #[test]
    fn lines_know_what_they_are_within() {
        let source = "- [ ] a\n    - [x] b\n        - [ ] c\n- plain\n    - [x] d\n\n# Later\n\n- [x] e\n";
        let lines = lines(markdown::read(source));
        let all: Vec<_> = lines
            .iter()
            .map(|line| (line.text.as_str(), line.depth, line.within, line.inner, line.finished))
            .collect();
        assert_eq!(
            all,
            [
                ("a", 0, 2, false, false),
                ("b", 1, 1, true, false),
                ("c", 2, 0, true, false),
                ("d", 0, 0, true, true),
                ("e", 0, 0, false, true),
            ]
        );
        assert_eq!(lines[4].section, "Later");
        assert_eq!(lines[3].section, "");
    }

    #[test]
    fn a_line_can_have_fields() {
        let day = |text| Value::Date(crate::date::DateRange::on(Stamp::parse(text).unwrap()));
        assert_eq!(
            fields("Call [due:: 2026-02-01] (Big Deal:: 3) 📅 2026-03-01 ✅2026-03-02"),
            [
                ("due".to_owned(), day("2026-02-01")),
                ("big-deal".into(), Value::Number(3.)),
                ("due".into(), day("2026-03-01")),
                ("completion".into(), day("2026-03-02")),
            ]
        );
        assert_eq!(fields("🗓️ 2026-03-01 std::fmt"), [("due".into(), day("2026-03-01"))]);
        assert!(fields("an [url](https://x.org) at 10:30 📅 soon").is_empty());
    }
}
