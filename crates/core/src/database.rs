//! Databases: typed properties, the rows that hold them, and the views that show them.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};

use crate::date::{DateRange, Remind, Repeat, Stamp};
use crate::facts::FileField;
use crate::formula;
use crate::icon::Symbol;
use crate::text::Color;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    #[default]
    Todo,
    InProgress,
    Done,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// Only a status has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
}

impl Choice {
    pub fn new(name: impl Into<String>, color: Option<Color>) -> Self {
        Self {
            name: name.into(),
            color,
            stage: None,
        }
    }

    /// Whether it stands for a stage. One that was made by hand does not say, but its name may.
    fn is_at(&self, stage: Stage) -> bool {
        let named = || {
            let name = self.name.to_lowercase();
            match name.trim() {
                "done" | "complete" | "completed" | "finished" => Stage::Done,
                "in progress" | "doing" | "started" => Stage::InProgress,
                _ => Stage::Todo,
            }
        };
        self.stage.unwrap_or_else(named) == stage
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberFormat {
    #[default]
    Plain,
    Commas,
    Percent,
    Euro,
    Dollar,
    Pound,
}

impl NumberFormat {
    pub const ALL: [Self; 6] = [
        Self::Plain,
        Self::Commas,
        Self::Percent,
        Self::Euro,
        Self::Dollar,
        Self::Pound,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Plain => "Number",
            Self::Commas => "Number with Commas",
            Self::Percent => "Percentage",
            Self::Euro => "Euro",
            Self::Dollar => "US Dollar",
            Self::Pound => "Pound",
        }
    }

    pub fn show(self, number: f64) -> String {
        let money = |sign: &str| {
            let minus = if number < 0. { "-" } else { "" };
            format!("{minus}{sign}{}", commas(&format!("{:.2}", number.abs())))
        };
        match self {
            Self::Plain => plain_number(number),
            Self::Commas => commas(&plain_number(number)),
            Self::Percent => format!("{}%", plain_number(number * 100.)),
            Self::Euro => money("€"),
            Self::Dollar => money("$"),
            Self::Pound => money("£"),
        }
    }
}

/// The shortest form that is true to about ten decimals, hiding binary rounding.
pub fn plain_number(number: f64) -> String {
    if !number.is_finite() {
        return "–".into();
    }
    let text = format!("{number:.10}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

pub(crate) fn commas(number: &str) -> String {
    let (sign, digits) = match number.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", number),
    };
    let (whole, fraction) = match digits.split_once('.') {
        Some((whole, fraction)) => (whole, format!(".{fraction}")),
        None => (digits, String::new()),
    };
    let mut out = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    format!("{sign}{out}{fraction}")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PropertyKind {
    Title,
    Text,
    Number {
        #[serde(default)]
        format: NumberFormat,
    },
    Select {
        #[serde(default)]
        options: Vec<Choice>,
    },
    MultiSelect {
        #[serde(default)]
        options: Vec<Choice>,
    },
    Status {
        #[serde(default)]
        options: Vec<Choice>,
    },
    Date,
    Checkbox,
    Url,
    Email,
    Phone,
    Files,
    /// Links to rows of the database with this id.
    Relation {
        database: String,
    },
    /// Sums up `property` over the rows that this database's `relation` links to.
    Rollup {
        relation: String,
        property: String,
        calculation: Calculation,
    },
    Formula {
        expression: String,
    },
    Created,
    Edited,
    /// Something of the file itself, as Obsidian's bases have it.
    File {
        field: FileField,
    },
}

impl PropertyKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Title => "Title",
            Self::Text => "Text",
            Self::Number { .. } => "Number",
            Self::Select { .. } => "Select",
            Self::MultiSelect { .. } => "Multi-Select",
            Self::Status { .. } => "Status",
            Self::Date => "Date",
            Self::Checkbox => "Checkbox",
            Self::Url => "URL",
            Self::Email => "Email",
            Self::Phone => "Phone",
            Self::Files => "Files",
            Self::Relation { .. } => "Relation",
            Self::Rollup { .. } => "Rollup",
            Self::Formula { .. } => "Formula",
            Self::Created => "Created Time",
            Self::Edited => "Last Edited Time",
            Self::File { .. } => "File Information",
        }
    }

    /// The SF Symbol that stands for it.
    pub fn symbol(&self) -> &'static str {
        match self {
            Self::Title => "textformat",
            Self::Text => "text.alignleft",
            Self::Number { .. } => "number",
            Self::Select { .. } => "chevron.down.circle",
            Self::MultiSelect { .. } => "list.bullet",
            Self::Status { .. } => "circle.dotted",
            Self::Date => "calendar",
            Self::Checkbox => "checkmark.square",
            Self::Url => "link",
            Self::Email => "envelope",
            Self::Phone => "phone",
            Self::Files => "paperclip",
            Self::Relation { .. } => "arrow.up.right",
            Self::Rollup { .. } => "magnifyingglass",
            Self::Formula { .. } => "function",
            Self::Created | Self::Edited => "clock",
            Self::File { field } => field.symbol(),
        }
    }

    /// Whether its value is worked out rather than typed in.
    pub fn is_computed(&self) -> bool {
        matches!(
            self,
            Self::Rollup { .. }
                | Self::Formula { .. }
                | Self::Created
                | Self::Edited
                | Self::File { .. }
        )
    }

    /// Whether its values are days.
    pub fn is_date(&self) -> bool {
        match self {
            Self::Date | Self::Created | Self::Edited => true,
            Self::File { field } => field.is_date(),
            _ => false,
        }
    }

    pub fn options(&self) -> Option<&Vec<Choice>> {
        match self {
            Self::Select { options } | Self::MultiSelect { options } | Self::Status { options } => {
                Some(options)
            }
            _ => None,
        }
    }

    pub fn options_mut(&mut self) -> Option<&mut Vec<Choice>> {
        match self {
            Self::Select { options } | Self::MultiSelect { options } | Self::Status { options } => {
                Some(options)
            }
            _ => None,
        }
    }

    pub fn new_status() -> Self {
        let choice = |name: &str, color, stage| Choice {
            name: name.into(),
            color,
            stage: Some(stage),
        };
        Self::Status {
            options: vec![
                choice("Not started", None, Stage::Todo),
                choice("In progress", Some(Color::Blue), Stage::InProgress),
                choice("Done", Some(Color::Green), Stage::Done),
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Property {
    pub id: String,
    /// Also the key its values have in each row's file.
    pub name: String,
    #[serde(flatten)]
    pub kind: PropertyKind,
    /// A symbol that was chosen for it, as pages have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

impl Property {
    pub fn new(id: impl Into<String>, name: impl Into<String>, kind: PropertyKind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            icon: None,
        }
    }

    /// The symbol that stands for it, which is that of its kind if none was chosen.
    pub fn symbol(&self) -> &str {
        let own = self.icon.as_deref().and_then(Symbol::parse);
        own.map_or(self.kind.symbol(), |own| own.name)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
    #[default]
    Empty,
    Text(String),
    Number(f64),
    Choice(String),
    Choices(Vec<String>),
    Date(DateRange),
    Checked(bool),
    /// Ids of rows.
    Links(Vec<String>),
    /// Paths within the workspace, or web addresses.
    Files(Vec<String>),
}

/// Where a file is that a value holds, and what it is called.
///
/// After a `|` stands what that is, as in a link, for a file that has another name.
pub fn file_parts(file: &str) -> (&str, &str) {
    match file.split_once('|').filter(|_| !file.contains("://")) {
        Some((path, label)) => (path, label),
        None => (file, file.rsplit('/').next().unwrap_or(file)),
    }
}

impl Value {
    /// An unticked box is a value like any other, but has nothing in it.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Text(text) | Self::Choice(text) => text.is_empty(),
            Self::Choices(list) | Self::Links(list) | Self::Files(list) => list.is_empty(),
            Self::Checked(on) => !on,
            Self::Number(_) | Self::Date(_) => false,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Number(number) => Some(*number),
            Self::Checked(on) => Some(f64::from(u8::from(*on))),
            Self::Text(text) => text.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn date(&self) -> Option<DateRange> {
        match self {
            Self::Date(date) => Some(*date),
            _ => None,
        }
    }

    pub fn items(&self) -> &[String] {
        match self {
            Self::Choice(text) | Self::Text(text) => std::slice::from_ref(text),
            Self::Choices(list) | Self::Links(list) | Self::Files(list) => list,
            _ => &[],
        }
    }

    /// As plain text, for searching and for export.
    pub fn plain(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Text(text) | Self::Choice(text) => text.clone(),
            Self::Files(list) => list
                .iter()
                .map(|file| file_parts(file).1)
                .collect::<Vec<_>>()
                .join(", "),
            Self::Choices(list) | Self::Links(list) => list.join(", "),
            Self::Number(number) => plain_number(*number),
            Self::Date(date) => date.to_string(),
            Self::Checked(on) => if *on { "Yes" } else { "No" }.into(),
        }
    }

    pub fn to_json(&self) -> Json {
        match self {
            Self::Empty => Json::Null,
            Self::Text(text) | Self::Choice(text) => json!(text),
            Self::Choices(list) | Self::Links(list) | Self::Files(list) => json!(list),
            Self::Number(number) if number.fract() == 0. && number.abs() < 1e15 => {
                json!(*number as i64)
            }
            Self::Number(number) => json!(number),
            Self::Date(date) => json!(date.to_string()),
            Self::Checked(on) => json!(on),
        }
    }

    /// Reads what a file holds as the kind of value the property wants, converting if it can.
    pub fn from_json(kind: &PropertyKind, json: &Json) -> Self {
        let text = || match json {
            Json::String(text) => text.clone(),
            Json::Null => String::new(),
            Json::Array(list) => {
                let list: Vec<_> = list.iter().filter_map(Json::as_str).collect();
                list.join(", ")
            }
            other => other.to_string(),
        };
        let list = || match json {
            Json::Array(list) => list
                .iter()
                .filter(|item| !item.is_null())
                .map(|item| {
                    item.as_str()
                        .map_or_else(|| item.to_string(), str::to_owned)
                })
                .collect(),
            Json::String(text) => text
                .split(',')
                .map(|item| item.trim().to_owned())
                .filter(|item| !item.is_empty())
                .collect(),
            _ => Vec::new(),
        };
        let value = match kind {
            PropertyKind::Number { .. } => json
                .as_f64()
                .or_else(|| text().trim().parse().ok())
                .map_or(Self::Empty, Self::Number),
            PropertyKind::Checkbox => {
                let on = json
                    .as_bool()
                    .unwrap_or(matches!(json.as_str(), Some("Yes" | "true")));
                return Self::Checked(on);
            }
            PropertyKind::Date => DateRange::parse(&text()).map_or(Self::Empty, Self::Date),
            PropertyKind::Select { .. } | PropertyKind::Status { .. } => Self::Choice(match json {
                Json::Array(_) => list().into_iter().next().unwrap_or_default(),
                _ => text(),
            }),
            PropertyKind::MultiSelect { .. } => Self::Choices(list()),
            PropertyKind::Relation { .. } => Self::Links(list()),
            PropertyKind::Files => Self::Files(list()),
            _ => Self::Text(text()),
        };
        if value.is_empty() { Self::Empty } else { value }
    }
}

/// A page in a database, as far as its database is concerned.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub created: Stamp,
    pub edited: Stamp,
    /// By property id. Holds only what was typed in; see [`value_of`] for the rest.
    pub values: BTreeMap<String, Value>,
    /// How often it is to be done again.
    pub repeat: Option<Repeat>,
    /// When to tell of it before its day.
    pub remind: Option<Remind>,
}

impl Row {
    /// One that nothing was filled in for.
    pub(crate) fn new(id: String, title: String, created: Stamp, edited: Stamp) -> Self {
        Self {
            id,
            title,
            created,
            edited,
            values: BTreeMap::new(),
            repeat: None,
            remind: None,
        }
    }
}

/// Finds rows and databases by id, for relations.
pub trait Library {
    fn database(&self, id: &str) -> Option<&Database>;
    fn row(&self, id: &str) -> Option<&Row>;

    /// Something of a row's file.
    fn about(&self, _row: &str, _field: FileField) -> Option<Value> {
        None
    }

    /// The name of a row's file; that of a note is without its extension.
    fn file_name(&self, _row: &str) -> Option<String> {
        None
    }

    /// What a row's file has under a key, whatever its database makes of that.
    fn note(&self, _row: &str, _key: &str) -> Option<Value> {
        None
    }

    /// Whether a row's file has a key spelled just so.
    fn has(&self, _row: &str, _key: &str) -> Option<bool> {
        None
    }

    /// The row that a link in the file of another leads to.
    fn follow_link(&self, _row: &str, _link: &str) -> Option<String> {
        None
    }

    /// What `this` is in a base: the page that it is shown on, or the base.
    fn host(&self) -> Option<&str> {
        None
    }
}

/// Relations can go round in circles; computed values stop looking at this depth.
const DEPTH: usize = 6;

pub fn value_of(
    library: &dyn Library,
    database: &Database,
    row: &Row,
    property: &Property,
) -> Value {
    value_at(library, database, row, property, DEPTH)
}

fn value_at(
    library: &dyn Library,
    database: &Database,
    row: &Row,
    property: &Property,
    depth: usize,
) -> Value {
    match &property.kind {
        PropertyKind::Title => Value::Text(row.title.clone()),
        PropertyKind::Created => Value::Date(DateRange::on(row.created)),
        PropertyKind::Edited => Value::Date(DateRange::on(row.edited)),
        PropertyKind::Checkbox => match row.values.get(&property.id) {
            Some(value) => value.clone(),
            None => Value::Checked(false),
        },
        PropertyKind::Rollup {
            relation,
            property: target,
            calculation,
        } => {
            if depth == 0 {
                return Value::Empty;
            }
            let Some(related) = database.property(relation).and_then(|property| {
                let PropertyKind::Relation { database } = &property.kind else {
                    return None;
                };
                library.database(database)
            }) else {
                return Value::Empty;
            };
            let Some(target) = related.property(target) else {
                return Value::Empty;
            };
            let links = row
                .values
                .get(relation)
                .map(Value::items)
                .unwrap_or_default();
            let values: Vec<Value> = links
                .iter()
                .filter_map(|id| library.row(id))
                .map(|row| value_at(library, related, row, target, depth - 1))
                .collect();
            calculation.over(&values)
        }
        PropertyKind::Formula { expression } => {
            if depth == 0 {
                return Value::Empty;
            }
            let look_up = |name: &str| known(library, database, row, name, depth - 1);
            if database.gathers {
                formula::evaluate_foreign(expression, &look_up).unwrap_or_default()
            } else {
                formula::evaluate(expression, &look_up).unwrap_or_default()
            }
        }
        PropertyKind::File { field } => library.about(&row.id, *field).unwrap_or_default(),
        _ => row.values.get(&property.id).cloned().unwrap_or_default(),
    }
}

/// What a name stands for in a condition from Obsidian.
pub(crate) fn look_up(
    library: &dyn Library,
    database: &Database,
    row: &Row,
    name: &str,
) -> Option<Value> {
    // Obsidian goes by what the note has, and not by what we take that for.
    let own = || {
        (!name.contains(['.', ':']))
            .then(|| library.note(&row.id, name))
            .flatten()
    };
    own().or_else(|| known(library, database, row, name, DEPTH))
}

/// What a name in a formula stands for.
fn known(
    library: &dyn Library,
    database: &Database,
    row: &Row,
    name: &str,
    depth: usize,
) -> Option<Value> {
    if let Some(name) = name.strip_prefix("this.") {
        let this = library.host()?;
        return match name.strip_prefix("file.") {
            Some(name) => of_file(library, library.row(this)?, name),
            None => library.note(this, name),
        };
    }
    if let Some((what, link)) = name
        .strip_prefix("at:")
        .and_then(|rest| rest.split_once(':'))
    {
        let there = library.follow_link(&row.id, link)?;
        return match what.strip_prefix("file.") {
            Some(name) => of_file(library, library.row(&there)?, name),
            None => library.note(&there, what),
        };
    }
    if let Some(key) = name.strip_prefix("has:") {
        return library.has(&row.id, key).map(Value::Checked);
    }
    let named = |name: &str, computed: Option<bool>| {
        let lower = name.to_lowercase();
        let own = database.properties.iter().filter(|property| {
            let wanted = computed.is_none_or(|computed| property.kind.is_computed() == computed);
            wanted && !matches!(property.kind, PropertyKind::File { .. })
        });
        own.clone()
            .find(|property| property.name == name)
            .or_else(|| { own }.find(|property| property.name.to_lowercase() == lower))
    };
    let of = |property: &Property| match value_at(library, database, row, property, depth) {
        Value::Links(ids) => {
            let title = |id: String| library.row(&id).map_or(id, |row| row.title.clone());
            Value::Choices(ids.into_iter().map(title).collect())
        }
        value => value,
    };
    if let Some(name) = name.strip_prefix("formula.") {
        return named(name, Some(true)).map(of);
    }
    if let Some(name) = name.strip_prefix("file.") {
        if let Some(value) = of_file(library, row, name) {
            return Some(value);
        }
        if name == "tags" {
            let tags = value_at(library, database, row, named("tags", None)?, depth);
            return Some(Value::Choices(tags.items().to_vec()));
        }
        return None;
    }
    if database.gathers {
        // It is the note's own that is meant there, just as the note has it.
        let own = library.note(&row.id, name);
        return own
            .or_else(|| named(name, Some(true)).map(of))
            .or(Some(Value::Empty));
    }
    named(name, None).map(of)
}

/// What `file.` and a name stand for.
fn of_file(library: &dyn Library, row: &Row, name: &str) -> Option<Value> {
    let day = |stamp| Some(Value::Date(DateRange::on(stamp)));
    let link = |id: &String| {
        // Links are told apart by where they lead, which their titles need not.
        let path = library.about(id, FileField::Path);
        let path = path.map_or_else(|| id.clone(), |path| path.plain());
        if path.starts_with("[[") {
            path
        } else {
            format!("[[{path}]]")
        }
    };
    if matches!(name, "name" | "basename") {
        let mut whole = library
            .file_name(&row.id)
            .unwrap_or_else(|| row.title.clone());
        let extension = library
            .about(&row.id, FileField::Extension)
            .map(|end| end.plain());
        if let Some(end) = extension.filter(|end| name == "basename" && end != "md")
            && let Some(rest) = whole.strip_suffix(&format!(".{end}"))
        {
            whole = rest.to_owned();
        }
        return Some(Value::Text(whole));
    }
    let value =
        FileField::parse(name).and_then(|field| Some((field, library.about(&row.id, field)?)));
    match (value, name) {
        (Some((FileField::File, _)), _) => Some(Value::Text(link(&row.id))),
        (Some((_, Value::Links(ids))), _) => Some(Value::Choices(ids.iter().map(link).collect())),
        (Some((field, Value::Empty)), _) if field.is_links() || field == FileField::Tags => {
            Some(Value::Choices(Vec::new()))
        }
        (Some((FileField::Tags, Value::Choices(tags))), _) => Some(Value::Choices(
            tags.iter().map(|tag| format!("#{tag}")).collect(),
        )),
        (Some((_, value)), _) => Some(value),
        (None, "file") => Some(Value::Text(row.title.clone())),
        (None, "ext") => Some(Value::Text("md".into())),
        (None, "ctime") => day(row.created),
        (None, "mtime") => day(row.edited),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Calculation {
    /// The values themselves, listed.
    Show,
    Count,
    Empty,
    Filled,
    Unique,
    PercentFilled,
    Sum,
    Average,
    Median,
    Min,
    Max,
    Range,
}

impl Calculation {
    pub const ALL: [Self; 12] = [
        Self::Show,
        Self::Count,
        Self::Empty,
        Self::Filled,
        Self::Unique,
        Self::PercentFilled,
        Self::Sum,
        Self::Average,
        Self::Median,
        Self::Min,
        Self::Max,
        Self::Range,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Show => "Show Values",
            Self::Count => "Count",
            Self::Empty => "Empty",
            Self::Filled => "Filled",
            Self::Unique => "Unique",
            Self::PercentFilled => "Percentage Filled",
            Self::Sum => "Sum",
            Self::Average => "Average",
            Self::Median => "Median",
            Self::Min => "Min",
            Self::Max => "Max",
            Self::Range => "Range",
        }
    }

    pub fn over(self, values: &[Value]) -> Value {
        let filled = values.iter().filter(|value| !value.is_empty());
        let count = |count: usize| Value::Number(count as f64);
        let mut numbers: Vec<f64> = values.iter().filter_map(Value::number).collect();
        numbers.sort_by(f64::total_cmp);
        let (first, last) = (numbers.first().copied(), numbers.last().copied());
        let number = |number: Option<f64>| number.map_or(Value::Empty, Value::Number);
        match self {
            Self::Show => {
                let mut seen = HashSet::new();
                let shown: Vec<String> = filled
                    .flat_map(|value| match value {
                        Value::Choices(list) | Value::Links(list) => list.clone(),
                        Value::Files(list) => list
                            .iter()
                            .map(|file| file_parts(file).1.to_owned())
                            .collect(),
                        other => vec![other.plain()],
                    })
                    .filter(|text| seen.insert(text.clone()))
                    .collect();
                if shown.is_empty() {
                    Value::Empty
                } else {
                    Value::Text(shown.join(", "))
                }
            }
            Self::Count => count(values.len()),
            Self::Filled => count(filled.count()),
            Self::Empty => count(values.len() - filled.count()),
            Self::Unique => count(filled.map(Value::plain).collect::<HashSet<_>>().len()),
            Self::PercentFilled if values.is_empty() => Value::Empty,
            Self::PercentFilled => Value::Number(filled.count() as f64 / values.len() as f64),
            Self::Sum => Value::Number(numbers.iter().sum()),
            Self::Average => {
                number(first.map(|_| numbers.iter().sum::<f64>() / numbers.len() as f64))
            }
            Self::Median => {
                let middle = numbers.len() / 2;
                number(first.map(|_| match numbers.len() % 2 {
                    0 => (numbers[middle - 1] + numbers[middle]) / 2.,
                    _ => numbers[middle],
                }))
            }
            Self::Min | Self::Max | Self::Range => {
                let dates = values.iter().filter_map(Value::date);
                let earliest = dates.clone().map(|date| date.start).min();
                let latest = dates.map(|date| date.end.unwrap_or(date.start)).max();
                match (self, earliest, latest) {
                    (Self::Min, Some(day), _) | (Self::Max, _, Some(day)) => {
                        Value::Date(DateRange::on(day))
                    }
                    (Self::Range, Some(start), Some(end)) => Value::Date(DateRange {
                        start,
                        end: Some(end),
                    }),
                    (Self::Min, ..) => number(first),
                    (Self::Max, ..) => number(last),
                    _ => number(first.zip(last).map(|(first, last)| last - first)),
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Test {
    Is,
    IsNot,
    Contains,
    DoesNotContain,
    StartsWith,
    EndsWith,
    Greater,
    Less,
    AtLeast,
    AtMost,
    Empty,
    NotEmpty,
}

impl Test {
    /// The tests that make sense for a property, the usual one first.
    pub fn for_kind(kind: &PropertyKind) -> &'static [Test] {
        use Test::*;
        match kind {
            PropertyKind::Checkbox => &[Is, IsNot],
            PropertyKind::Number { .. } | PropertyKind::Rollup { .. } => {
                &[Is, IsNot, Greater, Less, AtLeast, AtMost, Empty, NotEmpty]
            }
            PropertyKind::Date | PropertyKind::Created | PropertyKind::Edited => {
                &[Is, Less, Greater, AtMost, AtLeast, Empty, NotEmpty]
            }
            PropertyKind::Select { .. } | PropertyKind::Status { .. } => {
                &[Is, IsNot, Empty, NotEmpty]
            }
            PropertyKind::MultiSelect { .. } | PropertyKind::Relation { .. } => {
                &[Contains, DoesNotContain, Empty, NotEmpty]
            }
            PropertyKind::Files => &[Empty, NotEmpty],
            PropertyKind::File { field } => match field {
                FileField::Tags => &[Contains, DoesNotContain, Empty, NotEmpty],
                FileField::Size => &[Greater, Less, AtLeast, AtMost],
                field if field.is_date() => &[Is, Less, Greater, AtMost, AtLeast],
                field if field.is_links() => &[Empty, NotEmpty],
                _ => &[Is, IsNot, Contains, DoesNotContain, StartsWith, EndsWith],
            },
            _ => &[
                Contains,
                DoesNotContain,
                Is,
                IsNot,
                StartsWith,
                EndsWith,
                Empty,
                NotEmpty,
            ],
        }
    }

    pub fn label(self, kind: &PropertyKind) -> &'static str {
        let date = kind.is_date();
        match self {
            Self::Is => "is",
            Self::IsNot => "is not",
            Self::Contains => "contains",
            Self::DoesNotContain => "does not contain",
            Self::StartsWith => "starts with",
            Self::EndsWith => "ends with",
            Self::Greater if date => "is after",
            Self::Less if date => "is before",
            Self::AtLeast if date => "is on or after",
            Self::AtMost if date => "is on or before",
            Self::Greater => ">",
            Self::Less => "<",
            Self::AtLeast => "≥",
            Self::AtMost => "≤",
            Self::Empty => "is empty",
            Self::NotEmpty => "is not empty",
        }
    }

    pub fn needs_operand(self) -> bool {
        !matches!(self, Self::Empty | Self::NotEmpty)
    }

    pub fn is_denial(self) -> bool {
        matches!(self, Self::IsNot | Self::DoesNotContain)
    }

    /// Whether it can be asked about several values at once.
    pub fn takes_several(self) -> bool {
        matches!(
            self,
            Self::Is | Self::IsNot | Self::Contains | Self::DoesNotContain
        )
    }

    fn accepts(self, ordering: Ordering) -> bool {
        match self {
            Self::Is => ordering.is_eq(),
            Self::IsNot => ordering.is_ne(),
            Self::Greater => ordering.is_gt(),
            Self::Less => ordering.is_lt(),
            Self::AtLeast => ordering.is_ge(),
            Self::AtMost => ordering.is_le(),
            _ => false,
        }
    }

    /// Whether a value passes. Of several operands, one is enough, or none for a test that asks
    /// for something not to be.
    pub fn passes(self, value: &Value, operand: &str, today: NaiveDate) -> bool {
        if operand.contains(SEVERAL) && self.needs_operand() {
            let mut each = operands(operand).map(|operand| self.passes(value, operand, today));
            return if self.is_denial() {
                each.all(|passes| passes)
            } else {
                each.any(|passes| passes)
            };
        }
        match self {
            Self::Empty => return value.is_empty(),
            Self::NotEmpty => return !value.is_empty(),
            // A rule still being filled in lets everything through.
            _ if operand.is_empty() => return true,
            _ => {}
        }
        match value {
            // Only a formula is asked this of anything but text.
            _ if matches!(
                self,
                Self::Contains | Self::DoesNotContain | Self::StartsWith | Self::EndsWith
            ) => {}
            Value::Checked(on) => {
                let same = operand == if *on { "true" } else { "false" };
                return same == (self == Self::Is);
            }
            Value::Number(number) => {
                return match operand.trim().parse::<f64>() {
                    Ok(operand) => self.accepts(number.total_cmp(&operand)),
                    Err(_) => self == Self::IsNot,
                };
            }
            Value::Date(date) => {
                let Some(day) = Stamp::parse_relative(operand, today).map(|stamp| stamp.date)
                else {
                    return self == Self::IsNot;
                };
                return match self {
                    Self::Is => date.covers(day),
                    _ => self.accepts(date.start.date.cmp(&day)),
                };
            }
            _ => {}
        }
        let wanted = operand.to_lowercase();
        let items: Vec<String> = match value {
            Value::Empty => Vec::new(),
            Value::Checked(on) => vec![on.to_string()],
            Value::Number(_) | Value::Date(_) => vec![value.plain().to_lowercase()],
            other => other
                .items()
                .iter()
                .map(|item| item.to_lowercase())
                .collect(),
        };
        let any = |test: &dyn Fn(&String) -> bool| items.iter().any(test);
        let listed = matches!(value, Value::Choices(_) | Value::Links(_));
        let contains = || {
            any(&|item| {
                if listed {
                    *item == wanted
                } else {
                    item.contains(&wanted)
                }
            })
        };
        match self {
            Self::Is => any(&|item| *item == wanted),
            Self::IsNot => !any(&|item| *item == wanted),
            Self::Contains => contains(),
            Self::DoesNotContain => !contains(),
            Self::StartsWith => any(&|item| item.starts_with(&wanted)),
            Self::EndsWith => any(&|item| item.ends_with(&wanted)),
            _ => false,
        }
    }
}

/// What is between the values of a rule that has several. None of them has a line break in it.
const SEVERAL: char = '\n';

/// The values of a rule. One that has none yet has an empty one.
pub fn operands(operand: &str) -> impl Iterator<Item = &str> {
    operand.split(SEVERAL)
}

/// `operand` with a value more or, if it is one of them already, without it.
pub fn toggled(operand: &str, value: &str) -> String {
    let mut list: Vec<&str> = operands(operand).filter(|one| !one.is_empty()).collect();
    match list.iter().position(|one| *one == value) {
        Some(at) => {
            list.remove(at);
        }
        None => list.push(value),
    }
    join_operands(&list)
}

pub(crate) fn join_operands(list: &[impl std::borrow::Borrow<str>]) -> String {
    list.join(&SEVERAL.to_string())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    All(Vec<Filter>),
    Any(Vec<Filter>),
    Rule {
        property: String,
        test: Test,
        #[serde(default)]
        operand: String,
    },
    /// A test made in Obsidian that no rule can say.
    Expression(String),
}

impl Default for Filter {
    fn default() -> Self {
        Self::All(Vec::new())
    }
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::All(list) | Self::Any(list) => list.is_empty(),
            Self::Rule { .. } | Self::Expression(_) => false,
        }
    }

    pub fn passes(
        &self,
        library: &dyn Library,
        database: &Database,
        row: &Row,
        today: NaiveDate,
    ) -> bool {
        match self {
            Self::All(list) => list
                .iter()
                .all(|filter| filter.passes(library, database, row, today)),
            Self::Any(list) => {
                list.is_empty()
                    || list
                        .iter()
                        .any(|filter| filter.passes(library, database, row, today))
            }
            // A rule about a property since deleted no longer rules anything out.
            Self::Rule {
                property,
                test,
                operand,
            } => database.property(property).is_none_or(|property| {
                let value = value_of(library, database, row, property);
                // Obsidian tells large letters from small ones there, and notes are not all ours.
                if let (true, Test::Is | Test::IsNot, Value::Text(text) | Value::Choice(text)) =
                    (database.gathers && !operand.is_empty(), test, &value)
                {
                    let same = operands(operand).any(|one| formula::same_text(text, one));
                    return same == (*test == Test::Is);
                }
                test.passes(&value, operand, today)
            }),
            Self::Expression(source) => {
                let look_up =
                    |name: &str| look_up(library, database, row, name).or(Some(Value::Empty));
                // One that makes no sense here should not make every row vanish, but neither
                // should it have a base show every note there is.
                formula::evaluate_foreign(source, &look_up)
                    .map_or(!database.gathers, |value| formula::holds(&value))
            }
        }
    }

    /// A condition from Obsidian as it is shown: in words, if it is a plain one.
    pub fn in_words(source: &str) -> String {
        crate::base::in_words(source).unwrap_or_else(|| source.replace('\n', " "))
    }

    /// The same, for the middle of a sentence.
    pub fn in_words_within(source: &str) -> String {
        match crate::base::in_words(source) {
            Some(words) => crate::base::small_first(&words),
            None => Filter::in_words(source),
        }
    }

    fn forget(&mut self, id: &str) {
        if let Self::All(list) | Self::Any(list) = self {
            list.retain(|filter| !matches!(filter, Self::Rule { property, .. } if property == id));
            list.iter_mut().for_each(|filter| filter.forget(id));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sort {
    pub property: String,
    #[serde(default)]
    pub descending: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    #[default]
    Table,
    Board,
    List,
    Gallery,
    Calendar,
    Timeline,
}

impl Layout {
    pub const ALL: [Self; 6] = [
        Self::Table,
        Self::Board,
        Self::List,
        Self::Gallery,
        Self::Calendar,
        Self::Timeline,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Table => "Table",
            Self::Board => "Board",
            Self::List => "List",
            Self::Gallery => "Gallery",
            Self::Calendar => "Calendar",
            Self::Timeline => "Timeline",
        }
    }

    /// Whether its rows can stand in groups.
    pub fn is_grouped(self) -> bool {
        matches!(self, Self::Table | Self::Board | Self::List | Self::Gallery)
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Table => "tablecells",
            Self::Board => "rectangle.split.3x1",
            Self::List => "list.bullet",
            Self::Gallery => "square.grid.2x2",
            Self::Calendar => "calendar",
            Self::Timeline => "chart.bar.xaxis",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub id: String,
    pub name: String,
    pub layout: Layout,
    #[serde(skip_serializing_if = "Filter::is_empty")]
    pub filter: Filter,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sorts: Vec<Sort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_by: Option<String>,
    /// The date a calendar or timeline goes by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_by: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    /// Properties in the order this view has them, if that is its own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
    /// Columns of a board that Obsidian does not show; the empty name is that without a value.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_groups: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub widths: BTreeMap<String, f32>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub calculations: BTreeMap<String, Calculation>,
    /// The view as its file has it, with what only Obsidian knows of.
    #[serde(skip)]
    pub raw: Map<String, Json>,
}

impl View {
    /// How many rows it shows at most, if that was set in Obsidian.
    pub fn limit(&self) -> Option<usize> {
        self.raw
            .get("limit")?
            .as_u64()
            .filter(|limit| *limit > 0)
            .map(|limit| limit as usize)
    }

    /// Whether its groups go from last to first.
    fn turned(&self) -> bool {
        let direction = self
            .raw
            .get("groupBy")
            .and_then(|group| group.get("direction"));
        direction.and_then(Json::as_str) == Some("DESC")
    }

    pub fn new(name: impl Into<String>, layout: Layout) -> Self {
        Self {
            id: crate::fresh_id(),
            name: name.into(),
            layout,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Database {
    /// What every view shows no more than.
    #[serde(default, skip_serializing_if = "Filter::is_empty")]
    pub filter: Filter,
    pub properties: Vec<Property>,
    pub views: Vec<View>,
    /// The view that is shown until another is picked, by id, if one was chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_view: Option<String>,
    /// Whether its rows are notes from anywhere that its filters let through, and not those of a
    /// folder of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gathers: bool,
    /// What properties are shown as by their ids, where that is not their name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// The whole file, with what only Obsidian knows of.
    #[serde(skip)]
    pub(crate) raw: Map<String, Json>,
}

impl Default for Database {
    fn default() -> Self {
        let property = |name: &str, kind| Property::new(crate::fresh_id(), name, kind);
        Self {
            properties: vec![
                property("Name", PropertyKind::Title),
                property(
                    "Tags",
                    PropertyKind::MultiSelect {
                        options: Vec::new(),
                    },
                ),
            ],
            views: vec![View::new("Table", Layout::Table)],
            default_view: None,
            gathers: false,
            labels: BTreeMap::new(),
            filter: Filter::default(),
            raw: Map::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// What dropping a row here sets its property to.
    pub value: Value,
    pub title: String,
    pub color: Option<Color>,
    /// Indices into the rows that were grouped.
    pub rows: Vec<usize>,
}

/// `wanted`, or that with the first number after it that is not among the names.
fn free<'a>(wanted: &str, names: impl Iterator<Item = &'a str> + Clone) -> String {
    let taken = |name: &str| names.clone().any(|own| own.eq_ignore_ascii_case(name));
    if !taken(wanted) {
        return wanted.to_owned();
    }
    let mut numbered = (2..).map(|number| format!("{wanted} {number}"));
    numbered.find(|name| !taken(name)).unwrap_or_default()
}

impl Database {
    pub fn property(&self, id: &str) -> Option<&Property> {
        self.properties.iter().find(|property| property.id == id)
    }

    pub fn property_mut(&mut self, id: &str) -> Option<&mut Property> {
        self.properties
            .iter_mut()
            .find(|property| property.id == id)
    }

    /// One that gathers its rows from all notes, as those of Obsidian do.
    pub fn gathering() -> Self {
        let raw = json!({
            "filters": { "and": ["file.ext == \"md\""] },
            "views": [{ "type": "table", "name": "Table", "order": ["file.name"] }],
        });
        let mut database = Self {
            gathers: true,
            filter: Filter::All(vec![Filter::Expression("file.ext == \"md\"".into())]),
            ..Self::default()
        };
        database.properties.truncate(1);
        database.raw = raw.as_object().cloned().unwrap_or_default();
        database
    }

    /// What a view from Obsidian has as the picture on the card of a row: a link, an address, a
    /// path, or a colour.
    pub fn picture(&self, library: &dyn Library, view: &View, row: &Row) -> Option<String> {
        let source = view.raw.get("image")?.as_str()?;
        let look_up = |name: &str| known(library, self, row, name, DEPTH);
        let value = formula::evaluate_foreign(source, &look_up).ok()?;
        let text = match value.items() {
            [first, ..] => first.clone(),
            [] => value.plain(),
        };
        (!text.is_empty()).then_some(text)
    }

    /// Has something of the files themselves be there to show. Says its id.
    pub fn add_file_field(&mut self, field: FileField) -> String {
        crate::base::add_field(self, field)
    }

    /// What a property is shown as.
    pub fn label<'a>(&'a self, property: &'a Property) -> &'a str {
        match (self.labels.get(&property.id), &property.kind) {
            (Some(label), _) => label,
            (None, PropertyKind::File { field }) => field.label(),
            (None, _) => &property.name,
        }
    }

    pub fn title(&self) -> Option<&Property> {
        self.properties
            .iter()
            .find(|property| property.kind == PropertyKind::Title)
    }

    pub fn view(&self, id: &str) -> Option<&View> {
        self.views.iter().find(|view| view.id == id)
    }

    /// The view asked for, or else the default one, or else the first.
    pub fn view_or_default(&self, id: Option<&str>) -> Option<&View> {
        let find = |id: Option<&str>| id.and_then(|id| self.view(id));
        find(id)
            .or_else(|| find(self.default_view.as_deref()))
            .or(self.views.first())
    }

    /// `wanted`, or that with the first number after it that no property is called yet.
    pub fn free_name(&self, wanted: &str) -> String {
        free(
            wanted,
            self.properties
                .iter()
                .map(|property| property.name.as_str()),
        )
    }

    /// The same for a view. Links know views by their names.
    pub fn free_view_name(&self, wanted: &str) -> String {
        free(wanted, self.views.iter().map(|view| view.name.as_str()))
    }

    pub fn add_property(&mut self, name: &str, kind: PropertyKind) -> String {
        let id = crate::fresh_id();
        let name = self.free_name(name);
        self.properties.push(Property::new(id.clone(), name, kind));
        id
    }

    /// Removes a property and every mention of it in the views. The title stays.
    pub fn remove_property(&mut self, id: &str) {
        self.properties
            .retain(|property| property.id != id || property.kind == PropertyKind::Title);
        if self.property(id).is_some() {
            return;
        }
        self.filter.forget(id);
        self.labels.remove(id);
        for view in &mut self.views {
            view.filter.forget(id);
            view.order.retain(|other| other != id);
            view.sorts.retain(|sort| sort.property != id);
            view.hidden.retain(|hidden| hidden != id);
            view.widths.remove(id);
            view.calculations.remove(id);
            for slot in [&mut view.group_by, &mut view.date_by] {
                if slot.as_deref() == Some(id) {
                    *slot = None;
                }
            }
        }
    }

    /// The properties that a view shows, in its order. The names of the rows always come first.
    pub fn shown<'a>(&'a self, view: &'a View) -> impl Iterator<Item = &'a Property> {
        let mut shown: Vec<&Property> = self
            .properties
            .iter()
            .filter(|property| !view.hidden.contains(&property.id))
            .collect();
        let place = |property: &&Property| {
            let place = view.order.iter().position(|id| *id == property.id);
            (
                property.kind != PropertyKind::Title,
                place.unwrap_or(view.order.len()),
            )
        };
        shown.sort_by_key(place);
        shown.into_iter()
    }

    /// Moves a property to where another one is in a view. The names of the rows stay where they are, and
    /// nothing goes before them.
    pub fn shift(&mut self, view: &str, id: &str, to: &str) {
        let is_title = |id: &str| {
            self.property(id)
                .is_some_and(|property| property.kind == PropertyKind::Title)
        };
        if is_title(id) || is_title(to) {
            return;
        }
        fn shift<T>(list: &mut Vec<T>, id: &str, to: &str, name: impl Fn(&T) -> &str) {
            let find = |wanted: &str| list.iter().position(|item| name(item) == wanted);
            if let (Some(from), Some(to)) = (find(id), find(to)) {
                let item = list.remove(from);
                list.insert(to, item);
            }
        }
        let own = self.view(view).filter(|view| !view.order.is_empty());
        let own = own.map(|view| {
            self.shown(view)
                .map(|property| property.id.clone())
                .collect()
        });
        match (own, self.views.iter_mut().find(|other| other.id == view)) {
            (Some(own), Some(view)) => {
                view.order = own;
                shift(&mut view.order, id, to, String::as_str);
            }
            _ => shift(&mut self.properties, id, to, |property| &property.id),
        }
    }

    /// The property a board stands its columns on: the one chosen, or the first that can.
    pub fn group_property(&self, view: &View) -> Option<&Property> {
        let chosen = view.group_by.as_deref().and_then(|id| self.property(id));
        let fallback = || {
            (view.layout == Layout::Board)
                .then(|| {
                    let status =
                        |property: &&Property| matches!(property.kind, PropertyKind::Status { .. });
                    let select = |property: &&Property| property.kind.options().is_some();
                    self.properties
                        .iter()
                        .find(status)
                        .or_else(|| self.properties.iter().find(select))
                })
                .flatten()
        };
        chosen.or_else(fallback)
    }

    /// What says when a row is, where no view does: what its calendar goes by, or its first date.
    pub fn day_property(&self) -> Option<&Property> {
        let calendar = self
            .views
            .iter()
            .find(|view| view.layout == Layout::Calendar);
        match calendar {
            Some(view) => self.date_property(view),
            None => self
                .properties
                .iter()
                .find(|property| property.kind == PropertyKind::Date),
        }
    }

    /// What says whether a row is done: a status with a last stage or, without one, a checkbox.
    pub fn done_property(&self) -> Option<&Property> {
        let mut all = self.properties.iter();
        let status = all.find(|property| match &property.kind {
            PropertyKind::Status { options } => options.iter().any(|one| one.is_at(Stage::Done)),
            _ => false,
        });
        let checkbox = |property: &&Property| property.kind == PropertyKind::Checkbox;
        status.or_else(|| self.properties.iter().find(checkbox))
    }

    pub fn is_done(&self, row: &Row) -> bool {
        let Some(property) = self.done_property() else {
            return false;
        };
        match (&property.kind, row.values.get(&property.id)) {
            (PropertyKind::Status { options }, Some(Value::Choice(name))) => options
                .iter()
                .any(|one| one.name == *name && one.is_at(Stage::Done)),
            (_, value) => value == Some(&Value::Checked(true)),
        }
    }

    /// The property to set for a row to be done, or to do again, and what to.
    pub fn done_value(&self, done: bool) -> Option<(String, Value)> {
        let property = self.done_property()?;
        let value = match &property.kind {
            PropertyKind::Status { options } => {
                let stage = if done { Stage::Done } else { Stage::Todo };
                let option = options.iter().find(|one| one.is_at(stage));
                option.map_or(Value::Empty, |one| Value::Choice(one.name.clone()))
            }
            _ => Value::Checked(done),
        };
        Some((property.id.clone(), value))
    }

    pub fn date_property(&self, view: &View) -> Option<&Property> {
        let chosen = view.date_by.as_deref().and_then(|id| self.property(id));
        chosen.or_else(|| {
            self.properties
                .iter()
                .find(|property| property.kind == PropertyKind::Date)
        })
    }

    /// Where `row` stands among others by each sort in turn. Rows with no value come last.
    fn compare(&self, library: &dyn Library, sorts: &[Sort], a: &Row, b: &Row) -> Ordering {
        for sort in sorts {
            let Some(property) = self.property(&sort.property) else {
                continue;
            };
            let a = value_of(library, self, a, property);
            let b = value_of(library, self, b, property);
            let ordering = match (a == Value::Empty, b == Value::Empty) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    let ordering = compare_values(property, &a, &b);
                    if sort.descending {
                        ordering.reverse()
                    } else {
                        ordering
                    }
                }
            };
            if ordering.is_ne() {
                return ordering;
            }
        }
        Ordering::Equal
    }

    /// The rows `view` shows, in order. Rows that sort alike keep the order they came in.
    pub fn arrange<'a>(
        &self,
        library: &dyn Library,
        view: &View,
        rows: impl IntoIterator<Item = &'a Row>,
        today: NaiveDate,
    ) -> Vec<&'a Row> {
        let mut rows: Vec<&Row> = rows
            .into_iter()
            .filter(|row| self.filter.passes(library, self, row, today))
            .filter(|row| view.filter.passes(library, self, row, today))
            .collect();
        if !view.sorts.is_empty() {
            rows.sort_by(|a, b| self.compare(library, &view.sorts, a, b));
        }
        if let Some(limit) = view.limit() {
            rows.truncate(limit);
        }
        rows
    }

    /// Splits rows by a property. A row with several choices is in several groups.
    pub fn group(
        &self,
        library: &dyn Library,
        view: &View,
        property: &Property,
        rows: &[&Row],
    ) -> Vec<Group> {
        let many = matches!(property.kind, PropertyKind::MultiSelect { .. });
        let wrap = |name: &str| {
            if many {
                Value::Choices(vec![name.to_owned()])
            } else {
                Value::Choice(name.to_owned())
            }
        };
        let mut groups: Vec<Group> = match &property.kind {
            PropertyKind::Checkbox => [false, true]
                .map(|on| Group {
                    value: Value::Checked(on),
                    title: if on { "Checked" } else { "Unchecked" }.into(),
                    color: None,
                    rows: Vec::new(),
                })
                .into(),
            kind => kind
                .options()
                .into_iter()
                .flatten()
                .map(|choice| Group {
                    value: wrap(&choice.name),
                    title: choice.name.clone(),
                    color: choice.color,
                    rows: Vec::new(),
                })
                .collect(),
        };
        let listed = groups.len();
        let mut without = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let value = value_of(library, self, row, property);
            let titles: Vec<String> = match &value {
                Value::Checked(on) => vec![if *on { "Checked" } else { "Unchecked" }.into()],
                Value::Choices(list) => list.clone(),
                Value::Date(date) => vec![date.start.date.to_string()],
                other => vec![other.plain()],
            };
            let mut placed = false;
            for title in titles.into_iter().filter(|title| !title.is_empty()) {
                placed = true;
                match groups.iter_mut().find(|group| group.title == title) {
                    Some(group) => group.rows.push(index),
                    None => groups.push(Group {
                        value: if many { wrap(&title) } else { value.clone() },
                        title,
                        color: None,
                        rows: vec![index],
                    }),
                }
            }
            if !placed {
                without.push(index);
            }
        }
        // Options keep their own order; values met along the way go by theirs.
        groups[listed..].sort_by(|a, b| compare_values(property, &a.value, &b.value));
        if view.turned() && view.layout != Layout::Board {
            groups.reverse();
        }
        if !without.is_empty() || property.kind.options().is_some() {
            let group = Group {
                value: Value::Empty,
                title: format!("No {}", self.label(property)),
                color: None,
                rows: without,
            };
            groups.insert(0, group);
        }
        groups
    }
}

fn compare_values(property: &Property, a: &Value, b: &Value) -> Ordering {
    // Choices go in the order their options are listed.
    if let Some(options) = property.kind.options() {
        let rank = |value: &Value| {
            let name = value.items().first();
            options
                .iter()
                .position(|choice| Some(&choice.name) == name)
                .unwrap_or(options.len())
        };
        return rank(a)
            .cmp(&rank(b))
            .then_with(|| a.plain().cmp(&b.plain()));
    }
    compare_plain(a, b)
}

/// The same for values that no property says anything of.
pub(crate) fn compare_plain(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.total_cmp(b),
        (Value::Date(a), Value::Date(b)) => a.cmp(b),
        (Value::Checked(a), Value::Checked(b)) => a.cmp(b),
        _ => natural(&a.plain(), &b.plain()),
    }
}

/// Orders text as people do: ignoring case, with numbers in it by size.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (a_lower, b_lower) = (a.to_lowercase(), b.to_lowercase());
    let (mut left, mut right) = (a_lower.as_str(), b_lower.as_str());
    loop {
        let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
        let (l, r) = (digits(left), digits(right));
        let ordering = if l > 0 && r > 0 {
            let (a, b) = (
                left[..l].trim_start_matches('0'),
                right[..r].trim_start_matches('0'),
            );
            let ordering = a.len().cmp(&b.len()).then_with(|| a.cmp(b));
            (left, right) = (&left[l..], &right[r..]);
            ordering
        } else {
            match (left.chars().next(), right.chars().next()) {
                (None, None) => return a.cmp(b),
                (Some(l), Some(r)) => {
                    (left, right) = (&left[l.len_utf8()..], &right[r.len_utf8()..]);
                    l.cmp(&r)
                }
                (l, r) => l.is_some().cmp(&r.is_some()),
            }
        };
        if ordering.is_ne() {
            return ordering;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[derive(Default)]
    struct Shelf {
        databases: HashMap<String, Database>,
        rows: HashMap<String, Row>,
    }

    impl Library for Shelf {
        fn database(&self, id: &str) -> Option<&Database> {
            self.databases.get(id)
        }

        fn row(&self, id: &str) -> Option<&Row> {
            self.rows.get(id)
        }
    }

    fn day(text: &str) -> Stamp {
        Stamp::parse(text).unwrap()
    }

    fn today() -> NaiveDate {
        day("2026-12-22").date
    }

    fn row(title: &str, values: &[(&str, Value)]) -> Row {
        Row {
            id: title.to_lowercase(),
            title: title.into(),
            created: day("2026-01-01"),
            edited: day("2026-01-02"),
            values: values
                .iter()
                .map(|(id, value)| ((*id).to_owned(), value.clone()))
                .collect(),
            repeat: None,
            remind: None,
        }
    }

    fn database(properties: &[(&str, PropertyKind)]) -> Database {
        let mut database = Database::default();
        database.properties.truncate(1);
        for (id, kind) in properties {
            database
                .properties
                .push(Property::new(*id, *id, kind.clone()));
        }
        database
    }

    fn titles(rows: &[&Row]) -> Vec<String> {
        rows.iter().map(|row| row.title.clone()).collect()
    }

    fn number() -> PropertyKind {
        PropertyKind::Number {
            format: NumberFormat::Plain,
        }
    }

    fn rule(property: &str, test: Test, operand: &str) -> Filter {
        Filter::Rule {
            property: property.into(),
            test,
            operand: operand.into(),
        }
    }

    #[test]
    fn values_survive_json() {
        let date = Value::Date(DateRange::parse("2026-12-22/2026-12-24").unwrap());
        for (kind, value) in [
            (PropertyKind::Text, Value::Text("hi".into())),
            (number(), Value::Number(3.)),
            (number(), Value::Number(-0.25)),
            (PropertyKind::new_status(), Value::Choice("Done".into())),
            (
                PropertyKind::MultiSelect { options: vec![] },
                Value::Choices(vec!["a, b".into(), "c".into()]),
            ),
            (PropertyKind::Date, date),
            (PropertyKind::Checkbox, Value::Checked(true)),
            (
                PropertyKind::Relation {
                    database: "x".into(),
                },
                Value::Links(vec!["1".into()]),
            ),
            (PropertyKind::Text, Value::Empty),
        ] {
            assert_eq!(Value::from_json(&kind, &value.to_json()), value);
        }
        // Changing a property's type keeps what still makes sense.
        assert_eq!(
            Value::from_json(&number(), &json!("42")),
            Value::Number(42.)
        );
        assert_eq!(Value::from_json(&number(), &json!("many")), Value::Empty);
    }

    #[test]
    fn schemas_survive_json() {
        let mut database = database(&[("status", PropertyKind::new_status())]);
        database.views[0].filter = Filter::Any(vec![rule("status", Test::Is, "Done")]);
        database.views[0].sorts.push(Sort {
            property: "status".into(),
            descending: true,
        });
        let json = serde_json::to_string(&database).unwrap();
        assert_eq!(serde_json::from_str::<Database>(&json).unwrap(), database);
    }

    #[test]
    fn numbers_show_in_their_format() {
        assert_eq!(NumberFormat::Plain.show(0.1 + 0.2), "0.3");
        assert_eq!(NumberFormat::Plain.show(1200.), "1200");
        assert_eq!(NumberFormat::Commas.show(-1234567.5), "-1,234,567.5");
        assert_eq!(NumberFormat::Percent.show(0.125), "12.5%");
        assert_eq!(NumberFormat::Euro.show(-1234.), "-€1,234.00");
    }

    #[test]
    fn filters_nest_and_ignore_what_is_unfinished_or_gone() {
        let database = database(&[("n", number()), ("due", PropertyKind::Date)]);
        let due = |text: &str| ("due", Value::Date(DateRange::parse(text).unwrap()));
        let rows = [
            row("A", &[("n", Value::Number(1.)), due("2026-12-22")]),
            row(
                "B",
                &[("n", Value::Number(5.)), due("2026-12-20/2026-12-25")],
            ),
            row("C", &[("n", Value::Number(9.))]),
        ];
        let shown = |filter: Filter| {
            let view = View {
                filter,
                ..View::default()
            };
            titles(&database.arrange(&Shelf::default(), &view, &rows, today()))
        };
        assert_eq!(shown(rule("n", Test::Greater, "1")), ["B", "C"]);
        assert_eq!(shown(rule("n", Test::Greater, "")), ["A", "B", "C"]);
        assert_eq!(shown(rule("gone", Test::Is, "x")), ["A", "B", "C"]);
        assert_eq!(shown(rule("due", Test::Is, "today")), ["A", "B"]);
        assert_eq!(shown(rule("due", Test::Empty, "")), ["C"]);
        assert_eq!(
            shown(Filter::Any(vec![
                rule("n", Test::Is, "9"),
                Filter::All(vec![
                    rule("due", Test::Less, "today"),
                    rule("n", Test::AtMost, "5"),
                ]),
            ])),
            ["B", "C"]
        );
    }

    #[test]
    fn sorting_puts_blanks_last_both_ways() {
        let database = database(&[("n", number())]);
        let rows = [
            row("Item 10", &[("n", Value::Number(2.))]),
            row("Item 2", &[]),
            row("item 1", &[("n", Value::Number(7.))]),
        ];
        let shown = |property: &str, descending| {
            let view = View {
                sorts: vec![Sort {
                    property: property.into(),
                    descending,
                }],
                ..View::default()
            };
            titles(&database.arrange(&Shelf::default(), &view, &rows, today()))
        };
        assert_eq!(shown("n", false), ["Item 10", "item 1", "Item 2"]);
        assert_eq!(shown("n", true), ["item 1", "Item 10", "Item 2"]);
        let title = database.title().unwrap().id.clone();
        assert_eq!(shown(&title, false), ["item 1", "Item 2", "Item 10"]);
    }

    #[test]
    fn the_names_stay_the_first_column() {
        let mut database = Database::default();
        let title = database.title().unwrap().id.clone();
        let [a, b] = ["A", "B"].map(|name| database.add_property(name, PropertyKind::Text));
        let view = database.views[0].id.clone();
        let order = |database: &Database| -> Vec<String> {
            database
                .shown(&database.views[0])
                .map(|property| property.id.clone())
                .collect()
        };
        // As it may have been left by an older version, or by Obsidian.
        database.views[0].order = vec![b.clone(), title.clone(), a.clone()];
        assert_eq!(order(&database)[..3], [title.clone(), b.clone(), a.clone()]);
        database.shift(&view, &a, &b);
        assert_eq!(order(&database)[..3], [title.clone(), a.clone(), b.clone()]);
        database.shift(&view, &a, &title);
        database.shift(&view, &title, &b);
        assert_eq!(order(&database)[..3], [title, a, b]);
    }

    #[test]
    fn boards_group_by_status_in_the_order_of_its_options() {
        let database = database(&[("status", PropertyKind::new_status())]);
        let view = View::new("Board", Layout::Board);
        let status = database.group_property(&view).unwrap();
        let rows = [
            row("A", &[("status", Value::Choice("Done".into()))]),
            row("B", &[]),
            row("C", &[("status", Value::Choice("Dropped".into()))]),
        ];
        let rows: Vec<&Row> = rows.iter().collect();
        let groups = database.group(&Shelf::default(), &database.views[0], status, &rows);
        let shown: Vec<_> = groups
            .iter()
            .map(|group| (group.title.as_str(), group.rows.clone()))
            .collect();
        assert_eq!(
            shown,
            [
                ("No status", vec![1]),
                ("Not started", vec![]),
                ("In progress", vec![]),
                ("Done", vec![0]),
                ("Dropped", vec![2]),
            ]
        );
    }

    #[test]
    fn rollups_reach_through_relations_and_survive_loops() {
        let mut shelf = Shelf::default();
        let relation = |to: &str| PropertyKind::Relation {
            database: to.into(),
        };
        let rollup = |property: &str| PropertyKind::Rollup {
            relation: "links".into(),
            property: property.into(),
            calculation: Calculation::Sum,
        };
        let tasks = database(&[("hours", number()), ("links", relation("projects"))]);
        let projects = database(&[
            ("links", relation("tasks")),
            ("total", rollup("hours")),
            ("loop", rollup("loop")),
        ]);
        shelf.databases.insert("tasks".into(), tasks);
        shelf.databases.insert("projects".into(), projects.clone());
        for (title, hours) in [("One", 2.), ("Two", 3.5)] {
            let task = row(title, &[("hours", Value::Number(hours))]);
            shelf.rows.insert(task.id.clone(), task);
        }
        let links = Value::Links(vec!["one".into(), "two".into(), "deleted".into()]);
        let project = row("P", &[("links", links)]);
        let total = projects.property("total").unwrap();
        assert_eq!(
            value_of(&shelf, &projects, &project, total),
            Value::Number(5.5)
        );

        let knot = database(&[("links", relation("knot")), ("loop", rollup("loop"))]);
        shelf.databases.insert("knot".into(), knot.clone());
        let itself = row("Knot", &[("links", Value::Links(vec!["knot".into()]))]);
        shelf.rows.insert("knot".into(), itself.clone());
        // It only has to come to an end.
        value_of(&shelf, &knot, &itself, knot.property("loop").unwrap());
    }

    #[test]
    fn calculations_handle_nothing_at_all() {
        for calculation in Calculation::ALL {
            calculation.over(&[]);
            calculation.over(&[Value::Empty, Value::Checked(false)]);
        }
        let values = [Value::Number(4.), Value::Empty, Value::Number(1.)];
        assert_eq!(Calculation::Range.over(&values), Value::Number(3.));
        assert_eq!(Calculation::Median.over(&values), Value::Number(2.5));
        assert_eq!(Calculation::Empty.over(&values), Value::Number(1.));
    }

    #[test]
    fn the_default_view_is_shown_unless_another_is_asked_for() {
        let mut database = Database::default();
        database.views.push(View::new("Board", Layout::Board));
        let (first, second) = (database.views[0].id.clone(), database.views[1].id.clone());
        let shown = |database: &Database, id: Option<&str>| {
            database.view_or_default(id).unwrap().id.clone()
        };
        assert_eq!(shown(&database, None), first);
        database.default_view = Some(second.clone());
        assert_eq!(shown(&database, None), second);
        assert_eq!(shown(&database, Some("gone")), second);
        assert_eq!(shown(&database, Some(&first)), first);
        database.views.pop();
        assert_eq!(shown(&database, None), first);
    }

    #[test]
    fn removing_a_property_leaves_no_trace_in_views() {
        let mut database = database(&[("n", number())]);
        let view = &mut database.views[0];
        view.filter = Filter::All(vec![Filter::Any(vec![rule("n", Test::Is, "1")])]);
        view.sorts.push(Sort {
            property: "n".into(),
            descending: false,
        });
        view.group_by = Some("n".into());
        view.widths.insert("n".into(), 120.);
        database.remove_property("n");
        let json = serde_json::to_string(&database.views[0]).unwrap();
        assert!(!json.contains("\"n\""), "{json}");

        let title = database.title().unwrap().id.clone();
        database.remove_property(&title);
        assert!(database.title().is_some());
    }
}
