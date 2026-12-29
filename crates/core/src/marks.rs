//! The Markdown marks around what the caret is in, such as the `**` on both sides of a bold word.
//! They are there to be seen and stepped over, but are never part of the text.

use std::cmp::Reverse;
use std::ops::{Range, RangeInclusive};

use crate::block::{Block, BlockKind};
use crate::text::{RichText, Style};

/// What a pair of marks can do to the text between them, outermost first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emphasis {
    Strike,
    Bold,
    Italic,
    Code,
    Math,
}

impl Emphasis {
    const ALL: [Emphasis; 5] = [
        Self::Strike,
        Self::Bold,
        Self::Italic,
        Self::Code,
        Self::Math,
    ];

    fn sign(self) -> &'static str {
        match self {
            Self::Strike => "~~",
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Code => "`",
            Self::Math => "$",
        }
    }

    pub fn flag(self, style: &mut Style) -> &mut bool {
        match self {
            Self::Strike => &mut style.strike,
            Self::Bold => &mut style.bold,
            Self::Italic => &mut style.italic,
            Self::Code => &mut style.code,
            Self::Math => &mut style.math,
        }
    }

    pub fn is_on(self, style: &Style) -> bool {
        *self.flag(&mut style.clone())
    }

    /// Each stretch of text that has it, however many runs of other styles it is made of.
    pub fn spans(self, text: &RichText) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        for (range, _) in text.ranges().filter(|(_, style)| self.is_on(style)) {
            match out.last_mut() {
                Some(last) if last.end == range.start => last.end = range.end,
                _ => out.push(range),
            }
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Heading(u8),
    Opens(Emphasis),
    Closes(Emphasis),
}

/// A mark, and where in the text it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub at: usize,
    pub role: Role,
}

impl Mark {
    pub fn text(self) -> &'static str {
        match self.role {
            Role::Heading(level) => &"###### "[6 - usize::from(level.clamp(1, 6))..],
            Role::Opens(emphasis) | Role::Closes(emphasis) => emphasis.sign(),
        }
    }

    /// Makes `style`, that of the text on one side of the mark, that of the text after it.
    pub fn pass(self, style: &mut Style) {
        match self.role {
            Role::Heading(_) => {}
            Role::Opens(emphasis) => *emphasis.flag(style) = true,
            Role::Closes(emphasis) => *emphasis.flag(style) = false,
        }
    }
}

/// The marks of a block, and of all in it that `touched` reaches, in the order they are read.
pub fn around(block: &Block, touched: RangeInclusive<usize>) -> Vec<Mark> {
    if !block.kind.has_text() || block.kind.is_verbatim() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (depth, emphasis) in Emphasis::ALL.into_iter().enumerate() {
        for span in emphasis.spans(&block.text) {
            if span.start > *touched.end() || span.end < *touched.start() {
                continue;
            }
            // What opens last closes first.
            let opens = Mark {
                at: span.start,
                role: Role::Opens(emphasis),
            };
            out.push(((span.start, 1, Reverse(span.end), Reverse(0), depth), opens));
            let closes = Mark {
                at: span.end,
                role: Role::Closes(emphasis),
            };
            out.push((
                (span.end, 0, Reverse(span.start), Reverse(depth), 0),
                closes,
            ));
        }
    }
    out.sort_by_key(|(order, _)| *order);
    let heading = match block.kind {
        BlockKind::Heading { level, .. } => Some(Mark {
            at: 0,
            role: Role::Heading(level),
        }),
        _ => None,
    };
    heading
        .into_iter()
        .chain(out.into_iter().map(|(_, mark)| mark))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;

    /// The text of the first block with the marks that show when the caret is at `at`.
    fn shown(source: &str, at: usize) -> String {
        let block = &markdown::read(source)[0];
        let mut text = block.text.as_str().to_owned();
        for mark in around(block, at..=at).into_iter().rev() {
            text.insert_str(mark.at, mark.text());
        }
        text
    }

    #[test]
    fn only_what_the_caret_is_in_shows_its_marks() {
        let source = "a **bold** and *slanted* word";
        assert_eq!(shown(source, 0), "a bold and slanted word");
        assert_eq!(shown(source, 4), "a **bold** and slanted word");
        assert_eq!(shown(source, 13), "a bold and *slanted* word");
        // At either end counts as in it.
        assert_eq!(shown(source, 2), "a **bold** and slanted word");
        assert_eq!(shown(source, 6), "a **bold** and slanted word");
        assert_eq!(shown(source, 7), "a bold and slanted word");
    }

    #[test]
    fn marks_nest() {
        for source in [
            "***both***",
            "**a *b***",
            "***a** b*",
            "~~**`x`**~~",
            "**a *b* c**",
            "$x^2$",
        ] {
            let block = &markdown::read(source)[0];
            let mut text = block.text.as_str().to_owned();
            for mark in around(block, 0..=text.len()).into_iter().rev() {
                text.insert_str(mark.at, mark.text());
            }
            assert_eq!(text, source);
        }
    }

    #[test]
    fn headings_have_as_many_as_they_are_deep() {
        assert_eq!(shown("# One", 1), "# One");
        assert_eq!(shown("### Three **b**", 1), "### Three b");
        assert_eq!(shown("## **Two**", 0), "## **Two**");
        assert_eq!(shown("```\ncode\n```", 1), "code");
    }
}
