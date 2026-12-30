//! The block of `key: value` lines between `---` marks at the top of a page's file.
//!
//! Values are written as JSON, which is also YAML. What other apps wrote there and this one does
//! not understand is kept as it was.

use serde_json::Value as Json;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    pub value: Json,
    /// The lines it was read from.
    raw: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Front {
    pub entries: Vec<Entry>,
    /// Whether the body follows at once, with no empty line between. Obsidian leaves none.
    close: bool,
}

impl Front {
    /// Splits a file into its front matter and its body.
    pub fn split(source: &str) -> (Self, &str) {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let Some(rest) = source
            .strip_prefix("---\n")
            .or_else(|| source.strip_prefix("---\r\n"))
        else {
            return (Self::default(), source);
        };
        let mut at = 0;
        for line in rest.split_inclusive('\n') {
            if matches!(line.trim_end(), "---" | "...") {
                let body = &rest[at + line.len()..];
                let mut front = Self::read(&rest[..at]);
                front.close = !body.starts_with(['\n', '\r']);
                return (front, body.trim_start_matches(['\n', '\r']));
            }
            at += line.len();
        }
        // It never ends, so it was a rule and not front matter.
        (Self::default(), source)
    }

    fn read(source: &str) -> Self {
        let mut entries: Vec<Entry> = Vec::new();
        for line in source.lines() {
            let nested = line.starts_with([' ', '\t', '-', '#']) || line.trim().is_empty();
            match (split_key(line).filter(|_| !nested), entries.last_mut()) {
                (Some((key, value)), _) => entries.push(Entry {
                    key,
                    value: read_value(value),
                    raw: line.to_owned(),
                }),
                (None, Some(entry)) => {
                    entry.raw.push('\n');
                    entry.raw.push_str(line);
                }
                (None, None) => entries.push(Entry {
                    key: String::new(),
                    value: Json::Null,
                    raw: line.to_owned(),
                }),
            }
        }
        for entry in &mut entries {
            // A value on several lines only makes sense as a whole.
            if entry.raw.contains('\n')
                && let Some(value) = read_whole(&entry.raw)
            {
                entry.value = value;
            }
        }
        Self {
            entries,
            close: false,
        }
    }

    /// The lines that go before the body.
    pub fn write(&self) -> String {
        if self.entries.is_empty() {
            return String::new();
        }
        let mut out = String::from("---\n");
        for entry in &self.entries {
            out.push_str(&entry.raw);
            out.push('\n');
        }
        out.push_str(if self.close { "---\n" } else { "---\n\n" });
        out
    }

    /// Where a key is. Obsidian holds keys that differ only in case to be the same.
    fn position(&self, key: &str) -> Option<usize> {
        let exact = self.entries.iter().position(|entry| entry.key == key);
        exact.or_else(|| {
            let key = key.to_lowercase();
            self.entries
                .iter()
                .position(|entry| entry.key.to_lowercase() == key)
        })
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        self.position(key).map(|index| &self.entries[index].value)
    }

    /// The value under a key spelled just so.
    pub fn exact(&self, key: &str) -> Option<&Json> {
        self.entries
            .iter()
            .find(|entry| entry.key == key)
            .map(|entry| &entry.value)
    }

    pub fn text(&self, key: &str) -> Option<String> {
        match self.get(key)? {
            Json::String(text) => Some(text.clone()),
            Json::Null => None,
            other => Some(other.to_string()),
        }
    }

    pub fn flag(&self, key: &str) -> bool {
        self.get(key).and_then(Json::as_bool).unwrap_or(false)
    }

    /// Sets a key, or removes it when the value is null. One that does not change keeps its form.
    pub fn set(&mut self, key: &str, value: Json) {
        let found = self.position(key);
        if value.is_null() {
            if let Some(index) = found {
                self.entries.remove(index);
            }
            return;
        }
        if found.is_some_and(|index| self.entries[index].value == value) {
            return;
        }
        let entry = Entry {
            key: key.to_owned(),
            raw: format!("{}: {value}", write_key(key)),
            value,
        };
        match found {
            Some(index) => self.entries[index] = entry,
            None => self.entries.push(entry),
        }
    }
}

fn write_key(key: &str) -> String {
    let plain = key.starts_with(char::is_alphabetic)
        && !key.ends_with(' ')
        && key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-' | '(' | ')' | '/' | '.'));
    if plain {
        key.to_owned()
    } else {
        Json::from(key).to_string()
    }
}

fn split_key(line: &str) -> Option<(String, &str)> {
    if line.starts_with('"') {
        let mut parts = serde_json::Deserializer::from_str(line).into_iter::<String>();
        let key = parts.next()?.ok()?;
        let rest = line[parts.byte_offset()..].strip_prefix(':')?;
        return Some((key, rest.trim()));
    }
    let (key, value) = line.split_once(": ").or_else(|| {
        let key = line.trim_end().strip_suffix(':')?;
        Some((key, ""))
    })?;
    Some((key.trim().to_owned(), value.trim()))
}

/// The value on one line.
fn read_value(text: &str) -> Json {
    if text.is_empty() {
        return Json::Null;
    }
    if let Ok(value) = serde_json::from_str(text) {
        return value;
    }
    // Strictly this is a list in a list, but everyone who writes it means a link.
    if text.starts_with("[[") && text.ends_with("]]") && !text[2..].contains("[[") {
        return text.into();
    }
    // Most are plain words, and there can be very many of them.
    let plain = text.starts_with(char::is_alphanumeric)
        && !text.contains(": ")
        && !text.contains(" #")
        && !text.ends_with(':');
    if plain {
        return text.into();
    }
    match serde_yaml_ng::from_str(text) {
        Ok(value) => mend(value),
        Err(_) => text.into(),
    }
}

/// The value of an entry from all its lines.
fn read_whole(raw: &str) -> Option<Json> {
    let whole: serde_json::Map<String, Json> = serde_yaml_ng::from_str(raw).ok()?;
    whole.into_iter().next().map(|(_, value)| mend(value))
}

/// Links written without quotes came out as lists in lists.
fn mend(value: Json) -> Json {
    let Json::Array(list) = value else {
        return value;
    };
    if let [Json::Array(inner)] = list.as_slice() {
        let words: Option<Vec<&str>> = inner.iter().map(Json::as_str).collect();
        if let Some(words) = words {
            return format!("[[{}]]", words.join(", ")).into();
        }
    }
    Json::Array(list.into_iter().map(mend).collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_other_apps_wrote_is_kept_and_understood() {
        let source = "---\ntags:\n  - one\n  - two\naliases: [a, \"b, c\"]\ndate: 2026-12-22\n\
                      nested:\n  deep: 1\n# a comment\nname: 'it''s'\nlong: |-\n  one\n  two\n\
                      near:\n- \"[[A]]\"\n- [[B]]\nto: [[C]]\n---\n\nBody\n";
        let (mut front, body) = Front::split(source);
        assert_eq!(body, "Body\n");
        assert_eq!(front.get("tags"), Some(&json!(["one", "two"])));
        assert_eq!(front.get("aliases"), Some(&json!(["a", "b, c"])));
        assert_eq!(front.get("long"), Some(&json!("one\ntwo")));
        assert_eq!(front.get("near"), Some(&json!(["[[A]]", "[[B]]"])));
        assert_eq!(front.text("To").as_deref(), Some("[[C]]"));
        assert_eq!(front.text("date").as_deref(), Some("2026-12-22"));
        assert_eq!(front.text("name").as_deref(), Some("it's"));
        assert_eq!(format!("{}{body}", front.write()), source);

        front.set("tags", json!(["one", "two"]));
        assert_eq!(format!("{}{body}", front.write()), source);
        front.set("id", json!("x"));
        front.set("aliases", Json::Null);
        assert!(front.write().contains("nested:\n  deep: 1\n# a comment\n"));
        assert!(!front.write().contains("aliases"));
    }

    #[test]
    fn awkward_keys_and_values_survive() {
        let mut front = Front::default();
        for key in [
            "Due: when?",
            "\"quoted\"",
            "- dash",
            "# hash",
            "Ünï cödé",
            "1st",
            "a ",
        ] {
            front.set(key, json!(format!("{key}: \n---\n")));
        }
        let source = format!("{}body", front.write());
        let (back, body) = Front::split(&source);
        assert_eq!(back, front);
        assert_eq!(body, "body");
    }

    #[test]
    fn the_space_before_the_body_stays() {
        for source in [
            "---\na: 1\n---\nText\n",
            "---\na: 1\n---\n\nText\n",
            "Text\n",
        ] {
            let (front, body) = Front::split(source);
            assert_eq!(front.write() + body, source);
        }
    }

    #[test]
    fn a_rule_at_the_top_is_not_front_matter() {
        assert_eq!(Front::split("---\nText").1, "---\nText");
        assert_eq!(Front::split("Text").1, "Text");
    }
}
