//! A page's body is a flat list of blocks; `indent` alone says what is nested in what.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::text::{Color, RichText};

/// Identifies a block while the app runs. It is never written to disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(pub u64);

impl BlockId {
    pub fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub rows: Vec<Vec<RichText>>,
    pub header_row: bool,
    pub header_column: bool,
    /// How wide each column is, in percent of the table. Without any, they are all the same.
    pub widths: Vec<f32>,
}

/// Less of a table than this is too narrow to be written in, in percent.
const NARROWEST: f32 = 5.;

impl Table {
    pub fn new(rows: usize, columns: usize) -> Self {
        Self {
            rows: vec![vec![RichText::new(); columns.max(1)]; rows.max(1)],
            header_row: true,
            header_column: false,
            widths: Vec::new(),
        }
    }

    pub fn columns(&self) -> usize {
        self.rows.first().map_or(0, Vec::len)
    }

    /// The share of the table that a column has, in percent.
    pub fn width(&self, column: usize) -> f32 {
        let even = 100. / self.columns().max(1) as f32;
        self.widths.get(column).copied().unwrap_or(even)
    }

    /// Has the edge after a column `share` percent of the table further right than it was with `before`,
    /// which the column after it gives up.
    pub fn move_edge(&mut self, before: &Table, column: usize, share: f32) {
        let columns = before.columns();
        if column + 1 >= columns || self.columns() != columns {
            return;
        }
        let mut widths: Vec<f32> = (0..columns).map(|column| before.width(column)).collect();
        let both = widths[column] + widths[column + 1];
        let least = NARROWEST.min(both / 2.);
        let own = (widths[column] + share).clamp(least, both - least);
        (widths[column], widths[column + 1]) = (own, both - own);
        self.widths = widths
            .into_iter()
            .map(|width| (width * 10.).round() / 10.)
            .collect();
    }

    pub fn insert_column(&mut self, at: usize) {
        let at = at.min(self.columns());
        if !self.widths.is_empty() {
            // It is as wide as one is on average, for which the others make room.
            let count = self.widths.len() as f32;
            self.widths
                .iter_mut()
                .for_each(|width| *width *= count / (count + 1.));
            self.widths.insert(at, 100. / (count + 1.));
            self.round_widths();
        }
        for cells in &mut self.rows {
            cells.insert(at, RichText::new());
        }
    }

    pub fn remove_column(&mut self, at: usize) {
        if self.columns() < 2 || at >= self.columns() {
            return;
        }
        if !self.widths.is_empty() {
            self.widths.remove(at);
            let all: f32 = self.widths.iter().sum();
            self.widths
                .iter_mut()
                .for_each(|width| *width *= 100. / all.max(1.));
            self.round_widths();
        }
        for cells in &mut self.rows {
            cells.remove(at);
        }
    }

    fn round_widths(&mut self) {
        self.widths
            .iter_mut()
            .for_each(|width| *width = (*width * 10.).round() / 10.);
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum BlockKind {
    #[default]
    Paragraph,
    /// Level 1 to 3; deeper ones come only from other apps. `toggle` is `Some(open)` for a heading that folds.
    Heading {
        level: u8,
        toggle: Option<bool>,
    },
    Bullet,
    Numbered,
    Todo {
        checked: bool,
    },
    Toggle {
        open: bool,
    },
    Quote,
    /// `icon` is an emoji, or the name of the kind for one made in Obsidian that says more than
    /// an emoji can; see [`crate::markdown::callout_icon`].
    Callout {
        icon: String,
    },
    Code {
        language: String,
    },
    Equation,
    Divider,
    /// The block's text is the caption. `width` is a fraction of the page.
    Image {
        source: String,
        width: Option<f32>,
    },
    /// The block's text is the name shown.
    File {
        source: String,
    },
    /// The block's text is the title.
    Bookmark {
        url: String,
        description: String,
    },
    Table(Table),
    /// A page nested in this one; the block's text is the title it last had.
    Page {
        id: String,
    },
    /// A database shown in place, in the view named, or its first.
    Database {
        id: String,
        view: Option<String>,
    },
    Contents,
    /// Its children are `Column`s, one level deeper.
    Columns,
    /// A share of the width, relative to its siblings.
    Column {
        share: f32,
    },
}

impl BlockKind {
    /// Whether the block's own text can be edited in place.
    pub fn has_text(&self) -> bool {
        !matches!(
            self,
            Self::Divider
                | Self::Table(_)
                | Self::Page { .. }
                | Self::Database { .. }
                | Self::Contents
                | Self::Columns
                | Self::Column { .. }
        )
    }

    /// A block that is only there to place others.
    pub fn is_layout(&self) -> bool {
        matches!(self, Self::Columns | Self::Column { .. })
    }

    /// Whether Return at the end starts another block of the same kind.
    pub fn continues(&self) -> bool {
        matches!(
            self,
            Self::Bullet | Self::Numbered | Self::Todo { .. } | Self::Toggle { .. }
        )
    }

    pub fn is_list(&self) -> bool {
        self.continues()
    }

    /// Text shown exactly as typed, without styles.
    pub fn is_verbatim(&self) -> bool {
        matches!(self, Self::Code { .. } | Self::Equation)
    }

    /// `Some(open)` for the kinds that fold.
    pub fn fold(&self) -> Option<bool> {
        match self {
            Self::Toggle { open } => Some(*open),
            Self::Heading { toggle, .. } => *toggle,
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub id: BlockId,
    pub kind: BlockKind,
    pub text: RichText,
    pub indent: usize,
    pub color: Option<Color>,
    pub background: Option<Color>,
}

impl Default for Block {
    fn default() -> Self {
        Self::new(BlockKind::Paragraph, RichText::new())
    }
}

impl Block {
    pub fn new(kind: BlockKind, text: impl Into<RichText>) -> Self {
        Self {
            id: BlockId::fresh(),
            kind,
            text: text.into(),
            indent: 0,
            color: None,
            background: None,
        }
    }

    pub fn paragraph(text: impl Into<RichText>) -> Self {
        Self::new(BlockKind::Paragraph, text)
    }

    pub fn indented(mut self, indent: usize) -> Self {
        self.indent = indent;
        self
    }

    fn is_prose(&self) -> bool {
        self.kind.has_text() && !self.kind.is_verbatim()
    }

    /// Whether its text ends in code or an equation, of which each space counts.
    fn ends_as_typed(&self) -> bool {
        self.text
            .runs()
            .last()
            .is_some_and(|run| run.style.code || run.style.math)
    }

    /// Without the space after the last word of each of its lines.
    pub(crate) fn trimmed(&self) -> Self {
        let text = self.text.as_str();
        let end = text
            .trim_end_matches(|c: char| c.is_whitespace() && c != '\n')
            .len();
        let mut block = self.clone();
        if end < text.len() && self.is_prose() && !self.ends_as_typed() {
            block.text = self.text.slice(0..end);
        }
        if self.is_prose() && text.contains(" \n") {
            let whole = std::mem::take(&mut block.text);
            for (range, style) in whole.ranges() {
                let mut run = whole.as_str()[range.clone()].to_owned();
                if !style.code && !style.math {
                    while run.contains(" \n") {
                        run = run.replace(" \n", "\n");
                    }
                    if whole.as_str()[range.end..].starts_with('\n') {
                        run.truncate(run.trim_end_matches(' ').len());
                    }
                }
                block.text.push_str(&run, style.clone());
            }
        }
        block
    }

    /// Equal but for the running id.
    pub fn same_as(&self, other: &Block) -> bool {
        self.kind == other.kind
            && self.text == other.text
            && self.indent == other.indent
            && self.color == other.color
            && self.background == other.background
    }
}

/// The block at `index` with everything nested in it.
pub fn subtree(blocks: &[Block], index: usize) -> Range<usize> {
    let indent = blocks[index].indent;
    let end = blocks[index + 1..]
        .iter()
        .position(|block| block.indent <= indent)
        .map_or(blocks.len(), |offset| index + 1 + offset);
    index..end
}

pub fn parent(blocks: &[Block], index: usize) -> Option<usize> {
    let indent = blocks[index].indent;
    blocks[..index]
        .iter()
        .rposition(|block| block.indent < indent)
}

/// The number shown beside a numbered block, counted from the start of its list.
pub fn ordinal(blocks: &[Block], index: usize) -> usize {
    let indent = blocks[index].indent;
    1 + blocks[..index]
        .iter()
        .rev()
        .take_while(|block| {
            block.indent > indent || (block.indent == indent && block.kind == BlockKind::Numbered)
        })
        .filter(|block| block.indent == indent)
        .count()
}

/// Whether each block is on show, given the folds above it.
pub fn visible(blocks: &[Block]) -> Vec<bool> {
    let mut hidden_below: Option<usize> = None;
    blocks
        .iter()
        .map(|block| {
            if hidden_below.is_some_and(|indent| block.indent > indent) {
                return false;
            }
            hidden_below = (block.kind.fold() == Some(false)).then_some(block.indent);
            true
        })
        .collect()
}

/// The blocks as a file is to have them. The empty lines at the end are only where someone was about
/// to write, and nobody sees the space after the last word of a text, for which other apps would show
/// `&#32;`.
pub fn written(blocks: &[Block]) -> Vec<Block> {
    let mut blocks: Vec<Block> = blocks.iter().map(Block::trimmed).collect();
    while let Some(last) = blocks.last_mut() {
        let text = last.text.as_str();
        let end = text.trim_end().len();
        if last.is_prose() && end < text.len() && !last.ends_as_typed() {
            last.text = last.text.slice(0..end);
        }
        let blank = last.kind == BlockKind::Paragraph
            && last.text.is_empty()
            && last.color.is_none()
            && last.background.is_none();
        // A column has to hold something.
        let alone = blocks
            .iter()
            .rev()
            .nth(1)
            .is_some_and(|above| above.kind.is_layout());
        if !blank || alone {
            break;
        }
        blocks.pop();
    }
    blocks
}

/// Makes any list a valid one. No block is more than one level deeper than the one before it;
/// column lists hold only columns, two or more, and every column is in one and holds something.
pub fn normalize(blocks: &mut Vec<Block>) {
    let mut limit = 0;
    for block in blocks.iter_mut() {
        block.indent = block.indent.min(limit);
        limit = block.indent + 1;
    }
    if blocks.iter().any(|block| block.kind.is_layout()) {
        // Each step removes a block or puts a stray one in a column, so this ends.
        while repair_columns(blocks) {}
    }
}

fn repair_columns(blocks: &mut Vec<Block>) -> bool {
    let is_column = |block: &Block| matches!(block.kind, BlockKind::Column { .. });
    for index in 0..blocks.len() {
        let own = subtree(blocks, index);
        if is_column(&blocks[index]) {
            let placed = parent(blocks, index)
                .is_some_and(|parent| blocks[parent].kind == BlockKind::Columns);
            if own.len() == 1 || !placed {
                blocks[own].iter_mut().for_each(|block| {
                    block.indent = block.indent.saturating_sub(1);
                });
                blocks.remove(index);
                return true;
            }
        } else if blocks[index].kind == BlockKind::Columns {
            let inner = blocks[index].indent + 1;
            let children: Vec<usize> = own
                .clone()
                .filter(|&child| blocks[child].indent == inner)
                .collect();
            if let Some(&stray) = children.iter().find(|&&child| !is_column(&blocks[child])) {
                for block in subtree(blocks, stray) {
                    blocks[block].indent += 1;
                }
                let column = Block::new(BlockKind::Column { share: 1. }, "");
                blocks.insert(stray, column.indented(inner));
                return true;
            }
            match children.as_slice() {
                [] => {
                    blocks.remove(index);
                    return true;
                }
                // One column alone is only a page.
                [only] => {
                    for block in own {
                        blocks[block].indent = blocks[block].indent.saturating_sub(2);
                    }
                    blocks.remove(*only);
                    blocks.remove(index);
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_share_the_width_of_their_table() {
        let mut table = Table::new(1, 4);
        assert_eq!(table.width(3), 25.);
        let before = table.clone();
        table.move_edge(&before, 0, 10.);
        assert_eq!(table.widths, [35., 15., 25., 25.]);
        table.move_edge(&before, 0, 90.);
        assert_eq!(table.widths, [45., 5., 25., 25.]);
        // The last one ends where the table does.
        table.move_edge(&before, 3, 10.);
        assert_eq!(table.widths, [45., 5., 25., 25.]);
        table.insert_column(1);
        assert_eq!(table.widths, [36., 20., 4., 20., 20.]);
        table.remove_column(1);
        assert_eq!(
            (table.columns(), &table.widths[..]),
            (4, &[45., 5., 25., 25.][..])
        );
        for _ in 0..5 {
            table.remove_column(0);
        }
        assert_eq!((table.columns(), &table.widths[..]), (1, &[100.][..]));
    }

    fn numbered(indent: usize) -> Block {
        Block::new(BlockKind::Numbered, "").indented(indent)
    }

    #[test]
    fn subtree_stops_at_the_next_sibling() {
        let blocks: Vec<_> = [0, 1, 2, 1, 0]
            .into_iter()
            .map(|indent| Block::default().indented(indent))
            .collect();
        assert_eq!(subtree(&blocks, 0), 0..4);
        assert_eq!(subtree(&blocks, 1), 1..3);
        assert_eq!(subtree(&blocks, 4), 4..5);
        assert_eq!(parent(&blocks, 3), Some(0));
        assert_eq!(parent(&blocks, 4), None);
    }

    #[test]
    fn numbering_skips_nested_items_and_restarts_after_a_break() {
        let blocks = vec![
            numbered(0),
            numbered(1),
            numbered(1),
            numbered(0),
            Block::paragraph("break"),
            numbered(0),
        ];
        let numbers: Vec<_> = [0, 1, 2, 3, 5].map(|index| ordinal(&blocks, index)).into();
        assert_eq!(numbers, [1, 1, 2, 2, 1]);
    }

    #[test]
    fn a_closed_toggle_hides_all_it_holds() {
        let toggle = |open, indent| Block::new(BlockKind::Toggle { open }, "").indented(indent);
        let blocks = vec![
            toggle(false, 0),
            toggle(true, 1),
            Block::default().indented(2),
            Block::default(),
            toggle(true, 0),
            Block::default().indented(1),
        ];
        assert_eq!(visible(&blocks), [true, false, false, true, true, true]);
    }

    #[test]
    fn normalizing_closes_gaps_in_nesting() {
        let mut blocks: Vec<_> = [2, 3, 0, 4]
            .into_iter()
            .map(|indent| Block::default().indented(indent))
            .collect();
        normalize(&mut blocks);
        let indents: Vec<_> = blocks.iter().map(|block| block.indent).collect();
        assert_eq!(indents, [0, 1, 0, 1]);
    }

    #[test]
    fn normalizing_mends_columns() {
        let column = |indent| Block::new(BlockKind::Column { share: 1. }, "").indented(indent);
        let text = |text: &str, indent| Block::paragraph(text).indented(indent);
        let mended = |mut blocks: Vec<Block>| -> Vec<(usize, String)> {
            normalize(&mut blocks);
            let show = |block: &Block| match &block.kind {
                BlockKind::Columns => "columns".to_owned(),
                BlockKind::Column { .. } => "column".to_owned(),
                _ => block.text.as_str().to_owned(),
            };
            blocks
                .iter()
                .map(|block| (block.indent, show(block)))
                .collect()
        };
        let columns = || Block::new(BlockKind::Columns, "");
        let row = |indent: usize, text: &str| (indent, text.to_owned());
        assert_eq!(mended(vec![columns()]), []);
        assert_eq!(mended(vec![columns(), column(1), column(1)]), []);
        assert_eq!(mended(vec![column(0), text("a", 1)]), [row(0, "a")]);
        assert_eq!(
            mended(vec![
                columns(),
                column(1),
                text("a", 2),
                text("b", 3),
                column(1)
            ]),
            [row(0, "a"), row(1, "b")]
        );
        assert_eq!(
            mended(vec![columns(), text("a", 1), column(1), text("b", 2)]),
            [
                row(0, "columns"),
                row(1, "column"),
                row(2, "a"),
                row(1, "column"),
                row(2, "b")
            ]
        );
    }
}
