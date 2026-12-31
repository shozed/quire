//! What Obsidian knows of a note besides its properties: its tags, where its links lead, and how
//! its file is.

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::database::Value;
use crate::date::{DateRange, Stamp};
use crate::front::Front;
use crate::links::{self, Seen};

/// One of the things a base can show of the file itself, such as the folder it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileField {
    Tags,
    Folder,
    Path,
    Links,
    Backlinks,
    Embeds,
    Size,
    Created,
    Edited,
    /// The name with its extension.
    FullName,
    Extension,
    /// A link to the file.
    File,
}

impl FileField {
    pub const ALL: [Self; 12] = [
        Self::Tags,
        Self::Folder,
        Self::Path,
        Self::Links,
        Self::Backlinks,
        Self::Embeds,
        Self::Size,
        Self::Created,
        Self::Edited,
        Self::FullName,
        Self::Extension,
        Self::File,
    ];

    /// What comes after `file.` in a base.
    pub fn key(self) -> &'static str {
        match self {
            Self::Tags => "tags",
            Self::Folder => "folder",
            Self::Path => "path",
            Self::Links => "links",
            Self::Backlinks => "backlinks",
            Self::Embeds => "embeds",
            Self::Size => "size",
            Self::Created => "ctime",
            Self::Edited => "mtime",
            Self::FullName => "fullname",
            Self::Extension => "ext",
            Self::File => "file",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|field| field.key().eq_ignore_ascii_case(key))
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tags => "All Tags",
            Self::Folder => "Folder",
            Self::Path => "Path",
            Self::Links => "Links",
            Self::Backlinks => "Backlinks",
            Self::Embeds => "Embeds",
            Self::Size => "File Size",
            Self::Created => "File Created",
            Self::Edited => "File Modified",
            Self::FullName => "File Name",
            Self::Extension => "File Extension",
            Self::File => "File",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Tags => "tag",
            Self::Folder => "folder",
            Self::Path | Self::FullName | Self::Extension | Self::File => "doc",
            Self::Links => "arrow.up.right",
            Self::Backlinks => "arrow.down.left",
            Self::Embeds => "photo",
            Self::Size => "internaldrive",
            Self::Created | Self::Edited => "clock",
        }
    }

    pub fn is_date(self) -> bool {
        matches!(self, Self::Created | Self::Edited)
    }

    /// Whether it is a list of notes.
    pub fn is_links(self) -> bool {
        matches!(
            self,
            Self::Links | Self::Backlinks | Self::Embeds | Self::File
        )
    }
}

/// What there is to know of a note from its file alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Facts {
    pub size: u64,
    pub created: Option<Stamp>,
    pub edited: Option<Stamp>,
    /// Without `#`, those in the text before those of the properties, each of them once.
    pub tags: Vec<String>,
    /// What links say they lead to, also those in properties.
    pub links: Vec<String>,
    pub embeds: Vec<String>,
}

impl Facts {
    /// `body` is as in the file, with links by name.
    pub fn read(front: &Front, body: &str) -> Self {
        let mut facts = Self::default();
        let mut found = Vec::new();
        links::each_seen(body, |seen| match seen {
            Seen::Link { target, embed } => {
                add(&mut facts.links, target);
                if embed {
                    add(&mut facts.embeds, target);
                }
            }
            Seen::Text(text) => tags_in(text, &mut found),
        });
        for tag in &found {
            facts.tag(tag);
        }
        for entry in &front.entries {
            if matches!(entry.key.to_lowercase().as_str(), "tags" | "tag") {
                for tag in words(&entry.value) {
                    facts.tag(tag.trim_start_matches('#'));
                }
            }
            each_text(&entry.value, &mut |text| {
                if let Some(path) = links::inner(text) {
                    add(&mut facts.links, path);
                }
            });
        }
        facts
    }

    fn tag(&mut self, tag: &str) {
        let known = self
            .tags
            .iter()
            .any(|other| other.to_lowercase() == tag.to_lowercase());
        if !known && !tag.is_empty() {
            self.tags.push(tag.to_owned());
        }
    }
}

fn add(list: &mut Vec<String>, item: &str) {
    if !item.is_empty() && !list.iter().any(|other| other == item) {
        list.push(item.to_owned());
    }
}

fn each_text(value: &Json, act: &mut impl FnMut(&str)) {
    match value {
        Json::String(text) => act(text),
        Json::Array(list) => list.iter().for_each(|item| each_text(item, act)),
        _ => {}
    }
}

/// What a note has under a key. Tags are a list, however they are written.
pub(crate) fn under(key: &str, json: &Json) -> Value {
    if json.is_null() || !matches!(key.to_lowercase().as_str(), "tags" | "tag") {
        return guess(json);
    }
    let tags = words(json)
        .into_iter()
        .map(|tag| format!("#{}", tag.trim_start_matches('#')));
    Value::Choices(tags.collect())
}

/// Tags as front matter has them: a list, or text with commas or spaces between them.
fn words(value: &Json) -> Vec<String> {
    let mut out = Vec::new();
    each_text(value, &mut |text| {
        let words = text.split([',', ' ']).filter(|word| !word.is_empty());
        out.extend(words.map(str::to_owned));
    });
    out
}

/// Finds `#tags`: at the start of a word, and not made of digits alone.
pub(crate) fn tags_in(text: &str, out: &mut Vec<String>) {
    let mut before = ' ';
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        if c == '#' && before.is_whitespace() {
            let end = after
                .find(|c: char| {
                    !(c.is_alphanumeric()
                        || matches!(c, '_' | '-' | '/')
                        || !c.is_ascii() && !c.is_whitespace() && !is_mark(c))
                })
                .unwrap_or(after.len());
            let tag = after[..end].trim_end_matches('/');
            if tag.chars().any(|c| !c.is_ascii_digit()) {
                out.push(tag.to_owned());
            }
            before = after[..end].chars().last().unwrap_or(c);
            rest = &after[end..];
            continue;
        }
        before = c;
        rest = after;
    }
}

/// Marks beyond ASCII that end a tag.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{2000}'..='\u{206f}' | '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ff0f}' | '«' | '»' | '¿' | '¡')
}

/// What a value of a note is, going by nothing but how it is written.
pub(crate) fn guess(json: &Json) -> Value {
    match json {
        Json::Null => Value::Empty,
        Json::Bool(on) => Value::Checked(*on),
        Json::Number(number) => number.as_f64().map_or(Value::Empty, Value::Number),
        Json::String(text) => match Stamp::parse(text) {
            Some(stamp) if text.trim().len() >= 10 => Value::Date(DateRange::on(stamp)),
            _ => Value::Text(text.clone()),
        },
        Json::Array(list) => {
            let text = |item: &Json| {
                item.as_str()
                    .map_or_else(|| item.to_string(), str::to_owned)
            };
            Value::Choices(
                list.iter()
                    .filter(|item| !item.is_null())
                    .map(text)
                    .collect(),
            )
        }
        Json::Object(_) => Value::Text(json.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_tells_its_tags_and_links() {
        let source = "---\ntags: [book, Classic]\nrelated: \"[[Dune]]\"\n---\n\
            Text with #classic, #Greek/Epic and #123 but #1a.\n`#code` and x#no, https://x.org/#frag\n\
            # Heading\n```\n#fenced [[Not]]\n```\nSee [[Emma|her]], ![[pic.png|200]] and [Plan](Work/My%20Plan.md#Now), \
            [web](https://x.org) and [[Emma#End]].\n";
        let (front, body) = Front::split(source);
        let facts = Facts::read(&front, body);
        assert_eq!(facts.tags, ["classic", "Greek/Epic", "1a", "book"]);
        assert_eq!(facts.links, ["Emma", "pic.png", "Work/My Plan.md", "Dune"]);
        assert_eq!(facts.embeds, ["pic.png"]);
    }

    #[test]
    fn values_are_guessed_by_how_they_are_written() {
        let read = |text: &str| guess(&serde_json::from_str(text).unwrap());
        assert_eq!(
            read("\"2026-01-31\"").date().unwrap().start.to_string(),
            "2026-01-31"
        );
        assert_eq!(read("\"20260131\""), Value::Text("20260131".into()));
        assert_eq!(
            read("[1, \"b\", null]"),
            Value::Choices(vec!["1".into(), "b".into()])
        );
        assert_eq!(read("true"), Value::Checked(true));
    }
}
