//! How much there is on a page.

use unicode_segmentation::UnicodeSegmentation;

use crate::block::{Block, BlockKind};
use crate::database::commas;
use crate::query::Dialect;

/// As many words are read in a minute by most.
const PACE: usize = 230;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Statistics {
    pub words: usize,
    pub characters: usize,
    pub without_spaces: usize,
    pub paragraphs: usize,
}

impl Statistics {
    /// Counts what can be read on a page, but not its title. Equations, queries and links to the pages
    /// inside it are no text of its own.
    pub fn of(blocks: &[Block]) -> Self {
        let mut all = Self::default();
        for block in blocks {
            match &block.kind {
                BlockKind::Equation | BlockKind::Page { .. } | BlockKind::Database { .. } => {}
                BlockKind::Code { language } if Dialect::of(language).is_some() => {}
                BlockKind::Table(table) => {
                    let cells = table.rows.iter().flatten();
                    cells.for_each(|cell| all.add(cell.as_str()));
                }
                _ => {
                    let text = block.text.as_str();
                    all.add(text);
                    all.paragraphs += usize::from(!text.trim().is_empty());
                }
            }
        }
        all
    }

    fn add(&mut self, text: &str) {
        self.words += words(text);
        for letter in text.graphemes(true) {
            if letter.contains(['\n', '\r']) {
                continue;
            }
            self.characters += 1;
            self.without_spaces += usize::from(!letter.trim().is_empty());
        }
    }

    /// Each on a line of its own.
    pub fn in_words(&self) -> String {
        let time = match self.words.div_ceil(PACE) {
            0 | 1 => "less than a minute".to_owned(),
            minutes => format!("about {} minutes", commas(&minutes.to_string())),
        };
        let line = |name: &str, count: usize| format!("{name}: {}\n", commas(&count.to_string()));
        line("Words", self.words)
            + &line("Characters", self.characters)
            + &line("Characters without spaces", self.without_spaces)
            + &line("Paragraphs", self.paragraphs)
            + &format!("Reading time: {time}")
    }
}

/// Words are apart by spaces, other than in Chinese and Japanese, where each sign counts as one.
fn words(text: &str) -> usize {
    let sign = |c: &char| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}');
    let pieces = text.split(|c: char| c.is_whitespace() || c == '—');
    let each = pieces.map(|piece| {
        let signs = piece.chars().filter(sign).count();
        let other = piece.chars().any(|c| c.is_alphanumeric() && !sign(&c));
        signs + usize::from(other)
    });
    each.sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;

    #[test]
    fn words_are_counted_as_people_do() {
        for (text, count) in [
            ("", 0),
            ("It's a well-known fact, isn't it?", 6),
            ("one – two — three—four & 5.5", 5),
            ("我喜欢 Rust 语言", 6),
            ("안녕 세상", 2),
        ] {
            assert_eq!(words(text), count, "{text}");
        }
    }

    #[test]
    fn a_page_is_counted_by_what_can_be_read_on_it() {
        let source = "# One two\n\nA **bold** b👩‍👩‍👧\n\n- [ ] do it\n\n| a | b |\n| --- | --- |\n| c d | |\n\n\
            ```dataview\nLIST\n```\n\n```\nlet x\n```\n\n$$\nx^2\n$$\n\n---\n";
        let all = Statistics::of(&markdown::read(source));
        assert_eq!(
            all,
            Statistics { words: 13, characters: 31, without_spaces: 25, paragraphs: 4 }
        );
        assert_eq!(
            all.in_words(),
            "Words: 13\nCharacters: 31\nCharacters without spaces: 25\nParagraphs: 4\nReading time: less than a minute"
        );
        let long = Statistics { words: 2301, ..all };
        assert!(long.in_words().starts_with("Words: 2,301\n"));
        assert!(long.in_words().ends_with("about 11 minutes"));
    }
}
