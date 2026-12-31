//! Styled text: a string plus runs that cover it exactly.

use std::ops::Range;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    Gray,
    Brown,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Pink,
    Red,
}

impl Color {
    pub const ALL: [Color; 9] = [
        Color::Gray,
        Color::Brown,
        Color::Orange,
        Color::Yellow,
        Color::Green,
        Color::Blue,
        Color::Purple,
        Color::Pink,
        Color::Red,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Color::Gray => "gray",
            Color::Brown => "brown",
            Color::Orange => "orange",
            Color::Yellow => "yellow",
            Color::Green => "green",
            Color::Blue => "blue",
            Color::Purple => "purple",
            Color::Pink => "pink",
            Color::Red => "red",
        }
    }

    /// What people read, where `name` is what files say.
    pub fn label(self) -> &'static str {
        match self {
            Color::Gray => "Grey",
            Color::Brown => "Brown",
            Color::Orange => "Orange",
            Color::Yellow => "Yellow",
            Color::Green => "Green",
            Color::Blue => "Blue",
            Color::Purple => "Purple",
            Color::Pink => "Pink",
            Color::Red => "Red",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|color| color.name() == name)
    }
}

/// Mentions are links with their own schemes: `page:<id>` and `date:<iso date>`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub math: bool,
    pub link: Option<String>,
    pub color: Option<Color>,
    pub background: Option<Color>,
}

impl Style {
    pub fn is_plain(&self) -> bool {
        *self == Style::default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Run {
    /// Length in UTF-8 bytes, never zero.
    pub len: usize,
    pub style: Style,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct RichText {
    text: String,
    runs: Vec<Run>,
}

impl From<&str> for RichText {
    fn from(text: &str) -> Self {
        Self::styled(text, Style::default())
    }
}

impl From<String> for RichText {
    fn from(text: String) -> Self {
        Self::styled(text, Style::default())
    }
}

impl RichText {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn styled(text: impl Into<String>, style: Style) -> Self {
        let text = text.into();
        let runs = if text.is_empty() {
            Vec::new()
        } else {
            vec![Run {
                len: text.len(),
                style,
            }]
        };
        Self { text, runs }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// Each run with the bytes it covers.
    pub fn ranges(&self) -> impl Iterator<Item = (Range<usize>, &Style)> + '_ {
        let mut start = 0;
        self.runs.iter().map(move |run| {
            let range = start..start + run.len;
            start = range.end;
            (range, &run.style)
        })
    }

    pub fn push_str(&mut self, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        self.text.push_str(text);
        match self.runs.last_mut() {
            Some(last) if last.style == style => last.len += text.len(),
            _ => self.runs.push(Run {
                len: text.len(),
                style,
            }),
        }
    }

    pub fn push(&mut self, other: &RichText) {
        for (range, style) in other.ranges() {
            self.push_str(&other.text[range], style.clone());
        }
    }

    pub fn slice(&self, range: Range<usize>) -> RichText {
        let mut out = RichText::new();
        for (run, style) in self.ranges() {
            let start = run.start.max(range.start);
            let end = run.end.min(range.end);
            if start < end {
                out.push_str(&self.text[start..end], style.clone());
            }
        }
        out
    }

    pub fn split_off(&mut self, at: usize) -> RichText {
        let tail = self.slice(at..self.len());
        *self = self.slice(0..at);
        tail
    }

    /// The run that holds the byte at `offset`.
    pub fn style_of(&self, offset: usize) -> Option<(Range<usize>, &Style)> {
        self.ranges().find(|(range, _)| range.contains(&offset))
    }

    /// The style typing at `offset` takes: that of the character before it, or of the first
    /// character at the start. A link is not extended by typing at either of its edges.
    pub fn typing_style(&self, offset: usize) -> Style {
        let Some((_, style)) = self.style_of(offset.saturating_sub(1)) else {
            return Style::default();
        };
        let mut style = style.clone();
        let continues = offset > 0
            && self
                .style_of(offset)
                .is_some_and(|(_, next)| next.link == style.link);
        if !continues {
            style.link = None;
        }
        style
    }

    /// Without the comments in it, which other apps do not show. In code they are what it is about.
    pub fn without_comments(&self) -> RichText {
        let mut out = RichText::new();
        let mut from = 0;
        let mut at = 0;
        while let Some(start) = self.text[at..].find("<!--").map(|start| at + start) {
            let Some(end) = self.text[start..].find("-->").map(|end| start + end + 3) else {
                break;
            };
            at = end;
            if self.style_of(start).is_some_and(|(_, style)| style.code) {
                continue;
            }
            out.push(&self.slice(from..start));
            // One space is enough where there was one on either side.
            let apart = out.is_empty() || out.text.ends_with(char::is_whitespace);
            let rest = &self.text[end..];
            from = if apart { self.len() - rest.trim_start().len() } else { end };
            at = from;
        }
        if at == 0 {
            return self.clone();
        }
        out.push(&self.slice(from..self.len()));
        let long = out.text.trim_end().len();
        out.slice(0..long)
    }

    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        // Replacing a selection keeps the look of what was selected.
        let style = if range.is_empty() {
            self.typing_style(range.start)
        } else {
            self.style_of(range.start)
                .map(|(_, style)| style.clone())
                .unwrap_or_default()
        };
        self.replace_with(range, &RichText::styled(text, style));
    }

    pub fn replace_with(&mut self, range: Range<usize>, new: &RichText) {
        let mut out = self.slice(0..range.start);
        out.push(new);
        out.push(&self.slice(range.end..self.len()));
        *self = out;
    }

    pub fn update(&mut self, range: Range<usize>, change: impl Fn(&mut Style)) {
        let mut middle = RichText::new();
        for (run, style) in self.slice(range.clone()).ranges() {
            let mut style = style.clone();
            change(&mut style);
            middle.push_str(
                &self.text[range.start + run.start..range.start + run.end],
                style,
            );
        }
        self.replace_with(range, &middle);
    }

    pub fn all(&self, range: Range<usize>, test: impl Fn(&Style) -> bool) -> bool {
        !range.is_empty()
            && self
                .ranges()
                .filter(|(run, _)| run.start < range.end && run.end > range.start)
                .all(|(_, style)| test(style))
    }

    /// Turns a flag on across `range`, or off when all of it already has it.
    pub fn toggle(&mut self, range: Range<usize>, flag: fn(&mut Style) -> &mut bool) {
        let on = !self.all(range.clone(), |style| *flag(&mut style.clone()));
        self.update(range, |style| *flag(style) = on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold() -> Style {
        Style {
            bold: true,
            ..Style::default()
        }
    }

    #[test]
    fn comments_go_but_for_those_in_code() {
        let without = |source: &str| crate::markdown::read_inline(source).without_comments();
        for (source, wanted) in [
            ("a <!-- b --> c", "a c"),
            ("a<!-- b -->c <!--d-->", "ac"),
            ("<!-- a --> **b**", "b"),
            ("<!-- a -->", ""),
            ("a <!-- b", "a <!-- b"),
            ("`<!-- a -->` b <!-- c -->", "<!-- a --> b"),
        ] {
            let text = without(source);
            assert_eq!(text.as_str(), wanted, "{source}");
            covers(&text);
        }
        assert!(without("<!-- a --> **b**").runs()[0].style.bold);
    }

    fn covers(text: &RichText) {
        assert_eq!(
            text.runs().iter().map(|run| run.len).sum::<usize>(),
            text.len()
        );
        assert!(text.runs().iter().all(|run| run.len > 0));
        assert!(
            text.runs()
                .windows(2)
                .all(|pair| pair[0].style != pair[1].style)
        );
    }

    #[test]
    fn typing_inherits_the_style_before_the_caret() {
        let mut text = RichText::from("plain ");
        text.push_str("bold", bold());
        text.replace(10..10, "er");
        assert_eq!(text.as_str(), "plain bolder");
        assert_eq!(text.runs().len(), 2);
        assert_eq!(text.runs()[1].len, 6);
        covers(&text);
    }

    #[test]
    fn typing_after_a_link_leaves_the_link() {
        let link = Style {
            link: Some("https://example.com".into()),
            ..Style::default()
        };
        let mut text = RichText::styled("site", link.clone());
        text.replace(4..4, "!");
        assert_eq!(text.runs()[0].len, 4);
        assert!(text.runs()[1].style.is_plain());
        text.replace(2..2, "-");
        assert_eq!(text.runs()[0].len, 5);
        text.replace(0..0, ">");
        assert!(text.runs()[0].style.is_plain());
        covers(&text);
    }

    #[test]
    fn toggling_turns_a_mixed_range_on_then_off() {
        let mut text = RichText::from("one two three");
        text.toggle(4..7, |style| &mut style.bold);
        assert_eq!(text.runs().len(), 3);
        text.toggle(0..13, |style| &mut style.bold);
        assert_eq!(text.runs().len(), 1);
        assert!(text.runs()[0].style.bold);
        text.toggle(0..13, |style| &mut style.bold);
        assert!(text.runs()[0].style.is_plain());
        covers(&text);
    }

    #[test]
    fn splitting_and_joining_is_lossless() {
        let mut text = RichText::from("één ");
        text.push_str("vet", bold());
        text.push_str(" 🎈", Style::default());
        let whole = text.clone();
        let tail = text.split_off(8);
        covers(&text);
        covers(&tail);
        text.push(&tail);
        assert_eq!(text, whole);
    }

    #[test]
    fn deleting_everything_leaves_no_runs() {
        let mut text = RichText::styled("gone", bold());
        text.replace(0..4, "");
        assert!(text.is_empty());
        assert!(text.runs().is_empty());
    }
}
