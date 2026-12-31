//! Questions about notes that stand in a page as code: a base as Obsidian has it, a table or list
//! as the Dataview plugin has it, and SQL. The last two are turned into a base, so that all of
//! them come out alike.

use serde_json::{Map, Value as Json, json};

use crate::base;
use crate::formula::{Scope, field, quote};
use crate::tasks::{self, TaskQuery};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Base,
    Dataview,
    Sql,
}

impl Dialect {
    /// By the word after the ticks. `sql` alone is a piece of code like any other.
    pub fn of(language: &str) -> Option<Self> {
        match language.trim().to_lowercase().as_str() {
            "base" => Some(Self::Base),
            "dataview" => Some(Self::Dataview),
            "sqlseal" | "query-sql" | "sql query" => Some(Self::Sql),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Base => "Base",
            Self::Dataview => "Dataview",
            Self::Sql => "SQL",
        }
    }
}

/// A question as a base.
#[derive(Debug)]
pub(crate) struct Query {
    pub whole: Map<String, Json>,
    /// Whether it wants every property that the notes it finds have.
    pub all: bool,
}

/// `keys` are those that notes have, for names that a query cannot spell the way they do.
pub(crate) fn read(dialect: Dialect, source: &str, keys: &[String]) -> Result<Query> {
    match dialect {
        Dialect::Base => Ok(Query {
            whole: base::parse(source)?,
            all: false,
        }),
        Dialect::Dataview => Reader::new(source, false, keys)?.dataview(),
        Dialect::Sql => Reader::new(source, true, keys)?.sql(),
    }
}

/// The same for one about the to-do lines of notes, which are no table. `None` if it is another.
pub(crate) fn read_tasks(
    dialect: Dialect,
    source: &str,
    keys: &[String],
) -> Option<Result<TaskQuery>> {
    let first = source.split_whitespace().next()?;
    (dialect == Dialect::Dataview && first.eq_ignore_ascii_case("task")).then(|| {
        let mut reader = Reader::new(source, false, keys)?;
        reader.tasks = true;
        reader.about_tasks()
    })
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Word(String),
    /// A name in quotes, which is never a word of the language itself.
    Name(String),
    Text(String),
    Number(String),
    Link(String),
    Tag(String),
    /// An expression that is known already.
    Known(String),
    Mark(&'static str),
}

impl Token {
    fn shown(&self) -> String {
        match self {
            Self::Word(text) | Self::Name(text) | Self::Number(text) | Self::Known(text) => {
                text.clone()
            }
            Self::Text(text) => quote(text),
            Self::Link(path) => format!("[[{path}]]"),
            Self::Tag(tag) => format!("#{tag}"),
            Self::Mark(mark) => (*mark).to_owned(),
        }
    }
}

const MARKS: [&str; 24] = [
    "||", "<>", "!=", ">=", "<=", "==", "&&", "=", ">", "<", "!", "&", "|", "(", ")", ",", "+",
    "-", "*", "/", "%", ".", "[", "]",
];

/// Words that Dataview has for days, inside `date()`.
fn day(word: &str) -> Option<&'static str> {
    Some(match word {
        "today" => "today()",
        "now" => "now()",
        "tomorrow" => "(today() + \"1 day\")",
        "yesterday" => "(today() - \"1 day\")",
        "som" => "date(today().format(\"YYYY-MM-01\"))",
        "eom" => "(date(today().format(\"YYYY-MM-01\")) + \"1 month\" - \"1 day\")",
        "soy" => "date(today().format(\"YYYY-01-01\"))",
        "eoy" => "date(today().format(\"YYYY-12-31\"))",
        _ => return None,
    })
}

fn tokens(source: &str, sql: bool) -> Result<Vec<Token>> {
    let mut out = Vec::new();
    let mut rest = source.trim_start();
    while let Some(c) = rest.chars().next() {
        if (sql && rest.starts_with("--")) || (!sql && rest.starts_with("//")) {
            rest = rest.find('\n').map_or("", |end| &rest[end..]).trim_start();
            continue;
        }
        let quoted = |mark: char| -> Result<(String, usize)> {
            let mut text = String::new();
            let mut letters = rest.char_indices().skip(1).peekable();
            while let Some((at, c)) = letters.next() {
                if c == '\\' && !sql {
                    text.extend(letters.next().map(|(_, c)| c));
                } else if c == mark && letters.peek().is_some_and(|(_, next)| sql && *next == mark)
                {
                    text.extend(letters.next().map(|(_, c)| c));
                } else if c == mark {
                    return Ok((text, at + c.len_utf8()));
                } else {
                    text.push(c);
                }
            }
            Err(format!("There is a {mark} without another to end it"))
        };
        let word = |start: usize, more: &[char]| {
            let end = rest[start..]
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || more.contains(&c)));
            end.map_or(rest.len(), |end| end + start)
        };
        let (token, used) = if rest.starts_with("[[") {
            let end = rest
                .find("]]")
                .ok_or("A link is missing its closing brackets")?;
            let path = rest[2..end].split(['|', '#']).next().unwrap_or_default();
            (Token::Link(path.trim().to_owned()), end + 2)
        } else if c == '\'' || (c == '"' && !sql) {
            let (text, used) = quoted(c)?;
            (Token::Text(text), used)
        } else if sql && (c == '"' || c == '`') {
            let (text, used) = quoted(c)?;
            (Token::Name(text), used)
        } else if c == '#' && !sql {
            let end = word(1, &['-', '/']);
            (Token::Tag(rest[1..end].to_owned()), end)
        } else if c.is_ascii_digit() {
            let end = word(0, &['.']);
            (Token::Number(rest[..end].to_owned()), end)
        } else if c.is_alphabetic() || c == '_' {
            let end = word(0, if sql { &[] } else { &['-'] });
            let name = &rest[..end];
            let inside = rest[end..]
                .strip_prefix('(')
                .and_then(|inside| inside.split_once(')'));
            let inside = inside
                .filter(|_| !sql)
                .map(|(inside, _)| (inside, end + inside.len() + 2));
            match (name.to_lowercase().as_str(), inside) {
                ("dur", Some((inside, used))) => {
                    (Token::Known(quote(inside.trim().trim_matches('"'))), used)
                }
                ("date", Some((inside, used))) if day(inside.trim()).is_some() => (
                    Token::Known(day(inside.trim()).unwrap_or_default().to_owned()),
                    used,
                ),
                ("date", Some((inside, used)))
                    if inside.trim().starts_with(|c: char| c.is_ascii_digit()) =>
                {
                    (
                        Token::Known(format!("date({})", quote(inside.trim()))),
                        used,
                    )
                }
                _ => (Token::Word(name.to_owned()), end),
            }
        } else {
            let mark = MARKS.into_iter().find(|mark| rest.starts_with(mark));
            let mark = mark.ok_or_else(|| format!("“{c}” does not belong in a query"));
            if c == ';' && rest[1..].trim().is_empty() {
                break;
            }
            let mark = mark?;
            (Token::Mark(mark), mark.len())
        };
        out.push(token);
        rest = rest[used..].trim_start();
    }
    Ok(out)
}

/// How tightly the outermost part of an expression holds together, as in a formula.
type Level = u8;
const WHOLE: Level = 7;

struct Said {
    text: String,
    level: Level,
    /// `file.name` or `note.status` if it is no more than that.
    field: Option<String>,
}

impl Said {
    fn whole(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            level: WHOLE,
            field: None,
        }
    }

    fn at(level: Level, text: String) -> Self {
        Self {
            text,
            level,
            field: None,
        }
    }

    fn least(&self, level: Level) -> String {
        if self.level < level {
            format!("({})", self.text)
        } else {
            self.text.clone()
        }
    }

    /// With a name of the kind `.lower()` after it.
    fn dot(&self, call: &str) -> Self {
        Self::whole(format!("{}.{call}", self.least(WHOLE)))
    }
}

struct Column {
    said: Said,
    name: Option<String>,
    /// How the query has it.
    source: String,
}

/// What there is to say of the one view of a base.
#[derive(Default)]
struct Parts {
    list: bool,
    filters: Vec<String>,
    order: Vec<String>,
    formulas: Map<String, Json>,
    labels: Map<String, Json>,
    sorts: Vec<Json>,
    /// The same as they were said, and whether they are the other way round.
    said: Vec<(String, bool)>,
    group: Option<String>,
    limit: Option<u64>,
}

impl Parts {
    /// The name to show or sort by an expression, which is a formula if it is no field.
    fn field(&mut self, said: Said, name: &str) -> String {
        if let Some(field) = said.field {
            return field;
        }
        let mut free = name.trim().to_owned();
        while self
            .formulas
            .get(&free)
            .is_some_and(|other| *other != said.text)
        {
            free.push('\'');
        }
        self.formulas.insert(free.clone(), json!(said.text));
        format!("formula.{free}")
    }

    fn show(&mut self, column: Column) {
        let shown = column.name.clone().unwrap_or(column.source);
        let field = self.field(column.said, &shown);
        if let Some(name) = column.name
            && !field.starts_with("formula.")
        {
            self.labels
                .insert(field.clone(), json!({ "displayName": name }));
        }
        if !self.order.contains(&field) {
            self.order.push(field);
        }
    }

    fn sort(&mut self, said: Said, down: bool) {
        self.said.push((said.text.clone(), down));
        let name = format!("Order {}", self.sorts.len() + 1);
        let field = self.field(said, &name);
        self.sorts
            .push(json!({ "property": field, "direction": if down { "DESC" } else { "ASC" } }));
    }

    fn whole(mut self, all: bool) -> Query {
        self.filters.insert(0, "file.ext == \"md\"".into());
        if self.order.first().is_none_or(|first| first != "file.name") {
            self.order.retain(|field| field != "file.name");
            self.order.insert(0, "file.name".into());
        }
        let mut view = Map::new();
        view.insert(
            "type".into(),
            json!(if self.list { "list" } else { "table" }),
        );
        view.insert(
            "name".into(),
            json!(if self.list { "List" } else { "Table" }),
        );
        view.insert("order".into(), json!(self.order));
        if !self.sorts.is_empty() {
            view.insert("sort".into(), self.sorts.into());
        }
        if let Some(group) = self.group {
            view.insert(
                "groupBy".into(),
                json!({ "property": group, "direction": "ASC" }),
            );
        }
        if let Some(limit) = self.limit {
            view.insert("limit".into(), json!(limit));
        }
        let mut whole = Map::new();
        whole.insert("filters".into(), json!({ "and": self.filters }));
        if !self.formulas.is_empty() {
            whole.insert("formulas".into(), self.formulas.into());
        }
        if !self.labels.is_empty() {
            whole.insert("properties".into(), self.labels.into());
        }
        whole.insert("views".into(), json!([view]));
        Query { whole, all }
    }
}

struct Reader<'a> {
    tokens: Vec<Token>,
    at: usize,
    sql: bool,
    keys: &'a [String],
    /// Whether it is about tasks, which have things to say themselves.
    tasks: bool,
    depth: usize,
}

impl<'a> Reader<'a> {
    fn new(source: &str, sql: bool, keys: &'a [String]) -> Result<Self> {
        Ok(Self {
            tokens: tokens(source, sql)?,
            at: 0,
            sql,
            keys,
            tasks: false,
            depth: 0,
        })
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn is_word(&self, ahead: usize, word: &str) -> bool {
        matches!(self.tokens.get(self.at + ahead), Some(Token::Word(own)) if own.eq_ignore_ascii_case(word))
    }

    fn word(&mut self, word: &str) -> bool {
        let there = self.is_word(0, word);
        self.at += usize::from(there);
        there
    }

    fn mark(&mut self, mark: &str) -> bool {
        let there = matches!(self.peek(), Some(Token::Mark(own)) if *own == mark);
        self.at += usize::from(there);
        there
    }

    fn need(&mut self, mark: &str) -> Result<()> {
        if self.mark(mark) {
            Ok(())
        } else {
            Err(self.lost(&format!("“{mark}” is missing")))
        }
    }

    /// What is wrong, and where.
    fn lost(&self, what: &str) -> String {
        match self.peek() {
            Some(token) => format!("{what} before “{}”", token.shown()),
            None => format!("{what} at the end"),
        }
    }

    // ------------------------------------------------------------ whole queries

    fn dataview(mut self) -> Result<Query> {
        let mut parts = Parts::default();
        match self.next() {
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("table") => {}
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("list") => parts.list = true,
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("calendar") => {
                return Err("CALENDAR queries cannot be shown here".into());
            }
            _ => return Err("A query starts with TABLE, LIST or TASK".into()),
        }
        if self.word("without") && !self.word("id") {
            return Err(self.lost("ID is missing"));
        }
        const CLAUSES: [&str; 6] = ["from", "where", "sort", "group", "flatten", "limit"];
        let ends =
            |own: &Self| own.peek().is_none() || CLAUSES.iter().any(|word| own.is_word(0, word));
        while !ends(&self) {
            let column = self.column()?;
            parts.show(column);
            if !self.mark(",") {
                break;
            }
        }
        while self.peek().is_some() {
            if self.word("from") {
                let from = self.origin()?;
                parts.filters.push(from.text);
            } else if self.word("where") {
                let test = self.either()?;
                parts.filters.push(test.text);
            } else if self.word("sort") {
                self.sorts(&mut parts)?;
            } else if self.is_word(0, "group") && self.is_word(1, "by") {
                self.at += 2;
                self.group(&mut parts)?;
            } else if self.word("limit") {
                parts.limit = Some(self.limit()?);
            } else if self.word("flatten") {
                return Err("FLATTEN is not supported here".into());
            } else {
                return Err(self.lost("Something is wrong"));
            }
        }
        Ok(parts.whole(false))
    }

    fn about_tasks(mut self) -> Result<TaskQuery> {
        let mut query = TaskQuery::default();
        self.word("task");
        while self.peek().is_some() {
            // What comes after the groups were made is about those.
            let grouped = query.group.is_some();
            let stage = match grouped {
                true => &mut query.groups,
                false => &mut query.lines,
            };
            if self.word("from") {
                query.from.push(self.origin()?.text);
            } else if self.word("where") {
                stage.tests.push(self.either()?.text);
            } else if self.word("sort") {
                let mut sorts = Parts::default();
                self.sorts(&mut sorts)?;
                // The last one has the last word.
                stage.sorts.splice(0..0, sorts.said);
            } else if self.word("limit") {
                let limit = usize::try_from(self.limit()?).unwrap_or(usize::MAX);
                stage.limit = Some(stage.limit.map_or(limit, |other| other.min(limit)));
            } else if self.is_word(0, "group") && self.is_word(1, "by") && !grouped {
                self.at += 2;
                query.group = Some(self.column()?.said.text);
            } else if self.word("flatten") {
                return Err("FLATTEN is not supported here".into());
            } else {
                return Err(self.lost("Something is wrong"));
            }
        }
        Ok(query)
    }

    fn sql(mut self) -> Result<Query> {
        let mut parts = Parts::default();
        for layout in ["grid", "html", "markdown"] {
            self.word(layout);
        }
        if self.is_word(0, "table") {
            return Err("Only notes can be asked for here, and no tables from other files".into());
        }
        if !self.word("select") {
            return Err("A query starts with SELECT".into());
        }
        self.word("distinct");
        let mut all = false;
        loop {
            if self.mark("*") {
                all = true;
            } else {
                let column = self.column()?;
                parts.show(column);
            }
            if !self.mark(",") {
                break;
            }
        }
        if !self.word("from") {
            return Err(self.lost("FROM is missing"));
        }
        match self.next() {
            Some(Token::Word(name))
                if ["files", "notes", "pages"].contains(&name.to_lowercase().as_str()) => {}
            // More than others have: only what is in a folder.
            Some(Token::Name(folder) | Token::Text(folder)) => {
                parts
                    .filters
                    .push(format!("file.inFolder({})", quote(&folder)));
            }
            Some(other) => {
                return Err(format!(
                    "There is no table “{}”. Notes are in “files”",
                    other.shown()
                ));
            }
            None => return Err("The name of a table is missing. Notes are in “files”".into()),
        }
        if self.word("where") {
            let test = self.either()?;
            parts.filters.push(test.text);
        }
        if self.is_word(0, "group") && self.is_word(1, "by") {
            self.at += 2;
            self.group(&mut parts)?;
        }
        if self.is_word(0, "order") && self.is_word(1, "by") {
            self.at += 2;
            self.sorts(&mut parts)?;
        }
        if self.word("limit") {
            parts.limit = Some(self.limit()?);
        }
        match self.peek() {
            Some(token) => Err(format!("“{}” is not supported here", token.shown())),
            None => Ok(parts.whole(all)),
        }
    }

    fn column(&mut self) -> Result<Column> {
        let start = self.at;
        let said = self.either()?;
        let said = Said {
            text: said.text.clone(),
            level: said.level,
            field: said.field,
        };
        let source: Vec<String> = self.tokens[start..self.at]
            .iter()
            .map(Token::shown)
            .collect();
        let mut source = source.join(" ");
        for (from, to) in [
            (" . ", "."),
            (" (", "("),
            ("( ", "("),
            (" )", ")"),
            (" ,", ","),
        ] {
            source = source.replace(from, to);
        }
        let name = if self.word("as") {
            match self.next() {
                Some(Token::Word(name) | Token::Name(name) | Token::Text(name)) => Some(name),
                _ => return Err("A name is missing after AS".into()),
            }
        } else {
            None
        };
        Ok(Column { said, name, source })
    }

    fn sorts(&mut self, parts: &mut Parts) -> Result<()> {
        loop {
            let said = self.either()?;
            let down = self.word("desc") || self.word("descending");
            if !down && !self.word("asc") {
                self.word("ascending");
            }
            parts.sort(said, down);
            if !self.mark(",") {
                return Ok(());
            }
        }
    }

    fn group(&mut self, parts: &mut Parts) -> Result<()> {
        let column = self.column()?;
        let name = column.name.unwrap_or(column.source);
        parts.group = Some(parts.field(column.said, &name));
        Ok(())
    }

    fn limit(&mut self) -> Result<u64> {
        let number = match self.next() {
            Some(Token::Number(number)) => number.parse().ok(),
            _ => None,
        };
        number.ok_or_else(|| "LIMIT needs a whole number".into())
    }

    // ------------------------------------------------------------ where notes are from

    fn origin(&mut self) -> Result<Said> {
        let mut left = self.origins()?;
        while self.word("or") || self.mark("||") || self.mark("|") {
            let right = self.origins()?;
            left = Said::at(1, format!("{} || {}", left.text, right.text));
        }
        Ok(left)
    }

    fn origins(&mut self) -> Result<Said> {
        let mut left = self.one_origin()?;
        while self.word("and") || self.mark("&&") || self.mark("&") {
            let right = self.one_origin()?;
            left = Said::at(2, format!("{} && {}", left.least(2), right.least(2)));
        }
        Ok(left)
    }

    fn one_origin(&mut self) -> Result<Said> {
        self.deeper()?;
        let said = match self.next() {
            Some(Token::Mark("-" | "!")) => {
                let inner = self.one_origin()?;
                Said::at(6, format!("!{}", inner.least(WHOLE)))
            }
            Some(Token::Mark("(")) => {
                let inner = self.origin()?;
                self.need(")")?;
                inner
            }
            Some(Token::Tag(tag)) => Said::whole(format!("file.hasTag({})", quote(&tag))),
            Some(Token::Text(folder)) => Said::whole(format!("file.inFolder({})", quote(&folder))),
            Some(Token::Link(path)) if path.is_empty() => Said::whole("file.hasLink(this.file)"),
            Some(Token::Link(path)) => Said::whole(format!("file.hasLink({})", quote(&path))),
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("outgoing") => {
                self.need("(")?;
                let Some(Token::Link(path)) = self.next() else {
                    return Err("outgoing() needs a link".into());
                };
                self.need(")")?;
                let link = if path.is_empty() {
                    "this.file".into()
                } else {
                    format!("link({})", quote(&path))
                };
                Said::whole(format!("file.backlinks.contains({link})"))
            }
            _ => return Err("FROM needs a #tag, a \"folder\" or a [[link]]".into()),
        };
        self.depth -= 1;
        Ok(said)
    }

    // ------------------------------------------------------------ expressions

    fn deeper(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > 60 {
            Err("This is nested too deeply".into())
        } else {
            Ok(())
        }
    }

    fn either(&mut self) -> Result<Said> {
        self.deeper()?;
        let mut left = self.both()?;
        while self.word("or") || (!self.sql && (self.mark("||") || self.mark("|"))) {
            let right = self.both()?;
            left = Said::at(1, format!("{} || {}", left.least(1), right.least(1)));
        }
        self.depth -= 1;
        Ok(left)
    }

    fn both(&mut self) -> Result<Said> {
        let mut left = self.not()?;
        while self.word("and") || self.mark("&&") || self.mark("&") {
            let right = self.not()?;
            left = Said::at(2, format!("{} && {}", left.least(2), right.least(2)));
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Said> {
        if self.sql && self.word("not") {
            self.deeper()?;
            let inner = self.not()?;
            self.depth -= 1;
            return Ok(denied(&inner));
        }
        self.compared()
    }

    fn compared(&mut self) -> Result<Said> {
        let left = self.sum()?;
        if self.sql {
            if self.word("is") {
                let not = self.word("not");
                if !self.word("null") {
                    return Err(self.lost("NULL is missing"));
                }
                let empty = left.dot("isEmpty()");
                return Ok(if not {
                    Said::at(6, format!("!{}", empty.text))
                } else {
                    empty
                });
            }
            let not = self.word("not");
            let found = if self.word("like") {
                let Some(Token::Text(pattern)) = self.next() else {
                    return Err("LIKE needs a text in quotes".into());
                };
                Some(like(&left, &pattern))
            } else if self.word("in") {
                self.need("(")?;
                let list = self.list(")")?;
                Some(Said::whole(format!("[{list}].contains({})", left.text)))
            } else if self.word("between") {
                let low = self.sum()?;
                if !self.word("and") {
                    return Err(self.lost("AND is missing"));
                }
                let high = self.sum()?;
                let (own, low, high) = (left.least(5), low.least(5), high.least(5));
                Some(Said::at(2, format!("{own} >= {low} && {own} <= {high}")))
            } else {
                None
            };
            match found {
                Some(found) if not => return Ok(denied(&found)),
                Some(found) => return Ok(found),
                None if not => return Err(self.lost("Something is missing after NOT")),
                None => {}
            }
        }
        for (mark, to) in [
            ("==", "=="),
            ("=", "=="),
            ("!=", "!="),
            ("<>", "!="),
            (">=", ">="),
            ("<=", "<="),
            (">", ">"),
            ("<", "<"),
        ] {
            if !self.mark(mark) {
                continue;
            }
            let right = self.sum()?;
            let level = if matches!(to, "==" | "!=") { 3 } else { 4 };
            let text = format!("{} {to} {}", left.least(5), right.least(5));
            // To SQL what is missing is no different from anything.
            if self.sql && to == "!=" {
                return Ok(Said::at(
                    2,
                    format!("{text} && !{}", left.dot("isEmpty()").text),
                ));
            }
            return Ok(Said::at(level, text));
        }
        Ok(left)
    }

    fn sum(&mut self) -> Result<Said> {
        let mut left = self.product()?;
        loop {
            let mark = if self.mark("+") {
                "+"
            } else if self.mark("-") {
                "-"
            } else if self.sql && self.mark("||") {
                "+ \"\" +"
            } else {
                return Ok(left);
            };
            let right = self.product()?;
            left = Said::at(5, format!("{} {mark} {}", left.least(5), right.least(6)));
        }
    }

    fn product(&mut self) -> Result<Said> {
        let mut left = self.single()?;
        while let Some(mark) = ["*", "/", "%"].into_iter().find(|mark| self.mark(mark)) {
            let right = self.single()?;
            left = Said::at(
                6,
                format!("{} {mark} {}", left.least(6), right.least(WHOLE)),
            );
        }
        Ok(left)
    }

    fn single(&mut self) -> Result<Said> {
        self.deeper()?;
        let said = if self.mark("!") {
            denied(&self.single()?)
        } else if self.mark("-") {
            let inner = self.single()?;
            Said::at(6, format!("-{}", inner.least(WHOLE)))
        } else {
            self.primary()?
        };
        self.depth -= 1;
        Ok(said)
    }

    fn list(&mut self, end: &str) -> Result<String> {
        Ok(self
            .items(end)?
            .iter()
            .map(|item| item.text.clone())
            .collect::<Vec<_>>()
            .join(", "))
    }

    fn items(&mut self, end: &str) -> Result<Vec<Said>> {
        let mut out = Vec::new();
        if self.mark(end) {
            return Ok(out);
        }
        loop {
            // The star of `count(*)` is said to be too much where that is.
            if self.mark("*") {
                out.push(Said::whole("*"));
            } else {
                out.push(self.either()?);
            }
            if self.mark(end) {
                return Ok(out);
            }
            self.need(",")?;
        }
    }

    fn primary(&mut self) -> Result<Said> {
        let mut said = match self.next() {
            Some(Token::Text(text)) => Said::whole(quote(&text)),
            Some(Token::Known(text)) => Said::whole(text),
            Some(Token::Link(path)) if path.is_empty() => Said::whole("this.file"),
            Some(Token::Link(path)) => Said::whole(format!("link({})", quote(&path))),
            Some(Token::Tag(tag)) => Said::whole(quote(&format!("#{tag}"))),
            Some(Token::Number(number)) => match number.parse::<f64>() {
                Ok(_) => Said::whole(number),
                Err(_) => return Err(format!("“{number}” is not a number")),
            },
            Some(Token::Mark("(")) => {
                let inner = self.either()?;
                self.need(")")?;
                return Ok(Said {
                    field: None,
                    ..inner
                });
            }
            Some(Token::Mark("[")) if !self.sql => {
                let list = self.list("]")?;
                Said::whole(format!("[{list}]"))
            }
            Some(Token::Name(name)) => self.named(&name)?,
            Some(Token::Word(word)) => {
                let lower = word.to_lowercase();
                if self.mark("(") {
                    let arguments = self.items(")")?;
                    call(&lower, &arguments)?
                } else {
                    match lower.as_str() {
                        "true" | "false" | "null" => Said::whole(lower),
                        "file" | "this" if self.mark(".") => self.member(&lower)?,
                        // Each row stands for itself in a group here.
                        "rows" if self.mark(".") => return self.primary(),
                        _ => self.named(&word)?,
                    }
                }
            }
            _ => {
                self.at -= 1;
                return Err(self.lost("Something is missing"));
            }
        };
        loop {
            if self.mark(".") {
                let Some(Token::Word(name)) = self.next() else {
                    return Err(self.lost("A name is missing"));
                };
                said = Said::whole(format!("{}.{name}", said.least(WHOLE)));
            } else if !self.sql && self.mark("[") {
                let index = self.either()?;
                self.need("]")?;
                said = Said::whole(format!("{}[{}]", said.least(WHOLE), index.text));
            } else {
                return Ok(said);
            }
        }
    }

    /// What follows `file.` or `this.`.
    fn member(&mut self, of: &str) -> Result<Said> {
        let Some(Token::Word(name)) = self.next() else {
            return Err(self.lost("A name is missing"));
        };
        let lower = name.to_lowercase();
        if of == "this" && lower == "file" {
            if !self.mark(".") {
                return Ok(Said::whole("this.file"));
            }
            let inner = self.member("file")?;
            return Ok(Said::whole(format!("this.{}", inner.text)));
        }
        if of == "this" {
            return Ok(Said::whole(format!("this[{}]", quote(self.key(&name)))));
        }
        let known = match lower.as_str() {
            "link" | "name" => "name",
            "ctime" | "cday" => "ctime",
            "mtime" | "mday" => "mtime",
            "tags" | "etags" => "tags",
            "outlinks" => "links",
            "inlinks" => "backlinks",
            "folder" | "path" | "size" | "ext" => &lower,
            // The first day that its name has in it, as with daily notes.
            "day" => {
                return Ok(Said::whole(
                    "date(file.name.replace(/^.*?(\\d{4}-\\d{2}-\\d{2}).*$/, \"$1\"))",
                ));
            }
            _ => return Err(format!("There is no “file.{name}” here")),
        };
        let field = format!("file.{known}");
        // As a link it is compared to links.
        let text = if lower == "link" {
            "file.asLink()".to_owned()
        } else {
            field.clone()
        };
        Ok(Said {
            text,
            level: WHOLE,
            field: Some(field),
        })
    }

    /// The key that notes have for a name, which may have to be written with other marks in a query.
    fn key<'b>(&'b self, name: &'b str) -> &'b str {
        let plain = tasks::plain;
        let same = self.keys.iter().find(|key| key.as_str() == name);
        let alike = || self.keys.iter().find(|key| plain(key) == plain(name));
        same.or_else(alike).map_or(name, String::as_str)
    }

    fn named(&self, name: &str) -> Result<Said> {
        if self.sql {
            let field = match name.to_lowercase().as_str() {
                "name" | "basename" => Some("file.name"),
                "path" => Some("file.path"),
                "folder" => Some("file.folder"),
                "created_at" | "ctime" => Some("file.ctime"),
                "modified_at" | "mtime" => Some("file.mtime"),
                "file_size" => Some("file.size"),
                _ => None,
            };
            // A property that notes do have goes first.
            let own = self.keys.iter().any(|key| key.eq_ignore_ascii_case(name));
            if let Some(field) = field.filter(|_| !own) {
                return Ok(Said {
                    text: field.into(),
                    level: WHOLE,
                    field: Some(field.into()),
                });
            }
        }
        if self.tasks && tasks::OWN.contains(&tasks::plain(name).as_str()) {
            return Ok(Said::whole(name));
        }
        let key = self.key(name);
        Ok(Said {
            text: field(Scope::Note, key),
            level: WHOLE,
            field: Some(format!("note.{key}")),
        })
    }
}

/// The opposite, which for something missing is true.
fn denied(said: &Said) -> Said {
    Said::at(6, format!("!{}", said.dot("isTruthy()").text))
}

/// `LIKE` as a pattern: `%` is anything, and `_` any one letter.
fn like(said: &Said, pattern: &str) -> Said {
    let mut out = String::from("/^");
    for c in pattern.chars() {
        match c {
            '%' => out.push_str(".*"),
            '_' => out.push('.'),
            c if c.is_alphanumeric() || c == ' ' || !c.is_ascii() => out.push(c),
            c => out.extend(['\\', c]),
        }
    }
    let there = format!("!{}", said.dot("isEmpty()").text);
    Said::at(
        2,
        format!(
            "{there} && {out}$/is.matches({})",
            said.dot("toString()").text
        ),
    )
}

/// The marks for parts of a day, which Dataview has from another place than Obsidian.
fn format_of(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        out.push(match c {
            'y' => 'Y',
            'd' => 'D',
            'L' => 'M',
            'c' | 'E' => 'd',
            c => c,
        });
    }
    out
}

fn call(name: &str, arguments: &[Said]) -> Result<Said> {
    let all = |list: &[Said]| {
        list.iter()
            .map(|one| one.text.clone())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let ("count" | "sum" | "avg" | "total" | "group_concat", [Said { text, .. }]) =
        (name, arguments)
        && (name != "sum" || text == "*")
    {
        return Err(format!(
            "{}() over several notes is not supported here",
            name.to_uppercase()
        ));
    }
    let method = |to: &str| match arguments {
        [subject, rest @ ..] => Ok(subject.dot(&format!("{to}({})", all(rest)))),
        [] => Err(format!("{name}() needs something in its brackets")),
    };
    Ok(match (name, arguments) {
        ("contains" | "icontains" | "econtains", [_, _]) => method("contains")?,
        ("containsword", [_, _]) => method("contains")?,
        ("startswith", _) => method("startsWith")?,
        ("endswith", _) => method("endsWith")?,
        ("length", [subject]) => subject.dot("length"),
        (
            "lower" | "join" | "replace" | "split" | "reverse" | "unique" | "flat" | "sort" | "abs"
            | "ceil" | "floor" | "round" | "trim" | "title" | "slice" | "sum" | "map" | "filter",
            _,
        ) => method(name)?,
        ("trunc", _) => method("floor")?,
        ("average", _) => method("mean")?,
        ("regexmatch", [pattern, subject]) => pattern_of(pattern, subject, true)?,
        ("regextest", [pattern, subject]) => pattern_of(pattern, subject, false)?,
        ("choice" | "iif", [_, _, _]) => Said::whole(format!("if({})", all(arguments))),
        ("default" | "ldefault" | "ifnull" | "coalesce", [value, other]) => Said::whole(format!(
            "if({}, {}, {})",
            value.dot("isEmpty()").text,
            other.text,
            value.text
        )),
        ("nonnull", [value]) => Said::whole(value.text.clone()),
        ("dateformat", [value, format]) => {
            value.dot(&format!("format({})", format_of(&format.text)))
        }
        ("date", [value]) if value.text == "\"now\"" => Said::whole("today()"),
        ("datetime", [value]) if value.text == "\"now\"" => Said::whole("now()"),
        ("date" | "datetime", [value]) => Said::whole(format!("date({})", value.text)),
        ("string", [_]) => method("toString")?,
        ("number" | "min" | "max" | "link" | "list", _) => {
            Said::whole(format!("{name}({})", all(arguments)))
        }
        ("array", _) => Said::whole(format!("[{}]", all(arguments))),
        _ => return Err(format!("There is no {name}() here that takes this")),
    })
}

fn pattern_of(pattern: &Said, subject: &Said, whole: bool) -> Result<Said> {
    let text: Option<String> = serde_json::from_str(&pattern.text).ok();
    let text = text
        .ok_or("A pattern has to be a text in quotes")?
        .replace('/', "\\/");
    let text = if whole { format!("^(?:{text})$") } else { text };
    Ok(Said::whole(format!("/{text}/.matches({})", subject.text)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formula;

    fn whole(dialect: Dialect, source: &str) -> Json {
        let keys = [
            "Due Date".to_owned(),
            "status".to_owned(),
            "done".to_owned(),
        ];
        let query =
            read(dialect, source, &keys).unwrap_or_else(|error| panic!("{source}: {error}"));
        let whole = Json::Object(query.whole);
        let formulas = whole["formulas"]
            .as_object()
            .into_iter()
            .flat_map(Map::values);
        for text in whole["filters"]["and"]
            .as_array()
            .unwrap()
            .iter()
            .chain(formulas)
        {
            let text = text.as_str().unwrap();
            assert!(formula::parse(text).is_ok(), "{source}: {text}");
        }
        whole
    }

    #[test]
    fn dataview_becomes_a_base() {
        let base = whole(
            Dialect::Dataview,
            "TABLE without id file.link AS Note, due-date, rating * 2 as \"Twice\", dateformat(file.mtime, \"yyyy-MM-dd\")\n\
             FROM (#book or \"Work/Now\") and -#old\nwhere !done and rating >= 3 AND due-date < date(today) + dur(7 days)\n\
             SORT rating DESC, file.name\nLIMIT 5",
        );
        assert_eq!(
            base["filters"]["and"],
            json!([
                "file.ext == \"md\"",
                "(file.hasTag(\"book\") || file.inFolder(\"Work/Now\")) && !file.hasTag(\"old\")",
                "!done.isTruthy() && rating >= 3 && note[\"Due Date\"] < today() + \"7 days\"",
            ])
        );
        assert_eq!(base["formulas"]["Twice"], "rating * 2");
        let view = &base["views"][0];
        assert_eq!(view["order"][0], "file.name");
        assert_eq!(view["order"][1], "note.Due Date");
        assert_eq!(view["order"][2], "formula.Twice");
        assert_eq!(
            base["formulas"]
                .as_object()
                .unwrap()
                .values()
                .nth(1)
                .unwrap(),
            "file.mtime.format(\"YYYY-MM-DD\")"
        );
        assert_eq!(base["properties"]["file.name"]["displayName"], "Note");
        assert_eq!(
            view["sort"],
            json!([
                { "property": "note.rating", "direction": "DESC" },
                { "property": "file.name", "direction": "ASC" },
            ])
        );
        assert_eq!(view["limit"], 5);
        let list = whole(
            Dialect::Dataview,
            "LIST FROM [[]] WHERE contains(status, \"a\") GROUP BY status",
        );
        assert_eq!(list["views"][0]["type"], "list");
        assert_eq!(list["views"][0]["groupBy"]["property"], "note.status");
        assert_eq!(list["filters"]["and"][1], "file.hasLink(this.file)");
        whole(Dialect::Dataview, "LIST");
        whole(
            Dialect::Dataview,
            "table rows.file.link from outgoing([[A b]]) where file = this.file or regexmatch(\"a/b.*\", status)",
        );
    }

    #[test]
    fn tasks_are_asked_for_with_formulas() {
        let read = |source: &str| {
            let keys = ["Due".to_owned(), "Completed".to_owned()];
            read_tasks(Dialect::Dataview, source, &keys)
        };
        let query = read(
            "TASK\nFROM -\"07 - Archives\" AND -\"99 - Meta\"\n\
             WHERE !completed AND text != \"\" AND (!file.day OR file.day >= date(today) - dur(180 days))\n\
             SORT due, text DESC\nLIMIT 9\nGROUP BY file.link\nSORT length(rows) DESC\nLIMIT 2",
        );
        let query = query.unwrap().unwrap();
        assert_eq!(
            query.from,
            ["!file.inFolder(\"07 - Archives\") && !file.inFolder(\"99 - Meta\")"]
        );
        assert!(query.lines.tests[0].starts_with("!completed.isTruthy() && text != \"\" && ("));
        assert_eq!(query.lines.sorts, [("Due".into(), false), ("text".into(), true)]);
        assert_eq!(query.lines.limit, Some(9));
        assert_eq!(query.group.as_deref(), Some("file.asLink()"));
        assert_eq!(query.groups.sorts, [("rows.length".into(), true)]);
        assert_eq!(query.groups.limit, Some(2));
        assert!(read("TABLE a").is_none() && read("").is_none());
        assert!(read("task flatten x").unwrap().unwrap_err().contains("FLATTEN"));
        assert!(read("TASK WHERE").unwrap().is_err());
    }

    #[test]
    fn sql_becomes_a_base() {
        let base = whole(
            Dialect::Sql,
            "-- all\nSELECT name, status AS \"State\", \"Due Date\", length(name) FROM files\n\
             WHERE status <> 'it''s' AND path LIKE 'Work/%' AND (due_date IS NOT NULL OR NOT done)\n\
             AND status IN ('a', 'b') and rating between 1 and 5\nORDER BY due_date DESC LIMIT 10;",
        );
        assert_eq!(
            base["filters"]["and"][1],
            "status != \"it's\" && !status.isEmpty() && \
            !file.path.isEmpty() && /^Work\\/.*$/is.matches(file.path.toString()) && \
            (!note[\"Due Date\"].isEmpty() || !done.isTruthy()) && [\"a\", \"b\"].contains(status) && \
            rating >= 1 && rating <= 5"
        );
        assert_eq!(base["properties"]["note.status"]["displayName"], "State");
        assert_eq!(
            base["views"][0]["order"],
            json!([
                "file.name",
                "note.status",
                "note.Due Date",
                "formula.length(name)"
            ])
        );
        assert!(read(Dialect::Sql, "select * from notes", &[]).unwrap().all);
    }

    #[test]
    fn what_a_query_cannot_do_here_is_said() {
        for (dialect, source, about) in [
            (Dialect::Dataview, "CALENDAR file.day", "CALENDAR queries"),
            (Dialect::Dataview, "TABLE a FROM b", "FROM needs"),
            (Dialect::Dataview, "TABLE a FLATTEN b", "FLATTEN"),
            (
                Dialect::Dataview,
                "TABLE a WHERE (b",
                "is missing at the end",
            ),
            (Dialect::Dataview, "", "starts with"),
            (Dialect::Sql, "select count(*) from files", "COUNT()"),
            (Dialect::Sql, "select a from tasks", "no table “tasks”"),
            (Dialect::Sql, "select a from files join b", "“join”"),
            (Dialect::Sql, "delete from files", "starts with SELECT"),
            (Dialect::Sql, "select 'a from files", "without another"),
        ] {
            let error = read(dialect, source, &[]).unwrap_err();
            assert!(error.contains(about), "{source}: {error}");
        }
        let deep = format!("TABLE {}1", "(".repeat(10_000));
        assert!(read(Dialect::Dataview, &deep, &[]).is_err());
        assert!(
            read(
                Dialect::Dataview,
                &format!("LIST FROM {}", "-".repeat(10_000)),
                &[]
            )
            .is_err()
        );
    }
}
