//! Formulas over a row's properties, such as `if(prop("Done"), "✓", dateBetween(prop("Due"), now(), "days"))`.
//!
//! What Obsidian writes in its bases is read as well: `Due.format("YYYY")`, `note["Tags"].length`.
//! `to_base` turns one of our own formulas into one that Obsidian understands.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use chrono::{Datelike, Days, Months, TimeDelta, Timelike};

use crate::database::{Calculation, Value, natural, plain_number};
use crate::date::{DateRange, Stamp};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

fn fail<T>(text: impl Into<String>) -> Result<T> {
    Err(Error(text.into()))
}

/// How deep an expression may nest, so that a hostile one cannot exhaust the stack.
const NESTING: usize = 64;

/// How long one may be: a long chain is a deep tree too.
const LENGTH: usize = 3000;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Name(String),
    Mark(&'static str),
    /// `/x/i`: what is between the slashes, and the letters after them.
    Pattern(String, String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Expr {
    Value(Value),
    Property(String),
    /// `note.x`, `formula.x` or `file.x`.
    Field(Scope, String),
    Call(String, Vec<Expr>),
    /// `x.length`
    Member(Box<Expr>, String),
    /// `x[0]`
    Index(Box<Expr>, Box<Expr>),
    /// `x.contains(y)`
    Method(Box<Expr>, String, Vec<Expr>),
    List(Vec<Expr>),
    /// `/x/i`
    Pattern(String, String),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    Note,
    Formula,
    File,
}

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Formula => "formula",
            Self::File => "file",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        [Self::Note, Self::Formula, Self::File]
            .into_iter()
            .find(|scope| scope.name() == name)
    }
}

/// The tokens, and whether any is a word that only formulas of our own have.
fn tokens(source: &str) -> Result<(Vec<Token>, bool)> {
    // Longer marks first, so that `>=` is not read as `>`.
    const MARKS: [&str; 23] = [
        "==", "!=", ">=", "<=", "&&", "||", "(", ")", ",", "+", "-", "*", "/", "%", "^", ">", "<",
        "?", ":", "!", ".", "[", "]",
    ];
    let mut out = Vec::new();
    let mut own = false;
    let mut rest = source;
    while let Some(c) = rest.chars().next() {
        if c.is_whitespace() {
            rest = &rest[c.len_utf8()..];
        } else if c == '"' || c == '\'' {
            let mut text = String::new();
            let mut chars = rest.char_indices().skip(1);
            loop {
                match chars.next() {
                    None => return fail("A text is missing its closing quote"),
                    Some((at, end)) if end == c => {
                        rest = &rest[at + 1..];
                        break;
                    }
                    Some((_, '\\')) => match chars.next() {
                        Some((_, 'n')) => text.push('\n'),
                        Some((_, other)) => text.push(other),
                        None => return fail("A text is missing its closing quote"),
                    },
                    Some((_, other)) => text.push(other),
                }
            }
            out.push(Token::Text(text));
        } else if c.is_ascii_digit()
            || (c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit()))
        {
            // A dot with no digit after it leads to a function: `2.round()`.
            let digit = |at: usize| rest.as_bytes().get(at).is_some_and(u8::is_ascii_digit);
            let end = rest
                .char_indices()
                .find(|&(at, c)| !c.is_ascii_digit() && !(c == '.' && digit(at + 1)))
                .map_or(rest.len(), |(at, _)| at);
            match rest[..end].parse() {
                Ok(number) => out.push(Token::Number(number)),
                Err(_) => return fail(format!("“{}” is not a number", &rest[..end])),
            }
            rest = &rest[end..];
        } else if c.is_alphabetic() || c == '_' {
            let end = rest
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(rest.len());
            let word = match &rest[..end] {
                "and" => Some("&&"),
                "or" => Some("||"),
                "not" => Some("!"),
                _ => None,
            };
            own |= word.is_some();
            out.push(word.map_or_else(|| Token::Name(rest[..end].to_owned()), Token::Mark));
            rest = &rest[end..];
        } else if c == '/' && !ends_operand(out.last()) {
            let mut guarded = false;
            let mut set = false;
            let end = rest.char_indices().skip(1).find(|&(_, c)| {
                let ends = c == '/' && !guarded && !set;
                set = if guarded {
                    set
                } else {
                    (set || c == '[') && c != ']'
                };
                guarded = c == '\\' && !guarded;
                ends
            });
            let Some((end, _)) = end else {
                return fail("A pattern is missing its closing slash");
            };
            let pattern = rest[1..end].to_owned();
            rest = &rest[end + 1..];
            let flags = rest
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(rest.len());
            out.push(Token::Pattern(pattern, rest[..flags].to_owned()));
            rest = &rest[flags..];
        } else if let Some(mark) = MARKS.into_iter().find(|mark| rest.starts_with(mark)) {
            out.push(Token::Mark(mark));
            rest = &rest[mark.len()..];
        } else {
            return fail(format!("“{c}” does not belong in a formula"));
        }
        if out.len() > LENGTH {
            return fail("The formula is too long");
        }
    }
    Ok((out, own))
}

fn ends_operand(token: Option<&Token>) -> bool {
    match token {
        Some(Token::Mark(mark)) => matches!(*mark, ")" | "]"),
        token => token.is_some(),
    }
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
    /// Whether something was met that Obsidian does not know.
    own: bool,
    /// Whether something was met that only Obsidian writes.
    foreign: bool,
}

impl Parser {
    fn take(&mut self, mark: &str) -> bool {
        let found = matches!(self.tokens.get(self.at), Some(Token::Mark(next)) if *next == mark);
        self.at += usize::from(found);
        found
    }

    fn expect(&mut self, mark: &str) -> Result<()> {
        if self.take(mark) {
            Ok(())
        } else {
            fail(format!("“{mark}” is missing"))
        }
    }

    fn expression(&mut self) -> Result<Expr> {
        let test = self.binary(0)?;
        if !self.take("?") {
            return Ok(test);
        }
        self.own = true;
        self.depth += 1;
        if self.depth > NESTING {
            return fail("The formula nests too deeply");
        }
        let yes = self.expression()?;
        self.expect(":")?;
        let no = self.expression()?;
        self.depth -= 1;
        Ok(Expr::Call("if".into(), vec![test, yes, no]))
    }

    fn binary(&mut self, level: usize) -> Result<Expr> {
        // Loosest first.
        const LEVELS: [&[&str]; 6] = [
            &["||"],
            &["&&"],
            &["==", "!="],
            &[">=", "<=", ">", "<"],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        let Some(marks) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.binary(level + 1)?;
        while let Some(mark) = marks.iter().find(|mark| self.take(mark)) {
            let right = self.binary(level + 1)?;
            left = Expr::Binary(mark, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    /// Every way to nest passes through here, so this is where depth is counted.
    fn unary(&mut self) -> Result<Expr> {
        self.depth += 1;
        if self.depth > NESTING {
            return fail("The formula nests too deeply");
        }
        let out = self.unary_inner()?;
        self.depth -= 1;
        Ok(out)
    }

    fn unary_inner(&mut self) -> Result<Expr> {
        for mark in ["-", "!"] {
            if self.take(mark) {
                return Ok(Expr::Unary(mark, Box::new(self.unary()?)));
            }
        }
        let base = self.primary()?;
        let base = self.tail(base)?;
        if self.take("^") {
            self.own = true;
            // Groups to the right, as in mathematics.
            let power = self.unary()?;
            return Ok(Expr::Binary("^", Box::new(base), Box::new(power)));
        }
        Ok(base)
    }

    /// What follows a value: `.length`, `.contains(…)`, `[0]`.
    fn tail(&mut self, mut base: Expr) -> Result<Expr> {
        loop {
            // `note`, `formula` and `file` only say where to look.
            let scope = match &base {
                Expr::Property(name) => Scope::parse(name),
                _ => None,
            };
            if self.take(".") {
                self.foreign = true;
                let Some(Token::Name(name)) = self.tokens.get(self.at).cloned() else {
                    return fail("A name is missing after “.”");
                };
                self.at += 1;
                base = if self.take("(") {
                    Expr::Method(Box::new(base), name, self.list(")")?)
                } else if let Some(scope) = scope {
                    Expr::Field(scope, name)
                } else {
                    Expr::Member(Box::new(base), name)
                };
            } else if self.take("[") {
                self.foreign = true;
                let index = self.expression()?;
                self.expect("]")?;
                base = match (scope, index) {
                    (Some(scope), Expr::Value(Value::Text(name))) => Expr::Field(scope, name),
                    (_, index) => Expr::Index(Box::new(base), Box::new(index)),
                };
            } else {
                return Ok(base);
            }
        }
    }

    /// Expressions with commas between them, up to and with `end`.
    fn list(&mut self, end: &str) -> Result<Vec<Expr>> {
        let mut out = Vec::new();
        if self.take(end) {
            return Ok(out);
        }
        loop {
            out.push(self.expression()?);
            if self.take(end) {
                return Ok(out);
            }
            self.expect(",")?;
        }
    }

    fn primary(&mut self) -> Result<Expr> {
        let Some(token) = self.tokens.get(self.at).cloned() else {
            return fail("The formula stops too early");
        };
        self.at += 1;
        match token {
            Token::Number(number) => Ok(Expr::Value(Value::Number(number))),
            Token::Text(text) => Ok(Expr::Value(Value::Text(text))),
            Token::Pattern(pattern, flags) => {
                self.foreign = true;
                Ok(Expr::Pattern(pattern, flags))
            }
            Token::Mark("(") => {
                let inner = self.expression()?;
                self.expect(")")?;
                Ok(inner)
            }
            Token::Mark("[") => {
                self.foreign = true;
                Ok(Expr::List(self.list("]")?))
            }
            Token::Mark(mark) => fail(format!("“{mark}” is out of place")),
            Token::Name(name) => {
                if !self.take("(") {
                    return match name.as_str() {
                        "true" => Ok(Expr::Value(Value::Checked(true))),
                        "false" => Ok(Expr::Value(Value::Checked(false))),
                        "null" => Ok(Expr::Value(Value::Empty)),
                        "pi" | "e" => {
                            self.own = true;
                            Ok(Expr::Value(Value::Number(if name == "e" {
                                std::f64::consts::E
                            } else {
                                std::f64::consts::PI
                            })))
                        }
                        // A one-word property may go without `prop("…")`.
                        _ => Ok(Expr::Property(name)),
                    };
                }
                let arguments = self.list(")")?;
                match (name.as_str(), arguments.as_slice()) {
                    ("prop", [Expr::Value(Value::Text(name))]) => {
                        self.own = true;
                        Ok(Expr::Property(name.clone()))
                    }
                    ("prop", _) => fail("prop needs the name of a property, in quotes"),
                    _ => Ok(Expr::Call(name, arguments)),
                }
            }
        }
    }
}

/// A formula taken apart.
pub(crate) struct Parsed {
    pub expr: Expr,
    pub own: bool,
    pub foreign: bool,
}

pub(crate) fn parse(source: &str) -> Result<Parsed> {
    let (tokens, own) = tokens(source)?;
    let mut parser = Parser {
        tokens,
        at: 0,
        depth: 0,
        own,
        foreign: false,
    };
    let expr = parser.expression()?;
    if parser.at < parser.tokens.len() {
        return fail("There is something after the end of the formula");
    }
    Ok(Parsed {
        expr,
        own: parser.own,
        foreign: parser.foreign,
    })
}

type LookUp<'a> = &'a dyn Fn(&str) -> Option<Value>;

thread_local! {
    /// Formulas taken apart before. The same few are worked out for row after row.
    static KNOWN: RefCell<HashMap<String, Rc<Result<Parsed>>>> = RefCell::default();
}

fn parse_once(source: &str) -> Rc<Result<Parsed>> {
    KNOWN.with_borrow_mut(|known| {
        if let Some(parsed) = known.get(source) {
            return parsed.clone();
        }
        if known.len() > 500 {
            known.clear();
        }
        let parsed = Rc::new(parse(source));
        known.insert(source.to_owned(), parsed.clone());
        parsed
    })
}

/// Works a formula out. `look_up` gives the value of a property, or `None` if there is none.
pub fn evaluate(source: &str, look_up: LookUp) -> Result<Value> {
    work(source, look_up, false)
}

/// The same for what is sure to be Obsidian's, down to where the two differ.
pub(crate) fn evaluate_foreign(source: &str, look_up: LookUp) -> Result<Value> {
    work(source, look_up, true)
}

fn work(source: &str, look_up: LookUp, foreign: bool) -> Result<Value> {
    if source.trim().is_empty() {
        return Ok(Value::Empty);
    }
    let parsed = parse_once(source);
    let parsed = parsed.as_ref().as_ref().map_err(Clone::clone)?;
    let scope = |name: &str| match name {
        // `date(x)` is the day of the month to us, but only a date to Obsidian.
        FOREIGN => Some(Value::Checked(foreign || parsed.foreign)),
        name => look_up(name),
    };
    run(&parsed.expr, &scope)
}

/// What is looked up to know whether a formula is Obsidian's.
const FOREIGN: &str = "date()";

/// Whether a value counts as true, as for a filter.
pub(crate) fn holds(value: &Value) -> bool {
    truth(value)
}

fn truth(value: &Value) -> bool {
    match value {
        Value::Number(number) => *number != 0.,
        other => !other.is_empty(),
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::Checked(on) => on.to_string(),
        other => other.plain(),
    }
}

fn run(expr: &Expr, look_up: LookUp) -> Result<Value> {
    match expr {
        Expr::Value(value) => Ok(value.clone()),
        Expr::Property(name) if name == "file" => Ok(look_up("file.file").unwrap_or_default()),
        Expr::Property(name) if name == "this" => Ok(look_up("this.file.file").unwrap_or_default()),
        Expr::Property(name) => match look_up(name) {
            Some(value) => Ok(value),
            None => fail(format!("There is no property “{name}”")),
        },
        Expr::Field(Scope::File, name) => match look_up(&format!("file.{name}")) {
            Some(value) => Ok(value),
            None => fail(format!("“file.{name}” is not known here")),
        },
        Expr::Field(Scope::Formula, name) => Ok(look_up(&format!("formula.{name}"))
            .or_else(|| look_up(name))
            .unwrap_or_default()),
        Expr::Field(_, name) => match look_up(name) {
            Some(value) => Ok(value),
            // Rows in Obsidian need not all have the same properties.
            None => Ok(Value::Empty),
        },
        Expr::List(items) => {
            let mut list = Vec::new();
            for item in items {
                list.push(text(&run(item, look_up)?));
            }
            Ok(Value::Choices(list))
        }
        Expr::Pattern(..) => fail("A pattern has to be asked whether it matches something"),
        Expr::Member(..) | Expr::Index(..) if of_this(expr).is_some() => Ok(of_this(expr)
            .and_then(|name| look_up(&name))
            .unwrap_or_default()),
        Expr::Member(..) | Expr::Index(..) if of_linked(expr).is_some() => {
            let Some((link, what)) = of_linked(expr) else {
                return Ok(Value::Empty);
            };
            let link = text(&run(link, look_up)?);
            Ok(look_up(&format!("at:{what}:{link}")).unwrap_or_default())
        }
        Expr::Member(inner, name) => member(&run(inner, look_up)?, name),
        Expr::Index(inner, index) => {
            let list = run(inner, look_up)?;
            let Some(index) = run(index, look_up)?.number() else {
                return Ok(Value::Empty);
            };
            let items = list.items();
            let at = if index < 0. {
                items.len() as f64 + index
            } else {
                index
            };
            let item = (at >= 0.).then(|| items.get(at as usize)).flatten();
            Ok(item.map_or(Value::Empty, |item| Value::Text(item.clone())))
        }
        Expr::Method(inner, name, arguments) => {
            if **inner == Expr::Property("file".into()) {
                let arguments = work_out(arguments, look_up)?;
                return of_file(name, &arguments, look_up);
            }
            if let Expr::Pattern(pattern, flags) = &**inner {
                if name != "matches" {
                    return fail(format!("There is no function “{name}” for a pattern"));
                }
                let whole = work_out(arguments, look_up)?
                    .first()
                    .map(text)
                    .unwrap_or_default();
                return Ok(Value::Checked(regex(pattern, flags)?.is_match(&whole)));
            }
            let subject = run(inner, look_up)?;
            if let [Expr::Pattern(pattern, flags), rest @ ..] = arguments.as_slice()
                && matches!(name.as_str(), "replace" | "split")
            {
                if subject == Value::Empty {
                    return Ok(Value::Empty);
                }
                let (pattern, all) = (regex(pattern, flags)?, flags.contains('g'));
                let rest = work_out(rest, look_up)?;
                return Ok(with_pattern(&text(&subject), name, &pattern, all, &rest));
            }
            if matches!(name.as_str(), "map" | "filter" | "reduce") {
                return each(&subject, name, arguments, look_up);
            }
            method(&subject, name, &work_out(arguments, look_up)?)
        }
        Expr::Unary("!", inner) => match run(inner, look_up)? {
            // There, the opposite of nothing is nothing.
            Value::Empty if is_foreign(look_up) => Ok(Value::Empty),
            value => Ok(Value::Checked(!truth(&value))),
        },
        Expr::Unary(_, inner) => Ok(match run(inner, look_up)?.number() {
            Some(number) => Value::Number(-number),
            None => Value::Empty,
        }),
        Expr::Binary("&&", left, right) => Ok(Value::Checked(
            truth(&run(left, look_up)?) && truth(&run(right, look_up)?),
        )),
        Expr::Binary("||", left, right) => Ok(Value::Checked(
            truth(&run(left, look_up)?) || truth(&run(right, look_up)?),
        )),
        Expr::Binary(mark, left, right) => {
            let (left, right) = (run(left, look_up)?, run(right, look_up)?);
            // Nothing is neither more nor less than anything there, and cannot be reckoned with.
            let lacks = match *mark {
                "==" | "!=" => false,
                "+" => {
                    let bare = |value: &Value| matches!(value, Value::Empty | Value::Number(_));
                    bare(&left) && bare(&right)
                }
                _ => true,
            };
            if (left == Value::Empty || right == Value::Empty) && is_foreign(look_up) {
                if lacks {
                    return Ok(Value::Empty);
                }
                // Nor is it the same as `false`.
                if left != right && *mark != "+" {
                    return Ok(Value::Checked(*mark == "!="));
                }
            }
            Ok(combine(mark, &left, &right))
        }
        // Only the branch taken is worked out.
        Expr::Call(name, arguments) if name == "if" => match arguments.as_slice() {
            [test, yes, no] => {
                let taken = if truth(&run(test, look_up)?) { yes } else { no };
                run(taken, look_up)
            }
            // What Obsidian allows.
            [test, yes] => {
                if truth(&run(test, look_up)?) {
                    run(yes, look_up)
                } else {
                    Ok(Value::Empty)
                }
            }
            _ => fail("if needs a test and two results"),
        },
        Expr::Call(name, arguments) => {
            let values = work_out(arguments, look_up)?;
            match (name.as_str(), values.as_slice()) {
                ("date", [Value::Text(text)]) => Ok(Stamp::parse(text)
                    .map_or(Value::Empty, |stamp| Value::Date(DateRange::on(stamp)))),
                ("date", [value]) if is_foreign(look_up) => Ok(value.clone()),
                ("min" | "max", values)
                    if values.contains(&Value::Empty) && is_foreign(look_up) =>
                {
                    Ok(Value::Empty)
                }
                _ => call(name, &values),
            }
        }
    }
}

fn is_foreign(look_up: LookUp) -> bool {
    look_up(FOREIGN) == Some(Value::Checked(true))
}

/// The name that something of `this` is looked up by: `this.file.name` or `this.status`.
fn of_this(expr: &Expr) -> Option<String> {
    let (inner, name) = match expr {
        Expr::Member(inner, name) => (inner, name),
        Expr::Index(inner, index) => match &**index {
            Expr::Value(Value::Text(name)) => (inner, name),
            _ => return None,
        },
        _ => return None,
    };
    let this = |expr: &Expr| *expr == Expr::Property("this".into());
    match &**inner {
        inner if this(inner) && name == "file" => Some("this.file.file".into()),
        inner if this(inner) => Some(format!("this.{name}")),
        Expr::Member(outer, file) if this(outer) && file == "file" => {
            Some(format!("this.file.{name}"))
        }
        _ => None,
    }
}

/// What is asked of the file that a link leads to: the link, and `file.name` or `status`.
fn of_linked(expr: &Expr) -> Option<(&Expr, String)> {
    let (inner, name) = match expr {
        Expr::Member(inner, name) => (inner, name),
        Expr::Index(inner, index) => match &**index {
            Expr::Value(Value::Text(name)) => (inner, name),
            _ => return None,
        },
        _ => return None,
    };
    let file = |expr| match expr {
        &Expr::Method(ref link, ref name, _) if name == "asFile" => Some(&**link),
        _ => None,
    };
    if let Some(link) = file(&**inner) {
        return (name != "properties").then(|| (link, format!("file.{name}")));
    }
    match &**inner {
        Expr::Member(outer, middle) if middle == "properties" => {
            Some((file(&**outer)?, name.clone()))
        }
        _ => None,
    }
}

/// How long ago something was, or how long it is until then, in words.
fn relative(then: Stamp) -> String {
    let now = Stamp::now();
    let minutes = |stamp: Stamp| {
        let time = stamp.time.unwrap_or_default();
        i64::from(stamp.date.num_days_from_ce()) * 1440
            + i64::from(time.hour() * 60 + time.minute())
    };
    let past = minutes(then) - minutes(now);
    let far = past.abs() as f64;
    let (hours, days) = (far / 60., far / 1440.);
    let some = |number: f64, one: &str, many: &str| {
        let number = number.round() as i64;
        if number <= 1 {
            one.to_owned()
        } else {
            format!("{number} {many}")
        }
    };
    let words = match far {
        far if far < 1. => "a few seconds".to_owned(),
        far if far < 45. => some(far, "a minute", "minutes"),
        _ if hours < 22. => some(hours, "an hour", "hours"),
        _ if days < 26. => some(days, "a day", "days"),
        _ if days < 320. => some(days / 30.4, "a month", "months"),
        _ => some(days / 365., "a year", "years"),
    };
    if past > 0 {
        format!("in {words}")
    } else {
        format!("{words} ago")
    }
}

/// The same pattern is asked of one note after another, and takes a moment to make sense of.
fn regex(pattern: &str, flags: &str) -> Result<regex::Regex> {
    thread_local! {
        static KNOWN: RefCell<HashMap<String, regex::Regex>> = RefCell::default();
    }
    let key = format!("{flags}/{pattern}");
    if let Some(known) = KNOWN.with_borrow(|known| known.get(&key).cloned()) {
        return Ok(known);
    }
    let made = make_regex(pattern, flags)?;
    KNOWN.with_borrow_mut(|known| {
        if known.len() > 200 {
            known.clear();
        }
        known.insert(key, made.clone());
    });
    Ok(made)
}

fn make_regex(pattern: &str, flags: &str) -> Result<regex::Regex> {
    let built = regex::RegexBuilder::new(pattern)
        .case_insensitive(flags.contains('i'))
        .multi_line(flags.contains('m'))
        .dot_matches_new_line(flags.contains('s'))
        .size_limit(1 << 20)
        .build();
    built.map_err(|_| Error(format!("“/{pattern}/” is not a pattern")))
}

fn with_pattern(
    whole: &str,
    name: &str,
    pattern: &regex::Regex,
    all: bool,
    rest: &[Value],
) -> Value {
    if name == "split" {
        let most = rest
            .first()
            .and_then(Value::number)
            .map_or(usize::MAX, |most| most.max(0.) as usize);
        return Value::Choices(pattern.split(whole).take(most).map(str::to_owned).collect());
    }
    let new = rest.first().map(text).unwrap_or_default();
    Value::Text(
        pattern
            .replacen(whole, usize::from(!all), new.as_str())
            .into_owned(),
    )
}

/// How links are compared: by the file they lead to, however that is written.
fn bare(text: &str) -> &str {
    let inner = text
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_suffix("]]"))
        .unwrap_or(text);
    let path = inner.split(['|', '#']).next().unwrap_or(inner);
    path.strip_suffix(".md").unwrap_or(path)
}

fn is_link(text: &str) -> bool {
    text.starts_with("[[") && text.ends_with("]]")
}

/// Whether two texts are the same or, if one is a link, lead to the same.
pub(crate) fn same_text(a: &str, b: &str) -> bool {
    if a == b || !(is_link(a) || is_link(b)) {
        return a == b;
    }
    let (a, b) = (bare(a).to_lowercase(), bare(b).to_lowercase());
    let ends = |long: &str, short: &str| {
        long.strip_suffix(short)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('/'))
    };
    !a.is_empty() && !b.is_empty() && (ends(&a, &b) || ends(&b, &a))
}

fn work_out(arguments: &[Expr], look_up: LookUp) -> Result<Vec<Value>> {
    arguments
        .iter()
        .map(|argument| run(argument, look_up))
        .collect()
}

/// `3 days` or `2h`, as Obsidian writes a length of time: how many, and of what.
fn duration(text: &str) -> Option<(f64, &'static str)> {
    let digits = text
        .char_indices()
        .find(|&(at, c)| !c.is_ascii_digit() && !(at == 0 && c == '-'))
        .map_or(text.len(), |(at, _)| at);
    let amount = text[..digits].parse().ok()?;
    let unit = &text[digits..];
    let unit = match unit.strip_prefix(' ').unwrap_or(unit) {
        "y" | "year" | "years" => "year",
        "M" | "month" | "months" => "month",
        "w" | "week" | "weeks" => "week",
        "d" | "day" | "days" => "day",
        "h" | "hour" | "hours" => "hour",
        "m" | "minute" | "minutes" => "minute",
        "s" | "second" | "seconds" => "second",
        _ => return None,
    };
    Some((amount, unit))
}

/// How many days a unit of time is, near enough to compare by.
fn days_in(unit: &str) -> Option<f64> {
    Some(match unit.trim_end_matches('s') {
        "year" => 365.25,
        "month" => 365.25 / 12.,
        "week" => 7.,
        "day" => 1.,
        "hour" => 1. / 24.,
        "minute" => 1. / 1440.,
        "second" => 1. / 86400.,
        "millisecond" => 1. / 86_400_000.,
        _ => return None,
    })
}

fn member(value: &Value, name: &str) -> Result<Value> {
    let number = |number: u32| Ok(Value::Number(f64::from(number)));
    match (value, name) {
        (Value::Empty, _) => Ok(Value::Empty),
        (Value::Choices(list) | Value::Links(list) | Value::Files(list), "length") => {
            Ok(Value::Number(list.len() as f64))
        }
        (Value::Text(text) | Value::Choice(text), "length") => {
            Ok(Value::Number(text.chars().count() as f64))
        }
        (Value::Date(date), "year") => Ok(Value::Number(f64::from(date.start.date.year()))),
        (Value::Date(date), "month") => number(date.start.date.month()),
        (Value::Date(date), "day") => number(date.start.date.day()),
        (Value::Date(date), "hour") => number(date.start.time.map_or(0, |time| time.hour())),
        (Value::Date(date), "minute") => number(date.start.time.map_or(0, |time| time.minute())),
        (Value::Date(date), "second") => number(date.start.time.map_or(0, |time| time.second())),
        // The time between two dates is a number of days.
        (Value::Number(days), unit) if unit.ends_with('s') && days_in(unit).is_some() => {
            Ok(finite(days / days_in(unit).unwrap_or(1.)))
        }
        _ => fail(format!("“.{name}” does not fit here")),
    }
}

fn of_file(name: &str, arguments: &[Value], look_up: LookUp) -> Result<Value> {
    match name {
        "hasTag" => {
            let tags = look_up("file.tags").unwrap_or_default();
            let tags: Vec<String> = tags.items().iter().map(|tag| tag.to_lowercase()).collect();
            let found = arguments.iter().any(|wanted| {
                let wanted = text(wanted).to_lowercase();
                let wanted = wanted.trim_start_matches('#');
                tags.iter().any(|tag| {
                    let rest = tag.trim_start_matches('#').strip_prefix(wanted);
                    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                })
            });
            Ok(Value::Checked(found))
        }
        "hasLink" => {
            let links = look_up("file.links").unwrap_or_default();
            let wanted: Vec<String> = arguments
                .iter()
                .map(|one| format!("[[{}]]", bare(&text(one))))
                .collect();
            let found = |link: &String| wanted.iter().any(|wanted| same_text(link, wanted));
            Ok(Value::Checked(
                wanted.first().is_some_and(|one| one != "[[]]") && links.items().iter().any(found),
            ))
        }
        "inFolder" => {
            let folder = look_up("file.folder")
                .map(|folder| text(&folder))
                .unwrap_or_default();
            let wanted = arguments.first().map(text).unwrap_or_default();
            let wanted = wanted.trim_matches('/');
            let rest = folder.strip_prefix(wanted);
            let inside = rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
            Ok(Value::Checked(wanted.is_empty() || inside))
        }
        "hasProperty" => {
            let name = arguments.first().map(text).unwrap_or_default();
            if let Some(there) = look_up(&format!("has:{name}")) {
                return Ok(there);
            }
            let there = look_up(&name).is_some_and(|value| value != Value::Empty);
            Ok(Value::Checked(there))
        }
        "asLink" => Ok(look_up("file.file")
            .or_else(|| look_up("file.name"))
            .unwrap_or_default()),
        _ => fail(format!("“file.{name}” is not known here")),
    }
}

/// The functions that take an expression and work it out for each item of a list.
fn each(subject: &Value, name: &str, arguments: &[Expr], look_up: LookUp) -> Result<Value> {
    if *subject == Value::Empty {
        return Ok(Value::Empty);
    }
    let with = |index: usize, item: &str, total: &Value, expr: &Expr| {
        let scope = |name: &str| match name {
            // Lists hold only text here, so what looks like a number is one again.
            "value" => Some(match item.parse::<f64>() {
                Ok(number) if plain_number(number) == item => Value::Number(number),
                _ => Value::Text(item.to_owned()),
            }),
            "index" => Some(Value::Number(index as f64)),
            "acc" => Some(total.clone()),
            name => look_up(name),
        };
        run(expr, &scope)
    };
    let items = subject.items().iter().enumerate();
    match (name, arguments) {
        ("map", [expr]) => {
            let mut out = Vec::new();
            for (index, item) in items {
                out.push(text(&with(index, item, &Value::Empty, expr)?));
            }
            Ok(Value::Choices(out))
        }
        ("filter", [expr]) => {
            let mut out = Vec::new();
            for (index, item) in items {
                if truth(&with(index, item, &Value::Empty, expr)?) {
                    out.push(item.clone());
                }
            }
            Ok(Value::Choices(out))
        }
        ("reduce", [expr, start]) => {
            let mut total = run(start, look_up)?;
            for (index, item) in items {
                total = with(index, item, &total, expr)?;
            }
            Ok(total)
        }
        _ => fail(format!("{name} has the wrong number of arguments")),
    }
}

/// `subject.name(…)`, by the rules Obsidian has for it.
fn method(subject: &Value, name: &str, arguments: &[Value]) -> Result<Value> {
    let string = |index: usize| arguments.get(index).map(text).unwrap_or_default();
    let number = |index: usize| arguments.get(index).and_then(Value::number);
    let yes = |on: bool| Ok(Value::Checked(on));
    let words = |text: String| Ok(Value::Text(text));
    let slice = |length: usize| {
        let at = |index: usize, usual: usize| match number(index) {
            Some(at) if at < 0. => (length as f64 + at).max(0.) as usize,
            Some(at) => (at as usize).min(length),
            None => usual,
        };
        let start = at(0, 0);
        start..at(1, length).max(start)
    };
    match name {
        // As there.
        "toString" if *subject == Value::Empty => return words("null".into()),
        "toString" => return words(text(subject)),
        "isTruthy" => return yes(truth(subject)),
        "isType" => {
            let kind = match subject {
                Value::Empty => "null",
                Value::Text(_) | Value::Choice(_) => "string",
                Value::Number(_) => "number",
                Value::Checked(_) => "boolean",
                Value::Date(_) => "date",
                Value::Choices(_) | Value::Links(_) | Value::Files(_) => "list",
            };
            return yes(string(0).eq_ignore_ascii_case(kind));
        }
        "isEmpty" => return yes(!matches!(subject, Value::Checked(_)) && subject.is_empty()),
        _ if *subject == Value::Empty => return Ok(Value::Empty),
        _ => {}
    }
    match subject {
        Value::Date(date) => {
            let stamp = date.start;
            match name {
                "format" => words(format_date(stamp, &string(0))),
                "date" => Ok(Value::Date(DateRange::on(Stamp::day(stamp.date)))),
                "time" => words(
                    stamp
                        .time
                        .unwrap_or_default()
                        .format("%H:%M:%S")
                        .to_string(),
                ),
                "relative" => words(relative(stamp)),
                _ => fail(format!("There is no function “{name}” for a date")),
            }
        }
        Value::Number(amount) => match name {
            "round" | "abs" | "ceil" | "floor" => {
                let mut values = vec![subject.clone()];
                values.extend(arguments.iter().cloned());
                call(name, &values)
            }
            "toFixed" => {
                let places = number(0).unwrap_or(0.).clamp(0., 20.) as usize;
                words(format!("{amount:.places$}"))
            }
            _ => fail(format!("There is no function “{name}” for a number")),
        },
        Value::Checked(_) => fail(format!("There is no function “{name}” for a checkbox")),
        Value::Text(whole) | Value::Choice(whole) => {
            let lower = whole.to_lowercase();
            let has = |wanted: &Value| lower.contains(&text(wanted).to_lowercase());
            match name {
                "contains" => yes(!string(0).is_empty() && has(&Value::Text(string(0)))),
                "containsAny" => yes(arguments.iter().any(has)),
                "containsAll" => yes(arguments.iter().all(has)),
                "startsWith" => yes(whole.starts_with(&string(0))),
                "endsWith" => yes(whole.ends_with(&string(0))),
                "lower" => words(lower),
                "trim" => words(whole.trim().to_owned()),
                "title" => {
                    let title = |word: &str| {
                        let mut rest = word.chars();
                        let first: String = rest
                            .next()
                            .into_iter()
                            .flat_map(char::to_uppercase)
                            .collect();
                        first + &rest.as_str().to_lowercase()
                    };
                    words(whole.split(' ').map(title).collect::<Vec<_>>().join(" "))
                }
                "replace" if string(0).is_empty() => words(whole.clone()),
                "replace" => words(whole.replace(&string(0), &string(1))),
                "repeat" => {
                    let times = number(0).unwrap_or(0.).max(0.) as usize;
                    if whole.len().saturating_mul(times) > 100_000 {
                        return fail("The text would be too long");
                    }
                    words(whole.repeat(times))
                }
                "reverse" => words(whole.chars().rev().collect()),
                "slice" => {
                    let range = slice(whole.chars().count());
                    words(whole.chars().skip(range.start).take(range.len()).collect())
                }
                "split" => {
                    let most = number(1).map_or(usize::MAX, |most| most.max(0.) as usize);
                    let mark = string(0);
                    let parts: Vec<String> = if mark.is_empty() {
                        whole.chars().take(most).map(String::from).collect()
                    } else {
                        whole.split(&mark).take(most).map(str::to_owned).collect()
                    };
                    Ok(Value::Choices(parts))
                }
                _ => fail(format!("There is no function “{name}” for a text")),
            }
        }
        // Its items are ids, which an expression can say nothing about.
        Value::Links(_) => fail(format!("“{name}” does not work on a relation here")),
        Value::Choices(list) | Value::Files(list) => {
            let has = |wanted: &Value| {
                let wanted = text(wanted).to_lowercase();
                let same = |item: &String| {
                    let item = item.to_lowercase();
                    // Tags are the same with a hash and without.
                    let bare = |text: &str| text.strip_prefix('#').unwrap_or(text).to_owned();
                    same_text(&item, &wanted) || bare(&item) == bare(&wanted)
                };
                list.iter().any(same)
            };
            let several: Vec<Value> = match arguments {
                [Value::Choices(list)] => list.iter().cloned().map(Value::Text).collect(),
                arguments => arguments.to_vec(),
            };
            let over = |calculation: Calculation| {
                let stamp = |item: &String| {
                    let text = Value::Text(item.clone());
                    DateRange::parse(item).map_or(text, Value::Date)
                };
                Ok(calculation.over(&list.iter().map(stamp).collect::<Vec<_>>()))
            };
            let items = |list: Vec<String>| Ok(Value::Choices(list));
            match name {
                "contains" => yes(arguments.first().is_some_and(has)),
                "containsAny" => yes(several.iter().any(has)),
                "containsAll" => yes(several.iter().all(has)),
                "join" => words(list.join(&string(0))),
                "flat" => items(list.clone()),
                "reverse" => items(list.iter().rev().cloned().collect()),
                "slice" => items(list[slice(list.len())].to_vec()),
                "sort" => {
                    let mut list = list.clone();
                    list.sort_by(|a, b| natural(a, b));
                    items(list)
                }
                "unique" => {
                    let mut seen = std::collections::HashSet::new();
                    items(
                        list.iter()
                            .filter(|item| seen.insert(*item))
                            .cloned()
                            .collect(),
                    )
                }
                "sum" => over(Calculation::Sum),
                "mean" => over(Calculation::Average),
                "median" => over(Calculation::Median),
                "min" | "earliest" => over(Calculation::Min),
                "max" | "latest" => over(Calculation::Max),
                _ => fail(format!("There is no function “{name}” for a list")),
            }
        }
        Value::Empty => Ok(Value::Empty),
    }
}

fn combine(mark: &str, left: &Value, right: &Value) -> Value {
    // Dates and lengths of time have an arithmetic of their own.
    let length = |value: &Value| match value {
        Value::Text(text) => duration(text),
        _ => None,
    };
    let days = |value: &Value| {
        length(value).and_then(|(amount, unit)| Some(Value::Number(amount * days_in(unit)?)))
    };
    match (left, right, mark) {
        (Value::Date(later), Value::Date(earlier), "-") => {
            let moment = |date: &DateRange| {
                date.start
                    .date
                    .and_time(date.start.time.unwrap_or_default())
            };
            let gap = (moment(later) - moment(earlier)).num_seconds();
            return finite(gap as f64 / 86400.);
        }
        // No day comes before or after none.
        (Value::Date(_), Value::Empty, "-" | "<" | ">" | "<=" | ">=")
        | (Value::Empty, Value::Date(_), "-" | "<" | ">" | "<=" | ">=") => return Value::Empty,
        (Value::Date(date), right, "+" | "-") => {
            let by = length(right).or(match right {
                Value::Number(days) => Some((*days, "day")),
                _ => None,
            });
            if let Some((amount, unit)) = by {
                let amount = if mark == "-" { -amount } else { amount };
                return shift(date.start, amount, unit)
                    .map_or(Value::Empty, |stamp| Value::Date(DateRange::on(stamp)));
            }
        }
        (Value::Date(_), Value::Text(day), "==" | "!=" | "<" | ">" | "<=" | ">=") => {
            if let Some(stamp) = Stamp::parse(day) {
                return combine(mark, left, &Value::Date(DateRange::on(stamp)));
            }
        }
        (Value::Number(_), Value::Text(_), "<" | ">" | "<=" | ">=") => {
            if let Some(right) = days(right) {
                return combine(mark, left, &right);
            }
        }
        (Value::Text(_), Value::Number(_), "*" | "/") => {
            if let Some(left) = days(left) {
                return combine(mark, &left, right);
            }
        }
        _ => {}
    }
    let ordering = || match (left, right) {
        (Value::Date(left), Value::Date(right)) => Some(left.start.cmp(&right.start)),
        _ => match (left.number(), right.number()) {
            (Some(left), Some(right)) => left.partial_cmp(&right),
            _ => Some(text(left).cmp(&text(right))),
        },
    };
    let same = || {
        if let (Value::Text(left) | Value::Choice(left), Value::Text(right) | Value::Choice(right)) =
            (left, right)
            && (is_link(left) || is_link(right))
        {
            return same_text(left, right);
        }
        // The hour only counts if both have one.
        if let (Value::Date(left), Value::Date(right)) = (left, right)
            && (left.start.time.is_none() || right.start.time.is_none())
        {
            return left.start.date == right.start.date;
        }
        (left.is_empty() && right.is_empty()) || ordering().is_some_and(|order| order.is_eq())
    };
    match mark {
        "==" => return Value::Checked(same()),
        "!=" => return Value::Checked(!same()),
        ">" => return Value::Checked(ordering().is_some_and(|order| order.is_gt())),
        "<" => return Value::Checked(ordering().is_some_and(|order| order.is_lt())),
        ">=" => return Value::Checked(ordering().is_some_and(|order| order.is_ge())),
        "<=" => return Value::Checked(ordering().is_some_and(|order| order.is_le())),
        _ => {}
    }
    let numeric =
        |value: &Value| matches!(value, Value::Number(_) | Value::Checked(_) | Value::Empty);
    if mark == "+" && !(numeric(left) && numeric(right)) {
        return Value::Text(text(left) + &text(right));
    }
    if left.is_empty() && right.is_empty() && !matches!(left, Value::Number(_) | Value::Checked(_))
    {
        return Value::Empty;
    }
    let (left, right) = (left.number().unwrap_or(0.), right.number().unwrap_or(0.));
    finite(match mark {
        "+" => left + right,
        "-" => left - right,
        "*" => left * right,
        "/" => left / right,
        "%" => left % right,
        _ => left.powf(right),
    })
}

/// Dividing by nothing gives nothing, and not infinity.
fn finite(number: f64) -> Value {
    if number.is_finite() {
        Value::Number(number)
    } else {
        Value::Empty
    }
}

fn shift(stamp: Stamp, amount: f64, unit: &str) -> Option<Stamp> {
    let whole = amount.trunc();
    if whole.abs() > 1e8 {
        return None;
    }
    let size = whole.abs() as u32;
    let days = |days: u32| {
        let days = Days::new(u64::from(days));
        if whole < 0. {
            stamp.date.checked_sub_days(days)
        } else {
            stamp.date.checked_add_days(days)
        }
    };
    let months = |months: u32| {
        let months = Months::new(months);
        if whole < 0. {
            stamp.date.checked_sub_months(months)
        } else {
            stamp.date.checked_add_months(months)
        }
    };
    let date = match unit.trim_end_matches('s') {
        "year" => months(size.checked_mul(12)?)?,
        "quarter" => months(size.checked_mul(3)?)?,
        "month" => months(size)?,
        "week" => days(size.checked_mul(7)?)?,
        "day" => days(size)?,
        unit @ ("hour" | "minute" | "second") => {
            let size = match unit {
                "hour" => 3600,
                "minute" => 60,
                _ => 1,
            };
            let time = stamp.time.unwrap_or_default();
            let moved = stamp
                .date
                .and_time(time)
                .checked_add_signed(TimeDelta::try_seconds(whole as i64 * size)?)?;
            return Some(Stamp {
                date: moved.date(),
                time: Some(moved.time()),
            });
        }
        _ => return None,
    };
    Some(Stamp { date, ..stamp })
}

fn between(later: Stamp, earlier: Stamp, unit: &str) -> Option<f64> {
    let moment = |stamp: Stamp| stamp.date.and_time(stamp.time.unwrap_or_default());
    let days = (later.date - earlier.date).num_days() as f64;
    let minutes = (moment(later) - moment(earlier)).num_minutes() as f64;
    let months = || {
        let count = |stamp: Stamp| stamp.date.year() * 12 + stamp.date.month0() as i32;
        let whole = count(later) - count(earlier);
        // A month that is not over does not count.
        let (a, b) = (later.date.day(), earlier.date.day());
        f64::from(match whole {
            1.. if a < b => whole - 1,
            ..=-1 if a > b => whole + 1,
            _ => whole,
        })
    };
    Some(match unit.trim_end_matches('s') {
        "year" => (months() / 12.).trunc(),
        "quarter" => (months() / 3.).trunc(),
        "month" => months(),
        "week" => (days / 7.).trunc(),
        "day" => days,
        "hour" => (minutes / 60.).trunc(),
        "minute" => minutes,
        _ => return None,
    })
}

fn call(name: &str, values: &[Value]) -> Result<Value> {
    let count = |least: usize, most: usize| {
        if (least..=most).contains(&values.len()) {
            Ok(())
        } else {
            fail(format!("{name} has the wrong number of arguments"))
        }
    };
    let number = |index: usize| values.get(index).and_then(Value::number);
    let string = |index: usize| values.get(index).map(text).unwrap_or_default();
    let stamp = |index: usize| {
        values
            .get(index)
            .and_then(Value::date)
            .map(|date| date.start)
    };
    let date = |stamp: Option<Stamp>| {
        stamp.map_or(Value::Empty, |stamp| Value::Date(DateRange::on(stamp)))
    };
    let known_unit = |index: usize| {
        let unit = string(index);
        const UNITS: [&str; 7] = ["year", "quarter", "month", "week", "day", "hour", "minute"];
        if UNITS.contains(&unit.trim_end_matches('s')) {
            Ok(unit)
        } else {
            fail(format!("“{unit}” is not a unit of time"))
        }
    };
    let of_number = |change: fn(f64) -> f64| -> Result<Value> {
        count(1, 1)?;
        Ok(number(0).map_or(Value::Empty, |number| finite(change(number))))
    };
    let of_date = |part: fn(Stamp) -> u32| -> Result<Value> {
        count(1, 1)?;
        Ok(stamp(0).map_or(Value::Empty, |stamp| Value::Number(f64::from(part(stamp)))))
    };
    match name {
        "empty" => {
            count(1, 1)?;
            let zero = values[0] == Value::Number(0.);
            Ok(Value::Checked(values[0].is_empty() || zero))
        }
        "length" => {
            count(1, 1)?;
            let length = match &values[0] {
                Value::Choices(list) | Value::Links(list) | Value::Files(list) => list.len(),
                other => text(other).chars().count(),
            };
            Ok(Value::Number(length as f64))
        }
        "concat" => Ok(Value::Text(values.iter().map(text).collect())),
        "join" => {
            count(2, usize::MAX)?;
            let parts: Vec<String> = values[1..].iter().map(text).collect();
            Ok(Value::Text(parts.join(&string(0))))
        }
        "contains" => {
            count(2, 2)?;
            Ok(Value::Checked(match &values[0] {
                Value::Choices(list) | Value::Links(list) => list.contains(&string(1)),
                other => text(other).contains(&string(1)),
            }))
        }
        "replace" | "replaceAll" => {
            count(3, 3)?;
            let (whole, from, to) = (string(0), string(1), string(2));
            Ok(Value::Text(match name {
                _ if from.is_empty() => whole,
                "replace" => whole.replacen(&from, &to, 1),
                _ => whole.replace(&from, &to),
            }))
        }
        "lower" | "upper" | "trim" | "format" => {
            count(1, 1)?;
            let whole = string(0);
            Ok(Value::Text(match name {
                "lower" => whole.to_lowercase(),
                "upper" => whole.to_uppercase(),
                "trim" => whole.trim().to_owned(),
                _ => whole,
            }))
        }
        "slice" => {
            count(2, 3)?;
            let start = number(1).unwrap_or(0.).max(0.) as usize;
            let end = number(2).map_or(usize::MAX, |end| end.max(0.) as usize);
            let length = end.saturating_sub(start);
            Ok(Value::Text(
                string(0).chars().skip(start).take(length).collect(),
            ))
        }
        "list" => {
            count(1, 1)?;
            Ok(match &values[0] {
                value @ (Value::Empty | Value::Choices(_) | Value::Links(_) | Value::Files(_)) => {
                    value.clone()
                }
                other => Value::Choices(vec![text(other)]),
            })
        }
        "link" => {
            count(1, 2)?;
            Ok(Value::Text(string(values.len() - 1)))
        }
        // The text itself: what it is added to or compared with makes sense of it.
        "duration" => {
            count(1, 1)?;
            Ok(if duration(&string(0)).is_some() {
                values[0].clone()
            } else {
                Value::Empty
            })
        }
        "toNumber" | "number" => {
            count(1, 1)?;
            Ok(number(0).map_or(Value::Empty, Value::Number))
        }
        "abs" => of_number(f64::abs),
        "ceil" => of_number(f64::ceil),
        "floor" => of_number(f64::floor),
        "sqrt" => of_number(f64::sqrt),
        "ln" => of_number(f64::ln),
        "log10" => of_number(f64::log10),
        "exp" => of_number(f64::exp),
        "sign" => of_number(|number| if number == 0. { 0. } else { number.signum() }),
        "round" => {
            count(1, 2)?;
            let places = number(1).unwrap_or(0.).clamp(-12., 12.) as i32;
            let scale = 10f64.powi(places);
            Ok(number(0).map_or(Value::Empty, |number| {
                finite((number * scale).round() / scale)
            }))
        }
        "min" | "max" | "sum" | "mean" => {
            let numbers: Vec<f64> = values.iter().filter_map(Value::number).collect();
            if numbers.is_empty() {
                return Ok(Value::Empty);
            }
            let sum: f64 = numbers.iter().sum();
            Ok(finite(match name {
                "min" => numbers.iter().copied().fold(f64::INFINITY, f64::min),
                "max" => numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                "sum" => sum,
                _ => sum / numbers.len() as f64,
            }))
        }
        "now" => {
            count(0, 0)?;
            Ok(date(Some(Stamp::now())))
        }
        "today" => {
            count(0, 0)?;
            Ok(date(Some(Stamp::today())))
        }
        "parseDate" => {
            count(1, 1)?;
            Ok(date(Stamp::parse(&string(0))))
        }
        "start" => {
            count(1, 1)?;
            Ok(date(stamp(0)))
        }
        "end" => {
            count(1, 1)?;
            Ok(date(
                values[0]
                    .date()
                    .map(|range| range.end.unwrap_or(range.start)),
            ))
        }
        "dateAdd" | "dateSubtract" => {
            count(3, 3)?;
            let unit = known_unit(2)?;
            let sign = if name == "dateAdd" { 1. } else { -1. };
            let moved = stamp(0)
                .zip(number(1))
                .and_then(|(stamp, amount)| shift(stamp, sign * amount, &unit));
            Ok(date(moved))
        }
        "dateBetween" => {
            count(3, 3)?;
            let unit = known_unit(2)?;
            let gap = stamp(0)
                .zip(stamp(1))
                .and_then(|(later, earlier)| between(later, earlier, &unit));
            Ok(gap.map_or(Value::Empty, Value::Number))
        }
        "formatDate" => {
            count(2, 2)?;
            Ok(stamp(0).map_or(Value::Empty, |stamp| {
                Value::Text(format_date(stamp, &string(1)))
            }))
        }
        "year" => of_date(|stamp| stamp.date.year().max(0) as u32),
        "month" => of_date(|stamp| stamp.date.month()),
        "date" => of_date(|stamp| stamp.date.day()),
        "day" => of_date(|stamp| stamp.date.weekday().number_from_monday()),
        "week" => of_date(|stamp| stamp.date.iso_week().week()),
        "hour" => of_date(|stamp| stamp.time.map_or(0, |time| time.hour())),
        "minute" => of_date(|stamp| stamp.time.map_or(0, |time| time.minute())),
        _ => fail(format!("There is no function “{name}”")),
    }
}

/// Patterns such as `D MMMM YYYY`. Text in square brackets stands for itself.
fn format_date(stamp: Stamp, pattern: &str) -> String {
    const PARTS: [(&str, &str); 22] = [
        ("YYYY", "%Y"),
        ("YY", "%y"),
        ("MMMM", "%B"),
        ("MMM", "%b"),
        ("MM", "%m"),
        ("M", "%-m"),
        ("DD", "%d"),
        ("D", "%-d"),
        ("dddd", "%A"),
        ("ddd", "%a"),
        ("HH", "%H"),
        ("H", "%-H"),
        ("hh", "%I"),
        ("h", "%-I"),
        ("mm", "%M"),
        ("m", "%-M"),
        ("ss", "%S"),
        ("s", "%-S"),
        ("A", "%p"),
        ("a", "%P"),
        ("E", "%u"),
        ("W", "%-V"),
    ];
    let moment = stamp.date.and_time(stamp.time.unwrap_or_default());
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(c) = rest.chars().next() {
        let literal = rest.strip_prefix('[').and_then(|rest| rest.split_once(']'));
        if let Some((text, tail)) = literal {
            out.push_str(text);
            rest = tail;
        } else if let Some((part, format)) = PARTS.iter().find(|(part, _)| rest.starts_with(part)) {
            out.push_str(&moment.format(format).to_string());
            rest = &rest[part.len()..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// How a formula's result reads in a cell.
pub fn show(value: &Value, today: chrono::NaiveDate) -> String {
    match value {
        Value::Number(number) => plain_number(*number),
        Value::Date(date) => date.label(today),
        other => other.plain(),
    }
}

// ------------------------------------------------------------ for Obsidian

/// What a property is called in a base.
pub(crate) struct Place {
    pub text: String,
    /// Whether its values are lists.
    pub list: bool,
    /// Where the last day of its dates is.
    pub end: Option<String>,
}

pub(crate) fn is_word(name: &str) -> bool {
    const TAKEN: [&str; 9] = [
        "note", "file", "formula", "this", "true", "false", "null", "if", "values",
    ];
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !TAKEN.contains(&name)
        // Words of our own formulas.
        && !["and", "or", "not", "pi", "e"].contains(&name)
}

pub(crate) fn quote(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

pub(crate) fn field(scope: Scope, name: &str) -> String {
    match scope {
        Scope::Note if is_word(name) => name.to_owned(),
        scope if is_word(name) => format!("{}.{name}", scope.name()),
        scope => format!("{}[{}]", scope.name(), quote(name)),
    }
}

/// How tightly the outermost part of a piece of text holds together.
type Level = u8;
const WHOLE: Level = 7;

struct Translator<'a> {
    place: &'a dyn Fn(&str) -> Option<Place>,
    changed: bool,
    foreign: bool,
}

/// A formula as Obsidian would write it, or `None` if it has no way to. One that Obsidian
/// understands as it is comes back unchanged.
pub(crate) fn to_base(source: &str, place: &dyn Fn(&str) -> Option<Place>) -> Option<String> {
    let parsed = parse(source).ok()?;
    let mut translator = Translator {
        place,
        changed: parsed.own,
        foreign: parsed.foreign,
    };
    let (text, _) = translator.write(&parsed.expr)?;
    Some(if translator.changed {
        text
    } else {
        source.trim().to_owned()
    })
}

impl Translator<'_> {
    /// `expr` in brackets if it holds together less tightly than `least`.
    fn within(&mut self, expr: &Expr, least: Level) -> Option<String> {
        let (text, level) = self.write(expr)?;
        Some(if level < least {
            format!("({text})")
        } else {
            text
        })
    }

    fn all(&mut self, list: &[Expr]) -> Option<String> {
        let list: Option<Vec<String>> = list.iter().map(|expr| self.within(expr, 0)).collect();
        Some(list?.join(", "))
    }

    fn write(&mut self, expr: &Expr) -> Option<(String, Level)> {
        const LEVELS: [&[&str]; 6] = [
            &["||"],
            &["&&"],
            &["==", "!="],
            &[">=", "<=", ">", "<"],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        Some(match expr {
            Expr::Value(Value::Number(number)) if *number < 0. => (number.to_string(), 6),
            // A dot after a number would be read as part of it.
            Expr::Value(Value::Number(number)) => (number.to_string(), 6),
            Expr::Value(Value::Text(text)) => (quote(text), WHOLE),
            Expr::Value(Value::Checked(on)) => (on.to_string(), WHOLE),
            Expr::Value(_) => ("null".into(), WHOLE),
            Expr::Property(name) => {
                if ["value", "index", "acc", "this", "file"].contains(&name.as_str())
                    && self.foreign
                {
                    return Some((name.clone(), WHOLE));
                }
                let place = (self.place)(name)?;
                self.changed |= place.text != *name;
                (place.text, WHOLE)
            }
            Expr::Field(Scope::Note, name) => {
                let text = field(Scope::Note, name);
                (text, WHOLE)
            }
            Expr::Field(scope, name) => (field(*scope, name), WHOLE),
            Expr::List(items) => (format!("[{}]", self.all(items)?), WHOLE),
            Expr::Pattern(pattern, flags) => (format!("/{pattern}/{flags}"), WHOLE),
            Expr::Member(inner, name) => (format!("{}.{name}", self.within(inner, WHOLE)?), WHOLE),
            Expr::Index(inner, index) => {
                let index = self.within(index, 0)?;
                (format!("{}[{index}]", self.within(inner, WHOLE)?), WHOLE)
            }
            // Only known here.
            Expr::Method(_, name, _) if name == "upper" => return None,
            Expr::Method(inner, name, arguments) => {
                let arguments = self.all(arguments)?;
                (
                    format!("{}.{name}({arguments})", self.within(inner, WHOLE)?),
                    WHOLE,
                )
            }
            Expr::Unary(mark, inner) => (format!("{mark}{}", self.within(inner, WHOLE)?), 6),
            Expr::Binary("^", base, power) => {
                // Obsidian has no powers, but a small one is only a product.
                self.changed = true;
                let Expr::Value(Value::Number(power)) = **power else {
                    return None;
                };
                if power.fract() != 0. || !(1. ..=6.).contains(&power) {
                    return None;
                }
                let base = self.within(base, WHOLE)?;
                (vec![base; power as usize].join(" * "), 5)
            }
            Expr::Binary(mark, left, right) => {
                let level = LEVELS.iter().position(|marks| marks.contains(mark))? as Level;
                let left = self.within(left, level)?;
                (
                    format!("{left} {mark} {}", self.within(right, level + 1)?),
                    level,
                )
            }
            Expr::Call(name, arguments) => self.call(name, arguments)?,
        })
    }

    fn call(&mut self, name: &str, arguments: &[Expr]) -> Option<(String, Level)> {
        // These mean the same to both.
        const SHARED: [&str; 14] = [
            "if", "now", "today", "min", "max", "number", "list", "link", "duration", "file",
            "image", "icon", "html", "random",
        ];
        let by_date =
            name == "date" && !self.foreign && !matches!(arguments, [Expr::Value(Value::Text(_))]);
        if SHARED.contains(&name) || (name == "date" && !by_date) {
            return Some((format!("{name}({})", self.all(arguments)?), WHOLE));
        }
        self.changed = true;
        let whole = |text: String| Some((text, WHOLE));
        let list = matches!(arguments.first(), Some(Expr::Property(name))
            if (self.place)(name).is_some_and(|place| place.list));
        // Most take their first argument before the dot.
        let on = arguments.first().map(|first| self.within(first, WHOLE));
        let on = match on {
            Some(on) => on?,
            None => String::new(),
        };
        let literal = |index: usize| match arguments.get(index) {
            Some(Expr::Value(Value::Text(text))) => Some(text.clone()),
            _ => None,
        };
        // Cuts off what is behind the point, whichever side of zero it is on.
        let cut = |text: &str| format!("if({text} < 0, ({text}).ceil(), ({text}).floor())");
        match (name, arguments) {
            ("empty", [_]) => whole(format!("if({on}, false, true)")),
            ("length", [_]) if list => whole(format!("if({on}, {on}.length, 0)")),
            ("length", [_]) => whole(format!("if({on}, {on}.toString().length, 0)")),
            ("concat", parts) => {
                let mut out = String::from("\"\"");
                for part in parts {
                    out = format!("{out} + {}", self.within(part, 5)?);
                }
                Some((out, 4))
            }
            ("join", [mark, parts @ ..]) => {
                let mark = self.within(mark, 0)?;
                let mut list = Vec::new();
                for part in parts {
                    list.push(format!("\"\" + {}", self.within(part, 5)?));
                }
                whole(format!("[{}].join({mark})", list.join(", ")))
            }
            ("contains", [_, wanted]) => {
                let wanted = self.within(wanted, 5)?;
                let plain = list || literal(1).is_some();
                let wanted = if plain {
                    wanted
                } else {
                    format!("\"\" + {wanted}")
                };
                whole(format!("{on}.contains({wanted})"))
            }
            ("replaceAll", [_, from, to]) => {
                let (from, to) = (self.within(from, 0)?, self.within(to, 0)?);
                whole(format!("{on}.replace({from}, {to})"))
            }
            ("replace", [_, _, to]) => {
                // Only a pattern replaces no more than the first.
                let from: String = literal(1).filter(|from| !from.is_empty())?.chars().fold(
                    String::new(),
                    |mut out, c| {
                        if c.is_ascii_punctuation() {
                            out.push('\\');
                        }
                        out.push(c);
                        out
                    },
                );
                literal(2).filter(|to| !to.contains('$'))?;
                let to = self.within(to, 0)?;
                (!from.contains('\n')).then(|| (format!("{on}.replace(/{from}/, {to})"), WHOLE))
            }
            ("lower" | "trim", [_]) => whole(format!("{on}.{name}()")),
            ("abs" | "ceil" | "floor", [_]) => whole(format!("{on}.{name}()")),
            ("round", [_]) => whole(format!("{on}.round()")),
            ("round", [_, Expr::Value(Value::Number(places))]) if *places >= 0. => {
                whole(format!("{on}.round({places})"))
            }
            ("format", [_]) => Some((format!("\"\" + {on}"), 4)),
            ("slice", [_, rest @ ..]) => whole(format!("{on}.slice({})", self.all(rest)?)),
            ("toNumber", [_]) => whole(format!("number({on})")),
            ("sign", [_]) => whole(format!(
                "if({on} > 0, 1, if({on} < 0, -1, if({on} == 0, 0)))"
            )),
            ("sum" | "mean", parts) if !parts.is_empty() => {
                let mut out = Vec::new();
                for part in parts {
                    out.push(self.within(part, 5)?);
                }
                let sum = out.join(" + ");
                match name {
                    "sum" => Some((sum, 4)),
                    _ => Some((format!("({sum}) / {}", parts.len()), 5)),
                }
            }
            ("parseDate", [_]) => whole(format!("date({on})")),
            ("start", [_]) => whole(on),
            ("end", [Expr::Property(name)]) => match (self.place)(name)?.end {
                Some(end) => whole(format!("if({end}, {end}, {on})")),
                None => whole(on),
            },
            ("year" | "month" | "hour" | "minute", [_]) => whole(format!("{on}.{name}")),
            ("date", [_]) => whole(format!("{on}.day")),
            ("day", [_]) => whole(format!("number({on}.format(\"E\"))")),
            ("week", [_]) => whole(format!("number({on}.format(\"W\"))")),
            ("formatDate", [_, pattern]) => {
                let pattern = self.within(pattern, 0)?;
                whole(format!("{on}.format({pattern})"))
            }
            ("dateAdd" | "dateSubtract", [_, amount, _]) => {
                let unit = literal(2)?;
                let unit = unit.trim_end_matches('s');
                let (unit, times) = if unit == "quarter" {
                    ("month", 3.)
                } else {
                    (unit, 1.)
                };
                duration(&format!("1 {unit}"))?;
                let mark = if name == "dateAdd" { '+' } else { '-' };
                let by = match amount {
                    Expr::Value(Value::Number(amount)) => {
                        quote(&format!("{} {unit}s", (amount * times).trunc()))
                    }
                    amount => {
                        let amount = self.within(amount, 6)?;
                        let amount = if times == 1. {
                            amount
                        } else {
                            format!("{amount} * 3")
                        };
                        format!("duration(({amount}).round() + \" {unit}s\")")
                    }
                };
                // Without a date only the time added would be left.
                whole(format!("if({on}, {on} {mark} {by})"))
            }
            ("dateBetween", [_, earlier, _]) => {
                let unit = literal(2)?;
                let (a, b) = (on, self.within(earlier, WHOLE)?);
                let days = format!("({a}.date() - {b}.date()).days.round()");
                let months = {
                    let gap = format!("(({a}.year - {b}.year) * 12 + {a}.month - {b}.month)");
                    format!(
                        "if({gap} > 0 && {a}.day < {b}.day, {gap} - 1, \
                         if({gap} < 0 && {a}.day > {b}.day, {gap} + 1, {gap}))"
                    )
                };
                whole(match unit.trim_end_matches('s') {
                    "day" => days,
                    "week" => cut(&format!("({days} / 7)")),
                    "month" => months,
                    "quarter" => cut(&format!("({months} / 3)")),
                    "year" => cut(&format!("({months} / 12)")),
                    "hour" => cut(&format!("({a} - {b}).hours")),
                    "minute" => cut(&format!("({a} - {b}).minutes")),
                    _ => return None,
                })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work_out(source: &str) -> Result<Value> {
        evaluate(source, &|name| match name {
            "Price" => Some(Value::Number(12.5)),
            "Done" => Some(Value::Checked(true)),
            "Name" => Some(Value::Text("Milk".into())),
            "Tags" => Some(Value::Choices(vec!["a".into(), "b".into()])),
            "Due" => DateRange::parse("2026-01-31/2026-02-02").map(Value::Date),
            "Nothing" => Some(Value::Empty),
            _ => None,
        })
    }

    fn shows(source: &str) -> String {
        match work_out(source) {
            Ok(value) => text(&value),
            Err(error) => panic!("{source}: {error}"),
        }
    }

    #[test]
    fn arithmetic_binds_as_in_mathematics() {
        assert_eq!(shows("1 + 2 * 3"), "7");
        assert_eq!(shows("(1 + 2) * 3"), "9");
        assert_eq!(shows("10 - 3 - 2"), "5");
        assert_eq!(shows("2 ^ 3 ^ 2"), "512");
        assert_eq!(shows("-2 ^ 2"), "-4");
        assert_eq!(shows("2 * -3"), "-6");
        assert_eq!(shows("7 % 4 / 2"), "1.5");
        assert_eq!(shows("0.1 + 0.2"), "0.3");
        assert_eq!(shows("1 / 0"), "");
    }

    #[test]
    fn logic_and_comparison() {
        assert_eq!(shows("1 < 2 and not (2 < 1)"), "true");
        assert_eq!(shows("Done ? \"yes\" : \"no\""), "yes");
        assert_eq!(shows("1 > 2 ? 1 : 2 > 1 ? 3 : 4"), "3");
        assert_eq!(shows("if(prop(\"Nothing\") == \"\", 1, 2)"), "1");
        assert_eq!(shows("10 > 9"), "true");
        assert_eq!(shows("\"b\" > \"a\""), "true");
        assert_eq!(shows("false || Price >= 12.5"), "true");
        // The branch not taken is never worked out.
        assert_eq!(shows("if(true, 1, prop(\"Missing\"))"), "1");
    }

    #[test]
    fn text_functions() {
        assert_eq!(shows("Name + \": \" + Price"), "Milk: 12.5");
        assert_eq!(shows("length(Name) + length(Tags)"), "6");
        assert_eq!(shows("contains(Tags, \"a\")"), "true");
        assert_eq!(shows("slice(\"héllo\", 1, 3)"), "él");
        assert_eq!(shows("slice(\"abc\", 2, 1)"), "");
        assert_eq!(shows("upper(replaceAll(\"a-b-c\", \"-\", \"\"))"), "ABC");
        assert_eq!(shows("join(\", \", 1, 2, 3)"), "1, 2, 3");
        assert_eq!(shows("'it\\'s'"), "it's");
    }

    #[test]
    fn dates_move_by_the_calendar() {
        assert_eq!(shows("dateAdd(Due, 1, \"months\")"), "2026-02-28");
        assert_eq!(shows("dateSubtract(Due, 1, \"year\")"), "2025-01-31");
        assert_eq!(shows("dateBetween(end(Due), Due, \"days\")"), "2");
        assert_eq!(
            shows("dateBetween(parseDate(\"2026-03-30\"), Due, \"months\")"),
            "1"
        );
        assert_eq!(
            shows("dateAdd(parseDate(\"2026-01-01T23:30\"), 45, \"minutes\")"),
            "2026-01-02T00:15"
        );
        assert_eq!(
            shows("formatDate(Due, \"dddd D MMMM YYYY [at] HH:mm\")"),
            "Saturday 31 January 2026 at 00:00"
        );
        assert_eq!(shows("year(Due) + month(Due)"), "2027");
        assert_eq!(
            shows(
                "dateAdd(Due, 1e99, \"days\")"
                    .replace("1e99", "99999999999")
                    .as_str()
            ),
            ""
        );
        assert_eq!(shows("dateAdd(Nothing, 1, \"days\")"), "");
        assert_eq!(shows("Nothing - Due"), "");
        assert_eq!(shows("Nothing < Due"), "");
        assert_eq!(shows("Due == dateAdd(Due, 90, \"minutes\")"), "true");
    }

    #[test]
    fn mistakes_are_explained() {
        for (source, about) in [
            ("1 +", "stops too early"),
            ("(1", "“)” is missing"),
            ("1 2", "after the end"),
            ("prop(\"Missing\")", "no property “Missing”"),
            ("frob(1)", "no function “frob”"),
            ("\"open", "closing quote"),
            ("round()", "number of arguments"),
            ("dateAdd(Due, 1, \"moons\")", "“moons” is not a unit"),
            ("1 # 2", "does not belong"),
            ("1.2.3", "not a number"),
        ] {
            let error = work_out(source).unwrap_err().0;
            assert!(error.contains(about), "{source}: {error}");
        }
        assert!(work_out(&"(".repeat(10_000)).is_err());
        assert!(work_out(&"-".repeat(10_000)).is_err());
        assert!(work_out(&format!("{}1", "2^".repeat(10_000))).is_err());
        assert!(work_out(&format!("{}1", "1 ? 1 : ".repeat(10_000))).is_err());
        assert!(work_out(&format!("{}1", "1 + ".repeat(200))).is_ok());
        assert_eq!(work_out("  "), Ok(Value::Empty));
    }

    #[test]
    fn what_obsidian_writes_is_understood() {
        assert_eq!(shows("Name.lower().contains(\"MIL\")"), "true");
        assert_eq!(shows("note[\"Tags\"].length + note.Price"), "14.5");
        assert_eq!(
            shows("Tags.contains(\"a\") && !Tags.contains(\"c\")"),
            "true"
        );
        assert_eq!(
            shows("(Price / 5).toFixed(2) + \" dollars\""),
            "2.50 dollars"
        );
        assert_eq!(shows("Due.format(\"YYYY.MM\") + Due.day"), "2026.0131");
        assert_eq!(shows("Due + \"1M\""), "2026-02-28");
        assert_eq!(shows("date(\"2026-02-03\") - Due"), "3");
        assert_eq!(shows("(date(\"2026-02-03\") - Due).hours.round()"), "72");
        assert_eq!(shows("(date(\"2026-02-03\") - Due) > \"2 days\""), "true");
        assert_eq!(shows("Due < \"2026-02-01\""), "true");
        // The day of the month to us, a date to Obsidian.
        assert_eq!(shows("date(Due)"), "31");
        assert_eq!(shows("date(note.Due)"), "2026-01-31/2026-02-02");
        assert_eq!(shows("Tags.map(value + index).join(\"-\")"), "a0-b1");
        assert_eq!(
            shows("[3, 1, 2].filter(value > 1).reduce(acc + value, 0)"),
            "5"
        );
        assert_eq!(shows("Tags[0] + Tags[-1]"), "ab");
        assert_eq!(shows("Nothing.isEmpty()"), "true");
        assert_eq!(shows("note.Missing.lower()"), "");
        assert_eq!(shows("if(Nothing, 1)"), "");
        assert_eq!(shows("2.5.round() + 3.round()"), "6");
        assert_eq!(shows("/^m.l/i.matches(Name)"), "true");
        assert_eq!(shows("Name.replace(/[aeiou]/g, \"_\")"), "M_lk");
        assert_eq!(shows("Name.split(/i|l/).length"), "3");
        assert_eq!(shows("(4 / 2 / 1).toString()"), "2");
        for source in [
            "/a",
            "/(/.matches(Name)",
            "/a/",
            "Name.frob()",
            "file.size",
            "Name.",
            "Tags[",
        ] {
            assert!(work_out(source).is_err(), "{source}");
        }
        assert!(work_out(&format!("Name{}", ".lower()".repeat(10_000))).is_err());
        assert!(work_out(&"[".repeat(10_000)).is_err());
    }

    #[test]
    fn formulas_are_put_as_obsidian_does() {
        let place = |name: &str| {
            let plain = |text: &str| Place {
                text: text.into(),
                list: false,
                end: None,
            };
            Some(match name {
                "Name" => plain("file.name"),
                "Price" | "Done" => plain(name),
                "Unit Cost" => plain("note[\"Unit Cost\"]"),
                "Total" => plain("formula.Total"),
                "Tags" => Place {
                    list: true,
                    ..plain("Tags")
                },
                "Due" => Place {
                    end: Some("note[\"Due (end)\"]".into()),
                    ..plain("Due")
                },
                _ => return None,
            })
        };
        let put = |source: &str| to_base(source, &place);
        for (source, wanted) in [
            // What both understand stays as it was typed.
            ("Price*2 + (1)", "Price*2 + (1)"),
            ("Tags.contains( \"a\" )", "Tags.contains( \"a\" )"),
            ("prop(\"Price\") * 1.2", "Price * 1.2"),
            ("(Price + 1) * Total", "(Price + 1) * formula.Total"),
            (
                "prop(\"Unit Cost\") - (1 - Price)",
                "note[\"Unit Cost\"] - (1 - Price)",
            ),
            ("Done ? \"yes\" : Name", "if(Done, \"yes\", file.name)"),
            ("not Done and Price > 1", "!Done && Price > 1"),
            ("empty(Tags)", "if(Tags, false, true)"),
            ("round(Price / 3, 2)", "(Price / 3).round(2)"),
            ("round(2.5)", "(2.5).round()"),
            ("Price ^ 2", "Price * Price"),
            (
                "dateAdd(Due, 2, \"quarters\")",
                "if(Due, Due + \"6 months\")",
            ),
            (
                "dateSubtract(Due, Price, \"day\")",
                "if(Due, Due - duration((Price).round() + \" days\"))",
            ),
            (
                "dateBetween(now(), Due, \"days\")",
                "(now().date() - Due.date()).days.round()",
            ),
            (
                "end(Due)",
                "if(note[\"Due (end)\"], note[\"Due (end)\"], Due)",
            ),
            ("date(Due)", "Due.day"),
            ("formatDate(Due, \"D MMM\")", "Due.format(\"D MMM\")"),
            (
                "replace(Name, \"a.b\", \"c\")",
                "file.name.replace(/a\\.b/, \"c\")",
            ),
        ] {
            assert_eq!(put(source).as_deref(), Some(wanted), "{source}");
        }
        for source in [
            "sqrt(Price)",
            "upper(Name)",
            "prop(\"Gone\")",
            "1 +",
            "Price ^ Price",
        ] {
            assert_eq!(put(source), None, "{source}");
        }
    }
}
