//! Editing a cell of a table. It is one text and never more than that, as Markdown has no blocks within
//! tables: its lines can still be items of a list, by what they start with.

use std::ops::Range;

use super::{Change, Document, Pos, Selection};
use crate::block::{Block, BlockKind};
use crate::markdown;
use crate::text::{RichText, Style};

const BULLET: &str = "• ";
const OPEN: &str = "☐ ";
const DONE: &str = "☑ ";

/// What a line starts with if it is an item of a list.
fn item_mark(line: &str) -> Option<&str> {
    if let Some(mark) = [BULLET, OPEN, DONE]
        .into_iter()
        .find(|mark| line.starts_with(mark))
    {
        return Some(mark);
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    ((1..=4).contains(&digits) && line[digits..].starts_with(". ")).then(|| &line[..digits + 2])
}

/// What the item after one with this mark starts with.
fn next_mark(mark: &str) -> String {
    match mark
        .strip_suffix(". ")
        .and_then(|number| number.parse::<u32>().ok())
    {
        Some(number) => format!("{}. ", number + 1),
        None if mark == DONE => OPEN.to_owned(),
        None => mark.to_owned(),
    }
}

/// The mark of the first item of such a list; none for what is no list in a cell.
fn mark_of(kind: &BlockKind) -> Option<&'static str> {
    match kind {
        BlockKind::Bullet => Some(BULLET),
        BlockKind::Numbered => Some("1. "),
        BlockKind::Todo { checked: false } => Some(OPEN),
        BlockKind::Todo { checked: true } => Some(DONE),
        _ => None,
    }
}

/// The text with the box at `at` ticked, or no longer ticked, if there is one at the start of a line.
/// Where that is comes first.
pub fn ticked(text: &RichText, at: usize) -> Option<(Range<usize>, RichText)> {
    let source = text.as_str();
    let start = source.get(..at)?.rfind('\n').map_or(0, |end| end + 1);
    let mark = item_mark(&source[start..]).filter(|mark| at < start + mark.len())?;
    let other = match mark {
        OPEN => DONE,
        DONE => OPEN,
        _ => return None,
    };
    let mut text = text.clone();
    let mark = mark.to_owned();
    text.replace(start..start + mark.len(), other);
    Some((start..start + mark.trim_end().len(), text))
}

/// Blocks as the one text that a cell can hold.
fn flat(blocks: &[Block]) -> RichText {
    let mut out = RichText::new();
    let mut number = 0;
    for block in blocks {
        let mark = mark_of(&block.kind).unwrap_or_default();
        number = if block.kind == BlockKind::Numbered {
            number + 1
        } else {
            0
        };
        let mark = if number > 0 {
            format!("{number}. ")
        } else {
            mark.to_owned()
        };
        let lines = match &block.kind {
            BlockKind::Table(table) => table
                .rows
                .iter()
                .map(|cells| {
                    let mut line = RichText::new();
                    for cell in cells.iter().filter(|cell| !cell.is_empty()) {
                        if !line.is_empty() {
                            line.push_str(" ", Style::default());
                        }
                        line.push(cell);
                    }
                    line
                })
                .collect(),
            kind if kind.is_layout() => Vec::new(),
            _ => vec![block.text.clone()],
        };
        for line in lines
            .iter()
            .filter(|line| !line.is_empty() || !mark.is_empty())
        {
            if !out.is_empty() {
                out.push_str("\n", Style::default());
            }
            out.push_str(&mark, Style::default());
            out.push(line);
        }
    }
    out
}

impl Document {
    /// The text of a cell, to be edited by itself.
    pub fn cell(text: RichText) -> Self {
        let mut document = Self::new(vec![Block::paragraph(text)]);
        document.is_cell = true;
        document
    }

    pub fn is_cell(&self) -> bool {
        self.is_cell
    }

    /// Whether this makes something of a cell or of a line in it.
    pub fn fits_in_cell(kind: &BlockKind) -> bool {
        *kind == BlockKind::Paragraph || mark_of(kind).is_some()
    }

    fn line_start(&self, at: usize) -> usize {
        let text = self.blocks[0].text.as_str();
        text[..at].rfind('\n').map_or(0, |end| end + 1)
    }

    /// The mark of an item that ends where the caret is.
    pub(super) fn mark_before(&self) -> Option<Range<usize>> {
        let at = self.selection.head.at;
        let start = self.line_start(at);
        let mark = item_mark(&self.blocks[0].text.as_str()[start..])?;
        (self.selection.is_caret() && start + mark.len() == at).then_some(start..at)
    }

    /// Makes a list of a line for which its mark was typed. Says whether there was one.
    pub(super) fn finish_item(&mut self) -> bool {
        let at = self.selection.head.at;
        let start = self.line_start(at);
        let mark = match &self.blocks[0].text.as_str()[start..at] {
            "- " | "* " | "+ " => BULLET,
            "[] " | "[ ] " => OPEN,
            "[x] " => DONE,
            _ => return false,
        };
        self.remember(Change::Other);
        self.blocks[0].text.replace(start..at, mark);
        self.selection = Selection::caret(Pos::new(0, start + mark.len()));
        self.settle();
        true
    }

    /// Goes on in a new line, which is another item within a list. An empty item ends it.
    pub(super) fn break_cell(&mut self) {
        if let Some(mark) = self.mark_before()
            && self.blocks[0].text.as_str()[mark.end..]
                .chars()
                .next()
                .is_none_or(|next| next == '\n')
        {
            self.remember(Change::Other);
            self.blocks[0].text.replace(mark.clone(), "");
            self.selection = Selection::caret(Pos::new(0, mark.start));
            return self.settle();
        }
        let at = self.selection.start().at;
        let start = self.line_start(at);
        let mark = item_mark(&self.blocks[0].text.as_str()[start..at]).map(next_mark);
        self.insert_plain(&format!("\n{}", mark.unwrap_or_default()));
    }

    /// Makes the lines that are selected a list, or plain text again if they are one of that kind.
    pub(super) fn turn_lines(&mut self, kind: &BlockKind) {
        if !Self::fits_in_cell(kind) {
            return;
        }
        let (from, to) = (
            self.line_start(self.selection.start().at),
            self.selection.end().at,
        );
        let text = self.blocks[0].text.as_str();
        let mut starts = vec![from];
        starts.extend(
            text[from..to]
                .match_indices('\n')
                .map(|(at, _)| from + at + 1),
        );
        let old: Vec<_> = starts
            .iter()
            .map(|&start| item_mark(&text[start..]).unwrap_or_default().to_owned())
            .collect();
        let wanted = mark_of(kind);
        let is_wanted = |mark: &String| match kind {
            BlockKind::Numbered => mark.ends_with(". "),
            _ => Some(mark.as_str()) == wanted,
        };
        let wanted = wanted.filter(|_| !old.iter().all(is_wanted));
        self.remember(Change::Other);
        let mut next = wanted.map(str::to_owned);
        let (mut anchor, mut head, mut moved) =
            (self.selection.anchor.at, self.selection.head.at, 0_isize);
        for (start, old) in starts.into_iter().zip(old) {
            let new = next.clone().unwrap_or_default();
            next = next.map(|mark| next_mark(&mark));
            let start = start.saturating_add_signed(moved);
            self.blocks[0].text.replace(start..start + old.len(), &new);
            for at in [&mut anchor, &mut head] {
                if *at >= start {
                    // Within the old mark, it goes to the end of the new one.
                    let past = at.saturating_sub(start + old.len());
                    *at = start + new.len() + past;
                }
            }
            moved += new.len() as isize - old.len() as isize;
        }
        self.selection = Selection {
            anchor: Pos::new(0, anchor),
            head: Pos::new(0, head),
        };
        self.settle();
    }

    pub(super) fn paste_in_cell(&mut self, source: &str) {
        let text = flat(&markdown::read(source.trim_end_matches('\n')));
        self.remember(Change::Other);
        if !self.selection.is_caret() {
            self.remove_selected();
        }
        let at = self.selection.head.at;
        self.blocks[0].text.replace_with(at..at, &text);
        self.selection = Selection::caret(Pos::new(0, at + text.len()));
        self.pending = None;
        self.settle();
    }
}

#[cfg(test)]
mod tests {
    use super::super::Unit;
    use super::*;

    fn typed(cell: &mut Document, text: &str) {
        for c in text.chars() {
            cell.insert(&c.to_string());
        }
    }

    fn text(cell: &Document) -> &str {
        cell.blocks()[0].text.as_str()
    }

    #[test]
    fn a_cell_stays_one_text_whatever_is_done_to_it() {
        let mut cell = Document::cell("one".into());
        cell.select_all();
        cell.enter();
        cell.insert_blocks(vec![Block::new(BlockKind::Divider, "")]);
        cell.turn_into(BlockKind::Heading {
            level: 1,
            toggle: None,
        });
        cell.duplicate();
        cell.delete_blocks();
        cell.indent(true);
        cell.start_below();
        cell.pick(0, 0);
        cell.paste("# A\n\n---\n\n| b | c |\n| --- | --- |\n| d | e |\n\n- f\n- **g**");
        typed(&mut cell, "\n# ---```");
        cell.set_apart();
        assert_eq!(cell.blocks().len(), 1);
        assert_eq!(cell.blocks()[0].kind, BlockKind::Paragraph);
        assert!(
            text(&cell).contains("A\nb c\nd e\n• f\n• g"),
            "{}",
            text(&cell)
        );
    }

    #[test]
    fn marks_and_styles_work_in_cells() {
        let mut cell = Document::cell(RichText::new());
        typed(&mut cell, "a **b** ");
        assert_eq!(markdown::write_inline(&cell.blocks()[0].text), "a **b** ");
        cell.select_all();
        cell.toggle_style(|style| &mut style.italic);
        assert!(cell.has_style(|style| &mut style.italic));
    }

    #[test]
    fn lines_of_a_cell_can_be_a_list() {
        let mut cell = Document::cell(RichText::new());
        typed(&mut cell, "- one");
        assert_eq!(text(&cell), "• one");
        cell.enter();
        typed(&mut cell, "two");
        cell.enter();
        cell.enter();
        typed(&mut cell, "end");
        assert_eq!(text(&cell), "• one\n• two\nend");
        cell.select_all();
        cell.turn_into(BlockKind::Numbered);
        assert_eq!(text(&cell), "1. one\n2. two\n3. end");
        cell.place(Pos::new(0, usize::MAX), false);
        cell.break_line();
        assert!(text(&cell).ends_with("3. end\n4. "));
        cell.erase(Unit::Character, false);
        assert!(text(&cell).ends_with("3. end\n"));
        cell.select_all();
        cell.turn_into(BlockKind::Todo { checked: false });
        assert_eq!(text(&cell), "☐ one\n☐ two\n☐ end\n☐ ");
        cell.turn_into(BlockKind::Todo { checked: false });
        assert_eq!(text(&cell), "one\ntwo\nend\n");
        while cell.undo() {}
        assert_eq!(text(&cell), "");
    }

    #[test]
    fn boxes_are_ticked_where_they_are() {
        let list: RichText = "☐ one\n☑ two ☐ ".into();
        let after = |at: usize| ticked(&list, at).map(|(_, text)| text.as_str().to_owned());
        assert_eq!(after(0).as_deref(), Some("☑ one\n☑ two ☐ "));
        assert_eq!(after("☐ one\n".len()).as_deref(), Some("☐ one\n☐ two ☐ "));
        assert_eq!(after("☐ on".len()), None);
        assert_eq!(after("☐ one\n☑ two ".len()), None);
        assert_eq!(ticked(&"• a".into(), 0), None);
    }
}
