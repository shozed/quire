//! Editing a page: a caret or selection over its blocks, what each key does to them, and undo.

use std::ops::Range;
use std::time::{Duration, Instant};

use unicode_segmentation::UnicodeSegmentation;

use crate::block::{Block, BlockId, BlockKind, normalize, parent, subtree, visible};
use crate::markdown;
use crate::marks::{self, Mark, Role};
use crate::text::{Color, RichText, Style};

mod cell;

pub use cell::ticked;

/// Typing within this long of the last change is undone along with it.
const PAUSE: Duration = Duration::from_millis(900);
const HISTORY: usize = 200;

/// A place in the text: a block by its index, and a byte offset in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub block: usize,
    pub at: usize,
}

impl Pos {
    pub fn new(block: usize, at: usize) -> Self {
        Self { block, at }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Pos,
    /// The end that moves.
    pub head: Pos,
}

impl Selection {
    pub fn caret(pos: Pos) -> Self {
        Self {
            anchor: pos,
            head: pos,
        }
    }

    pub fn is_caret(self) -> bool {
        self.anchor == self.head
    }

    pub fn start(self) -> Pos {
        self.anchor.min(self.head)
    }

    pub fn end(self) -> Pos {
        self.anchor.max(self.head)
    }
}

/// A place with the words looked for: in the text of a block, or in a cell of a table by row and column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub block: usize,
    pub cell: Option<(usize, usize)>,
    pub range: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Character,
    Word,
    /// To the edge of the block.
    Block,
}

/// Whole blocks that are selected, from one to another. It counts for as long as the selection is the one
/// that came with it.
#[derive(Clone, Copy)]
struct Picked {
    anchor: BlockId,
    head: BlockId,
    selection: Selection,
}

#[derive(Clone)]
struct Moment {
    blocks: Vec<Block>,
    selection: Selection,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Typing(BlockId),
    Erasing(BlockId),
    Other,
}

pub struct Document {
    blocks: Vec<Block>,
    pub selection: Selection,
    picked: Option<Picked>,
    /// A style chosen with nothing selected, for what is typed next.
    pending: Option<Style>,
    undo: Vec<Moment>,
    redo: Vec<Moment>,
    last: Option<(Change, Instant)>,
    /// Goes up with every change, so that a view can tell whether to save.
    revision: u64,
    /// Whether it is the text of a cell, which can hold no blocks.
    is_cell: bool,
}

impl Document {
    pub fn new(mut blocks: Vec<Block>) -> Self {
        if blocks.is_empty() {
            blocks.push(Block::default());
        }
        normalize(&mut blocks);
        Self {
            blocks,
            selection: Selection::default(),
            picked: None,
            pending: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last: None,
            revision: 0,
            is_cell: false,
        }
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn index_of(&self, id: BlockId) -> Option<usize> {
        self.blocks.iter().position(|block| block.id == id)
    }

    // ------------------------------------------------------------ history

    fn remember(&mut self, change: Change) {
        let now = Instant::now();
        let joins = change != Change::Other
            && self
                .last
                .is_some_and(|(last, when)| last == change && now - when < PAUSE);
        if !joins {
            self.undo.push(Moment {
                blocks: self.blocks.clone(),
                selection: self.selection,
            });
            if self.undo.len() > HISTORY {
                self.undo.remove(0);
            }
        }
        self.last = Some((change, now));
        self.redo.clear();
        self.revision += 1;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        self.step(false)
    }

    pub fn redo(&mut self) -> bool {
        self.step(true)
    }

    fn step(&mut self, forward: bool) -> bool {
        let (from, to) = if forward {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(moment) = from.pop() else {
            return false;
        };
        to.push(Moment {
            blocks: std::mem::replace(&mut self.blocks, moment.blocks),
            selection: self.selection,
        });
        self.selection = moment.selection;
        self.picked = None;
        self.pending = None;
        self.last = None;
        self.revision += 1;
        true
    }

    /// Any change to one block that has no operation of its own, such as to a table's cells.
    pub fn change_block(&mut self, id: BlockId, change: impl FnOnce(&mut Block)) {
        if let Some(index) = self.index_of(id) {
            self.remember(Change::Typing(id));
            change(&mut self.blocks[index]);
            self.settle();
        }
    }

    /// Folding is not an edit to undo, but is saved like one.
    pub fn set_open(&mut self, index: usize, open: bool) {
        match &mut self.blocks[index].kind {
            BlockKind::Toggle { open: slot } => *slot = open,
            BlockKind::Heading {
                toggle: Some(slot), ..
            } => *slot = open,
            _ => return,
        }
        self.revision += 1;
        if !open && subtree(&self.blocks, index).contains(&self.selection.head.block) {
            self.selection = Selection::caret(Pos::new(index, self.blocks[index].text.len()));
        }
    }

    /// Repairs whatever an operation may have left invalid.
    fn settle(&mut self) {
        if self.blocks.is_empty() {
            self.blocks.push(Block::default());
        }
        let last = self.blocks.len() - 1;
        let Selection { anchor, head } = self.selection;
        let held = [anchor, head].map(|pos| {
            let block = pos.block.min(last);
            (self.blocks[block].id, Pos { block, ..pos })
        });
        normalize(&mut self.blocks);
        if self.blocks.is_empty() {
            self.blocks.push(Block::default());
        }
        let [anchor, head] = held.map(|(id, pos)| {
            let last = self.blocks.len() - 1;
            let mut block = self.index_of(id).unwrap_or(pos.block.min(last));
            // A caret has no business in a block that only places others.
            while self.blocks[block].kind.is_layout() && block < last {
                block += 1;
            }
            let text = self.blocks[block].text.as_str();
            let mut at = pos.at.min(text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            Pos { block, at }
        });
        self.selection = Selection { anchor, head };
    }

    // ------------------------------------------------------------ moving

    pub fn place(&mut self, pos: Pos, extend: bool) {
        self.selection.head = pos;
        if !extend {
            self.selection.anchor = pos;
        }
        self.picked = None;
        self.pending = None;
        self.last = None;
        self.settle();
    }

    fn neighbour(&self, block: usize, forward: bool) -> Option<usize> {
        let shown = visible(&self.blocks);
        let stops = |&index: &usize| shown[index] && !self.blocks[index].kind.is_layout();
        if forward {
            (block + 1..self.blocks.len()).find(stops)
        } else {
            (0..block).rev().find(stops)
        }
    }

    pub fn step_from(&self, pos: Pos, unit: Unit, forward: bool) -> Pos {
        let text = self.blocks[pos.block].text.as_str();
        let at = match (unit, forward) {
            (Unit::Block, true) => return Pos::new(pos.block, text.len()),
            (Unit::Block, false) => return Pos::new(pos.block, 0),
            (Unit::Character, true) => text[pos.at..]
                .graphemes(true)
                .next()
                .map(|grapheme| pos.at + grapheme.len()),
            (Unit::Character, false) => text[..pos.at]
                .graphemes(true)
                .next_back()
                .map(|grapheme| pos.at - grapheme.len()),
            (Unit::Word, true) => (pos.at < text.len()).then(|| {
                text.unicode_word_indices()
                    .map(|(start, word)| start + word.len())
                    .find(|&end| end > pos.at)
                    .unwrap_or(text.len())
            }),
            (Unit::Word, false) => (pos.at > 0).then(|| {
                text.unicode_word_indices()
                    .map(|(start, _)| start)
                    .take_while(|&start| start < pos.at)
                    .last()
                    .unwrap_or(0)
            }),
        };
        match (at, self.neighbour(pos.block, forward)) {
            (Some(at), _) => Pos { at, ..pos },
            (None, None) => pos,
            (None, Some(block)) if forward => Pos::new(block, 0),
            (None, Some(block)) => Pos::new(block, self.blocks[block].text.len()),
        }
    }

    pub fn go(&mut self, unit: Unit, forward: bool, extend: bool) {
        let selection = self.selection;
        let steps = !extend && selection.is_caret();
        if steps && unit == Unit::Character && self.step_over_mark(forward) {
            return;
        }
        // An arrow with something selected goes to that end of it.
        let to = if !extend && !selection.is_caret() && unit == Unit::Character {
            if forward {
                selection.end()
            } else {
                selection.start()
            }
        } else {
            self.step_from(selection.head, unit, forward)
        };
        self.place(to, extend);
        // Whoever comes from the right has yet to pass the marks there; the edges of a line are
        // outside all of them.
        if steps && (unit == Unit::Block || (unit == Unit::Character && !forward)) {
            let marks = self.marks_at_caret();
            let first = headings(&marks);
            if marks.len() > first {
                let outside = unit == Unit::Block && !forward;
                self.pass(&marks, if outside { first } else { marks.len() });
            }
        }
    }

    // ------------------------------------------------------------ marks

    /// The Markdown marks to show: those around what the caret is in, or a selection in one block.
    pub fn marks(&self) -> Vec<Mark> {
        let (start, end) = (self.selection.start(), self.selection.end());
        if start.block != end.block {
            return Vec::new();
        }
        marks::around(&self.blocks[start.block], start.at..=end.at)
    }

    fn marks_at_caret(&self) -> Vec<Mark> {
        let at = self.selection.head.at;
        self.marks()
            .into_iter()
            .filter(|mark| mark.at == at)
            .collect()
    }

    /// The style of what is typed after so many of the marks at the caret.
    fn style_past(&self, marks: &[Mark], count: usize) -> Style {
        let Pos { block, at } = self.selection.head;
        let mut style = self.blocks[block].text.typing_style(at);
        if at == 0 {
            // It is that of what comes next, which is in all of them.
            for mark in marks {
                if let Role::Opens(kind) = mark.role {
                    *kind.flag(&mut style) = false;
                }
            }
        }
        marks[..count].iter().for_each(|mark| mark.pass(&mut style));
        style
    }

    /// How many of the marks where the caret is come before it. What is typed there is in the
    /// style of just that place, so the one says the other.
    pub fn marks_passed(&self) -> usize {
        self.passed(&self.marks_at_caret())
    }

    fn passed(&self, marks: &[Mark]) -> usize {
        let first = headings(marks);
        let typing = self.typing_style();
        let same = |style: Style| {
            marks.iter().all(|mark| match mark.role {
                Role::Heading(_) => true,
                Role::Opens(kind) | Role::Closes(kind) => kind.is_on(&style) == kind.is_on(&typing),
            })
        };
        (first..=marks.len())
            .find(|&count| same(self.style_past(marks, count)))
            .unwrap_or(first)
    }

    fn pass(&mut self, marks: &[Mark], count: usize) {
        self.pending = Some(self.style_past(marks, count));
        self.last = None;
    }

    /// Moves the caret past the mark beside it, if there is one, which is no move in the text.
    fn step_over_mark(&mut self, forward: bool) -> bool {
        let marks = self.marks_at_caret();
        let passed = self.passed(&marks);
        let to = if forward {
            Some(passed + 1).filter(|&to| to <= marks.len())
        } else {
            passed.checked_sub(1).filter(|&to| to >= headings(&marks))
        };
        if let Some(to) = to {
            self.pass(&marks, to);
        }
        to.is_some()
    }

    /// Erases the mark beside the caret, and with it its partner and what the two do.
    fn erase_mark(&mut self, forward: bool) -> bool {
        let Pos { block, at } = self.selection.head;
        // At the start of a line, Backspace is about the line.
        if !forward && at == 0 {
            return false;
        }
        let marks = self.marks_at_caret();
        let passed = self.passed(&marks);
        let mark = if forward {
            Some(passed)
        } else {
            passed.checked_sub(1)
        };
        let Some(Role::Opens(kind) | Role::Closes(kind)) =
            mark.and_then(|mark| marks.get(mark)).map(|mark| mark.role)
        else {
            return false;
        };
        let spans = kind.spans(&self.blocks[block].text);
        let Some(span) = spans
            .into_iter()
            .find(|span| span.start == at || span.end == at)
        else {
            return false;
        };
        let mut style = self.typing_style();
        *kind.flag(&mut style) = false;
        self.remember(Change::Other);
        self.blocks[block]
            .text
            .update(span, |style| *kind.flag(style) = false);
        // The caret stays where it is among the marks that are left.
        self.pending = Some(style);
        true
    }

    pub fn select_word(&mut self, pos: Pos) {
        let text = self.blocks[pos.block].text.as_str();
        let word = text
            .split_word_bound_indices()
            .find(|(start, word)| (*start..start + word.len()).contains(&pos.at))
            .or_else(|| text.split_word_bound_indices().next_back());
        if let Some((start, word)) = word {
            let end = start + word.len();
            self.place(Pos::new(pos.block, start), false);
            self.place(Pos::new(pos.block, end), true);
        }
    }

    pub fn select_block(&mut self, block: usize) {
        self.place(Pos::new(block, 0), false);
        self.place(Pos::new(block, usize::MAX), true);
    }

    /// The text of the block first; with that selected already, the whole page.
    /// Selects whole blocks, from one to another, each with all that is in it.
    pub fn pick(&mut self, anchor: usize, head: usize) {
        if self.is_cell {
            return self.select_block(0);
        }
        let last = self.blocks.len() - 1;
        let (anchor, head) = self.on_a_par(anchor.min(last), head.min(last));
        let ends = [anchor, head].map(|index| self.blocks[index].id);
        let edge = |index: usize, end: bool| match end {
            false => Pos::new(index, 0),
            // What only places others has no text to be at the end of.
            true if self.blocks[index].kind.is_layout() => {
                Pos::new(subtree(&self.blocks, index).end - 1, usize::MAX)
            }
            true => Pos::new(index, usize::MAX),
        };
        let down = anchor <= head;
        let (from, to) = (edge(anchor, !down), edge(head, down));
        self.place(from, false);
        self.place(to, true);
        self.hold(ends);
    }

    /// The blocks that are selected as a whole.
    pub fn picked(&self) -> Option<Range<usize>> {
        let (anchor, head) = self.picked_ends()?;
        Some(self.span(anchor.min(head), anchor.max(head)))
    }

    /// The first and the last of them, in the order they were taken.
    pub fn picked_ends(&self) -> Option<(usize, usize)> {
        let picked = self
            .picked
            .filter(|picked| picked.selection == self.selection)?;
        self.index_of(picked.anchor).zip(self.index_of(picked.head))
    }

    fn hold(&mut self, [anchor, head]: [BlockId; 2]) {
        self.picked = Some(Picked {
            anchor,
            head,
            selection: self.selection,
        });
    }

    /// Where the selection of whole blocks started, or would if it went on from the caret.
    pub fn pick_start(&self) -> usize {
        self.picked_ends()
            .map_or(self.selection.anchor.block, |(anchor, _)| anchor)
    }

    /// Selects one more block above or below, or one less.
    pub fn pick_on(&mut self, down: bool) {
        let Some((anchor, head)) = self.picked_ends() else {
            return;
        };
        let from = if down && head >= anchor {
            subtree(&self.blocks, head).end - 1
        } else {
            head
        };
        if let Some(next) = self.neighbour(from, down) {
            self.pick(anchor, next);
        }
    }

    /// The same two blocks, or what they are in if they are in different columns: these can only be
    /// taken together.
    fn on_a_par(&self, mut one: usize, mut other: usize) -> (usize, usize) {
        let column = |index: usize| {
            std::iter::successors(Some(index), |&up| parent(&self.blocks, up))
                .find(|&up| matches!(self.blocks[up].kind, BlockKind::Column { .. }))
        };
        let around = |column: usize| parent(&self.blocks, column).unwrap_or(column);
        loop {
            match (column(one), column(other)) {
                (a, b) if a == b => return (one, other),
                (Some(a), _) if !subtree(&self.blocks, a).contains(&other) => one = around(a),
                (_, Some(b)) => other = around(b),
                _ => return (one, other),
            }
        }
    }

    /// From one block to another below it, each with all that is in it.
    fn span(&self, first: usize, last: usize) -> Range<usize> {
        let mut end = first;
        while end <= last {
            end = subtree(&self.blocks, end).end;
        }
        first..end
    }

    /// All blocks that move along with one of them: those that are selected with it, or only what is in it.
    pub fn moved_with(&self, block: usize) -> Range<usize> {
        let selected = self.picked().unwrap_or_else(|| {
            let (one, other) =
                self.on_a_par(self.selection.anchor.block, self.selection.head.block);
            self.span(one.min(other), one.max(other))
        });
        if selected.contains(&block) {
            selected
        } else {
            subtree(&self.blocks, block)
        }
    }

    pub fn select_all(&mut self) {
        let block = self.selection.head.block;
        let whole = Selection {
            anchor: Pos::new(block, 0),
            head: Pos::new(block, self.blocks[block].text.len()),
        };
        let done = self.selection.start() == whole.anchor && self.selection.end() == whole.head;
        if done || self.selection.start().block != self.selection.end().block {
            self.place(Pos::default(), false);
            self.place(Pos::new(usize::MAX, usize::MAX), true);
        } else {
            self.selection = whole;
        }
    }

    // ------------------------------------------------------------ typing

    pub fn typing_style(&self) -> Style {
        if let Some(style) = &self.pending {
            return style.clone();
        }
        let start = self.selection.start();
        let text = &self.blocks[start.block].text;
        if self.selection.is_caret() {
            text.typing_style(start.at)
        } else {
            text.style_of(start.at)
                .map(|(_, style)| style.clone())
                .unwrap_or_default()
        }
    }

    /// Types `text`, which may turn a mark just finished, such as `**bold**` or `# `, into style.
    pub fn insert(&mut self, text: &str) {
        let single = !text.contains('\n') && text.graphemes(true).count() == 1;
        self.insert_plain(text);
        if single && !self.blocks[self.selection.head.block].kind.is_verbatim() {
            self.finish_mark(text);
            if text == " " {
                self.link_address(text.len());
            }
        }
    }

    /// Shift-Return: goes on in a new line of the same block.
    pub fn break_line(&mut self) {
        self.link_address(0);
        if self.is_cell {
            return self.break_cell();
        }
        self.insert_plain("\n");
    }

    /// Makes a link of a web address that was typed up to `past` bytes before the caret. That is a
    /// step of its own, so that one can have it be only text.
    fn link_address(&mut self, past: usize) {
        let Pos { block, at } = self.selection.head;
        if !self.selection.is_caret() || self.blocks[block].kind.is_verbatim() || at < past {
            return;
        }
        let text = &self.blocks[block].text;
        let Some((range, link)) = address_before(text.as_str(), at - past) else {
            return;
        };
        let plain = |style: &Style| style.link.is_none() && !style.code && !style.math;
        if text.all(range.clone(), plain) {
            self.remember(Change::Other);
            self.blocks[block]
                .text
                .update(range, |style| style.link = Some(link.clone()));
            self.settle();
        }
    }

    /// Types `text` with nothing made of it.
    pub fn insert_plain(&mut self, text: &str) {
        let style = self.typing_style();
        let id = self.blocks[self.selection.start().block].id;
        if self.selection.is_caret() {
            self.remember(Change::Typing(id));
        } else {
            self.remember(Change::Other);
            self.remove_selected();
            // What replaces the selection is undone with it.
            self.last = Some((Change::Typing(id), Instant::now()));
        }
        let mut pos = self.selection.head;
        if !self.blocks[pos.block].kind.has_text() {
            let below = Block::default().indented(self.blocks[pos.block].indent);
            pos = Pos::new(subtree(&self.blocks, pos.block).end, 0);
            self.blocks.insert(pos.block, below);
        }
        let block = &mut self.blocks[pos.block];
        let style = if block.kind.is_verbatim() {
            Style::default()
        } else {
            style
        };
        block
            .text
            .replace_with(pos.at..pos.at, &RichText::styled(text, style));
        self.selection = Selection::caret(Pos::new(pos.block, pos.at + text.len()));
        self.pending = None;
        self.settle();
    }

    /// Replaces part of the block the caret is in, for input methods and completions.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        let block = self.selection.head.block;
        self.selection = Selection {
            anchor: Pos::new(block, range.start),
            head: Pos::new(block, range.end),
        };
        self.settle();
        self.insert_plain(text);
    }

    fn finish_mark(&mut self, typed: &str) {
        let Pos { block, at } = self.selection.head;
        if self.is_cell && typed == " " && self.finish_item() {
            return;
        }
        let before = &self.blocks[block].text.as_str()[..at];
        if !self.is_cell && (self.blocks[block].kind == BlockKind::Paragraph || typed == " ") {
            let kind = match (before, &self.blocks[block].kind) {
                ("---" | "—-", BlockKind::Paragraph) => Some(BlockKind::Divider),
                ("```", BlockKind::Paragraph) => Some(BlockKind::Code {
                    language: String::new(),
                }),
                (mark, kind) if mark.ends_with(' ') => shortcut(mark.trim_end(), kind),
                _ => None,
            };
            if let Some(kind) = kind {
                self.remember(Change::Other);
                self.blocks[block].text.replace(0..at, "");
                self.blocks[block].kind = kind.clone();
                self.selection = Selection::caret(Pos::new(block, 0));
                if kind == BlockKind::Divider {
                    let indent = self.blocks[block].indent;
                    let rest = std::mem::take(&mut self.blocks[block].text);
                    self.blocks
                        .insert(block + 1, Block::paragraph(rest).indented(indent));
                    self.selection = Selection::caret(Pos::new(block + 1, 0));
                }
                self.settle();
                return;
            }
        }
        // Within code nothing is a mark; the character typed takes that style, so ask for it.
        let text = &self.blocks[block].text;
        if at > 0
            && text
                .style_of(at - 1)
                .is_some_and(|(_, style)| style.code || style.math)
        {
            return;
        }
        // An address may have any of the marks in it.
        if address_before(text.as_str(), at).is_some() {
            return;
        }
        if let Some((range, inner)) = finished_mark(text, at) {
            self.remember(Change::Other);
            let length = inner.len();
            let start = range.start;
            let mut after = self.blocks[block].text.typing_style(start);
            after.link = None;
            self.blocks[block].text.replace_with(range, &inner);
            self.selection = Selection::caret(Pos::new(block, start + length));
            // What comes next is not part of it.
            self.pending = Some(after);
            self.settle();
        }
    }

    /// The page that the block with the caret links to, if that is all there is in it.
    pub fn lone_link(&self) -> Option<&str> {
        let Pos { block, at } = self.selection.head;
        let block = &self.blocks[block];
        let text = block.text.as_str();
        let whole = 0..text.trim_end().len();
        if self.is_cell
            || block.kind != BlockKind::Paragraph
            || !self.selection.is_caret()
            || at < whole.end
        {
            return None;
        }
        let link = block.text.style_of(0)?.1.link.as_deref()?;
        let alone = block
            .text
            .all(whole, |style| style.link.as_deref() == Some(link));
        link.strip_prefix("page:")
            .filter(|id| alone && !id.contains('#'))
    }

    /// Makes a block of its own of the link to a page that is alone in its line, and goes on below.
    pub fn set_apart(&mut self) {
        let Some(id) = self.lone_link().map(str::to_owned) else {
            return;
        };
        self.remember(Change::Other);
        let block = &mut self.blocks[self.selection.head.block];
        block.text = block.text.as_str().trim_end().into();
        block.kind = BlockKind::Page { id };
        self.settle();
        self.enter();
    }

    /// Return: splits the block, or steps out of a list from an empty item.
    pub fn enter(&mut self) {
        if self.is_cell {
            return self.break_line();
        }
        // Whole blocks are not replaced by a new line. It goes on in the last of them.
        if self.picked().is_some() {
            return self.place(self.selection.end(), false);
        }
        self.link_address(0);
        self.remember(Change::Other);
        if !self.selection.is_caret() {
            self.remove_selected();
        }
        let Pos { block, at } = self.selection.head;
        let kind = self.blocks[block].kind.clone();
        if kind == BlockKind::Paragraph && self.blocks[block].text.as_str() == "$$" {
            self.blocks[block].kind = BlockKind::Equation;
            self.blocks[block].text = RichText::new();
            self.selection = Selection::caret(Pos::new(block, 0));
            return self.settle();
        }
        // An equation is done with then; what breaks a line within it is Shift-Return.
        if kind == BlockKind::Equation && !self.blocks[block].text.is_empty() {
            let below = Block::default().indented(self.blocks[block].indent);
            self.blocks.insert(block + 1, below);
            self.selection = Selection::caret(Pos::new(block + 1, 0));
            return self.settle();
        }
        if kind.is_verbatim() && kind != BlockKind::Equation {
            self.blocks[block].text.replace(at..at, "\n");
            self.selection = Selection::caret(Pos::new(block, at + 1));
            return self.settle();
        }
        let empty = self.blocks[block].text.is_empty();
        if empty && kind.has_text() && kind != BlockKind::Paragraph {
            if self.blocks[block].indent > 0 && kind.is_list() && self.can_outdent(block) {
                self.shift(block, false);
            } else {
                self.blocks[block].kind = BlockKind::Paragraph;
            }
            return self.settle();
        }
        // So does an empty last line within another block, such as a toggle.
        let last =
            |next: Option<&Block>| next.is_none_or(|next| next.indent < self.blocks[block].indent);
        if empty
            && self.blocks[block].indent > 0
            && last(self.blocks.get(block + 1))
            && self.can_outdent(block)
        {
            self.shift(block, false);
            return self.settle();
        }
        let indent = self.blocks[block].indent;
        if !kind.has_text() {
            let below = subtree(&self.blocks, block).end;
            self.blocks.insert(below, Block::default().indented(indent));
            self.selection = Selection::caret(Pos::new(below, 0));
            return self.settle();
        }
        if at == 0 && !empty {
            // The block moves down whole, keeping its kind and what is in it.
            let above = match &kind {
                BlockKind::Todo { .. } => BlockKind::Todo { checked: false },
                kind if kind.continues() => kind.clone(),
                _ => BlockKind::Paragraph,
            };
            self.blocks
                .insert(block, Block::new(above, "").indented(indent));
            self.selection = Selection::caret(Pos::new(block + 1, 0));
            return self.settle();
        }
        let tail = self.blocks[block].text.split_off(at);
        let mut next = Block::new(
            match &kind {
                BlockKind::Todo { .. } => BlockKind::Todo { checked: false },
                BlockKind::Toggle { .. } => BlockKind::Toggle { open: true },
                kind if kind.continues() => kind.clone(),
                _ => BlockKind::Paragraph,
            },
            tail,
        );
        next.color = self.blocks[block].color.filter(|_| kind.continues());
        next.background = self.blocks[block].background.filter(|_| kind.continues());
        let place = match kind.fold() {
            // An open toggle takes the new line inside it.
            Some(true) => {
                next.kind = BlockKind::Paragraph;
                next.indent = indent + 1;
                block + 1
            }
            // Past what a closed one hides.
            Some(false) => {
                next.indent = indent;
                subtree(&self.blocks, block).end
            }
            None => {
                next.indent = indent;
                // What was nested in the item now follows the half that comes after it.
                block + 1
            }
        };
        self.blocks.insert(place, next);
        self.selection = Selection::caret(Pos::new(place, 0));
        self.settle();
    }

    pub fn erase(&mut self, unit: Unit, forward: bool) {
        if self.picked().is_some() {
            return self.delete_blocks();
        }
        if !self.selection.is_caret() {
            self.remember(Change::Other);
            self.remove_selected();
            return self.settle();
        }
        if unit == Unit::Character && self.erase_mark(forward) {
            return;
        }
        if self.is_cell
            && !forward
            && unit == Unit::Character
            && let Some(mark) = self.mark_before()
        {
            self.selection.anchor.at = mark.start;
            self.remember(Change::Other);
            self.remove_selected();
            return self.settle();
        }
        let pos = self.selection.head;
        if !forward && pos.at == 0 {
            return self.erase_backward_from_start(pos.block);
        }
        let to = self.step_from(pos, unit, forward);
        if to == pos {
            return;
        }
        if to.block == pos.block {
            self.remember(Change::Erasing(self.blocks[pos.block].id));
        } else {
            self.remember(Change::Other);
        }
        if to.block != pos.block && !self.blocks[to.block].kind.has_text() {
            let range = subtree(&self.blocks, to.block);
            self.blocks.drain(range);
            return self.settle();
        }
        self.selection.head = to;
        self.remove_selected();
        self.settle();
    }

    /// Backspace at the start undoes, in turn, the block's kind, its nesting, and the break.
    fn erase_backward_from_start(&mut self, block: usize) {
        let kind = &self.blocks[block].kind;
        if !kind.has_text() {
            self.remember(Change::Other);
            let range = subtree(&self.blocks, block);
            self.blocks.drain(range);
            let to = self
                .neighbour(block.min(self.blocks.len()), false)
                .unwrap_or(0);
            self.selection = Selection::caret(Pos::new(to, usize::MAX));
            return self.settle();
        }
        if *kind != BlockKind::Paragraph {
            self.remember(Change::Other);
            self.blocks[block].kind = BlockKind::Paragraph;
            return self.settle();
        }
        if self.can_outdent(block) {
            self.remember(Change::Other);
            self.shift(block, false);
            return self.settle();
        }
        let Some(above) = self.neighbour(block, false) else {
            return;
        };
        // The first line in a column has nothing before it to join.
        if parent(&self.blocks, block).is_some_and(|parent| {
            matches!(self.blocks[parent].kind, BlockKind::Column { .. }) && above < parent
        }) {
            return;
        }
        self.remember(Change::Other);
        if self.blocks[above].kind.has_text() {
            self.selection = Selection {
                anchor: Pos::new(above, self.blocks[above].text.len()),
                head: Pos::new(block, 0),
            };
            self.remove_selected();
        } else if self.blocks[block].text.is_empty() {
            self.blocks.remove(block);
            self.selection = Selection::caret(Pos::new(above, 0));
        } else {
            let range = subtree(&self.blocks, above);
            let removed = range.len();
            self.blocks.drain(range);
            self.selection = Selection::caret(Pos::new(block - removed, 0));
        }
        self.settle();
    }

    /// Takes out what is selected and joins what is left of its two ends.
    fn remove_selected(&mut self) {
        if let Some(range) = self.picked() {
            let instead = Block::default().indented(self.blocks[range.start].indent);
            self.selection = Selection::caret(Pos::new(range.start, 0));
            self.pending = None;
            self.blocks.splice(range, [instead]);
            return;
        }
        let (start, end) = (self.selection.start(), self.selection.end());
        self.selection = Selection::caret(start);
        self.pending = None;
        if start.block == end.block {
            if self.blocks[start.block].kind.has_text() {
                let text = &mut self.blocks[start.block].text;
                text.replace_with(start.at..end.at, &RichText::new());
            }
            return;
        }
        let first_has_text = self.blocks[start.block].kind.has_text();
        let last_has_text = self.blocks[end.block].kind.has_text();
        let tail = if last_has_text {
            let text = &self.blocks[end.block].text;
            text.slice(end.at..text.len())
        } else {
            RichText::new()
        };
        if first_has_text {
            let first = &mut self.blocks[start.block].text;
            *first = first.slice(0..start.at);
            first.push(&tail);
            self.blocks.drain(start.block + 1..=end.block);
        } else {
            let indent = self.blocks[start.block].indent;
            self.blocks.drain(start.block..=end.block);
            self.blocks
                .insert(start.block, Block::paragraph(tail).indented(indent));
            self.selection = Selection::caret(Pos::new(start.block, 0));
        }
    }

    // ------------------------------------------------------------ styling

    /// The part of each block that is selected.
    pub fn selected(&self) -> impl Iterator<Item = (usize, Range<usize>)> + '_ {
        let (start, end) = (self.selection.start(), self.selection.end());
        let picked = self.picked();
        let whole = picked.is_some();
        picked
            .unwrap_or(start.block..end.block + 1)
            .map(move |block| {
                let from = if block == start.block && !whole {
                    start.at
                } else {
                    0
                };
                let to = if block == end.block && !whole {
                    end.at
                } else {
                    self.blocks[block].text.len()
                };
                (block, from..to)
            })
    }

    fn styled(&self) -> Vec<(usize, Range<usize>)> {
        self.selected()
            .filter(|(block, range)| !range.is_empty() && !self.blocks[*block].kind.is_verbatim())
            .collect()
    }

    pub fn has_style(&self, flag: fn(&mut Style) -> &mut bool) -> bool {
        self.is_styled(|style| *flag(&mut style.clone()))
    }

    /// The colour that all of the selection has, or the one behind it. That may be none, and nothing
    /// is returned if there are several.
    pub fn color(&self, background: bool) -> Option<Option<Color>> {
        std::iter::once(None)
            .chain(Color::ALL.map(Some))
            .find(|&color| {
                self.is_styled(|style| {
                    color
                        == if background {
                            style.background
                        } else {
                            style.color
                        }
                })
            })
    }

    fn is_styled(&self, test: impl Fn(&Style) -> bool) -> bool {
        let parts = self.styled();
        if parts.is_empty() {
            return test(&self.typing_style());
        }
        parts
            .into_iter()
            .all(|(block, range)| self.blocks[block].text.all(range, &test))
    }

    pub fn toggle_style(&mut self, flag: fn(&mut Style) -> &mut bool) {
        let on = !self.has_style(flag);
        self.restyle(|style| *flag(style) = on);
    }

    pub fn restyle(&mut self, change: impl Fn(&mut Style)) {
        if self.selection.is_caret() {
            let mut style = self.typing_style();
            change(&mut style);
            self.pending = Some(style);
            return;
        }
        self.remember(Change::Other);
        for (block, range) in self.styled() {
            self.blocks[block].text.update(range, &change);
        }
    }

    /// Where `query` is on the page, whatever the case of either, from the top on.
    pub fn find(&self, query: &str) -> Vec<Found> {
        let mut found = Vec::new();
        for (block, own) in self.blocks.iter().enumerate() {
            let own_text = find_in(own.text.as_str(), query).into_iter();
            found.extend(own_text.map(|range| Found {
                block,
                cell: None,
                range,
            }));
            let BlockKind::Table(table) = &own.kind else {
                continue;
            };
            for (row, cells) in table.rows.iter().enumerate() {
                for (column, cell) in cells.iter().enumerate() {
                    let in_cell = find_in(cell.as_str(), query).into_iter();
                    found.extend(in_cell.map(|range| Found {
                        block,
                        cell: Some((row, column)),
                        range,
                    }));
                }
            }
        }
        found
    }

    /// Puts `new` in place of what was found, all in one step. It is styled as what it replaces was.
    pub fn replace_found(&mut self, found: &[Found], new: &str) {
        // The title of a page that is linked to is not this page's to change.
        let mut found: Vec<&Found> = found
            .iter()
            .filter(|found| {
                let block = self.blocks.get(found.block);
                block.is_some_and(|block| found.cell.is_some() || block.kind.has_text())
            })
            .collect();
        if found.is_empty() {
            return;
        }
        self.remember(Change::Other);
        // From the end on, so that the places of the others stay right.
        found.sort_by_key(|found| std::cmp::Reverse((found.block, found.cell, found.range.start)));
        for Found { block, cell, range } in &found {
            let block = &mut self.blocks[*block];
            let text = match (cell, &mut block.kind) {
                (None, _) => Some(&mut block.text),
                (Some((row, column)), BlockKind::Table(table)) => table
                    .rows
                    .get_mut(*row)
                    .and_then(|cells| cells.get_mut(*column)),
                _ => None,
            };
            if let Some(text) = text {
                let style = text.style_of(range.start).map(|(_, style)| style.clone());
                text.replace_with(
                    range.clone(),
                    &RichText::styled(new, style.unwrap_or_default()),
                );
            }
        }
        if let Some(first) = found.last() {
            let at = if first.cell.is_some() {
                0
            } else {
                first.range.start + new.len()
            };
            self.selection = Selection::caret(Pos::new(first.block, at));
        }
        self.pending = None;
        self.settle();
    }

    /// The link the caret is in, and the part of the block that it covers.
    pub fn link_at(&self, pos: Pos) -> Option<(Range<usize>, String)> {
        let text = &self.blocks.get(pos.block)?.text;
        let found = [Some(pos.at), pos.at.checked_sub(1)]
            .into_iter()
            .flatten()
            .find_map(|at| text.style_of(at)?.1.link.clone())?;
        // It may be split into runs of different styles.
        let mut whole: Option<Range<usize>> = None;
        for (range, style) in text.ranges() {
            let same = style.link.as_ref() == Some(&found);
            match &mut whole {
                Some(whole) if same && whole.end == range.start => whole.end = range.end,
                Some(whole) if whole.contains(&pos.at) || whole.end == pos.at => break,
                _ if same => whole = Some(range),
                _ => {}
            }
        }
        whole.map(|range| (range, found))
    }

    // ------------------------------------------------------------ blocks

    /// The outermost blocks the selection touches, each with all that is in it.
    pub fn selected_blocks(&self) -> Range<usize> {
        let (start, end) = (self.selection.start(), self.selection.end());
        self.picked()
            .unwrap_or_else(|| self.span(start.block, end.block))
    }

    fn roots(&self, range: Range<usize>) -> Vec<usize> {
        let mut out = Vec::new();
        let mut index = range.start;
        while index < range.end {
            out.push(index);
            index = subtree(&self.blocks, index).end;
        }
        out
    }

    pub fn turn_into(&mut self, kind: BlockKind) {
        if self.is_cell {
            return self.turn_lines(&kind);
        }
        self.remember(Change::Other);
        for index in self.selection.start().block..=self.selection.end().block {
            let block = &mut self.blocks[index];
            if !block.kind.has_text() {
                continue;
            }
            if kind.is_verbatim() {
                block.text = RichText::from(block.text.as_str());
            }
            block.kind = kind.clone();
        }
        self.settle();
    }

    pub fn set_block_color(&mut self, color: Option<Color>, background: bool) {
        self.remember(Change::Other);
        if self.is_cell {
            // The file has no colours for cells, but for the text in them.
            if !self.selection.is_caret() {
                return self.restyle(|style| {
                    *if background {
                        &mut style.background
                    } else {
                        &mut style.color
                    } = color;
                });
            }
            let whole = 0..self.blocks[0].text.len();
            return self.blocks[0].text.update(whole, |style| {
                *if background {
                    &mut style.background
                } else {
                    &mut style.color
                } = color;
            });
        }
        for index in self.roots(self.selected_blocks()) {
            let block = &mut self.blocks[index];
            if background {
                block.background = color;
            } else {
                block.color = color;
            }
        }
    }

    /// Puts blocks after the one the caret is in, or in its place if it is an empty paragraph.
    pub fn insert_blocks(&mut self, mut new: Vec<Block>) {
        if self.is_cell {
            return;
        }
        if new.is_empty() {
            return;
        }
        self.remember(Change::Other);
        normalize(&mut new);
        let index = self.selection.head.block;
        let base = self.blocks[index].indent;
        for block in &mut new {
            block.indent += base;
            block.id = BlockId::fresh();
        }
        let spare = self.blocks[index].kind == BlockKind::Paragraph
            && self.blocks[index].text.is_empty()
            && subtree(&self.blocks, index).len() == 1;
        let at = if spare {
            self.blocks.remove(index);
            index
        } else {
            subtree(&self.blocks, index).end
        };
        let count = new.len();
        self.blocks.splice(at..at, new);
        let mut last = at + count - 1;
        if matches!(
            self.blocks[last].kind,
            BlockKind::Image { .. } | BlockKind::File { .. }
        ) {
            // Hardly anyone goes on with a caption or the name of a file. The line below is an empty one,
            // so that the next picture goes there and not further down.
            let next = self.blocks.get(last + 1);
            let empty = |next: &Block| {
                next.kind == BlockKind::Paragraph && next.text.is_empty() && next.indent == base
            };
            if !next.is_some_and(empty) {
                self.blocks
                    .insert(last + 1, Block::default().indented(base));
            }
            last += 1;
        } else if !self.blocks[last].kind.has_text() {
            // Leaves somewhere to go on typing.
            let next = self.blocks.get(last + 1);
            if next.is_none_or(|next| next.indent < base || !next.kind.has_text()) {
                self.blocks
                    .insert(last + 1, Block::default().indented(base));
            }
            last += 1;
        }
        self.selection = Selection::caret(Pos::new(last, usize::MAX));
        self.settle();
    }

    /// Whether there is no way on from the end of the caret's block but for Return, which stays in
    /// it, or in its column.
    pub fn is_shut_in(&self) -> bool {
        let Pos { block, at } = self.selection.head;
        let own = &self.blocks[block];
        let in_column =
            std::iter::successors(parent(&self.blocks, block), |&up| parent(&self.blocks, up))
                .any(|up| self.blocks[up].kind.is_layout());
        at == own.text.len()
            && self.neighbour(block, true).is_none()
            && (own.kind.is_verbatim() || in_column)
    }

    /// Goes to an empty line below everything, making one if there is none.
    pub fn start_below(&mut self) {
        if self.is_cell {
            return;
        }
        let last = self.blocks.len() - 1;
        let block = &self.blocks[last];
        if block.kind == BlockKind::Paragraph && block.text.is_empty() && block.indent == 0 {
            return self.place(Pos::new(last, 0), false);
        }
        self.remember(Change::Other);
        self.blocks.push(Block::default());
        self.selection = Selection::caret(Pos::new(last + 1, 0));
        self.settle();
    }

    fn can_outdent(&self, index: usize) -> bool {
        parent(&self.blocks, index)
            .is_some_and(|parent| !matches!(self.blocks[parent].kind, BlockKind::Column { .. }))
    }

    fn shift(&mut self, index: usize, inward: bool) {
        for block in subtree(&self.blocks, index) {
            let indent = &mut self.blocks[block].indent;
            *indent = if inward {
                *indent + 1
            } else {
                indent.saturating_sub(1)
            };
        }
    }

    pub fn indent(&mut self, inward: bool) {
        if self.is_cell {
            return;
        }
        let roots = self.roots(self.selected_blocks());
        let first = roots[0];
        let allowed = if inward {
            // It must have a sibling above to go into, and one that can hold it.
            first > 0
                && self.blocks[first - 1].indent >= self.blocks[first].indent
                && !matches!(self.blocks[first].kind, BlockKind::Column { .. })
        } else {
            self.can_outdent(first)
        };
        if !allowed {
            return;
        }
        self.remember(Change::Other);
        for index in roots {
            if inward || self.can_outdent(index) {
                self.shift(index, inward);
            }
        }
        self.settle();
    }

    /// Moves the selected blocks past the sibling above or below.
    pub fn move_blocks(&mut self, down: bool) {
        let range = self.selected_blocks();
        let indent = self.blocks[range.start].indent;
        let to = if down {
            match self.blocks.get(range.end) {
                Some(next) if next.indent == indent => subtree(&self.blocks, range.end).end,
                _ => return,
            }
        } else {
            let above = (0..range.start)
                .rev()
                .take_while(|&index| self.blocks[index].indent >= indent)
                .find(|&index| self.blocks[index].indent == indent);
            match above {
                Some(above) => above,
                None => return,
            }
        };
        self.move_range(range, to, indent);
    }

    /// Moves blocks to before the one at `to`, nested `indent` deep, taking the selection along.
    pub fn move_range(&mut self, range: Range<usize>, to: usize, indent: usize) {
        if range.is_empty() || (range.start < to && to < range.end) {
            return;
        }
        self.remember(Change::Other);
        let picked = self.picked.filter(|_| self.picked().is_some());
        let was = self.blocks[range.start].indent;
        let held = |pos: Pos| range.contains(&pos.block).then(|| pos.block - range.start);
        let (anchor, head) = (held(self.selection.anchor), held(self.selection.head));
        let mut moved: Vec<Block> = self.blocks.drain(range.clone()).collect();
        for block in &mut moved {
            block.indent = (block.indent + indent).saturating_sub(was);
        }
        let to = if to >= range.end {
            to - range.len()
        } else {
            to
        };
        self.blocks.splice(to..to, moved);
        match (anchor, head) {
            (Some(anchor), Some(head)) => {
                self.selection.anchor.block = to + anchor;
                self.selection.head.block = to + head;
            }
            _ => self.selection = Selection::caret(Pos::new(to, 0)),
        }
        self.settle();
        if let Some(Picked { anchor, head, .. }) =
            picked.filter(|_| anchor.is_some() && head.is_some())
        {
            self.hold([anchor, head]);
        }
    }

    /// Puts blocks beside another, making columns of the two or joining those there are.
    pub fn move_beside(&mut self, range: Range<usize>, target: usize, after: bool) {
        if range.contains(&target) || range.is_empty() {
            return;
        }
        self.remember(Change::Other);
        let id = self.blocks[target].id;
        let first = self.blocks[range.start].id;
        let mut moved: Vec<Block> = self.blocks.drain(range).collect();
        let was = moved[0].indent;
        for block in &mut moved {
            // Of several, the first need not be the outermost.
            block.indent = block.indent.saturating_sub(was);
        }
        normalize(&mut self.blocks);
        let Some(mut target) = self.index_of(id) else {
            return self.settle();
        };
        let column = |indent| Block::new(BlockKind::Column { share: 1. }, "").indented(indent);
        // Inside a column already: the new one goes beside that.
        let mut up = Some(target);
        while let Some(index) = up {
            if matches!(self.blocks[index].kind, BlockKind::Column { .. }) {
                target = index;
                break;
            }
            up = parent(&self.blocks, index);
        }
        let own = subtree(&self.blocks, target);
        if matches!(self.blocks[target].kind, BlockKind::Column { .. }) {
            let indent = self.blocks[target].indent;
            let at = if after { own.end } else { own.start };
            let new = std::iter::once(column(indent)).chain(moved.into_iter().map(|mut block| {
                block.indent += indent + 1;
                block
            }));
            self.blocks.splice(at..at, new);
        } else {
            let indent = self.blocks[target].indent;
            let mut there: Vec<Block> = self.blocks.drain(own.clone()).collect();
            for block in &mut there {
                block.indent -= indent;
            }
            let (left, right) = if after {
                (there, moved)
            } else {
                (moved, there)
            };
            let mut new = vec![Block::new(BlockKind::Columns, "").indented(indent)];
            for side in [left, right] {
                new.push(column(indent + 1));
                new.extend(side.into_iter().map(|mut block| {
                    block.indent += indent + 2;
                    block
                }));
            }
            self.blocks.splice(own.start..own.start, new);
        }
        let to = self.index_of(first).unwrap_or(0);
        self.selection = Selection::caret(Pos::new(to, 0));
        self.settle();
    }

    pub fn duplicate(&mut self) {
        if self.is_cell {
            return;
        }
        self.remember(Change::Other);
        let range = self.selected_blocks();
        let copies: Vec<Block> = self.blocks[range.clone()]
            .iter()
            .map(|block| Block {
                id: BlockId::fresh(),
                ..block.clone()
            })
            .collect();
        let count = range.len();
        self.blocks.splice(range.end..range.end, copies);
        let ends = self.picked_ends();
        self.selection.anchor.block += count;
        self.selection.head.block += count;
        self.settle();
        if let Some((anchor, head)) = ends {
            self.hold([anchor, head].map(|index| self.blocks[index + count].id));
        }
    }

    pub fn delete_blocks(&mut self) {
        if self.is_cell {
            return;
        }
        self.remember(Change::Other);
        let range = self.selected_blocks();
        let start = range.start;
        self.blocks.drain(range);
        self.settle();
        let to = if start < self.blocks.len() {
            start
        } else {
            self.neighbour(self.blocks.len(), false).unwrap_or(0)
        };
        self.selection = Selection::caret(Pos::new(to, 0));
        self.settle();
    }

    // ------------------------------------------------------------ clipboard

    /// What is selected, as Markdown. Part of one block is only its text.
    pub fn copy(&self) -> String {
        let (start, end) = (self.selection.start(), self.selection.end());
        if start.block == end.block && self.picked().is_none() {
            let block = &self.blocks[start.block];
            if block.kind.is_verbatim() {
                return block.text.as_str()[start.at..end.at].to_owned();
            }
            if block.kind.has_text() {
                let text = block.text.slice(start.at..end.at);
                return if text.runs().iter().all(|run| run.style.is_plain()) {
                    text.as_str().to_owned()
                } else {
                    markdown::write_inline(&text)
                };
            }
        }
        let mut blocks: Vec<Block> = self
            .selected()
            .map(|(index, range)| {
                let mut block = self.blocks[index].clone();
                if block.kind.has_text() {
                    block.text = block.text.slice(range);
                }
                block
            })
            .collect();
        let least = blocks.iter().map(|block| block.indent).min().unwrap_or(0);
        for block in &mut blocks {
            block.indent -= least;
        }
        normalize(&mut blocks);
        // Other apps would show what stands for space at the end of a line.
        let blocks: Vec<Block> = blocks.iter().map(Block::trimmed).collect();
        markdown::write(&blocks)
    }

    pub fn paste(&mut self, source: &str) {
        let source = source.replace("\r\n", "\n");
        let here = self.selection.start().block;
        if self.blocks[here].kind == BlockKind::Equation {
            return self.insert_plain(unmarked(&source));
        }
        if self.blocks[here].kind.is_verbatim() {
            return self.insert_plain(&source);
        }
        let is_link = !source.trim().contains(char::is_whitespace)
            && ["https://", "http://", "mailto:"]
                .iter()
                .any(|scheme| source.trim().starts_with(scheme));
        if is_link {
            let link = source.trim().to_owned();
            if self.styled().is_empty() {
                let style = Style {
                    link: Some(link.clone()),
                    ..self.typing_style()
                };
                self.pending = Some(style);
                self.insert_plain(&link);
            } else {
                // Pasting a link over words links the words.
                self.restyle(|style| style.link = Some(link.clone()));
            }
            return;
        }
        if self.is_cell {
            return self.paste_in_cell(&source);
        }
        let mut new = markdown::read(&source);
        let inline = matches!(new.as_slice(), [only] if only.kind == BlockKind::Paragraph);
        self.remember(Change::Other);
        if !self.selection.is_caret() {
            self.remove_selected();
        }
        let pos = self.selection.head;
        if inline && self.blocks[pos.block].kind.has_text() {
            let text = std::mem::take(&mut new[0].text);
            self.blocks[pos.block]
                .text
                .replace_with(pos.at..pos.at, &text);
            self.selection = Selection::caret(Pos::new(pos.block, pos.at + text.len()));
            return self.settle();
        }
        // The rest of the line goes after what is pasted.
        let has_text = self.blocks[pos.block].kind.has_text();
        let tail = if has_text && pos.at < self.blocks[pos.block].text.len() {
            Some(self.blocks[pos.block].text.split_off(pos.at))
        } else {
            None
        };
        self.insert_blocks(new);
        // One step back undoes all of it.
        self.undo.pop();
        if let Some(tail) = tail {
            let last = self.selection.head;
            if self.blocks[last.block].kind.has_text() {
                self.blocks[last.block].text.push(&tail);
            }
            self.selection = Selection::caret(last);
        }
        self.settle();
    }
}

/// How many of the marks at a place are the block's own, which the caret is always after.
fn headings(marks: &[Mark]) -> usize {
    marks
        .iter()
        .filter(|mark| matches!(mark.role, Role::Heading(_)))
        .count()
}

/// An equation without the marks around it, which often come along when one is pasted.
pub fn unmarked(source: &str) -> &str {
    let inner = source.trim();
    for (open, close) in [("$$", "$$"), ("\\[", "\\]"), ("\\(", "\\)"), ("$", "$")] {
        if let Some(inner) = inner
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
            && !inner.contains(open)
            && !inner.ends_with('\\')
        {
            return inner.trim();
        }
    }
    source
}

/// The kind of block that `mark`, typed at its start and followed by a space, asks for.
fn shortcut(mark: &str, kind: &BlockKind) -> Option<BlockKind> {
    // Within a list only a checkbox still means something, and within a heading only another size.
    match (mark, kind) {
        ("[]" | "[ ]", BlockKind::Paragraph | BlockKind::Bullet) => {
            Some(BlockKind::Todo { checked: false })
        }
        ("[x]", BlockKind::Paragraph | BlockKind::Bullet) => {
            Some(BlockKind::Todo { checked: true })
        }
        ("#" | "##" | "###", BlockKind::Paragraph) => Some(BlockKind::Heading {
            level: mark.len() as u8,
            toggle: None,
        }),
        // A heading becomes one of another size, and goes on folding if it does.
        ("#" | "##" | "###", BlockKind::Heading { toggle, .. }) => Some(BlockKind::Heading {
            level: mark.len() as u8,
            toggle: *toggle,
        }),
        (_, kind) if *kind != BlockKind::Paragraph => None,
        ("-" | "*" | "+", _) => Some(BlockKind::Bullet),
        ("1." | "1)", _) => Some(BlockKind::Numbered),
        (">" | "\"" | "“" | "|", _) => Some(BlockKind::Quote),
        ("$$", _) => Some(BlockKind::Equation),
        _ => None,
    }
}

/// The mark that ends at `at`, if one does, and the styled text that should stand in its place.
fn finished_mark(text: &RichText, at: usize) -> Option<(Range<usize>, RichText)> {
    type Flag = fn(&mut Style) -> &mut bool;
    const MARKS: [(&str, Flag); 7] = [
        ("**", |style| &mut style.bold),
        ("__", |style| &mut style.bold),
        ("$$", |style| &mut style.math),
        ("~~", |style| &mut style.strike),
        ("*", |style| &mut style.italic),
        ("`", |style| &mut style.code),
        ("$", |style| &mut style.math),
    ];
    let before = &text.as_str()[..at];
    // In a code span still being typed, everything but its end is only text.
    let last = before.chars().next_back()?;
    let in_code = before[..at - last.len_utf8()]
        .match_indices('`')
        .any(|(tick, _)| {
            let opens = before[..tick]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace);
            opens && before[tick + 1..].starts_with(|c: char| !c.is_whitespace())
        });
    if in_code && last != '`' {
        return None;
    }
    // So it is in an equation. After a single `$` only up to a space, as that may be a price.
    let in_math = before[..at - last.len_utf8()]
        .match_indices('$')
        .any(|(mark, _)| {
            let opens = before[..mark]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace);
            let rest = &before[mark + 1..];
            let double = rest
                .strip_prefix('$')
                .is_some_and(|rest| !rest.contains("$$") || last == '$');
            let single = !rest.contains(char::is_whitespace)
                && !rest[..rest.len() - last.len_utf8()].contains('$');
            opens && (double || single)
        });
    if in_math && last != '$' {
        return None;
    }
    if let Some(rest) = before.strip_suffix(')')
        && let Some(open) = rest.rfind("](")
        && let Some(start) = rest[..open].rfind('[')
    {
        let target = &rest[open + 2..];
        if open > start + 1 && !target.is_empty() && !target.contains(char::is_whitespace) {
            let mut label = text.slice(start + 1..open);
            label.update(0..label.len(), |style| style.link = Some(target.to_owned()));
            return Some((start..at, label));
        }
    }
    let (mark, flag) = MARKS.iter().find(|(mark, _)| before.ends_with(mark))?;
    let inner_end = at - mark.len();
    let start = before[..inner_end].rfind(mark)?;
    let inner = start + mark.len()..inner_end;
    let body = &before[inner.clone()];
    let single = &mark[..1];
    // `**a*` is a bold mark half done, and `2 * 3 *` is arithmetic.
    let part_of_longer = mark.len() == 1 && before[..start].ends_with(single);
    // Nor is `US$5 or A$` an equation.
    let money = *mark == "$" && before[..start].ends_with(char::is_alphanumeric);
    if body.is_empty()
        || money
        || body.starts_with(char::is_whitespace)
        || body.ends_with(char::is_whitespace)
        || body.starts_with(single)
        || part_of_longer
    {
        return None;
    }
    let mut styled = text.slice(inner);
    if matches!(*mark, "`" | "$$" | "$") {
        styled = RichText::from(styled.as_str());
    }
    styled.update(0..styled.len(), |style| *flag(style) = true);
    Some((start..at, styled))
}

/// The web address that ends at `end`, but for what only belongs to the sentence around it, and where
/// it leads.
fn address_before(text: &str, end: usize) -> Option<(Range<usize>, String)> {
    let line = &text[..end];
    let start = line.char_indices().rev().find(|(_, c)| c.is_whitespace());
    let start = start.map_or(0, |(index, c)| index + c.len_utf8());
    let word = line[start..].trim_start_matches(['(', '[', '<', '"', '\'', '“', '‘', '„', '«']);
    let start = end - word.len();
    let mut word = word;
    loop {
        let shorter = word.trim_end_matches([
            '.', ',', ';', ':', '!', '?', '>', ']', '"', '\'', '”', '’', '“', '»', '…',
        ]);
        // An address can well end with a bracket that opened within it.
        let closed =
            shorter.ends_with(')') && shorter.matches(')').count() > shorter.matches('(').count();
        let shorter = if closed {
            &shorter[..shorter.len() - 1]
        } else {
            shorter
        };
        if shorter == word {
            break;
        }
        word = shorter;
    }
    let lower = word.to_lowercase();
    let link = if ["https://", "http://"].iter().any(|scheme| {
        lower
            .strip_prefix(scheme)
            .is_some_and(|rest| rest.starts_with(char::is_alphanumeric))
    }) {
        word.to_owned()
    } else if lower.strip_prefix("www.").is_some_and(|rest| {
        rest.split_once('.')
            .is_some_and(|(name, end)| !name.is_empty() && end.starts_with(char::is_alphanumeric))
    }) {
        format!("https://{word}")
    } else {
        return None;
    };
    Some((start..start + word.len(), link))
}

/// Where `query` is in `text`, whatever the case of either.
fn find_in(text: &str, query: &str) -> Vec<Range<usize>> {
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let mut found = Vec::new();
    let mut from = 0;
    for (start, _) in text.char_indices() {
        if start < from || query.is_empty() {
            continue;
        }
        let mut wanted = query.iter();
        let mut end = start;
        let mut next = wanted.next();
        for c in text[start..].chars() {
            if next.is_none() {
                break;
            }
            if !c.to_lowercase().all(|lower| {
                let same = next == Some(&lower);
                next = wanted.next();
                same
            }) {
                end = start;
                break;
            }
            end += c.len_utf8();
        }
        if next.is_none() && end > start {
            found.push(start..end);
            from = end;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page from Markdown, with the caret where `|` is, or a selection between two of them.
    fn page(source: &str) -> Document {
        let mut document = Document::new(markdown::read(source));
        let mut marks = Vec::new();
        for (index, block) in document.blocks.iter_mut().enumerate() {
            while let Some(at) = block.text.as_str().find('‸') {
                block
                    .text
                    .replace_with(at..at + '‸'.len_utf8(), &RichText::new());
                marks.push(Pos::new(index, at));
            }
        }
        document.selection = match marks.as_slice() {
            [] => Selection::default(),
            [caret] => Selection::caret(*caret),
            [anchor, head, ..] => Selection {
                anchor: *anchor,
                head: *head,
            },
        };
        document
    }

    fn shows(document: &Document) -> String {
        let mut blocks = document.blocks.to_vec();
        let mut marks = vec![document.selection.end()];
        if !document.selection.is_caret() {
            marks.push(document.selection.start());
        }
        for mark in marks {
            let text = &mut blocks[mark.block].text;
            text.replace_with(mark.at..mark.at, &"‸".into());
        }
        markdown::write(&blocks)
    }

    fn typed(document: &mut Document, text: &str) {
        for c in text.chars() {
            document.insert(&c.to_string());
        }
    }

    #[track_caller]
    fn check(before: &str, act: impl FnOnce(&mut Document), after: &str) {
        let mut document = page(before);
        let start = document.blocks.clone();
        act(&mut document);
        assert_eq!(shows(&document).trim_end(), after.trim_end());
        // Whatever it did, undoing all of it must give the page back.
        while document.undo() {}
        let same = document.blocks.len() == start.len()
            && document
                .blocks
                .iter()
                .zip(&start)
                .all(|(a, b)| a.same_as(b));
        assert!(same, "undo left {}", shows(&document));
    }

    #[test]
    fn return_on_an_empty_last_line_leaves_a_toggle() {
        let toggle = Block::new(BlockKind::Toggle { open: true }, "details");
        let mut document = Document::new(vec![toggle, Block::paragraph("inside").indented(1)]);
        document.place(Pos::new(1, usize::MAX), false);
        document.enter();
        assert_eq!(document.blocks()[2].indent, 1);
        document.enter();
        assert_eq!(document.blocks().len(), 3);
        assert_eq!(document.blocks()[2].indent, 0);
    }

    #[test]
    fn the_caret_goes_below_a_picture() {
        let picture = |name: &str| {
            let kind = BlockKind::Image {
                source: name.into(),
                width: None,
            };
            vec![Block::new(kind, "")]
        };
        check(
            "one‸\n\ntwo",
            |page| page.insert_blocks(picture("a.png")),
            "one\n\n![](a.png)\n\n‸\n\ntwo",
        );
        check(
            "‸\n\ntwo",
            |page| page.insert_blocks(picture("a.png")),
            "![](a.png)\n\n‸\n\ntwo",
        );
        let two = |page: &mut Document| {
            page.insert_blocks(picture("a.png"));
            page.insert_blocks(picture("b.png"));
        };
        check("one‸", two, "one\n\n![](a.png)\n\n![](b.png)\n\n‸");
    }

    #[test]
    fn return_splits_and_leaves_lists() {
        check("one ‸two", |page| page.enter(), "one&#32;\n\n‸two");
        check("- one‸", |page| page.enter(), "- one\n- ‸");
        check("- one\n- ‸", |page| page.enter(), "- one\n\n‸");
        check("- one\n    - ‸", |page| page.enter(), "- one\n- ‸");
        check("# Title‸", |page| page.enter(), "# Title\n\n‸");
        check("- [x] ‸done", |page| page.enter(), "- [ ] \n- [x] ‸done");
        check("# ‸T", |page| page.enter(), "<!--{}-->\n\n# ‸T");
    }

    #[test]
    fn a_heading_takes_another_size() {
        let typed_there = |mark: &'static str| move |page: &mut Document| typed(page, mark);
        check("# ‸Title", typed_there("## "), "## ‸Title");
        check("### ‸Title", typed_there("# "), "# ‸Title");
        check("## Ti‸tle", typed_there("# "), "## Ti# ‸tle");
        check("## ‸Title", typed_there("- "), "## - ‸Title");
        check(
            "## ‸Title <!--{\"toggle\":true}-->",
            typed_there("### "),
            "### ‸Title <!--{\"toggle\":true}-->",
        );
    }

    #[test]
    fn return_begins_and_ends_an_equation() {
        check("$$‸", Document::enter, "$$\n‸\n$$");
        check("$$\nx‸\n$$", Document::enter, "$$\nx\n$$\n\n‸");
        check("$$\n‸\n$$", Document::enter, "‸");
        check("$$\nx‸\n$$", |page| page.insert_plain("\n"), "$$\nx\n‸\n$$");
    }

    #[test]
    fn a_pasted_equation_loses_its_marks() {
        check("$$\n‸\n$$", |page| page.paste("$$\nx\n$$\n"), "$$\nx‸\n$$");
        check("$$\na‸\n$$", |page| page.paste("\\[x\\]"), "$$\nax‸\n$$");
    }

    #[test]
    fn backspace_undoes_kind_then_nesting_then_the_break() {
        let mut document = page("- one\n    - ‸two");
        let mut steps = Vec::new();
        for _ in 0..3 {
            document.erase(Unit::Character, false);
            steps.push(shows(&document).trim_end().to_owned());
        }
        assert_eq!(steps, ["- one\n\n    ‸two", "- one\n\n‸two", "- one‸two"]);
        check(
            "a\n\n---\n\n‸b",
            |page| page.erase(Unit::Character, false),
            "a\n\n‸b",
        );
    }

    #[test]
    fn deleting_across_blocks_joins_the_ends() {
        check(
            "one ‸two\n\n- three\n- fo‸ur\n- five",
            |page| page.erase(Unit::Character, true),
            "one ‸ur\n\n- five",
        );
        check(
            "ab‸\n\ncd",
            |page| page.erase(Unit::Character, true),
            "ab‸cd",
        );
    }

    #[test]
    fn whole_characters_go_at_once() {
        check("a👩‍👩‍👧‸", |page| page.erase(Unit::Character, false), "a‸");
        check("one two‸", |page| page.erase(Unit::Word, false), "one ‸");
        check(
            "‸one two",
            |page| page.go(Unit::Word, true, true),
            "‸one‸ two",
        );
    }

    #[test]
    fn marks_become_blocks() {
        for (source, after) in [
            ("# T", "# T‸"),
            ("### T", "### T‸"),
            ("- a", "- a‸"),
            ("1. a", "1. a‸"),
            ("[] a", "- [ ] a‸"),
            ("- [] a", "- [ ] a‸"),
            ("\" a", "> a‸"),
            ("> a", "> a‸"),
            ("---a", "---\n\na‸"),
        ] {
            check("‸", |page| typed(page, source), after);
        }
        check("‸", |page| typed(page, "```x"), "```\nx‸\n```");
        check("‸", |page| typed(page, "$$ x"), "$$\nx‸\n$$");
    }

    #[test]
    fn marks_become_styles_and_typing_goes_on_plain() {
        for (source, after) in [
            ("**b** c", "**b** c‸"),
            ("*i* c", "*i* c‸"),
            ("`x*y*` c", "`x*y*` c‸"),
            ("~~s~~ c", "~~s~~ c‸"),
            ("$x_1*y*$ c", "$x_1*y*$ c‸"),
            ("$$x$$ c", "$x$ c‸"),
            ("$$a *b* c$$ d", "$a *b* c$ d‸"),
            ("$5 *b* c", "\\$5 *b* c‸"),
            ("[t](http://a.b) c", "[t](http://a.b) c‸"),
            ("**a *b* c** d", "**a *b* c** d‸"),
        ] {
            check("‸", |page| typed(page, source), after);
        }
        check("‸", |page| typed(page, "2 * 3 * 4"), "2 \\* 3 \\* 4‸");
        for money in ["$5 and $6", "US$5 or A$6"] {
            let mut document = page("‸");
            typed(&mut document, money);
            assert!(
                document.blocks[0]
                    .text
                    .runs()
                    .iter()
                    .all(|run| !run.style.math),
                "{money}"
            );
        }
    }

    #[test]
    fn arrows_step_in_and_out_of_marks() {
        let go = |page: &mut Document, forward| page.go(Unit::Character, forward, false);
        // From within, the end of the word comes first and then the marks.
        let mut page = page("a **bold‸** word");
        assert_eq!(page.marks_passed(), 0);
        go(&mut page, true);
        assert_eq!((page.selection.head.at, page.marks_passed()), (6, 1));
        assert!(!page.typing_style().bold);
        go(&mut page, true);
        assert_eq!(page.selection.head.at, 7);
        // And back, first outside of them.
        go(&mut page, false);
        assert_eq!((page.selection.head.at, page.marks_passed()), (6, 1));
        typed(&mut page, "x");
        assert_eq!(shows(&page).trim_end(), "a **bold**x‸ word");
    }

    #[test]
    fn a_line_has_its_edges_outside_the_marks() {
        let edge = |forward| {
            move |page: &mut Document| {
                page.go(Unit::Block, forward, false);
                typed(page, "x");
            }
        };
        check("**bo‸ld**", edge(true), "**bold**x‸");
        check("**bo‸ld**", edge(false), "x‸**bold**");
        // But a click there, or Return, goes on in the style of the word.
        check("**‸bold**", |page| typed(page, "x"), "**x**‸**bold**");
        let mut page = page("# **bo‸ld**");
        page.go(Unit::Block, false, false);
        assert_eq!(page.marks_passed(), 1);
        page.go(Unit::Character, true, false);
        assert_eq!((page.selection.head.at, page.marks_passed()), (0, 2));
    }

    #[test]
    fn erasing_a_mark_takes_its_style_away() {
        let back = |page: &mut Document| page.erase(Unit::Character, false);
        check(
            "a **bold‸** word",
            |page| {
                page.go(Unit::Character, true, false);
                back(page);
            },
            "a bold‸ word",
        );
        check(
            "a ‸**bold** word",
            |page| page.erase(Unit::Character, true),
            "a ‸bold word",
        );
        // One pair at a time, from where the caret is.
        check(
            "***both‸***",
            |page| {
                page.go(Unit::Block, true, false);
                back(page);
                assert_eq!(page.marks_passed(), 1);
                back(page);
            },
            "both‸",
        );
        // Within the word nothing has changed, nor at the start of a line.
        check("a **bold‸** word", back, "a **bol**‸ word");
        check("one\n\n**‸two**", back, "one‸**two**");
    }

    #[test]
    fn styles_toggle_over_several_blocks_and_ahead_of_typing() {
        check(
            "o‸ne\n\ntw‸o",
            |page| page.toggle_style(|style| &mut style.bold),
            "o‸**ne**\n\n**tw**‸o",
        );
        check(
            "a‸",
            |page| {
                page.toggle_style(|style| &mut style.italic);
                typed(page, "bc");
                page.toggle_style(|style| &mut style.italic);
                typed(page, "d");
            },
            "a*bc*d‸",
        );
    }

    #[test]
    fn a_selection_has_a_colour_if_all_of_it_does() {
        let mut page = page("‸one\n\ntwo‸");
        assert_eq!(page.color(false), Some(None));
        page.restyle(|style| style.color = Some(Color::Red));
        assert_eq!(page.color(false), Some(Some(Color::Red)));
        assert_eq!(page.color(true), Some(None));
        page.selection.anchor = Pos::new(0, 1);
        page.restyle(|style| style.color = None);
        page.selection.anchor = Pos::new(0, 0);
        assert_eq!(page.color(false), None);
    }

    #[test]
    fn nesting_takes_what_is_inside_along() {
        check(
            "- a\n- ‸b\n    - c",
            |page| page.indent(true),
            "- a\n    - ‸b\n        - c",
        );
        check("- ‸a", |page| page.indent(true), "- ‸a");
        check(
            "- a\n    - ‸b\n        - c",
            |page| page.indent(false),
            "- a\n- ‸b\n    - c",
        );
    }

    #[test]
    fn blocks_move_past_their_siblings() {
        check(
            "- ‸a\n    - b\n- c\n    - d",
            |page| page.move_blocks(true),
            "- c\n    - d\n- ‸a\n    - b",
        );
        check(
            "- a\n    - b\n- ‸c",
            |page| page.move_blocks(false),
            "- ‸c\n- a\n    - b",
        );
        check("- ‸a", |page| page.move_blocks(true), "- ‸a");
    }

    #[test]
    fn dropping_beside_makes_columns_and_emptying_them_removes_them() {
        let mut document = page("a\n\nb\n\nc");
        document.move_beside(0..1, 1, true);
        let kinds: Vec<_> = document
            .blocks()
            .iter()
            .map(|block| (block.indent, block.text.as_str().to_owned()))
            .collect();
        let row = |indent: usize, text: &str| (indent, text.to_owned());
        let expected = [
            row(0, ""),
            row(1, ""),
            row(2, "b"),
            row(1, ""),
            row(2, "a"),
            row(0, "c"),
        ];
        assert_eq!(kinds, expected);
        document.move_beside(5..6, 2, false);
        assert_eq!(document.blocks()[2].text.as_str(), "c");
        assert_eq!(document.blocks().len(), 7);
        for text in ["a", "b", "c"] {
            let index = document
                .blocks()
                .iter()
                .position(|block| block.text.as_str() == text)
                .unwrap();
            document.select_block(index);
            document.delete_blocks();
        }
        assert_eq!(document.blocks().len(), 1);
        assert_eq!(document.blocks()[0].kind, BlockKind::Paragraph);
    }

    #[test]
    fn whole_blocks_are_picked() {
        let texts = |page: &Document| -> Vec<String> {
            page.blocks()
                .iter()
                .map(|block| block.text.as_str().to_owned())
                .collect()
        };
        let mut page = page("# a\n\n- b\n\t- c\n- d\n\n---\n\ne");
        assert_eq!(texts(&page), ["a", "b", "c", "d", "", "e"]);
        page.pick(1, 1);
        assert_eq!(
            (page.picked(), page.moved_with(2), page.moved_with(3)),
            (Some(1..3), 1..3, 3..4)
        );
        assert_eq!(page.copy().trim(), "- b\n    - c");
        page.pick_on(true);
        assert_eq!(page.picked(), Some(1..4));
        page.pick_on(true);
        assert_eq!(page.picked(), Some(1..5));
        // Back again, and on above where it started.
        page.pick_on(false);
        page.pick_on(false);
        page.pick_on(false);
        assert_eq!(page.picked(), Some(1..3));
        page.pick_on(false);
        assert_eq!((page.picked(), page.pick_start()), (Some(0..3), 1));

        page.pick(3, 4);
        page.move_blocks(true);
        assert_eq!(texts(&page), ["a", "b", "c", "e", "d", ""]);
        assert_eq!(page.picked(), Some(4..6));
        page.duplicate();
        assert_eq!((page.blocks().len(), page.picked()), (8, Some(6..8)));
        page.erase(Unit::Character, false);
        assert_eq!((texts(&page).len(), page.picked()), (6, None));

        // One that is only a line is there to be erased as well.
        page.pick(5, 5);
        page.erase(Unit::Character, false);
        assert_eq!(texts(&page), ["a", "b", "c", "e", "d"]);
        page.pick(0, 1);
        page.enter();
        assert_eq!(
            (page.picked(), page.selection),
            (None, Selection::caret(Pos::new(1, 1)))
        );
        page.pick(0, 1);
        page.insert("x");
        assert_eq!(texts(&page), ["x", "e", "d"]);
        page.undo();
        assert_eq!(texts(&page), ["a", "b", "c", "e", "d"]);
        // Anything else that is done with the caret ends it.
        page.pick(1, 3);
        page.go(Unit::Character, false, true);
        assert_eq!(page.picked(), None);
    }

    #[test]
    fn columns_are_picked_together() {
        let mut page = page("a\n\nb\n\nc");
        page.move_beside(1..2, 0, true);
        let at = |page: &Document, text: &str| {
            page.blocks()
                .iter()
                .position(|block| block.text.as_str() == text)
                .unwrap()
        };
        let (a, b, c) = (at(&page, "a"), at(&page, "b"), at(&page, "c"));
        page.pick(b, b);
        assert_eq!(page.picked(), Some(b..b + 1));
        page.pick(a, b);
        assert_eq!(page.picked(), Some(0..c));
        page.pick(b, c);
        assert_eq!(page.picked(), Some(0..c + 1));
        page.pick(c, a);
        assert_eq!((page.picked(), page.pick_start()), (Some(0..c + 1), c));
        page.delete_blocks();
        assert_eq!(page.blocks().len(), 1);
    }

    #[test]
    fn pasting_fits_in_where_it_can() {
        check("a‸d", |page| page.paste("b **c**"), "ab **c**‸d");
        check("a‸d", |page| page.paste("- b\n- c"), "a\n\n- b\n- c‸d");
        check("‸", |page| page.paste("# T\n\ntext"), "# T\n\ntext‸");
        check(
            "‸word‸",
            |page| page.paste("https://a.b/c"),
            "‸[word](https://a.b/c)‸",
        );
        let mut code = page("```\nx\n```");
        code.place(Pos::new(0, 1), false);
        code.paste("\n# y\n");
        assert_eq!(code.blocks()[0].text.as_str(), "x\n# y\n");
    }

    #[test]
    fn addresses_become_links_as_they_are_typed() {
        let type_in = |page: &mut Document, text: &str| {
            for c in text.chars() {
                match c {
                    '\n' => page.enter(),
                    c => page.insert(&c.to_string()),
                }
            }
        };
        let typed = |text: &str| {
            let mut document = page("");
            type_in(&mut document, text);
            markdown::write(document.blocks()).trim_end().to_owned()
        };
        assert_eq!(
            typed("see https://a.b/c now"),
            "see [https://a.b/c](https://a.b/c) now"
        );
        assert_eq!(typed("www.a.org\nx"), "[www.a.org](https://www.a.org)\n\nx");
        assert_eq!(
            typed("(https://a.b/x_(y)), z"),
            "([https://a.b/x\\_(y)](https://a.b/x_%28y%29)), z"
        );
        assert_eq!(typed("https://a.b. C"), "[https://a.b](https://a.b). C");
        // Marks within one are part of it.
        assert!(typed("https://a.b/*c*/d ").contains("(https://a.b/*c*/d)"));
        for text in ["https:// x", "www. x", "www.a x", "a.b x", "https://a.b"] {
            assert!(!typed(text).contains("]("), "{text}");
        }
        assert_eq!(typed("`https://a.b` x"), "`https://a.b` x");
        // One step back it is only text, and stays so.
        let mut document = page("");
        type_in(&mut document, "https://a.b ");
        assert!(document.undo());
        type_in(&mut document, "c ");
        assert_eq!(document.blocks()[0].text.as_str(), "https://a.b c ");
        assert_eq!(document.blocks()[0].text.runs().len(), 1);
        let mut code = page("```\nx\n```");
        code.place(Pos::new(0, 1), false);
        type_in(&mut code, " https://a.b ");
        assert!(
            code.blocks()[0]
                .text
                .runs()
                .iter()
                .all(|run| run.style.link.is_none())
        );
    }

    #[test]
    fn copying_and_pasting_gives_the_same() {
        let source = "# T\n\n- a **b**\n    - c\n\n> q\n";
        let mut document = page(source);
        document.select_all();
        document.select_all();
        let copied = document.copy();
        assert_eq!(copied, source);
        let mut other = Document::new(Vec::new());
        other.paste(&copied);
        assert_eq!(markdown::write(other.blocks()), source);
    }

    #[test]
    fn typing_is_undone_in_one_go_and_redone() {
        let mut document = page("‸");
        typed(&mut document, "hello");
        document.enter();
        typed(&mut document, "you");
        document.undo();
        document.undo();
        assert_eq!(shows(&document).trim_end(), "hello‸");
        document.undo();
        assert!(!document.can_undo());
        while document.redo() {}
        assert_eq!(shows(&document).trim_end(), "hello\n\nyou‸");
    }

    #[test]
    fn a_folded_block_is_stepped_over() {
        let mut document = page("- a <!--{\"toggle\":false}-->\n    - hidden\n\nb");
        document.place(Pos::new(0, 1), false);
        document.go(Unit::Character, true, false);
        assert_eq!(document.selection.head, Pos::new(2, 0));
        document.place(Pos::new(0, 1), false);
        document.enter();
        assert_eq!(document.selection.head.block, 2);
    }

    #[test]
    fn the_link_at_the_caret_spans_its_styles() {
        let document = page("x [a **b**](u)[c](v)");
        assert_eq!(document.link_at(Pos::new(0, 3)), Some((2..5, "u".into())));
        assert_eq!(document.link_at(Pos::new(0, 5)), Some((5..6, "v".into())));
        assert_eq!(document.link_at(Pos::new(0, 0)), None);
    }

    /// Random keys on a page with every kind of block, looking for panics and broken invariants.
    #[test]
    fn nothing_that_can_be_pressed_breaks_the_page() {
        let source = "# T\n\ntext **bold** 👩‍👩‍👧\n\n- a\n    - b\n        - c\n\n---\n\n\
                      <!--columns-->\n\n<!--column 1-->\n\nleft\n\n<!--column 1-->\n\nright\n\n\
                      <!--/columns-->\n\n```rust\ncode\n```\n\n| a | b |\n| --- | --- |\n| c | d |\n\n\
                      - t <!--{\"toggle\":false}-->\n    in\n\n> [!x] call\n";
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = move |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below.max(1) as u64) as usize
        };
        for _ in 0..300 {
            let mut page = page(source);
            for _ in 0..60 {
                let block = random(page.blocks.len());
                let other = random(page.blocks.len());
                let unit = [Unit::Character, Unit::Word, Unit::Block][random(3)];
                let yes = random(2) == 0;
                match random(24) {
                    0 | 1 => page.place(Pos::new(block, random(12)), yes),
                    2 => page.enter(),
                    3 | 4 => page.erase(unit, yes),
                    5 | 6 => page.go(unit, yes, random(2) == 0),
                    7 => page.indent(yes),
                    8 => page.move_blocks(yes),
                    9 => typed(
                        &mut page,
                        ["# ", "**x**", "- ", "[] ", "---", "é"][random(6)],
                    ),
                    10 => page.toggle_style(|style| &mut style.bold),
                    11 => page.paste(["x", "- a\n- b", "---", "a\n\nb", ""][random(5)]),
                    12 => page.duplicate(),
                    13 => page.delete_blocks(),
                    14 => drop(page.undo()),
                    15 => drop(page.redo()),
                    16 => page.select_all(),
                    17 => page.select_word(Pos::new(block, 0)),
                    18 => page.set_open(block, yes),
                    19 => page.move_beside(subtree(&page.blocks, block), other, yes),
                    20 => {
                        let range = subtree(&page.blocks, block);
                        let indent = page.blocks[other].indent;
                        page.move_range(range, other, indent);
                    }
                    21 => page.turn_into(BlockKind::Quote),
                    22 => drop(page.copy()),
                    _ => page.restyle(|style| style.link = Some("u".into())),
                }
                assert!(!page.blocks.is_empty());
                let mut limit = 0;
                for block in &page.blocks {
                    assert!(block.indent <= limit);
                    limit = block.indent + 1;
                }
                for pos in [page.selection.anchor, page.selection.head] {
                    let text = page.blocks[pos.block].text.as_str();
                    assert!(text.is_char_boundary(pos.at) && pos.at <= text.len());
                }
            }
        }
    }

    #[test]
    fn there_is_a_way_out_of_what_a_page_ends_with() {
        let code = Block::new(
            BlockKind::Code {
                language: String::new(),
            },
            "let x",
        );
        let mut page = Document::new(vec![Block::default(), code]);
        page.place(Pos::new(1, 0), false);
        assert!(!page.is_shut_in());
        page.place(Pos::new(1, 5), false);
        assert!(page.is_shut_in());
        page.start_below();
        assert_eq!(page.blocks.len(), 3);
        assert_eq!(page.selection.head, Pos::new(2, 0));
        // An empty line that is there already is as good as another.
        page.start_below();
        assert_eq!(page.blocks.len(), 3);
        assert!(!page.is_shut_in());
    }

    #[test]
    fn what_is_started_below_columns_is_in_none_of_them() {
        let mut page = Document::new(vec![
            Block::new(BlockKind::Paragraph, "a"),
            Block::new(BlockKind::Paragraph, "b"),
        ]);
        page.move_beside(1..2, 0, true);
        let last = page.blocks.len() - 1;
        page.place(Pos::new(last, 1), false);
        assert!(page.is_shut_in());
        page.start_below();
        let below = page.blocks.last().unwrap();
        assert_eq!((below.indent, &below.kind), (0, &BlockKind::Paragraph));
    }

    #[test]
    fn finding_minds_neither_case_nor_accents_width() {
        assert_eq!(find_in("Écrire, écrire", "éCR"), [0..4, 9..13]);
        assert_eq!(find_in("aaaa", "aa"), [0..2, 2..4]);
        assert!(find_in("abc", "").is_empty());
        assert!(find_in("ab", "abc").is_empty());
    }

    #[test]
    fn what_was_found_is_replaced_in_one_step() {
        let all = |new: &'static str| {
            move |page: &mut Document| {
                let found = page.find("cat");
                page.replace_found(&found, new);
            }
        };
        check(
            "a **cat** and a Cat‸\n\n# Cats",
            all("dog"),
            "a **dog**‸ and a dog\n\n# dogs",
        );
        check("cat‸cat", all("cattle"), "cattle‸cattle");
        check("‸none", all("dog"), "‸none");
        check("cat‸cat", all(""), "‸");
        let mut table = page("| cat | b |\n| --- | --- |\n| a | two cats |");
        let found = table.find("CAT");
        assert_eq!(
            found.iter().map(|found| found.cell).collect::<Vec<_>>(),
            [Some((0, 0)), Some((1, 1))]
        );
        table.replace_found(&found, "dog");
        assert_eq!(
            markdown::write(table.blocks()).trim_end(),
            "| dog | b |\n| --- | --- |\n| a | two dogs |"
        );
        // The title of a page is not to be changed from another one.
        let mut link = Document::new(vec![Block::new(BlockKind::Page { id: "x".into() }, "Cat")]);
        let found = link.find("cat");
        link.replace_found(&found, "dog");
        assert_eq!(link.blocks()[0].text.as_str(), "Cat");
    }

    #[test]
    fn a_link_alone_in_its_line_becomes_a_page() {
        let mut document = page("[Trip](page:x)‸");
        document.insert_plain(" ");
        assert_eq!(document.lone_link(), Some("x"));
        document.set_apart();
        let kinds: Vec<_> = document
            .blocks()
            .iter()
            .map(|block| block.kind.clone())
            .collect();
        assert_eq!(
            kinds,
            [BlockKind::Page { id: "x".into() }, BlockKind::Paragraph]
        );
        assert_eq!(
            (document.blocks()[0].text.as_str(), document.selection.head),
            ("Trip", Pos::new(1, 0))
        );
        for other in [
            "see [Trip](page:x)‸",
            "‸[Trip](page:x)",
            "- [Trip](page:x)‸",
            "[Trip](page:x#Day)‸",
            "[a](https://a.b)‸",
            "‸",
        ] {
            assert_eq!(page(other).lone_link(), None, "{other}");
        }
    }
}
