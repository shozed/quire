//! Databases as Obsidian's bases: `.base` files, which are YAML.
//!
//! Most of a file is what Obsidian knows of a base: filters, formulas and views. Under `quire` is
//! all that a database has here, and some more than a base can say, such as the colours of
//! options. When both say the same, the second counts. Where the first has been changed since,
//! that was done in Obsidian and is taken over, piece by piece.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Map, Value as Json, json};

use crate::database::{
    Calculation, Choice, Database, Filter, Layout, NumberFormat, Property, PropertyKind, Sort,
    Test, Value, View, join_operands, natural, operands,
};
use crate::date::{DateRange, Stamp};
use crate::facts::FileField;
use crate::formula::{self, Expr, Place, Scope, field, quote};
use crate::front::Front;
use crate::store::{in_file_name, property_key};

pub(crate) const OWN: &str = "quire";
/// What it was called when the app was still Sheaf.
const OLD_OWN: &str = "sheaf";
const TITLE: &str = "file.name";

/// What there is to know around a database to read or write its file.
pub(crate) struct Scene<'a> {
    /// The folder its rows are in, as Obsidian names it. One that gathers its rows has none.
    pub folder: &'a str,
    /// What a link to a row says, by the row's id, and back.
    pub name: &'a dyn Fn(&str) -> Option<String>,
    pub find: &'a dyn Fn(&str) -> Option<String>,
    /// The database that a row is in.
    pub home: &'a dyn Fn(&str) -> Option<String>,
    pub database: &'a dyn Fn(&str) -> Option<&'a Database>,
    pub rows: &'a [&'a Front],
    /// The kinds of properties set in Obsidian, by their names in lower case.
    pub types: &'a BTreeMap<String, String>,
}

/// What the id of a property made from a key of Obsidian's starts with.
const FROM_NOTE: &str = "note:";

/// The key a property has in the files of rows.
pub(crate) fn key_of(property: &Property) -> String {
    // One that gathers notes may well show what elsewhere is the app's own, such as `title`.
    match property.id.strip_prefix(FROM_NOTE) {
        Some(key) if key == property.name => key.to_owned(),
        _ => property_key(&property.name),
    }
}

/// The key that the last day of a date goes by.
pub(crate) fn end_key(key: &str) -> String {
    format!("{key} (end)")
}

fn names(list: &Json) -> impl Iterator<Item = &str> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
}

/// A property as Obsidian has it at hand: `note.Status`, whether written so or `Status`.
fn full(id: &str) -> String {
    match id.split_once('.') {
        Some(("file" | "formula" | "note", _)) => id.to_owned(),
        _ if id == "file" => "file.file".into(),
        _ => format!("note.{id}"),
    }
}

/// The shortest way to write `full`, which is what Obsidian does.
fn short(full: &str) -> &str {
    let Some(name) = full.strip_prefix("note.") else {
        return full;
    };
    let first = name.split('.').next().unwrap_or(name);
    if matches!(first, "file" | "formula" | "note") {
        full
    } else {
        name
    }
}

fn scoped(full: &str) -> Option<(Scope, &str)> {
    let (scope, name) = full.split_once('.')?;
    Some((
        match scope {
            "note" => Scope::Note,
            "formula" => Scope::Formula,
            _ => Scope::File,
        },
        name,
    ))
}

/// How properties go by in a base.
struct Names {
    /// By id; one that Obsidian could not work out has none.
    full: HashMap<String, String>,
    formulas: Vec<(String, String)>,
}

impl Names {
    fn new(database: &Database, scene: &Scene) -> Self {
        let mut full: HashMap<String, String> = HashMap::new();
        for property in &database.properties {
            let name = match &property.kind {
                PropertyKind::Title => TITLE.into(),
                PropertyKind::Created => "note.created".into(),
                PropertyKind::Edited => "note.edited".into(),
                PropertyKind::Formula { .. } | PropertyKind::Rollup { .. } => {
                    format!("formula.{}", property.name)
                }
                PropertyKind::File { field } => format!("file.{}", field.key()),
                _ => format!("note.{}", key_of(property)),
            };
            full.insert(property.id.clone(), name);
        }
        // One formula may need another that cannot be said, so this goes on until none is lost.
        loop {
            let mut formulas = Vec::new();
            let mut lost = Vec::new();
            for property in &database.properties {
                let text = match &property.kind {
                    _ if !full.contains_key(&property.id) => continue,
                    PropertyKind::Formula { expression } => {
                        let old = database
                            .raw
                            .get("formulas")
                            .and_then(|all| all.get(&property.name));
                        if old.and_then(Json::as_str) == Some(expression) {
                            Some(expression.clone())
                        } else {
                            formula::to_base(expression, &|name| place(database, &full, name))
                        }
                    }
                    PropertyKind::Rollup {
                        relation,
                        property: target,
                        calculation,
                    } => rollup(database, scene, relation, target, *calculation),
                    _ => continue,
                };
                match text {
                    Some(text) => formulas.push((property.name.clone(), text)),
                    None => lost.push(property.id.clone()),
                }
            }
            if lost.is_empty() {
                return Self { full, formulas };
            }
            full.retain(|id, _| !lost.contains(id));
        }
    }

    fn get(&self, id: &str) -> Option<&str> {
        self.full.get(id).map(String::as_str)
    }

    fn id(&self, full: &str) -> Option<&str> {
        let full = full.to_lowercase();
        let full = if full == "file.basename" {
            TITLE
        } else {
            &full
        };
        let mut all = self.full.iter();
        all.find(|(_, other)| other.to_lowercase() == *full)
            .map(|(id, _)| id.as_str())
    }

    fn text(&self, id: &str) -> Option<String> {
        let (scope, name) = scoped(self.get(id)?)?;
        Some(field(scope, name))
    }
}

/// What a formula of ours has to say for a property in a base.
fn place(database: &Database, full: &HashMap<String, String>, name: &str) -> Option<Place> {
    let own = database.properties.iter();
    let property = own
        .clone()
        .find(|property| property.name == name)
        .or_else(|| { own }.find(|property| property.name.to_lowercase() == name.to_lowercase()))?;
    let (scope, key) = scoped(full.get(&property.id)?)?;
    let text = field(scope, key);
    Some(match &property.kind {
        // A box never ticked has no value there, and neither has the opposite of no value.
        PropertyKind::Checkbox => Place {
            text: format!("({text} == true)"),
            list: false,
            end: None,
        },
        kind => Place {
            text,
            list: matches!(
                kind,
                PropertyKind::MultiSelect { .. }
                    | PropertyKind::Relation { .. }
                    | PropertyKind::Files
            ),
            end: (*kind == PropertyKind::Date).then(|| field(Scope::Note, &end_key(key))),
        },
    })
}

fn rollup(
    database: &Database,
    scene: &Scene,
    relation: &str,
    target: &str,
    calculation: Calculation,
) -> Option<String> {
    let relation = database.property(relation)?;
    let PropertyKind::Relation { database: related } = &relation.kind else {
        return None;
    };
    let target = (scene.database)(related)?.property(target)?;
    let numeric = matches!(
        target.kind,
        PropertyKind::Number { .. } | PropertyKind::Checkbox
    );
    let one = match &target.kind {
        PropertyKind::Title => "value.asFile().basename".into(),
        PropertyKind::Created => "value.asFile().properties[\"created\"]".into(),
        PropertyKind::Edited => "value.asFile().properties[\"edited\"]".into(),
        kind if kind.is_computed() => return None,
        _ => format!(
            "value.asFile().properties[{}]",
            quote(&property_key(&target.name))
        ),
    };
    let list = field(Scope::Note, &property_key(&relation.name));
    let all = format!("list({list}).map({one})");
    // What is ticked counts as filled, and `true` has no `isEmpty`.
    let test = match target.kind {
        PropertyKind::Checkbox => ["value == true", "value != true"],
        _ => ["!value.isEmpty()", "value.isEmpty()"],
    };
    let filled = format!("{all}.filter({})", test[0]);
    let dates = target.kind == PropertyKind::Date;
    let ends = |low: &str, high: &str| {
        let day = "format(\"YYYY-MM-DD\")";
        format!("{filled}.{low}().{day} + \" – \" + {filled}.{high}().{day}")
    };
    let text = match calculation {
        Calculation::Show if target.kind == PropertyKind::Checkbox => return None,
        Calculation::Show => format!("{filled}.flat().unique()"),
        Calculation::Count => format!("list({list}).length"),
        Calculation::Filled => format!("{filled}.length"),
        Calculation::Empty => format!("{all}.filter({}).length", test[1]),
        Calculation::Unique => format!("{filled}.unique().length"),
        Calculation::PercentFilled => {
            format!("({filled}.length / {all}.length * 100).round() + \"%\"")
        }
        Calculation::Min if dates => format!("{filled}.earliest()"),
        Calculation::Max if dates => format!("{filled}.latest()"),
        Calculation::Range if dates => ends("earliest", "latest"),
        // Nothing but numbers can be reckoned with.
        _ if !numeric || target.kind == PropertyKind::Checkbox => return None,
        Calculation::Sum => format!("{filled}.sum()"),
        Calculation::Average => format!("{filled}.mean()"),
        Calculation::Median => format!("{filled}.median()"),
        Calculation::Min => format!("{filled}.min()"),
        Calculation::Max => format!("{filled}.max()"),
        Calculation::Range => format!("{filled}.max() - {filled}.min()"),
    };
    // Without any links there is nothing at all there, not even a list to count.
    let none = match calculation {
        Calculation::Count
        | Calculation::Filled
        | Calculation::Empty
        | Calculation::Unique
        | Calculation::Sum => "0",
        _ => "null",
    };
    Some(format!("if({list}, {text}, {none})"))
}

// ---------------------------------------------------------------- filters

const DAYS: [(&str, &str); 7] = [
    ("today", "today()"),
    ("tomorrow", "today() + \"1 day\""),
    ("yesterday", "today() - \"1 day\""),
    ("one week ago", "today() - \"7 days\""),
    ("one week from now", "today() + \"7 days\""),
    ("one month ago", "today() - \"1 month\""),
    ("one month from now", "today() + \"1 month\""),
];

fn write_day(operand: &str) -> Option<String> {
    let operand = operand.trim();
    let known = DAYS.iter().find(|(name, _)| *name == operand);
    known.map(|(_, text)| (*text).to_owned()).or_else(|| {
        let day = Stamp::day(Stamp::parse(operand)?.date);
        Some(format!("date(\"{day}\")"))
    })
}

/// Makes text of anything; `toString` would make the word “null” of nothing.
fn as_words(name: &str) -> String {
    format!("(\"\" + {name})")
}

struct Rules<'a, 's> {
    database: &'a Database,
    names: &'a Names,
    scene: &'a Scene<'s>,
}

impl Rules<'_, '_> {
    /// Whether any date of a property is more than one day.
    fn is_ranged(&self, id: &str) -> Option<String> {
        let key = end_key(self.names.get(id)?.strip_prefix("note.")?);
        self.scene
            .rows
            .iter()
            .any(|row| row.get(&key).is_some_and(|end| !end.is_null()))
            .then_some(key)
    }

    fn rule(
        &self,
        property: &Property,
        test: Test,
        operand: &str,
        careful: bool,
    ) -> Option<String> {
        let name = self.names.text(&property.id)?;
        let kind = &property.kind;
        let dates = kind.is_date() && *kind != PropertyKind::Date;
        let listed = matches!(kind, PropertyKind::File { field } if field.is_links() || *field == FileField::Tags);
        match test {
            Test::Empty | Test::NotEmpty => {
                let not = if test == Test::NotEmpty { "!" } else { "" };
                // `true` and lengths of time have no `isEmpty`.
                let name = if kind.is_computed() && !dates && !listed {
                    as_words(&name)
                } else {
                    name
                };
                return Some(format!("{not}{name}.isEmpty()"));
            }
            _ if operand.is_empty() => return None,
            _ => {}
        }
        let several: Vec<&str> = operands(operand).collect();
        if several.len() > 1 {
            return self.several(property, test, &several, careful);
        }
        // There it is text, such as `50%`.
        if matches!(
            kind,
            PropertyKind::Rollup {
                calculation: Calculation::PercentFilled,
                ..
            }
        ) {
            return None;
        }
        let mark = match test {
            Test::Is => "==",
            Test::IsNot => "!=",
            Test::Greater => ">",
            Test::Less => "<",
            Test::AtLeast => ">=",
            _ => "<=",
        };
        let value = match kind {
            PropertyKind::Checkbox => {
                let on = (operand == "true") == (test == Test::Is);
                return Some(format!("{name} {} true", if on { "==" } else { "!=" }));
            }
            kind if kind.is_date() => {
                let day = write_day(operand)?;
                let end = careful.then(|| self.is_ranged(&property.id)).flatten();
                return Some(match (test, end) {
                    (Test::Is, Some(end)) => {
                        let end = field(Scope::Note, &end);
                        format!("{name} == {day} || ({name} <= {day} && {end} >= {day})")
                    }
                    // The hour of the day does not count.
                    (Test::Greater | Test::AtMost, _) => format!("{name}.date() {mark} {day}"),
                    _ => format!("{name} {mark} {day}"),
                });
            }
            PropertyKind::Relation { .. } => {
                format!("link({})", quote(&(self.scene.name)(operand)?))
            }
            PropertyKind::Number { .. }
            | PropertyKind::Rollup { .. }
            | PropertyKind::Formula { .. }
                if operand.trim().parse::<f64>().is_ok() =>
            {
                operand.trim().to_owned()
            }
            PropertyKind::File {
                field: FileField::Size,
            } => operand.trim().parse::<f64>().ok()?.to_string(),
            PropertyKind::Number { .. } => return None,
            PropertyKind::Formula { .. } if matches!(operand, "true" | "false") => operand.into(),
            _ => quote(operand),
        };
        let texts = matches!(
            test,
            Test::Contains | Test::DoesNotContain | Test::StartsWith | Test::EndsWith
        );
        let value = match kind {
            PropertyKind::Formula { .. } if texts => quote(operand),
            PropertyKind::Title => quote(&operand.chars().map(in_file_name).collect::<String>()),
            _ => value,
        };
        // A formula may well give something other than text, and so may text that looks like it.
        let text = match kind {
            PropertyKind::Formula { .. } => as_words(&name),
            PropertyKind::MultiSelect { .. }
            | PropertyKind::Relation { .. }
            | PropertyKind::File { .. } => name.clone(),
            _ if careful && texts && self.is_mixed(&property.id) => as_words(&name),
            _ => name.clone(),
        };
        // Only these tell large letters from small ones there.
        let small = matches!(test, Test::StartsWith | Test::EndsWith)
            && operand.to_lowercase() != operand.to_uppercase();
        let (text, value) = match small {
            true => (format!("{text}.lower()"), value.to_lowercase()),
            false => (text, value),
        };
        Some(match test {
            Test::Contains => format!("{text}.contains({value})"),
            Test::DoesNotContain => format!("{text}.contains({value}) != true"),
            Test::StartsWith => format!("{text}.startsWith({value})"),
            Test::EndsWith => format!("{text}.endsWith({value})"),
            _ => format!("{name} {mark} {value}"),
        })
    }

    /// A rule with several values, as one condition.
    fn several(
        &self,
        property: &Property,
        test: Test,
        all: &[&str],
        careful: bool,
    ) -> Option<String> {
        let texts = matches!(
            property.kind,
            PropertyKind::MultiSelect { .. } | PropertyKind::File { .. }
        );
        if texts && matches!(test, Test::Contains | Test::DoesNotContain) {
            let list: Vec<String> = all.iter().map(|one| quote(one)).collect();
            let not = if test == Test::DoesNotContain {
                " != true"
            } else {
                ""
            };
            return Some(format!(
                "{}.containsAny({}){not}",
                self.names.text(&property.id)?,
                list.join(", ")
            ));
        }
        let rules: Option<Vec<String>> = all
            .iter()
            .map(|one| self.rule(property, test, one, careful))
            .collect();
        Some(rules?.join(if test.is_denial() { " && " } else { " || " }))
    }

    /// The other way round: the rule that several about the same property come to.
    fn read_several(&self, mark: &str, expr: &Expr, source: &str) -> Option<Filter> {
        let (mut left, mut found) = (expr, Vec::new());
        loop {
            match left {
                Expr::Binary(other, more, last) if *other == mark => {
                    found.push(&**last);
                    left = more;
                }
                last => {
                    found.push(last);
                    break;
                }
            }
        }
        found.reverse();
        let mut same: Option<(String, Test)> = None;
        let mut list = Vec::new();
        for one in found {
            // A date with an end is a rule of its own, and not one of several.
            if matches!(one, Expr::Binary("||" | "&&", ..)) {
                return None;
            }
            let Filter::Rule {
                property,
                test,
                operand,
            } = self.read_rule(one, source)?
            else {
                return None;
            };
            let fits =
                test.takes_several() && test.is_denial() == (mark == "&&") && !operand.is_empty();
            let new = (property, test);
            if !fits || same.as_ref().is_some_and(|same| *same != new) {
                return None;
            }
            same = Some(new);
            list.push(operand);
        }
        let (property, test) = same?;
        // Two dates, or ticked and not, can be said but not chosen here.
        let kind = &self.database.property(&property)?.kind;
        let chosen = kind.options().is_some()
            || matches!(
                kind,
                PropertyKind::Relation { .. }
                    | PropertyKind::Text
                    | PropertyKind::Title
                    | PropertyKind::File { .. }
            );
        chosen.then(|| Filter::Rule {
            property,
            test,
            operand: join_operands(&list),
        })
    }

    /// Whether Obsidian takes any value of a property for something other than text.
    fn is_mixed(&self, id: &str) -> bool {
        let key = self
            .names
            .get(id)
            .and_then(|name| name.strip_prefix("note."));
        let other = |json: &Json| match json {
            Json::Null => false,
            Json::String(text) => {
                Stamp::parse(text).is_some() || (text.starts_with("[[") && text.ends_with("]]"))
            }
            _ => true,
        };
        key.is_some_and(|key| {
            self.scene
                .rows
                .iter()
                .filter_map(|row| row.get(key))
                .any(other)
        })
    }

    /// What to write for `filter`, given what stood there: that, if it says the same.
    fn write(&self, filter: &Filter, old: Option<&Json>) -> Option<Json> {
        let same = |old: &&Json| {
            // Dates may since have become longer than a day.
            self.read(old) == *filter && self.say(filter, false).as_ref() != Some(*old)
        };
        old.filter(same).cloned().or_else(|| self.say(filter, true))
    }

    fn say(&self, filter: &Filter, careful: bool) -> Option<Json> {
        let list = |list: &[Filter]| {
            list.iter()
                .map(|filter| self.say(filter, careful))
                .collect::<Vec<_>>()
        };
        match filter {
            Filter::Expression(source) => Some(json!(source)),
            Filter::Rule {
                property,
                test,
                operand,
            } => {
                let property = self.database.property(property)?;
                self.rule(property, *test, operand, careful).map(Json::from)
            }
            Filter::All(filters) => {
                let filters: Vec<Json> = list(filters).into_iter().flatten().collect();
                (!filters.is_empty()).then(|| json!({ "and": filters }))
            }
            Filter::Any(filters) => {
                // One that cannot be said would let through rows that the others do not.
                let kept: Option<Vec<Json>> = list(filters).into_iter().collect();
                kept.filter(|list| !list.is_empty())
                    .map(|list| json!({ "or": list }))
            }
        }
    }

    fn read(&self, json: &Json) -> Filter {
        let list = |list: &Json| {
            list.as_array()
                .into_iter()
                .flatten()
                .map(|one| self.read(one))
                .collect()
        };
        match json {
            Json::String(source) => {
                let rule = formula::parse(source)
                    .ok()
                    .and_then(|parsed| self.read_rule(&parsed.expr, source));
                rule.unwrap_or_else(|| Filter::Expression(source.clone()))
            }
            Json::Object(map) => match map.iter().next() {
                Some((key, inner)) if key == "and" => Filter::All(list(inner)),
                Some((key, inner)) if key == "or" => Filter::Any(list(inner)),
                Some((key, _)) if key == "not" => Filter::Expression(as_text(json)),
                _ => Filter::default(),
            },
            _ => Filter::default(),
        }
    }

    fn property(&self, expr: &Expr) -> Option<&Property> {
        let full = match expr {
            Expr::Property(name) => format!("note.{name}"),
            Expr::Field(Scope::Note, name) => format!("note.{name}"),
            Expr::Field(Scope::Formula, name) => format!("formula.{name}"),
            Expr::Field(Scope::File, name) => format!("file.{name}"),
            _ => return None,
        };
        self.database.property(self.names.id(&full)?)
    }

    /// The rule that `source` says, if there is one that says just the same.
    fn read_rule(&self, expr: &Expr, source: &str) -> Option<Filter> {
        let rule = |property: &Property, test: Test, operand: String| {
            Test::for_kind(&property.kind)
                .contains(&test)
                .then(|| Filter::Rule {
                    property: property.id.clone(),
                    test,
                    operand,
                })
        };
        let on = Expr::Value(Value::Checked(true));
        match expr {
            Expr::Unary("!", inner) => match &**inner {
                Expr::Method(_, name, arguments) if name == "isEmpty" && arguments.is_empty() => {
                    match self.read_rule(inner, source)? {
                        Filter::Rule { property, .. } => rule(
                            self.database.property(&property)?,
                            Test::NotEmpty,
                            String::new(),
                        ),
                        _ => None,
                    }
                }
                subject => {
                    let property = self.property(subject)?;
                    // Not even that is said of notes without the property, which a base may gather.
                    let checkbox =
                        property.kind == PropertyKind::Checkbox && !self.database.gathers;
                    checkbox
                        .then(|| rule(property, Test::Is, "false".into()))
                        .flatten()
                }
            },
            Expr::Property(_) | Expr::Field(..) => {
                let property = self.property(expr)?;
                let checkbox = property.kind == PropertyKind::Checkbox;
                checkbox
                    .then(|| rule(property, Test::Is, "true".into()))
                    .flatten()
            }
            Expr::Method(subject, name, arguments) => {
                let bare = |expr: &'_ Expr, wanted: &str| match expr {
                    Expr::Method(inner, name, none) if name == wanted && none.is_empty() => {
                        Some(inner.clone())
                    }
                    _ => None,
                };
                let lower = bare(subject, "lower");
                let small = lower.is_some();
                let subject = lower.unwrap_or_else(|| subject.clone());
                let subject = bare(&subject, "toString").unwrap_or(subject);
                let subject = match *subject {
                    Expr::Binary("+", none, inner)
                        if *none == Expr::Value(Value::Text(String::new())) =>
                    {
                        *inner
                    }
                    subject => subject,
                };
                let property = self.property(&subject)?;
                let test = match name.as_str() {
                    "isEmpty" if arguments.is_empty() => {
                        return rule(property, Test::Empty, String::new());
                    }
                    "containsAny" if arguments.len() > 1 => {
                        let lists = matches!(
                            property.kind,
                            PropertyKind::MultiSelect { .. }
                                | PropertyKind::File {
                                    field: FileField::Tags
                                }
                        );
                        let all: Option<Vec<String>> = arguments
                            .iter()
                            .map(|one| self.operand(property, one))
                            .collect();
                        let all = all.filter(|_| lists && !small)?;
                        return rule(property, Test::Contains, join_operands(&all));
                    }
                    "contains" => Test::Contains,
                    "startsWith" => Test::StartsWith,
                    "endsWith" => Test::EndsWith,
                    _ => return None,
                };
                let [argument] = arguments.as_slice() else {
                    return None;
                };
                let operand = self.operand(property, argument)?;
                let cased = operand.to_lowercase() != operand.to_uppercase();
                let same = match test {
                    Test::Contains => !small,
                    // Here the size of letters never matters.
                    _ if small => operand.to_lowercase() == operand,
                    _ => !cased,
                };
                same.then(|| rule(property, test, operand)).flatten()
            }
            Expr::Binary("!=", inner, yes)
                if **yes == on && matches!(**inner, Expr::Method(..)) =>
            {
                match self.read_rule(inner, source)? {
                    Filter::Rule {
                        property,
                        test: Test::Contains,
                        operand,
                    } => rule(
                        self.database.property(&property)?,
                        Test::DoesNotContain,
                        operand,
                    ),
                    _ => None,
                }
            }
            Expr::Binary("&&", ..) => self.read_several("&&", expr, source),
            Expr::Binary("||", simple, _) => {
                if let Some(several) = self.read_several("||", expr, source) {
                    return Some(several);
                }
                let found = self.read_rule(simple, source)?;
                let Filter::Rule {
                    property,
                    test: Test::Is,
                    operand,
                } = &found
                else {
                    return None;
                };
                let property = self.database.property(property)?;
                let whole = self.rule(property, Test::Is, operand, true)?;
                (whole == source).then_some(found)
            }
            Expr::Binary(mark, subject, value) => {
                let test = match *mark {
                    "==" => Test::Is,
                    "!=" => Test::IsNot,
                    ">" => Test::Greater,
                    "<" => Test::Less,
                    ">=" => Test::AtLeast,
                    "<=" => Test::AtMost,
                    _ => return None,
                };
                let subject = match &**subject {
                    Expr::Method(inner, name, none) if name == "date" && none.is_empty() => inner,
                    subject => subject,
                };
                let property = self.property(subject)?;
                let operand = self.operand(property, value)?;
                match (&property.kind, test, operand.as_str()) {
                    (PropertyKind::Checkbox, _, "false") if self.database.gathers => None,
                    (PropertyKind::Checkbox, Test::IsNot, "true") => {
                        rule(property, Test::Is, "false".into())
                    }
                    _ => rule(property, test, operand),
                }
            }
            _ => None,
        }
    }

    /// What a rule about `property` would have as its operand for `expr`.
    fn operand(&self, property: &Property, expr: &Expr) -> Option<String> {
        let text = |expr: &Expr| match expr {
            Expr::Value(Value::Text(text)) => Some(text.clone()),
            _ => None,
        };
        Some(match (&property.kind, expr) {
            (kind, expr) if kind.is_date() => match expr {
                Expr::Value(Value::Text(day)) => Stamp::parse(day)?.to_string(),
                Expr::Call(name, arguments) if name == "date" => {
                    Stamp::parse(&text(arguments.first()?)?)?.to_string()
                }
                expr => {
                    let same =
                        |text: &str| formula::parse(text).is_ok_and(|known| known.expr == *expr);
                    DAYS.iter().find(|(_, text)| same(text))?.0.into()
                }
            },
            (PropertyKind::Relation { .. }, Expr::Call(name, arguments)) if name == "link" => {
                (self.scene.find)(&text(arguments.first()?)?)?
            }
            (PropertyKind::Relation { .. } | PropertyKind::Files, _) => return None,
            (PropertyKind::Checkbox, Expr::Value(Value::Checked(on))) => on.to_string(),
            (PropertyKind::Checkbox, _) => return None,
            (_, Expr::Value(Value::Number(number))) => crate::database::plain_number(*number),
            (_, Expr::Unary("-", inner)) => match &**inner {
                Expr::Value(Value::Number(number)) => crate::database::plain_number(-number),
                _ => return None,
            },
            (PropertyKind::Formula { .. }, Expr::Value(Value::Checked(on))) => on.to_string(),
            (
                PropertyKind::File {
                    field: FileField::Tags,
                },
                expr,
            ) => text(expr)?.trim_start_matches('#').to_owned(),
            (PropertyKind::Number { .. }, _) => return None,
            (_, expr) => text(expr).filter(|text| !text.is_empty())?,
        })
    }
}

/// A filter with groups in it as one expression.
fn as_text(json: &Json) -> String {
    let join = |list: &Json, mark: &str| {
        let list = list.as_array().into_iter().flatten();
        let parts: Vec<String> = list.map(|one| format!("({})", as_text(one))).collect();
        if parts.is_empty() {
            "true".into()
        } else {
            parts.join(mark)
        }
    };
    match json {
        Json::String(source) => source.clone(),
        Json::Object(map) => match map.iter().next() {
            Some((key, list)) if key == "and" => join(list, " && "),
            Some((key, list)) if key == "or" => join(list, " || "),
            Some((_, list)) if list.as_array().is_none_or(Vec::is_empty) => "true".into(),
            // The opposite of nothing would be nothing again, and this makes it false first.
            Some((_, list)) if list.as_array().is_some_and(|list| list.len() == 1) => {
                format!("!({} || false)", join(list, ""))
            }
            Some((_, list)) => format!("!({})", join(list, " || ")),
            None => "true".into(),
        },
        _ => "true".into(),
    }
}

/// What of the filter of a whole base only says which folder its rows are in.
#[derive(Debug, Default, PartialEq)]
struct Whereabouts {
    folder: Option<String>,
    /// The conditions with the folder's name left out.
    form: Vec<String>,
    rest: Vec<Json>,
}

fn whereabouts(filters: Option<&Json>) -> Whereabouts {
    let mut out = Whereabouts::default();
    let list = match filters {
        None | Some(Json::Null) => return out,
        Some(Json::Object(map)) if map.contains_key("and") => {
            map["and"].as_array().cloned().unwrap_or_default()
        }
        Some(one) => vec![one.clone()],
    };
    for one in list {
        let expr = one.as_str().and_then(|source| formula::parse(source).ok());
        let is_file = |expr: &Expr, wanted: &str| matches!(expr, Expr::Field(Scope::File, name) if name == wanted);
        let found = match expr.map(|parsed| parsed.expr) {
            Some(Expr::Binary("==", file, value)) => match (&*file, *value) {
                (file, Expr::Value(Value::Text(folder))) if is_file(file, "folder") => {
                    Some(("file.folder == ", folder))
                }
                (file, Expr::Value(Value::Text(kind))) if is_file(file, "ext") && kind == "md" => {
                    out.form.push("file.ext == \"md\"".into());
                    continue;
                }
                _ => None,
            },
            Some(Expr::Method(file, name, arguments))
                if name == "inFolder" && *file == Expr::Property("file".into()) =>
            {
                match arguments.as_slice() {
                    [Expr::Value(Value::Text(folder))] => Some(("file.inFolder", folder.clone())),
                    _ => None,
                }
            }
            _ => None,
        };
        match found {
            Some((form, folder)) if out.folder.is_none() => {
                out.form.push(form.into());
                out.folder = Some(folder.trim_matches('/').to_owned());
            }
            _ => out.rest.push(one),
        }
    }
    out
}

fn write_whereabouts(form: &[String], folder: &str) -> Vec<Json> {
    let folder = quote(folder);
    let form = form.iter().map(|form| match form.as_str() {
        "file.inFolder" => json!(format!("file.inFolder({folder})")),
        "file.folder == " => json!(format!("file.folder == {folder}")),
        other => json!(other),
    });
    form.collect()
}

/// The folder that a base gathers its rows from, if it is a single one.
pub(crate) fn folder_of(whole: &Map<String, Json>) -> Option<String> {
    whereabouts(whole.get("filters")).folder
}

/// Whether what is in folders of that one counts as well.
pub(crate) fn goes_deep(whole: &Map<String, Json>) -> bool {
    whereabouts(whole.get("filters"))
        .form
        .iter()
        .any(|form| form == "file.inFolder")
}

/// Whether a file is only a database of ours, and says nothing yet that Obsidian would know.
pub(crate) fn is_bare(whole: &Map<String, Json>) -> bool {
    whole.keys().all(|key| key == OWN)
}

/// The filter of a base just as its file has it, for when nothing is known yet of its properties.
pub(crate) fn as_written(whole: &Map<String, Json>) -> Filter {
    fn read(json: &Json) -> Filter {
        match json {
            Json::String(source) if !source.trim().is_empty() => Filter::Expression(source.clone()),
            Json::Object(map) => {
                let list = |key: &str| -> Option<Vec<Filter>> {
                    let list = map.get(key)?;
                    Some(match list.as_array() {
                        Some(list) => list.iter().map(read).collect(),
                        None => vec![read(list)],
                    })
                };
                if let Some(all) = list("and") {
                    return Filter::All(all);
                }
                if let Some(any) = list("or") {
                    return Filter::Any(any);
                }
                // None of them, which has no filter of its own here.
                Filter::Expression(as_text(json))
            }
            _ => Filter::default(),
        }
    }
    whole.get("filters").map(read).unwrap_or_default()
}

/// Whether what a base shows depends on where it is shown.
pub(crate) fn asks_for_this(filter: &Filter) -> bool {
    match filter {
        Filter::All(list) | Filter::Any(list) => list.iter().any(asks_for_this),
        Filter::Rule { .. } => false,
        Filter::Expression(source) => source.contains("this"),
    }
}

/// The folder that new notes of a base go to, if it says so.
pub(crate) fn new_folder(whole: &Map<String, Json>) -> Option<&str> {
    whole
        .get("newItemFolder")
        .and_then(Json::as_str)
        .map(|folder| folder.trim_matches('/'))
}

/// What a note needs for a filter to let it through, as far as that is plain to see: a folder to
/// be in, and tags.
pub(crate) fn needs(filter: &Filter) -> (Option<String>, Vec<String>) {
    let (mut folder, mut tags) = (None, Vec::new());
    let list = match filter {
        Filter::All(list) => list.as_slice(),
        // One of them is enough.
        Filter::Any(list) => {
            let mut all = list.iter().map(needs);
            return all
                .find(|(folder, tags)| folder.is_some() || !tags.is_empty())
                .unwrap_or_default();
        }
        Filter::Expression(_) => std::slice::from_ref(filter),
        _ => return (folder, tags),
    };
    let word = |expr: &Expr| match expr {
        Expr::Value(Value::Text(text)) => Some(text.clone()),
        _ => None,
    };
    for one in list {
        let Filter::Expression(source) = one else {
            let (inner, more) = match one {
                Filter::All(_) | Filter::Any(_) => needs(one),
                _ => continue,
            };
            folder = folder.or(inner);
            tags.extend(more);
            continue;
        };
        match formula::parse(source).map(|parsed| parsed.expr) {
            Ok(Expr::Method(file, name, arguments)) if *file == Expr::Property("file".into()) => {
                match (name.as_str(), arguments.first().and_then(word)) {
                    ("hasTag", Some(tag)) => tags.push(tag.trim_start_matches('#').to_owned()),
                    ("inFolder", Some(inside)) => {
                        folder = folder.or(Some(inside.trim_matches('/').to_owned()))
                    }
                    _ => {}
                }
            }
            Ok(Expr::Method(list, name, arguments))
                if *list == Expr::Field(Scope::File, "tags".into()) && name == "contains" =>
            {
                tags.extend(
                    arguments
                        .first()
                        .and_then(word)
                        .map(|tag| tag.trim_start_matches('#').to_owned()),
                );
            }
            Ok(Expr::Binary("==", file, value))
                if *file == Expr::Field(Scope::File, "folder".into()) =>
            {
                folder = folder.or(word(&value).map(|inside| inside.trim_matches('/').to_owned()));
            }
            _ => {}
        }
    }
    (folder, tags)
}

/// What a condition from Obsidian comes to in words, if it is one of the plain ones.
pub fn in_words(source: &str) -> Option<String> {
    expr_in_words(formula::parse(source).ok()?.expr, false)
}

/// Words that go on within a sentence.
pub fn small_first(words: &str) -> String {
    let mut letters = words.chars();
    letters
        .next()
        .map(|first| first.to_lowercase().chain(letters).collect())
        .unwrap_or_default()
}

fn expr_in_words(expr: Expr, not: bool) -> Option<String> {
    let word = |expr: &Expr| match expr {
        Expr::Value(Value::Text(text)) => Some(text.clone()),
        _ => None,
    };
    let either = |yes: &str, no: &str| if not { no.to_owned() } else { yes.to_owned() };
    match expr {
        Expr::Unary("!", inner) => expr_in_words(*inner, !not),
        // How a lone condition under `not` is written, see `as_text`.
        Expr::Binary("||", one, last) if *last == Expr::Value(Value::Checked(false)) => {
            expr_in_words(*one, not)
        }
        // None of several is not the first and not the second.
        Expr::Binary("||", one, other) if not => Some(format!(
            "{} and {}",
            expr_in_words(*one, true)?,
            small_first(&expr_in_words(*other, true)?)
        )),
        Expr::Method(file, name, arguments) if *file == Expr::Property("file".into()) => {
            let words: Option<Vec<String>> = arguments.iter().map(word).collect();
            match (name.as_str(), words) {
                ("hasTag", Some(tags)) if !tags.is_empty() => {
                    let tags: Vec<String> = tags
                        .iter()
                        .map(|tag| format!("#{}", tag.trim_start_matches('#')))
                        .collect();
                    Some(format!(
                        "{} {}",
                        either("Tagged", "Not tagged"),
                        tags.join(" or ")
                    ))
                }
                ("inFolder", Some(folder)) if folder.len() == 1 => Some(format!(
                    "{} “{}”",
                    either("In", "Not in"),
                    folder[0].trim_matches('/')
                )),
                ("hasLink", Some(to)) if to.len() == 1 => Some(format!(
                    "{} “{}”",
                    either("Links to", "Does not link to"),
                    to[0]
                )),
                ("hasLink", None)
                    if matches!(&arguments[..], [Expr::Member(this, file)]
                    if file == "file" && **this == Expr::Property("this".into())) =>
                {
                    Some(either("Links here", "Does not link here"))
                }
                _ => None,
            }
        }
        Expr::Binary(mark @ ("==" | "!="), file, value) => {
            let is = (mark == "==") != not;
            let value = word(&value)?;
            match (*file, is) {
                (Expr::Field(Scope::File, field), true) if field == "ext" && value == "md" => {
                    Some("Notes only".into())
                }
                (Expr::Field(Scope::File, field), _) if field == "ext" => Some(format!(
                    "File type is {}{value}",
                    if is { "" } else { "not " }
                )),
                (Expr::Field(Scope::File, field), _) if field == "folder" => Some(format!(
                    "Folder is {}“{value}”",
                    if is { "" } else { "not " }
                )),
                _ => None,
            }
        }
        _ => None,
    }
}

// ---------------------------------------------------------------- writing

fn view_type(layout: Layout) -> &'static str {
    match layout {
        Layout::Board => "kanban",
        Layout::List => "list",
        Layout::Gallery => "cards",
        // There is nothing like these in Obsidian.
        Layout::Table | Layout::Calendar | Layout::Timeline => "table",
    }
}

fn layout_of(name: &str) -> Layout {
    match name {
        "kanban" => Layout::Board,
        "list" => Layout::List,
        "cards" => Layout::Gallery,
        _ => Layout::Table,
    }
}

const COUNT: (&str, &str) = ("Count", "values.length");
const PERCENT: (&str, &str) = (
    "Percent filled",
    "(values.filter(if(value.isType(\"boolean\"), value, !value.isEmpty())).length / values.length * 100).round() + \"%\"",
);

fn summary(calculation: Calculation, kind: &PropertyKind) -> Option<&'static str> {
    let date = kind.is_date();
    let checkbox = *kind == PropertyKind::Checkbox;
    Some(match calculation {
        Calculation::Show => return None,
        Calculation::Count => COUNT.0,
        Calculation::PercentFilled => PERCENT.0,
        Calculation::Empty if checkbox => "Unchecked",
        Calculation::Filled if checkbox => "Checked",
        Calculation::Empty => "Empty",
        Calculation::Filled => "Filled",
        Calculation::Unique => "Unique",
        Calculation::Sum => "Sum",
        Calculation::Average => "Average",
        Calculation::Median => "Median",
        Calculation::Min if date => "Earliest",
        Calculation::Max if date => "Latest",
        Calculation::Min => "Min",
        Calculation::Max => "Max",
        Calculation::Range => "Range",
    })
}

fn calculation(name: &str) -> Option<Calculation> {
    Some(match name {
        "Count" => Calculation::Count,
        "Percent filled" => Calculation::PercentFilled,
        "Empty" | "Unchecked" => Calculation::Empty,
        "Filled" | "Checked" => Calculation::Filled,
        "Unique" => Calculation::Unique,
        "Sum" => Calculation::Sum,
        "Average" => Calculation::Average,
        "Median" => Calculation::Median,
        "Min" | "Earliest" => Calculation::Min,
        "Max" | "Latest" => Calculation::Max,
        "Range" => Calculation::Range,
        _ => return None,
    })
}

/// Puts `value` where the key already is, or takes it out.
fn put(map: &mut Map<String, Json>, key: &str, value: Option<Json>) {
    match value {
        Some(value) => {
            map.insert(key.to_owned(), value);
        }
        None => {
            map.shift_remove(key);
        }
    }
}

/// What a view says about its groups.
#[derive(Clone, Debug, Default, PartialEq)]
struct Groups {
    by: Option<String>,
    hidden: Vec<String>,
}

struct Reader<'a, 's> {
    rules: Rules<'a, 's>,
}

impl Reader<'_, '_> {
    fn known<'a>(&'a self, id: &str) -> Option<&'a str> {
        self.rules.names.id(&full(id))
    }

    fn order(&self, raw: &Map<String, Json>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for id in raw
            .get("order")
            .into_iter()
            .flat_map(names)
            .filter_map(|id| self.known(id))
        {
            if !out.iter().any(|other| other == id) {
                out.push(id.to_owned());
            }
        }
        out
    }

    fn sorts(&self, raw: &Map<String, Json>) -> Vec<Sort> {
        let list = raw
            .get("sort")
            .and_then(Json::as_array)
            .into_iter()
            .flatten();
        list.filter_map(|sort| {
            let name = sort.get("property").or(sort.get("column"))?.as_str()?;
            Some(Sort {
                property: self.known(name)?.to_owned(),
                descending: sort.get("direction")?.as_str()? == "DESC",
            })
        })
        .collect()
    }

    fn filter(&self, raw: &Map<String, Json>) -> Filter {
        raw.get("filters")
            .map(|filter| self.rules.read(filter))
            .unwrap_or_default()
    }

    fn widths(&self, raw: &Map<String, Json>) -> BTreeMap<String, f32> {
        let sizes = raw
            .get("columnSize")
            .and_then(Json::as_object)
            .into_iter()
            .flatten();
        sizes
            .filter_map(|(id, width)| Some((self.known(id)?.to_owned(), width.as_f64()? as f32)))
            .collect()
    }

    fn calculations(&self, raw: &Map<String, Json>) -> BTreeMap<String, Calculation> {
        let list = raw
            .get("summaries")
            .and_then(Json::as_object)
            .into_iter()
            .flatten();
        list.filter_map(|(id, name)| {
            Some((self.known(id)?.to_owned(), calculation(name.as_str()?)?))
        })
        .collect()
    }

    fn groups(&self, raw: &Map<String, Json>) -> Groups {
        let by = raw
            .get("groupBy")
            .and_then(|group| group.get("property"))
            .and_then(Json::as_str);
        let by = by.and_then(|id| self.known(id)).map(str::to_owned);
        let mut hidden = Vec::new();
        if let Some(order) = raw.get("groupOrder").and_then(Json::as_array)
            && let Some(property) = by
                .as_deref()
                .and_then(|id| self.rules.database.property(id))
        {
            for name in self.columns(property) {
                let listed = order
                    .iter()
                    .any(|value| value.as_str().unwrap_or_default() == name);
                if !listed {
                    hidden.push(name);
                }
            }
        }
        Groups { by, hidden }
    }

    /// The columns of a board: that of rows without a value first, by the empty name.
    fn columns(&self, property: &Property) -> Vec<String> {
        let mut out = vec![String::new()];
        out.extend(
            property
                .kind
                .options()
                .into_iter()
                .flatten()
                .map(|choice| choice.name.clone()),
        );
        let mut met: Vec<String> = Vec::new();
        let key = key_of(property);
        for row in self.rules.scene.rows {
            if let Some(json) = row.get(&key)
                && let Value::Choice(name) = Value::from_json(&property.kind, json)
                && !out.contains(&name)
                && !met.contains(&name)
            {
                met.push(name);
            }
        }
        met.sort_by(|a, b| natural(a, b));
        out.extend(met);
        out
    }
}

fn write_view(reader: &Reader, view: &View) -> Map<String, Json> {
    let database = reader.rules.database;
    let names = reader.rules.names;
    let mut out = view.raw.clone();
    let old = view.raw.get("type").and_then(Json::as_str);
    if old.is_none_or(|old| view_type(layout_of(old)) != view_type(view.layout)) {
        out.insert("type".into(), json!(view_type(view.layout)));
    }
    out.insert("name".into(), json!(view.name));
    if view.layout == Layout::Gallery {
        out.entry("image").or_insert(json!("cover"));
    }
    put(
        &mut out,
        "filters",
        reader.rules.write(&view.filter, view.raw.get("filters")),
    );

    let mut groups = Groups {
        by: database
            .group_property(view)
            .map(|property| property.id.clone()),
        hidden: view.hidden_groups.clone(),
    };
    groups.by = groups.by.filter(|id| names.get(id).is_some());
    let property = groups.by.as_deref().and_then(|id| database.property(id));
    let old = reader.groups(&view.raw);
    let grouped = property.zip(property.and_then(|property| names.get(&property.id)));
    let direction = view
        .raw
        .get("groupBy")
        .and_then(|group| group.get("direction"));
    let direction = direction.filter(|_| old.by == groups.by).cloned();
    put(
        &mut out,
        "groupBy",
        grouped.map(|(_, name)| {
            json!({ "property": short(name), "direction": direction.unwrap_or(json!("ASC")) })
        }),
    );
    // A row with several choices is in a group for them all there, which no list could name.
    let single = property.filter(|property| {
        view.layout == Layout::Board
            && matches!(
                property.kind,
                PropertyKind::Select { .. } | PropertyKind::Status { .. }
            )
    });
    let columns = single.map(|property| {
        let columns = reader.columns(property).into_iter();
        let shown = columns.filter(|name| !groups.hidden.contains(name));
        let shown = shown.map(|name| {
            if name.is_empty() {
                Json::Null
            } else {
                json!(name)
            }
        });
        Json::Array(shown.collect())
    });
    if columns.is_some() || old.by != groups.by {
        put(&mut out, "groupOrder", columns);
    }

    let shown: Vec<&str> = database
        .shown(view)
        .filter_map(|property| names.get(&property.id))
        .collect();
    let raw: Vec<String> = view
        .raw
        .get("order")
        .into_iter()
        .flat_map(names_of)
        .collect();
    // Things of a file that have no place here, such as its size, stay where they are.
    let foreign = |id: &&String| id.starts_with("file.") && names.id(id).is_none();
    let known: Vec<&String> = raw.iter().filter(|id| !foreign(id)).collect();
    let bare = |list: &[&str]| -> Vec<String> {
        let named = |id: &&&str| matches!(**id, TITLE | "file.basename");
        list.iter()
            .filter(|id| !named(id))
            .map(|id| id.to_lowercase())
            .collect()
    };
    let known: Vec<&str> = known.into_iter().map(String::as_str).collect();
    // Obsidian can hide the name, or have it further on. Here it always comes first, which is no change.
    let same = bare(&known) == bare(&shown);
    if !same || (raw.is_empty() && !database.gathers) {
        let mut order: Vec<&str> = shown.iter().map(|id| short(id)).collect();
        order.extend(raw.iter().filter(foreign).map(|id| short(id)));
        out.insert("order".into(), json!(order));
    }

    if reader.sorts(&view.raw) != view.sorts {
        let sorts: Vec<Json> = view
            .sorts
            .iter()
            .filter_map(|sort| {
                let direction = if sort.descending { "DESC" } else { "ASC" };
                Some(json!({ "property": short(names.get(&sort.property)?), "direction": direction }))
            })
            .collect();
        put(&mut out, "sort", (!sorts.is_empty()).then(|| sorts.into()));
    }

    let widths: BTreeMap<&str, i64> = view
        .widths
        .iter()
        .filter_map(|(id, width)| Some((names.get(id)?, width.round() as i64)))
        .collect();
    let old: BTreeMap<&str, i64> = {
        let old = reader.widths(&view.raw);
        old.into_iter()
            .filter_map(|(id, width)| Some((names.get(&id)?, width.round() as i64)))
            .collect()
    };
    if widths != old {
        put(
            &mut out,
            "columnSize",
            (!widths.is_empty()).then(|| json!(widths)),
        );
    }

    if reader.calculations(&view.raw) != view.calculations {
        let mut all = Map::new();
        for (id, calculation) in &view.calculations {
            if let Some(property) = database.property(id)
                && let Some(name) = names.get(id)
                && let Some(summary) = summary(*calculation, &property.kind)
            {
                all.insert(short(name).to_owned(), json!(summary));
            }
        }
        // Summaries made in Obsidian.
        for (id, name) in view
            .raw
            .get("summaries")
            .and_then(Json::as_object)
            .into_iter()
            .flatten()
        {
            if name.as_str().and_then(calculation).is_none() && !all.contains_key(id) {
                all.insert(id.clone(), name.clone());
            }
        }
        put(&mut out, "summaries", (!all.is_empty()).then(|| all.into()));
    }
    out
}

fn names_of(list: &Json) -> impl Iterator<Item = String> + '_ {
    names(list).map(full)
}

/// The part of the file that is Obsidian's.
fn write_base(database: &Database, scene: &Scene) -> Map<String, Json> {
    let names = Names::new(database, scene);
    let reader = Reader {
        rules: Rules {
            database,
            names: &names,
            scene,
        },
    };
    let mut out = database.raw.clone();
    out.shift_remove(OWN);

    if database.gathers {
        put(
            &mut out,
            "filters",
            reader
                .rules
                .write(&database.filter, database.raw.get("filters")),
        );
    } else {
        let mut old = whereabouts(database.raw.get("filters"));
        if old.folder.is_none() {
            old.form = vec!["file.folder == ".into(), "file.ext == \"md\"".into()];
        }
        let mut filters = write_whereabouts(&old.form, scene.folder);
        let rest = json!({ "and": old.rest });
        match reader.rules.write(&database.filter, Some(&rest)) {
            Some(Json::Object(mut map)) if map.contains_key("and") => {
                filters.append(map["and"].as_array_mut().unwrap_or(&mut Vec::new()));
            }
            other => filters.extend(other),
        }
        out.insert("filters".into(), json!({ "and": filters }));
    }

    let formulas: Map<String, Json> = names
        .formulas
        .iter()
        .map(|(name, text)| (name.clone(), json!(text)))
        .collect();
    put(
        &mut out,
        "formulas",
        (!formulas.is_empty()).then(|| formulas.into()),
    );

    let mut properties = match out.get("properties") {
        Some(Json::Object(map)) => map.clone(),
        _ => Map::new(),
    };
    // Those of properties since removed or renamed would only stay about.
    properties.retain(|id, _| {
        let id = full(id);
        database.gathers || id.starts_with("file.") || names.id(&id).is_some()
    });
    for property in &database.properties {
        let Some(name) = names.get(&property.id) else {
            continue;
        };
        let key = properties.keys().find(|key| full(key) == name).cloned();
        let key = key.unwrap_or_else(|| short(name).to_owned());
        let usual = matches!(property.kind, PropertyKind::File { .. })
            // One from Obsidian is not to be told what we call it.
            || (database.gathers && property.kind == PropertyKind::Title && property.name == "Name")
            || name.split_once('.').is_some_and(|(_, last)| last == property.name);
        let mut about = properties
            .get(&key)
            .and_then(Json::as_object)
            .cloned()
            .unwrap_or_default();
        match database.labels.get(&property.id) {
            Some(label) => put(&mut about, "displayName", Some(json!(label))),
            None if !usual => put(&mut about, "displayName", Some(json!(property.name))),
            None if property.kind == PropertyKind::Title => {}
            None => put(&mut about, "displayName", None),
        }
        put(
            &mut properties,
            &key,
            (!about.is_empty()).then(|| about.into()),
        );
    }
    put(
        &mut out,
        "properties",
        (!properties.is_empty()).then(|| properties.into()),
    );

    let mut summaries = match out.get("summaries") {
        Some(Json::Object(map)) => map.clone(),
        _ => Map::new(),
    };
    for (calculation, (name, text)) in [
        (Calculation::Count, COUNT),
        (Calculation::PercentFilled, PERCENT),
    ] {
        let used = |view: &View| {
            view.calculations
                .values()
                .any(|other| *other == calculation)
        };
        if database.views.iter().any(used) {
            summaries.entry(name).or_insert(json!(text));
        }
    }
    put(
        &mut out,
        "summaries",
        (!summaries.is_empty()).then(|| summaries.into()),
    );

    let views: Vec<Json> = database
        .views
        .iter()
        .map(|view| write_view(&reader, view).into())
        .collect();
    out.insert("views".into(), views.into());
    if !database.gathers {
        out.insert("newItemFolder".into(), json!(scene.folder));
    }
    out
}

/// A number that is the same for the same content, whatever the order of its keys.
fn mark(json: &Json) -> u64 {
    fn feed(json: &Json, hash: &mut u64) {
        let mut add = |bytes: &[u8]| {
            for byte in bytes {
                *hash = (*hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        match json {
            Json::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                add(b"{");
                for key in keys {
                    feed(&json!(key), hash);
                    feed(&map[key], hash);
                }
            }
            Json::Array(list) => {
                add(b"[");
                list.iter().for_each(|item| feed(item, hash));
            }
            Json::Number(number) => add(format!("{:?}", number.as_f64()).as_bytes()),
            other => add(other.to_string().as_bytes()),
        }
        *hash = (*hash ^ 0xff).wrapping_mul(0x0100_0000_01b3);
    }
    let mut hash = 0xcbf2_9ce4_8422_2325;
    feed(json, &mut hash);
    hash
}

/// The text of a base, and what it holds. `about` is what there is to say of it as a page.
pub(crate) fn write(
    database: &Database,
    mut about: Map<String, Json>,
    scene: &Scene,
) -> Result<(String, Map<String, Json>), String> {
    let mut out = write_base(database, scene);
    about.retain(|_, value| !value.is_null());
    about.insert(
        "mark".into(),
        json!(format!("{:016x}", mark(&Json::Object(out.clone())))),
    );
    if let Json::Object(whole) =
        serde_json::to_value(database).map_err(|error| error.to_string())?
    {
        about.extend(whole);
    }
    out.insert(OWN.into(), about.into());
    let text = serde_yaml_ng::to_string(&out).map_err(|error| error.to_string())?;
    Ok((text, out))
}

/// The text of a base with nothing in it but what Obsidian knows, and what it holds.
pub(crate) fn plain(
    database: &Database,
    scene: &Scene,
) -> Result<(String, Map<String, Json>), String> {
    let out = write_base(database, scene);
    let text = serde_yaml_ng::to_string(&out).map_err(|error| error.to_string())?;
    Ok((text.trim_end().to_owned(), out))
}

/// Notes what the file of a database now holds.
pub(crate) fn remember(database: &mut Database, mut whole: Map<String, Json>) {
    whole.shift_remove(OWN);
    let views = whole
        .get("views")
        .and_then(Json::as_array)
        .into_iter()
        .flatten();
    for (view, raw) in database.views.iter_mut().zip(views) {
        view.raw = raw.as_object().cloned().unwrap_or_default();
    }
    database.raw = whole;
}

// ---------------------------------------------------------------- reading

pub(crate) fn parse(source: &str) -> Result<Map<String, Json>, String> {
    if source.trim().is_empty() {
        return Ok(Map::new());
    }
    let whole: Json = serde_yaml_ng::from_str(source).map_err(|error| error.to_string())?;
    match whole {
        Json::Object(mut map) => {
            if let Some(own) = map.shift_remove(OLD_OWN) {
                map.entry(OWN).or_insert(own);
            }
            Ok(map)
        }
        _ => Err("it is not a base".into()),
    }
}

/// What the file says of the database here. `None` for a base made in Obsidian.
pub(crate) fn stored(whole: &Map<String, Json>) -> Result<Option<Database>, String> {
    whole
        .get(OWN)
        .map(|own| serde_json::from_value(own.clone()).map_err(|error| error.to_string()))
        .transpose()
}

/// Takes over what was changed in Obsidian. `database` is what the file says is stored.
pub(crate) fn merge(
    database: Option<Database>,
    whole: &Map<String, Json>,
    gathers: bool,
    scene: &Scene,
) -> Database {
    let mut base = whole.clone();
    let own = base.shift_remove(OWN);
    let base = base;
    let foreign = database.is_none();
    let mut database = database.unwrap_or_else(|| Database {
        filter: Filter::default(),
        properties: vec![Property::new("file:name", "Name", PropertyKind::Title)],
        views: Vec::new(),
        default_view: None,
        gathers,
        labels: BTreeMap::new(),
        raw: Map::new(),
    });
    // It may have had a folder of its own when it was last written.
    let turned = database.gathers != gathers;
    database.gathers = gathers;
    database.raw = base.clone();
    let views: Vec<Map<String, Json>> = base
        .get("views")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|view| view.as_object().cloned())
        .collect();
    let names: Vec<&str> = views
        .iter()
        .map(|view| view.get("name").and_then(Json::as_str).unwrap_or("View"))
        .collect();
    if base.is_empty() && !foreign {
        // One that was only just turned into a base.
        return database;
    }
    let mut kept = match_views(&database.views, &views, &names);
    let touched = {
        let was = own
            .as_ref()
            .and_then(|own| own.get("mark"))
            .and_then(Json::as_str);
        was != Some(format!("{:016x}", mark(&Json::Object(base.clone()))).as_str())
    };
    if !touched && !turned && kept.iter().all(Option::is_some) && kept.len() == database.views.len()
    {
        for (view, raw) in kept.into_iter().flatten().zip(views) {
            database.views[view].raw = raw;
        }
        add_options(&mut database, scene);
        return database;
    }

    let options = |property: &Property| -> Option<(String, HashSet<String>)> {
        let names = property
            .kind
            .options()?
            .iter()
            .map(|choice| choice.name.clone());
        Some((property.id.clone(), names.collect()))
    };
    let options: HashMap<String, HashSet<String>> =
        database.properties.iter().filter_map(options).collect();
    // What the file would say if nothing had been changed in Obsidian.
    let expected = if foreign {
        Map::new()
    } else {
        let mut before = database.clone();
        for (view, raw) in kept.iter().zip(&views) {
            if let Some(view) = view {
                before.views[*view].raw = raw.clone();
            }
        }
        write_base(&before, scene)
    };

    let formulas = |map: &Map<String, Json>| -> Map<String, Json> {
        map.get("formulas")
            .and_then(Json::as_object)
            .cloned()
            .unwrap_or_default()
    };
    let (were, are) = (formulas(&expected), formulas(&base));
    database.properties.retain(|property| {
        // Formulas taken out there; those that never were in it stay.
        !property.kind.is_computed()
            || !were.contains_key(&property.name)
            || are.contains_key(&property.name)
    });
    for (name, text) in &are {
        let text = text.as_str().unwrap_or_default();
        if were.get(name).and_then(Json::as_str) == Some(text) {
            continue;
        }
        let kind = PropertyKind::Formula {
            expression: text.to_owned(),
        };
        match database.properties.iter_mut().find(|property| {
            property.name == *name
                && matches!(
                    property.kind,
                    PropertyKind::Formula { .. } | PropertyKind::Rollup { .. }
                )
        }) {
            Some(property) => property.kind = kind,
            None => {
                let name = database.free_name(name);
                let id = free_id(&database, format!("formula:{name}"));
                database.properties.push(Property::new(id, name, kind));
            }
        }
    }
    let label = |map: &Map<String, Json>, id: &str| {
        let all = map.get("properties").and_then(Json::as_object)?;
        let about = all.iter().find(|(key, _)| full(key) == id)?.1;
        about
            .get("displayName")
            .and_then(Json::as_str)
            .map(str::to_owned)
    };
    for (kind, id) in [
        (PropertyKind::Title, TITLE),
        (PropertyKind::Created, "note.created"),
        (PropertyKind::Edited, "note.edited"),
    ] {
        if let Some(name) =
            label(&base, id).filter(|name| label(&expected, id).as_ref() != Some(name))
            && database
                .properties
                .iter()
                .all(|property| property.name != name)
            && let Some(property) = database
                .properties
                .iter_mut()
                .find(|property| property.kind == kind)
        {
            property.name = name;
        }
    }
    add_properties(&mut database, &views, scene);
    database.labels = {
        let names = Names::new(&database, scene);
        let title = |property: &&Property| {
            !matches!(
                property.kind,
                PropertyKind::Title | PropertyKind::Created | PropertyKind::Edited
            )
        };
        let labels = database
            .properties
            .iter()
            .filter(title)
            .filter_map(|property| {
                let shown = label(&base, names.get(&property.id)?)?;
                (shown != property.name).then(|| (property.id.clone(), shown))
            });
        labels.collect()
    };

    // Views that are gone, new, or in another order.
    let mut left = std::mem::take(&mut database.views);
    let mut slots: Vec<Option<View>> = left.drain(..).map(Some).collect();
    let expected_views: Vec<Map<String, Json>> = expected
        .get("views")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|view| view.as_object().cloned())
        .collect();
    let mut expected_for = Vec::new();
    for (index, raw) in views.iter().enumerate() {
        let from = kept[index].take();
        let mut view = from.and_then(|from| slots[from].take()).unwrap_or_else(|| {
            let mut id = format!("view:{}", names[index]);
            while database.views.iter().any(|view| view.id == id)
                || slots.iter().flatten().any(|view| view.id == id)
            {
                id.push('\'');
            }
            View {
                id,
                ..View::default()
            }
        });
        view.name = names[index].to_owned();
        view.raw = raw.clone();
        expected_for.push(from.and_then(|from| expected_views.get(from)).cloned());
        database.views.push(view);
    }
    if database.views.is_empty() {
        let mut view = View::new("Table", Layout::Table);
        view.id = "view:Table".into();
        database.views.push(view);
        expected_for.push(None);
    }

    let names = Names::new(&database, scene);
    let snapshot = database.clone();
    let reader = Reader {
        rules: Rules {
            database: &snapshot,
            names: &names,
            scene,
        },
    };
    if gathers {
        if foreign || turned || expected.get("filters") != base.get("filters") {
            database.filter = base
                .get("filters")
                .map(|all| reader.rules.read(all))
                .unwrap_or_default();
        }
    } else {
        let global = whereabouts(base.get("filters")).rest;
        if foreign || whereabouts(expected.get("filters")).rest != global {
            database.filter = reader.rules.read(&json!({ "and": global }));
        }
    }
    let mut sorted: Vec<(String, Vec<String>)> = Vec::new();
    for (view, expected) in database.views.iter_mut().zip(expected_for) {
        let raw = view.raw.clone();
        let changed = |key: &str| match &expected {
            Some(expected) => expected.get(key) != raw.get(key),
            None => true,
        };
        if changed("type") {
            view.layout = layout_of(raw.get("type").and_then(Json::as_str).unwrap_or_default());
        }
        if changed("filters") {
            view.filter = reader.filter(&raw);
        }
        if changed("sort") {
            view.sorts = reader.sorts(&raw);
        }
        if changed("columnSize") {
            view.widths = reader.widths(&raw);
        }
        if changed("summaries") {
            view.calculations = reader.calculations(&raw);
        }
        if changed("groupBy") || changed("groupOrder") {
            let groups = reader.groups(&raw);
            if changed("groupBy") {
                view.group_by = groups.by.clone();
            }
            // A value that came up since was never listed, and so was not taken out.
            let before = groups.by.as_ref().and_then(|id| options.get(id));
            view.hidden_groups = groups.hidden;
            view.hidden_groups.retain(|name| {
                name.is_empty() || before.is_none_or(|before| before.contains(name))
            });
            // Columns in another order are options in another order.
            if let Some(by) = groups.by
                && let Some(order) = raw.get("groupOrder")
            {
                sorted.push((by, names_in(order)));
            }
        }
        // Without an order of its own, only the name is shown there.
        let bare = foreign && gathers && !raw.contains_key("order");
        if bare || (changed("order") && raw.contains_key("order")) {
            let order = reader.order(&raw);
            let hidden = |property: &&Property| {
                property.kind != PropertyKind::Title
                    // One that Obsidian does not know was not hidden there.
                    && names.get(&property.id).is_some()
                    && !order.contains(&property.id)
            };
            view.hidden = snapshot
                .properties
                .iter()
                .filter(|property| {
                    hidden(property)
                        || (names.get(&property.id).is_none() && view.hidden.contains(&property.id))
                })
                .map(|property| property.id.clone())
                .collect();
            let usual = snapshot.properties.iter().map(|property| &property.id);
            let usual: Vec<&String> = usual.filter(|id| order.contains(id)).collect();
            view.order = if usual.iter().copied().eq(&order) {
                Vec::new()
            } else {
                order
            };
        }
    }
    for (id, order) in sorted {
        if let Some(options) = database
            .property_mut(&id)
            .and_then(|property| property.kind.options_mut())
        {
            let place = |choice: &Choice| {
                order
                    .iter()
                    .position(|name| *name == choice.name)
                    .unwrap_or(order.len())
            };
            options.sort_by_key(place);
        }
    }
    add_options(&mut database, scene);
    database
}

fn names_in(list: &Json) -> Vec<String> {
    names(list).map(str::to_owned).collect()
}

fn free_id(database: &Database, mut id: String) -> String {
    while database.property(&id).is_some() {
        id.push('\'');
    }
    id
}

/// For each view of a file, the stored one that it is: by its name, or else by its place.
fn match_views(stored: &[View], views: &[Map<String, Json>], names: &[&str]) -> Vec<Option<usize>> {
    let mut taken = HashSet::new();
    let mut out: Vec<Option<usize>> = names
        .iter()
        .map(|name| {
            let mut all = stored.iter().enumerate();
            let found = all
                .find(|(index, view)| view.name == *name && !taken.contains(index))?
                .0;
            taken.insert(found);
            Some(found)
        })
        .collect();
    for (slot, view) in out.iter_mut().zip(views).filter(|(slot, _)| slot.is_none()) {
        let kind = view.get("type").and_then(Json::as_str).unwrap_or_default();
        let mut all = stored.iter().enumerate();
        let renamed = all.find(|(index, view)| {
            // One that is there under its own name has not been renamed.
            !taken.contains(index) && view_type(view.layout) == view_type(layout_of(kind))
        });
        if let Some((index, _)) = renamed {
            taken.insert(index);
            *slot = Some(index);
        }
    }
    out
}

/// Properties that a view shows and that are not known here yet.
fn add_properties(database: &mut Database, views: &[Map<String, Json>], scene: &Scene) {
    let mut wanted: Vec<(String, bool)> = Vec::new();
    for view in views {
        let group = view
            .get("groupBy")
            .and_then(|group| group.get("property"))
            .and_then(Json::as_str);
        let sorts = view
            .get("sort")
            .and_then(Json::as_array)
            .into_iter()
            .flatten();
        let sorts = sorts.filter_map(|sort| sort.get("property")?.as_str());
        let shown = view.get("order").into_iter().flat_map(names);
        for id in shown.chain(sorts).chain(group) {
            let name = full(id);
            if let Some(field) = name.strip_prefix("file.").and_then(FileField::parse) {
                add_field(database, field);
                continue;
            }
            let Some(name) = name.strip_prefix("note.").map(str::to_owned) else {
                continue;
            };
            let grouped = group == Some(id);
            match wanted
                .iter_mut()
                .find(|(other, _)| other.to_lowercase() == name.to_lowercase())
            {
                Some(found) => found.1 |= grouped,
                None => wanted.push((name, grouped)),
            }
        }
    }
    for (name, grouped) in wanted {
        add_key(database, &name, grouped, scene);
    }
}

/// Has a database show something of the files of its rows. Says the id of that property.
pub(crate) fn add_field(database: &mut Database, field: FileField) -> String {
    let kind = PropertyKind::File { field };
    if let Some(known) = database
        .properties
        .iter()
        .find(|property| property.kind == kind)
    {
        return known.id.clone();
    }
    let id = free_id(database, format!("file:{}", field.key()));
    let name = database.free_name(field.label());
    database
        .properties
        .push(Property::new(id.clone(), name, kind));
    id
}

/// Makes a property for a key that notes have, unless there is one already. Says its id.
pub(crate) fn add_key(
    database: &mut Database,
    name: &str,
    grouped: bool,
    scene: &Scene,
) -> Option<String> {
    let lower = name.to_lowercase();
    let known = database.properties.iter().find(|property| {
        let key = match &property.kind {
            PropertyKind::Created => "created".into(),
            PropertyKind::Edited => "edited".into(),
            PropertyKind::Formula { .. }
            | PropertyKind::Rollup { .. }
            | PropertyKind::File { .. }
            | PropertyKind::Title => return false,
            _ => key_of(property),
        };
        key.to_lowercase() == lower
    });
    if let Some(known) = known {
        return Some(known.id.clone());
    }
    let kind = match lower.as_str() {
        "created" if !database.gathers => PropertyKind::Created,
        "edited" if !database.gathers => PropertyKind::Edited,
        _ => kind_of(name, grouped, scene),
    };
    // The key itself is not to be changed, so in a folder of ours only one that is free can be shown.
    let taken = property_key(name) != name && !kind.is_computed()
        || database
            .properties
            .iter()
            .any(|property| property.name.to_lowercase() == lower);
    if taken && !database.gathers {
        return None;
    }
    let id = free_id(database, format!("{FROM_NOTE}{name}"));
    database
        .properties
        .push(Property::new(id.clone(), name, kind));
    Some(id)
}

/// The kind of property that fits what the rows have under `key`.
fn kind_of(key: &str, grouped: bool, scene: &Scene) -> PropertyKind {
    let values: Vec<&Json> = scene
        .rows
        .iter()
        .filter_map(|row| row.get(key))
        .filter(|value| !value.is_null())
        .collect();
    let set = scene.types.get(&key.to_lowercase()).map(String::as_str);
    match set {
        Some("checkbox") => return PropertyKind::Checkbox,
        Some("number") => {
            return PropertyKind::Number {
                format: NumberFormat::Plain,
            };
        }
        Some("date" | "datetime") => return PropertyKind::Date,
        _ => {}
    }
    let all =
        |test: &dyn Fn(&Json) -> bool| !values.is_empty() && values.iter().all(|value| test(value));
    let items: Vec<&str> = values
        .iter()
        .flat_map(|value| match value {
            Json::Array(list) => list.iter().filter_map(Json::as_str).collect(),
            other => other.as_str().into_iter().collect::<Vec<_>>(),
        })
        .collect();
    let options = || {
        let mut found: Vec<&str> = Vec::new();
        for item in items.iter().filter(|item| !item.is_empty()) {
            if !found.contains(item) {
                found.push(item);
            }
        }
        found.sort_by(|a, b| natural(a, b));
        found
            .into_iter()
            .map(|name| Choice::new(name, None))
            .collect::<Vec<_>>()
    };
    let linked: Option<Vec<String>> = items
        .iter()
        .map(|item| {
            let inner = item.strip_prefix("[[")?.strip_suffix("]]")?;
            let name = inner.split('|').next()?;
            (scene.home)(&(scene.find)(name)?)
        })
        .collect();
    if let Some(homes) = linked
        && let Some(first) = homes.first()
        && homes.iter().all(|home| home == first)
    {
        return PropertyKind::Relation {
            database: first.clone(),
        };
    }
    let text = |test: &dyn Fn(&str) -> bool| all(&|value| value.as_str().is_some_and(test));
    if all(&Json::is_boolean) {
        PropertyKind::Checkbox
    } else if all(&Json::is_number) {
        PropertyKind::Number {
            format: NumberFormat::Plain,
        }
    } else if matches!(set, Some("multitext" | "tags" | "aliases"))
        || values.iter().any(|value| value.is_array())
        || (values.is_empty() && matches!(key.to_lowercase().as_str(), "tags" | "aliases"))
    {
        PropertyKind::MultiSelect { options: options() }
    } else if text(&|text| DateRange::parse(text).is_some()) {
        PropertyKind::Date
    } else if text(&|text| text.starts_with("https://") || text.starts_with("http://")) {
        PropertyKind::Url
    } else if grouped || (key.eq_ignore_ascii_case("status") && !values.is_empty()) {
        PropertyKind::Select { options: options() }
    } else {
        PropertyKind::Text
    }
}

/// Choices typed in Obsidian join the options here.
fn add_options(database: &mut Database, scene: &Scene) {
    for property in &mut database.properties {
        let key = key_of(property);
        let kind = property.kind.clone();
        let Some(options) = property.kind.options_mut() else {
            continue;
        };
        let known: HashSet<String> = options.iter().map(|choice| choice.name.clone()).collect();
        let mut new: Vec<String> = Vec::new();
        for json in scene.rows.iter().filter_map(|row| row.get(&key)) {
            for name in Value::from_json(&kind, json).items() {
                if !name.is_empty() && !known.contains(name) && !new.contains(name) {
                    new.push(name.clone());
                }
            }
        }
        new.sort_by(|a, b| natural(a, b));
        options.extend(new.into_iter().map(|name| Choice::new(name, None)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_rules(check: impl Fn(&Database, &Rules)) {
        let mut database = Database {
            filter: Filter::default(),
            properties: vec![Property::new("title", "Name", PropertyKind::Title)],
            views: Vec::new(),
            default_view: None,
            gathers: false,
            labels: BTreeMap::new(),
            raw: Map::new(),
        };
        for (name, kind) in [
            ("Words", PropertyKind::Text),
            ("Plain", PropertyKind::Text),
            (
                "Cost",
                PropertyKind::Number {
                    format: Default::default(),
                },
            ),
            (
                "Tags",
                PropertyKind::MultiSelect {
                    options: Vec::new(),
                },
            ),
            ("Status", PropertyKind::new_status()),
            ("Due", PropertyKind::Date),
            ("Done", PropertyKind::Checkbox),
            (
                "Who",
                PropertyKind::Relation {
                    database: "people".into(),
                },
            ),
            ("A.b (c)", PropertyKind::Url),
            ("Files", PropertyKind::Files),
            (
                "Sum up",
                PropertyKind::Formula {
                    expression: "Cost + 1".into(),
                },
            ),
            ("Made", PropertyKind::Created),
        ] {
            database.add_property(name, kind);
        }
        let row = |text: &str| Front::split(text).0;
        let rows = [
            row("---\nWords: 2026-01-01\nPlain: x\nDue: 2026-01-01\nDue (end): 2026-01-03\n---\n"),
            row("---\nWords: hello\n---\n"),
        ];
        let rows: Vec<&Front> = rows.iter().collect();
        let types = BTreeMap::new();
        let scene = Scene {
            folder: "Tasks",
            name: &|id| Some(format!("Row {id}")),
            find: &|name| Some(name.strip_prefix("Row ")?.to_owned()),
            home: &|_| None,
            database: &|_| None,
            rows: &rows,
            types: &types,
        };
        let names = Names::new(&database, &scene);
        check(
            &database,
            &Rules {
                database: &database,
                names: &names,
                scene: &scene,
            },
        );
    }

    #[test]
    fn plain_conditions_are_put_in_words() {
        for (source, words) in [
            (
                "file.hasTag(\"book\", \"#film\")",
                Some("Tagged #book or #film"),
            ),
            ("!file.inFolder(\"Work/Old\")", Some("Not in “Work/Old”")),
            ("file.hasLink(this.file)", Some("Links here")),
            ("file.ext == \"md\"", Some("Notes only")),
            ("file.ext != \"md\"", Some("File type is not md")),
            (
                "!((file.hasTag(\"home\")) || false)",
                Some("Not tagged #home"),
            ),
            (
                "!((file.hasTag(\"home\")) || (file.inFolder(\"Old\")))",
                Some("Not tagged #home and not in “Old”"),
            ),
            ("file.name.length > 3", None),
        ] {
            assert_eq!(in_words(source).as_deref(), words, "{source}");
        }
    }

    #[test]
    fn a_new_note_meets_one_of_several_conditions() {
        let one = |source: &str| Filter::Expression(source.into());
        let both = Filter::All(vec![
            one("file.inFolder(\"Projects\")"),
            one("!(file.hasTag(\"home\"))"),
        ]);
        let either = Filter::Any(vec![one("file.hasTag(\"book\")"), both.clone()]);
        assert_eq!(needs(&either), (None, vec!["book".to_owned()]));
        let either = Filter::All(vec![Filter::Any(vec![one("rating > 3"), both])]);
        assert_eq!(needs(&either), (Some("Projects".to_owned()), Vec::new()));
    }

    #[test]
    fn rules_come_back_from_a_base_as_they_were() {
        with_rules(|database, rules| {
            for property in &database.properties {
                for &test in Test::for_kind(&property.kind) {
                    let operands: &[&str] = match &property.kind {
                        _ if !test.needs_operand() => &[""],
                        PropertyKind::Checkbox => &["true", "false"],
                        PropertyKind::Number { .. } => &["2", "-0.5"],
                        PropertyKind::Date | PropertyKind::Created => {
                            &["today", "tomorrow", "one month ago", "2026-02-28"]
                        }
                        PropertyKind::Formula { .. } => &["some \"text\"", "3"],
                        PropertyKind::Url | PropertyKind::Files => &["a \"b\" \\ c", "3"],
                        // The last has several values.
                        _ if test.takes_several() && test != Test::Is => {
                            &["a \"b\" \\ c", "3", "x\ny"]
                        }
                        _ => &["a \"b\" \\ c", "3"],
                    };
                    for operand in operands {
                        let rule = Filter::Rule {
                            property: property.id.clone(),
                            test,
                            operand: (*operand).into(),
                        };
                        // Unticked is the same as not ticked.
                        let same = match (&property.kind, test) {
                            (PropertyKind::Checkbox, Test::IsNot) => continue,
                            (PropertyKind::Title, _) => {
                                operand.replace(['"', '\\'], "-") == *operand
                            }
                            _ => true,
                        };
                        for careful in [false, true] {
                            let said = rules.say(&rule, careful).unwrap();
                            assert!(
                                !same || rules.read(&said) == rule,
                                "{} {said}",
                                property.name
                            );
                        }
                    }
                }
            }
        });
    }

    #[test]
    fn rules_are_put_so_that_obsidian_finds_the_same_rows() {
        with_rules(|database, rules| {
            let say = |name: &str, test, operand: &str| {
                let property = database
                    .properties
                    .iter()
                    .find(|property| property.name == name);
                rules.rule(property.unwrap(), test, operand, true).unwrap()
            };
            for (said, wanted) in [
                (
                    say("Name", Test::Is, "Rome: 1/2"),
                    "file.name == \"Rome- 1-2\"",
                ),
                (say("Plain", Test::Contains, "Ab"), "Plain.contains(\"Ab\")"),
                // Upper and lower case only matter to these two there.
                (
                    say("Plain", Test::StartsWith, "Ab"),
                    "Plain.lower().startsWith(\"ab\")",
                ),
                (say("Plain", Test::EndsWith, "12"), "Plain.endsWith(\"12\")"),
                // Obsidian takes one of these for a date, which contains nothing.
                (
                    say("Words", Test::Contains, "a"),
                    "(\"\" + Words).contains(\"a\")",
                ),
                (
                    say("Sum up", Test::Contains, "3"),
                    "(\"\" + formula[\"Sum up\"]).contains(\"3\")",
                ),
                (say("Sum up", Test::Is, "3"), "formula[\"Sum up\"] == 3"),
                (
                    say("Sum up", Test::Empty, ""),
                    "(\"\" + formula[\"Sum up\"]).isEmpty()",
                ),
                (
                    say("A.b (c)", Test::NotEmpty, ""),
                    "!note[\"A.b (c)\"].isEmpty()",
                ),
                (
                    say("Who", Test::Contains, "7"),
                    "Who.contains(link(\"Row 7\"))",
                ),
            ] {
                assert_eq!(said, wanted);
            }
            // This one does tell them apart, and so is not the rule of that name.
            let read = |source: &str| rules.read(&json!(source));
            assert_eq!(
                read("Plain.startsWith(\"Ab\")"),
                Filter::Expression("Plain.startsWith(\"Ab\")".into())
            );
            assert!(matches!(
                read("Plain.startsWith(\"12\")"),
                Filter::Rule { .. }
            ));
            assert!(matches!(read("Cost > Cost"), Filter::Expression(_)));
        });
    }
}
