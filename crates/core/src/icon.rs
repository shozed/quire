//! What a page can have for an icon: an emoji, a picture in the folder, or a symbol of the system.
//! It is kept as text, in which a symbol is `symbol:book.fill` or, with a colour,
//! `symbol:book.fill:blue`.

use std::fmt;

use crate::text::Color;

const SYMBOL: &str = "symbol:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Symbol<'a> {
    /// What the system calls it.
    pub name: &'a str,
    pub color: Option<Color>,
}

impl<'a> Symbol<'a> {
    pub fn parse(icon: &'a str) -> Option<Self> {
        let rest = icon.strip_prefix(SYMBOL)?;
        let (name, color) = match rest.split_once(':') {
            Some((name, color)) => (name, Color::parse(color)),
            None => (rest, None),
        };
        let fits = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
        (!name.is_empty() && name.chars().all(fits)).then_some(Self { name, color })
    }
}

impl fmt::Display for Symbol<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{SYMBOL}{}", self.name)?;
        match self.color {
            Some(color) => write!(f, ":{}", color.name()),
            None => Ok(()),
        }
    }
}

/// Whether text is any of these. Other apps put names of icons of their own where Quire has its, and
/// words could once be typed for one here.
pub fn is_icon(text: &str) -> bool {
    !text.is_ascii() || text.contains('/') || Symbol::parse(text).is_some()
}

/// The emoji, if it is one. Nothing else can stand in a text.
pub fn emoji(icon: &str) -> Option<&str> {
    (!icon.contains('/') && Symbol::parse(icon).is_none()).then_some(icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_are_read_as_they_are_written() {
        for color in [None, Some(Color::Blue)] {
            let symbol = Symbol {
                name: "book.fill",
                color,
            };
            assert_eq!(Symbol::parse(&symbol.to_string()), Some(symbol));
        }
        assert_eq!(Symbol::parse("symbol:star:mauve").unwrap().color, None);
        for none in [
            "symbol:",
            "symbol::blue",
            "symbol:a b",
            "star",
            "📚",
            "Attachments/a.png",
        ] {
            assert_eq!(Symbol::parse(none), None, "{none}");
        }
    }

    #[test]
    fn only_emoji_stand_in_a_text() {
        assert_eq!(emoji("📚"), Some("📚"));
        assert_eq!(emoji("Attachments/a.png"), None);
        assert_eq!(emoji("symbol:star"), None);
        assert!(is_icon("symbol:star") && !is_icon("star"));
    }
}
