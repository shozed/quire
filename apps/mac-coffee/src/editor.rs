//! The text of a page: its blocks, the caret, and what each key does. How that changes the text is the
//! core's to know; this shows it, and turns points and keys into places and changes.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use coffee::pasteboard::{self, Item};
use coffee::*;
use quire_core::block::{Table, ordinal, subtree, visible};
use quire_core::edit::{Document, Found, Pos, Selection, Unit};
use quire_core::marks::Mark;
use quire_core::query::Dialect;
use quire_core::store::Typeface;
use quire_core::{Block, BlockId, BlockKind, Color as Ink, RichText, Style, code, markdown};

use crate::flow::{Face, Flow};
use crate::library::Library;
use crate::look::{self, Look};
use crate::records::Records;
use crate::typing::{self, Input, Told, from_utf16, to_utf16};
use crate::{ask, prefs, shell, spelling, tex};

/// How much further in each level is.
const INDENT: f32 = 26.;
/// Text this far outside the window is laid out, but not drawn.
const SPARE: f32 = 700.;
/// How long after a change the page is written.
const SOON: Duration = Duration::from_millis(500);
/// How many tasks of a query are shown.
const TASKS: usize = 200;

/// A cell of a table that is being written in.
struct Cell {
    block: BlockId,
    row: usize,
    column: usize,
    text: Document,
}

/// The list that comes up for a `/`.
struct Slash {
    /// Where the stroke is in the text.
    at: usize,
    chosen: usize,
}

pub struct Find {
    pub words: String,
    pub with: String,
    pub replaces: bool,
    pub found: Vec<Found>,
    pub shown: usize,
}

/// Blocks that are being dragged by the handle of one.
struct Moving {
    block: BlockId,
    /// Before which block they would go, and whether below it instead.
    to: Option<(BlockId, bool)>,
}

/// A text as it was laid out, and what for.
struct Laid {
    text: RichText,
    marks: Vec<Mark>,
    face: Face,
    width: f32,
    flow: Rc<Flow>,
}

pub struct Editor {
    library: Entity<Library>,
    pub id: String,
    me: Option<Entity<Editor>>,
    pub doc: Document,
    /// What the document was at when it was last written.
    saved: u64,
    round: u64,
    cell: Option<Cell>,
    laid: HashMap<(BlockId, usize, usize), Laid>,
    marked: Option<Range<usize>>,
    pub focused: bool,
    /// Where the caret would be in a line long enough, while it goes up and down.
    goal: Option<f32>,
    selecting: bool,
    hovered: Option<BlockId>,
    moving: Option<Moving>,
    slash: Option<Slash>,
    pub find: Option<Find>,
    embeds: HashMap<BlockId, (String, Entity<Records>)>,
    /// The parts of queries as they were last read, and what is wrong with them.
    queries: HashMap<BlockId, (String, Option<String>)>,
    /// An image that is given another width, and what that was.
    sizing: Option<(BlockId, f32)>,
    /// A column of a table that is given another width.
    edge: Option<(BlockId, usize, Table)>,
    pub width: f32,
    /// What of the text can be seen, from its top.
    pub seen: (f32, f32),
    timers: Vec<Timer>,
    save: Option<Timer>,
}

/// What a line of the list for `/` makes.
#[derive(Clone)]
enum Pick {
    Kind(BlockKind),
    Image,
    File,
    Page,
    Link,
    Database,
    Base,
    Today,
}

fn choices() -> Vec<(&'static str, &'static str, Pick)> {
    let heading = |level, toggle| Pick::Kind(BlockKind::Heading { level, toggle });
    vec![
        ("text.alignleft", "Text", Pick::Kind(BlockKind::Paragraph)),
        ("textformat.size.larger", "Heading 1", heading(1, None)),
        ("textformat.size", "Heading 2", heading(2, None)),
        ("textformat.size.smaller", "Heading 3", heading(3, None)),
        ("checkmark.square", "To-do List", Pick::Kind(BlockKind::Todo { checked: false })),
        ("list.bullet", "Bulleted List", Pick::Kind(BlockKind::Bullet)),
        ("list.number", "Numbered List", Pick::Kind(BlockKind::Numbered)),
        ("chevron.right.circle", "Toggle List", Pick::Kind(BlockKind::Toggle { open: true })),
        ("chevron.right.square", "Toggle Heading", heading(2, Some(true))),
        ("text.quote", "Quote", Pick::Kind(BlockKind::Quote)),
        ("exclamationmark.bubble", "Callout", Pick::Kind(BlockKind::Callout { icon: "💡".into() })),
        ("curlybraces", "Code", Pick::Kind(BlockKind::Code { language: String::new() })),
        ("function", "Equation", Pick::Kind(BlockKind::Equation)),
        ("minus", "Divider", Pick::Kind(BlockKind::Divider)),
        ("tablecells", "Table", Pick::Kind(BlockKind::Table(Table::new(3, 3)))),
        ("rectangle.split.2x1", "Columns", Pick::Kind(BlockKind::Columns)),
        ("list.bullet.indent", "Table of Contents", Pick::Kind(BlockKind::Contents)),
        ("photo", "Image", Pick::Image),
        ("paperclip", "File", Pick::File),
        ("doc.badge.plus", "Page", Pick::Page),
        ("arrow.up.right", "Link to Page", Pick::Link),
        ("tablecells.badge.ellipsis", "Database", Pick::Database),
        ("line.3.horizontal.decrease", "Base", Pick::Base),
        ("calendar", "Today’s Date", Pick::Today),
    ]
}

/// How well a title fits what was typed: all of its letters in a row, or the starts of its words.
fn fits(title: &str, typed: &str) -> bool {
    let (title, typed) = (title.to_lowercase(), typed.trim().to_lowercase());
    let starts: String = title.split(' ').filter_map(|word| word.chars().next()).collect();
    title.contains(&typed) || starts.starts_with(&typed)
}

impl Editor {
    pub fn open(library: Entity<Library>, id: &str, cx: &mut Cx) -> Entity<Editor> {
        let shared = library.read(cx);
        let (blocks, round) = (shared.workspace.blocks(id), shared.round);
        let editor = cx.new(Self {
            library,
            id: id.to_owned(),
            me: None,
            doc: Document::new(blocks),
            saved: 0,
            round,
            cell: None,
            laid: HashMap::new(),
            marked: None,
            focused: false,
            goal: None,
            selecting: false,
            hovered: None,
            moving: None,
            slash: None,
            find: None,
            embeds: HashMap::new(),
            queries: HashMap::new(),
            sizing: None,
            edge: None,
            width: 700.,
            seen: (0., 1600.),
            timers: Vec::new(),
            save: None,
        });
        editor.update(cx, |this, _| {
            this.saved = this.doc.revision();
            this.me = Some(editor);
        });
        editor
    }

    // ------------------------------------------------------------ keeping it

    /// Writes the page, if there is anything new in it.
    pub fn flush(&mut self, cx: &mut Cx) {
        self.save = None;
        if self.doc.revision() == self.saved || self.marked.is_some() {
            return;
        }
        self.saved = self.doc.revision();
        let (id, blocks) = (self.id.clone(), self.doc.blocks().to_vec());
        self.library.update(cx, |library, _| {
            library.attempt("save the page", |workspace| workspace.save_blocks(&id, &blocks));
        });
    }

    fn touched(&mut self, cx: &mut Cx) {
        if let Some(cell) = &self.cell {
            let text = cell.text.blocks()[0].text.clone();
            let (block, row, column) = (cell.block, cell.row, cell.column);
            let table = self.doc.index_of(block).map(|index| &self.doc.blocks()[index].kind);
            let old = match table {
                Some(BlockKind::Table(table)) => table.rows.get(row).and_then(|cells| cells.get(column)),
                _ => None,
            };
            if old.is_some_and(|old| *old != text) {
                self.doc.change_block(block, |block| {
                    if let BlockKind::Table(table) = &mut block.kind {
                        table.rows[row][column] = text;
                    }
                });
            }
        }
        if self.doc.revision() != self.saved
            && let Some(me) = self.me
        {
            self.save = Some(cx.after(SOON, &me, |this: &mut Editor, cx| this.flush(cx)));
        }
        self.look_for(cx);
        self.settle(cx);
    }

    /// Reads the page again if it was changed elsewhere, unless there is more here than was written.
    fn catch_up(&mut self, cx: &mut Cx) {
        let shared = self.library.read(cx);
        if shared.round == self.round || self.doc.revision() != self.saved {
            return;
        }
        self.round = shared.round;
        let blocks = shared.workspace.blocks(&self.id);
        let same = blocks.len() == self.doc.blocks().len()
            && blocks.iter().zip(self.doc.blocks()).all(|(new, old)| new.same_as(old));
        if !same {
            let selection = self.doc.selection;
            self.doc = Document::new(blocks);
            self.doc.place(selection.head, false);
            self.saved = self.doc.revision();
            self.cell = None;
            self.laid.clear();
        }
    }

    /// Lets go of the databases that are only here for this page.
    pub fn close(&mut self, cx: &mut Cx) {
        for (_, (_, records)) in self.embeds.drain() {
            cx.release(records);
        }
        let inline: Vec<String> = self.queries.keys().map(|id| format!("inline:{}", id.0)).collect();
        self.library.update(cx, |library, _| inline.iter().for_each(|id| library.workspace.drop_inline(id)));
    }

    pub fn stop_finding(&mut self, cx: &mut Cx) {
        self.find = None;
        self.take_keys(cx);
    }

    // ------------------------------------------------------------ keys

    /// Has the keys go to this text.
    pub fn take_keys(&mut self, _: &mut Cx) {
        let Some(me) = self.me else {
            return;
        };
        self.focused = true;
        typing::focus(move |input, cx| {
            if me.is_alive(cx) {
                me.update(cx, |this, cx| this.typed(input, cx));
            }
        });
    }

    pub fn start(&mut self, cx: &mut Cx) {
        self.doc.place(Pos::default(), false);
        self.take_keys(cx);
        self.settle(cx);
    }

    /// The text that is written in: that of a cell, or the page.
    fn text(&self) -> &Document {
        self.cell.as_ref().map_or(&self.doc, |cell| &cell.text)
    }

    pub fn text_mut(&mut self) -> &mut Document {
        self.cell.as_mut().map_or(&mut self.doc, |cell| &mut cell.text)
    }

    fn here(&self) -> &Block {
        &self.text().blocks()[self.text().selection.head.block]
    }

    fn typed(&mut self, input: Input, cx: &mut Cx) {
        match input {
            Input::Focus(on) => {
                self.focused = on;
                if !on {
                    self.slash = None;
                    self.marked = None;
                }
                return;
            }
            Input::Unmarked => self.marked = None,
            Input::Marked(text, over) => {
                let range = self.over(over);
                self.text_mut().replace(range.clone(), &text);
                self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
            }
            Input::Text(text, over) => {
                if over.is_some() || self.marked.is_some() {
                    let range = self.over(over);
                    self.text_mut().replace(range, &text);
                    self.marked = None;
                } else {
                    self.text_mut().insert(&text);
                }
                if text == "/" && !self.here().kind.is_verbatim() && self.cell.is_none() {
                    let at = self.doc.selection.head.at - 1;
                    let before = self.here().text.as_str()[..at].chars().next_back();
                    if before.is_none_or(char::is_whitespace) {
                        self.slash = Some(Slash { at, chosen: 0 });
                    }
                }
            }
            Input::Command(name, shift) => return self.command(&name, shift, cx),
        }
        self.goal = None;
        if self.slash.is_some() && self.offers().is_empty() {
            self.slash = None;
        }
        self.touched(cx);
    }

    /// What is typed over: what AppKit says, what is not done being typed, or what is selected.
    fn over(&self, given: Option<Range<usize>>) -> Range<usize> {
        let text = self.here().text.as_str();
        if let Some(given) = given {
            return from_utf16(text, given.start)..from_utf16(text, given.end);
        }
        self.marked.clone().unwrap_or_else(|| {
            let selection = self.text().selection;
            match selection.start().block == selection.end().block {
                true => selection.start().at..selection.end().at,
                false => selection.head.at..selection.head.at,
            }
        })
    }

    fn command(&mut self, name: &str, shift: bool, cx: &mut Cx) {
        if self.slash.is_some() {
            let count = self.offers().len().max(1);
            let slash = self.slash.as_mut().expect("there is one");
            match name {
                "moveUp:" => return slash.chosen = (slash.chosen + count - 1) % count,
                "moveDown:" => return slash.chosen = (slash.chosen + 1) % count,
                "insertNewline:" | "insertTab:" => {
                    let chosen = slash.chosen.min(count - 1);
                    return self.choose(chosen, cx);
                }
                "cancelOperation:" => return self.slash = None,
                _ => {}
            }
        }
        let extend = name.contains("ModifySelection");
        let plain = name.replace("AndModifySelection", "");
        let vertical = matches!(plain.as_str(), "moveUp:" | "moveDown:");
        if !vertical {
            self.goal = None;
        }
        let before = self.text().revision();
        match plain.as_str() {
            "moveLeft:" | "moveBackward:" => self.text_mut().go(Unit::Character, false, extend),
            "moveRight:" | "moveForward:" => self.text_mut().go(Unit::Character, true, extend),
            "moveWordLeft:" | "moveWordBackward:" => self.text_mut().go(Unit::Word, false, extend),
            "moveWordRight:" | "moveWordForward:" => self.text_mut().go(Unit::Word, true, extend),
            "moveToBeginningOfLine:" | "moveToLeftEndOfLine:" => self.go_in_line(false, extend, cx),
            "moveToEndOfLine:" | "moveToRightEndOfLine:" => self.go_in_line(true, extend, cx),
            "moveToBeginningOfParagraph:" => self.text_mut().go(Unit::Block, false, extend),
            "moveToEndOfParagraph:" => self.text_mut().go(Unit::Block, true, extend),
            "moveToBeginningOfDocument:" | "scrollToBeginningOfDocument:" => {
                self.text_mut().place(Pos::default(), extend);
            }
            "moveToEndOfDocument:" | "scrollToEndOfDocument:" => {
                self.text_mut().place(Pos::new(usize::MAX, usize::MAX), extend);
            }
            "moveUp:" | "moveDown:" => self.go_beside(plain == "moveDown:", extend, cx),
            "pageUp:" | "scrollPageUp:" | "pageDown:" | "scrollPageDown:" => {
                let down = plain.to_lowercase().contains("down");
                for _ in 0..20 {
                    self.go_beside(down, extend, cx);
                }
            }
            "deleteBackward:" | "deleteBackwardByDecomposingPreviousCharacter:" => {
                self.text_mut().erase(Unit::Character, false);
            }
            "deleteForward:" => self.text_mut().erase(Unit::Character, true),
            "deleteWordBackward:" => self.text_mut().erase(Unit::Word, false),
            "deleteWordForward:" => self.text_mut().erase(Unit::Word, true),
            "deleteToBeginningOfLine:" | "deleteToBeginningOfParagraph:" => {
                self.text_mut().erase(Unit::Block, false);
            }
            "deleteToEndOfLine:" | "deleteToEndOfParagraph:" => self.text_mut().erase(Unit::Block, true),
            "insertNewline:" if shift => self.text_mut().break_line(),
            "insertNewline:" if self.cell.is_some() => return self.step_cell(1, 0, cx),
            "insertNewline:" => match &self.here().kind {
                BlockKind::Page { id } | BlockKind::Database { id, .. } => {
                    shell::open(id.clone());
                    return;
                }
                _ => self.doc.enter(),
            },
            "insertLineBreak:" | "insertNewlineIgnoringFieldEditor:" => self.text_mut().break_line(),
            "insertTab:" if self.cell.is_some() => return self.step_cell(0, 1, cx),
            "insertBacktab:" if self.cell.is_some() => return self.step_cell(0, -1, cx),
            "insertTab:" if matches!(self.here().kind, BlockKind::Code { .. }) => self.doc.insert_plain("    "),
            "insertTab:" => self.doc.indent(true),
            "insertBacktab:" => self.doc.indent(false),
            "cancelOperation:" => self.escape(cx),
            "selectAll:" => self.text_mut().select_all(),
            "undo:" => {
                self.leave_cell();
                self.doc.undo();
            }
            "redo:" => {
                self.leave_cell();
                self.doc.redo();
            }
            "copy:" => self.copy(cx),
            "cut:" => {
                self.copy(cx);
                if !self.text().selection.is_caret() || self.text().picked().is_some() {
                    self.text_mut().erase(Unit::Character, false);
                } else if !self.here().kind.has_text() {
                    self.doc.delete_blocks();
                }
            }
            "paste:" => self.paste(false, cx),
            "pasteAsPlainText:" => self.paste(true, cx),
            _ => return,
        }
        if self.slash.as_ref().is_some_and(|slash| self.doc.selection.head.at <= slash.at) {
            self.slash = None;
        }
        if self.text().revision() == before {
            self.settle(cx);
        } else {
            self.touched(cx);
        }
    }

    /// Escape selects the block that the caret is in, and then lets go of that.
    fn escape(&mut self, cx: &mut Cx) {
        if self.find.take().is_some() || self.leave_cell() {
            return self.settle(cx);
        }
        let head = self.doc.selection.head;
        match self.doc.picked() {
            Some(_) => self.doc.place(head, false),
            None => self.doc.pick(head.block, head.block),
        }
    }

    fn go_in_line(&mut self, end: bool, extend: bool, cx: &mut Cx) {
        let head = self.text().selection.head;
        let line = self.flow_here(cx).line_ends(head.at);
        let at = if end { line.end } else { line.start };
        self.text_mut().place(Pos { at, ..head }, extend);
    }

    fn go_beside(&mut self, down: bool, extend: bool, cx: &mut Cx) {
        if self.doc.picked().is_some() && self.cell.is_none() {
            if extend {
                return self.doc.pick_on(down);
            }
            let at = self.doc.selection.head;
            self.doc.place(at, false);
        }
        let head = self.text().selection.head;
        let flow = self.flow_here(cx);
        let x = self.goal.unwrap_or_else(|| flow.caret(head.at, 0).x);
        self.goal = Some(x);
        if self.here().kind.has_text()
            && let Some(at) = flow.beside(head.at, x, down)
        {
            return self.text_mut().place(Pos { at, ..head }, extend);
        }
        if self.cell.is_some() {
            return self.step_cell(if down { 1 } else { -1 }, 0, cx);
        }
        let shown = visible(self.doc.blocks());
        let stops = |index: &usize| shown[*index] && !self.doc.blocks()[*index].kind.is_layout();
        let next = match down {
            true => (head.block + 1..shown.len()).find(stops),
            false => (0..head.block).rev().find(stops),
        };
        match next {
            Some(next) if self.doc.blocks()[next].kind.has_text() => {
                let flow = self.flow_of(next, cx);
                self.doc.place(Pos::new(next, flow.edge(x, down)), extend);
            }
            Some(next) => self.doc.place(Pos::new(next, 0), extend),
            None if down => self.text_mut().go(Unit::Block, true, extend),
            None if !extend => shell::focus_title(),
            None => self.text_mut().go(Unit::Block, false, extend),
        }
    }

    fn copy(&mut self, cx: &mut Cx) {
        let text = self.text().copy();
        if text.is_empty() {
            return;
        }
        // Other pages and other apps know pages by their names, and other apps know no `<br>`.
        let workspace = &self.library.read(cx).workspace;
        let own = workspace.markdown_of(Some(&self.id), &text);
        let sent = workspace.markdown_of(Some(&self.id), &markdown::portable(&text));
        pasteboard::general().set(&[Item::Text(&sent), Item::Data(OWN, own.as_bytes())]);
    }

    fn paste(&mut self, plain: bool, cx: &mut Cx) {
        let board = pasteboard::general();
        let files = board.files();
        if !files.is_empty() {
            return self.add_files(files, cx);
        }
        if let Some(text) = board.text().filter(|text| !text.is_empty()) {
            if plain {
                return self.text_mut().insert_plain(&text);
            }
            let own = board.data(OWN).and_then(|own| String::from_utf8(own).ok());
            let text = own.unwrap_or(text);
            let text = self.library.read(cx).workspace.understand(&self.id, &text);
            return self.text_mut().paste(&text);
        }
        if let Some(png) = board.data(pasteboard::PNG) {
            let id = self.id.clone();
            let source = self.library.update(cx, |library, _| {
                library.attempt("keep the picture", |workspace| workspace.attach_bytes("png", &png, &id))
            });
            if let Some(source) = source {
                self.leave_cell();
                self.doc.insert_blocks(vec![Block::new(BlockKind::Image { source, width: None }, "")]);
            }
        }
    }

    pub fn add_files(&mut self, files: Vec<PathBuf>, cx: &mut Cx) {
        let id = self.id.clone();
        let mut blocks = Vec::new();
        for file in files {
            let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let source = self.library.update(cx, |library, _| {
                library.attempt("keep the file", |workspace| workspace.attach(&file, &id))
            });
            let Some(source) = source else {
                continue;
            };
            let end = file.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            let picture = ["png", "jpg", "jpeg", "gif", "webp", "heic", "tiff", "bmp", "svg", "avif"];
            blocks.push(match picture.contains(&end.as_str()) {
                true => Block::new(BlockKind::Image { source, width: None }, ""),
                false => Block::new(BlockKind::File { source }, name),
            });
        }
        self.leave_cell();
        self.doc.insert_blocks(blocks);
        self.touched(cx);
    }

    // ------------------------------------------------------------ cells

    fn leave_cell(&mut self) -> bool {
        self.marked = None;
        self.cell.take().is_some()
    }

    fn enter_cell(&mut self, block: BlockId, row: usize, column: usize, cx: &mut Cx) -> bool {
        let Some(index) = self.doc.index_of(block) else {
            return false;
        };
        let BlockKind::Table(table) = &self.doc.blocks()[index].kind else {
            return false;
        };
        let Some(text) = table.rows.get(row).and_then(|cells| cells.get(column)).cloned() else {
            return false;
        };
        self.doc.place(Pos::new(index, 0), false);
        self.cell = Some(Cell { block, row, column, text: Document::cell(text) });
        if !self.focused {
            self.take_keys(cx);
        }
        true
    }

    fn step_cell(&mut self, down: isize, right: isize, cx: &mut Cx) {
        let Some(cell) = &self.cell else {
            return;
        };
        let (block, row, column) = (cell.block, cell.row, cell.column);
        let Some(index) = self.doc.index_of(block) else {
            return;
        };
        let BlockKind::Table(table) = &self.doc.blocks()[index].kind else {
            return;
        };
        let columns = table.columns() as isize;
        let at = (row as isize + down) * columns + column as isize + right;
        if at >= 0 && at < table.rows.len() as isize * columns {
            self.enter_cell(block, (at / columns) as usize, (at % columns) as usize, cx);
            self.text_mut().place(Pos::new(0, usize::MAX), false);
        } else if down > 0 || right > 0 {
            self.leave_cell();
            self.doc.place(Pos::new(index, 0), false);
            let last = index + 1 >= self.doc.blocks().len();
            match last {
                true => self.doc.start_below(),
                false => self.doc.place(Pos::new(index + 1, 0), false),
            }
        }
        self.settle(cx);
    }

    fn change_table(&mut self, block: BlockId, cx: &mut Cx, change: impl FnOnce(&mut Table)) {
        self.leave_cell();
        self.doc.change_block(block, |block| {
            if let BlockKind::Table(table) = &mut block.kind {
                change(table);
            }
        });
        self.touched(cx);
    }

    // ------------------------------------------------------------ what can be asked for

    /// Does what a menu asks for by the name the core has for it. Says whether it was one for the text.
    pub fn ask(&mut self, id: &str, cx: &mut Cx) -> bool {
        let turn = |level| BlockKind::Heading { level, toggle: None };
        let kind = match id {
            "PlainText" => Some(BlockKind::Paragraph),
            "Heading1" => Some(turn(1)),
            "Heading2" => Some(turn(2)),
            "Heading3" => Some(turn(3)),
            "TodoList" => Some(BlockKind::Todo { checked: false }),
            "BulletList" => Some(BlockKind::Bullet),
            "NumberedList" => Some(BlockKind::Numbered),
            "ToggleList" => Some(BlockKind::Toggle { open: true }),
            "CodeBlock" => Some(BlockKind::Code { language: String::new() }),
            "QuoteBlock" => Some(BlockKind::Quote),
            "CalloutBlock" => Some(BlockKind::Callout { icon: "💡".into() }),
            _ => None,
        };
        if let Some(kind) = kind {
            let same = std::mem::discriminant(&self.here().kind) == std::mem::discriminant(&kind)
                && !matches!((&self.here().kind, &kind),
                    (BlockKind::Heading { level: a, .. }, BlockKind::Heading { level: b, .. }) if a != b);
            self.text_mut().turn_into(if same { BlockKind::Paragraph } else { kind });
            self.touched(cx);
            return true;
        }
        let text = self.text_mut();
        match id {
            "Bold" => text.toggle_style(|style| &mut style.bold),
            "Italic" => text.toggle_style(|style| &mut style.italic),
            "Underline" => text.toggle_style(|style| &mut style.underline),
            "Strikethrough" => text.toggle_style(|style| &mut style.strike),
            "InlineCode" => text.toggle_style(|style| &mut style.code),
            "InlineEquation" => text.toggle_style(|style| &mut style.math),
            "AddLink" => self.add_link(cx),
            "ToggleDone" => {
                let id = self.here().id;
                self.tick(id, cx);
            }
            "Duplicate" => self.doc.duplicate(),
            "MoveUp" => self.doc.move_blocks(false),
            "MoveDown" => self.doc.move_blocks(true),
            "PastePlain" => self.paste(true, cx),
            "FindInPage" | "ReplaceInPage" => {
                let words = self.find.take().map(|find| find.words).unwrap_or_default();
                let replaces = id == "ReplaceInPage";
                self.find = Some(Find { words, with: String::new(), replaces, found: Vec::new(), shown: 0 });
                self.look_for(cx);
                cx.focus("find");
            }
            "FindNext" => self.find_step(true, cx),
            "FindPrevious" => self.find_step(false, cx),
            "NextMisspelt" => self.next_misspelt(cx),
            _ => return false,
        }
        self.touched(cx);
        true
    }

    fn tick(&mut self, id: BlockId, cx: &mut Cx) {
        self.doc.change_block(id, |block| {
            if let BlockKind::Todo { checked } = &mut block.kind {
                *checked = !*checked;
            }
        });
        self.touched(cx);
    }

    fn add_link(&mut self, cx: &mut Cx) {
        let head = self.text().selection.head;
        let old = self.text().link_at(head);
        if self.text().selection.is_caret() {
            match &old {
                Some((range, _)) => {
                    let (start, end) = (range.start, range.end);
                    self.text_mut().place(Pos { at: start, ..head }, false);
                    self.text_mut().place(Pos { at: end, ..head }, true);
                }
                None => self.text_mut().select_word(head),
            }
        }
        let (Some(me), Some(anchor)) = (self.me, self.caret(cx)) else {
            return;
        };
        let old = old.map(|(_, link)| link).unwrap_or_default();
        ask::text(anchor, "Link to a web page", &old, cx, move |link, cx| {
            me.update(cx, |this: &mut Editor, cx| {
                let link = link.trim().to_owned();
                let address = match link.contains(':') || link.is_empty() {
                    true => link,
                    false => format!("https://{link}"),
                };
                this.text_mut().restyle(|style| style.link = (!address.is_empty()).then(|| address.clone()));
                this.touched(cx);
                this.take_keys(cx);
            });
        });
    }

    fn color(&mut self, color: Option<Ink>, background: bool, cx: &mut Cx) {
        if self.text().selection.is_caret() || self.text().picked().is_some() {
            self.text_mut().set_block_color(color, background);
        } else {
            self.text_mut().restyle(|style| match background {
                true => style.background = color,
                false => style.color = color,
            });
        }
        self.touched(cx);
    }

    fn color_menu(&self, background: bool, name: &str) -> Menu {
        let mut menu = Menu::new(name)
            .action("Default", move |this: &mut Editor, _, cx| this.color(None, background, cx))
            .separator();
        for color in Ink::ALL {
            menu = menu.action(color.label(), move |this: &mut Editor, _, cx| this.color(Some(color), background, cx));
        }
        menu
    }

    fn follow(&mut self, link: &str, cx: &mut Cx) {
        if let Some(id) = link.strip_prefix("page:") {
            shell::open(id.split('#').next().unwrap_or(id).to_owned());
        } else if let Some(name) = quire_core::links::wanted(link) {
            // A page that is linked to, but not there yet.
            let (page, link, name) = (self.id.clone(), link.to_owned(), name.to_owned());
            let library = self.library;
            ask::whether(&format!("Make the page “{name}”?"), "There is none with this name yet.", "Make Page", cx, move |cx| {
                let made = library.update(cx, |library, _| {
                    library.attempt("make the page", |workspace| workspace.make_wanted(&page, &link))
                });
                if let Some(id) = made {
                    shell::open(id);
                }
            });
        } else if link.contains("://") || link.starts_with("mailto:") {
            cx.open_url(link);
        }
    }

    // ------------------------------------------------------------ finding

    fn look_for(&mut self, _: &mut Cx) {
        if let Some(find) = &mut self.find {
            find.found = match find.words.is_empty() {
                true => Vec::new(),
                false => self.doc.find(&find.words),
            };
            find.shown = find.shown.min(find.found.len().saturating_sub(1));
        }
    }

    pub fn find_words(&mut self, words: &str, cx: &mut Cx) {
        if let Some(find) = &mut self.find {
            find.words = words.to_owned();
            find.shown = 0;
        }
        self.look_for(cx);
        self.show_found(cx);
    }

    pub fn find_step(&mut self, forward: bool, cx: &mut Cx) {
        if let Some(find) = &mut self.find
            && !find.found.is_empty()
        {
            let count = find.found.len();
            find.shown = (find.shown + if forward { 1 } else { count - 1 }) % count;
        }
        self.show_found(cx);
    }

    fn show_found(&mut self, cx: &mut Cx) {
        let found = self.find.as_ref().and_then(|find| find.found.get(find.shown)).cloned();
        if let Some(found) = found {
            self.leave_cell();
            let at = |at| Pos::new(found.block, at);
            let range = if found.cell.is_some() { 0..0 } else { found.range };
            self.doc.place(at(range.start), false);
            self.doc.place(at(range.end), true);
            self.settle(cx);
        }
    }

    pub fn replace_found(&mut self, all: bool, cx: &mut Cx) {
        let Some(find) = &self.find else {
            return;
        };
        let these = match all {
            true => find.found.clone(),
            false => find.found.get(find.shown).cloned().into_iter().collect(),
        };
        let with = find.with.clone();
        self.doc.replace_found(&these, &with);
        self.touched(cx);
        self.show_found(cx);
    }

    fn next_misspelt(&mut self, cx: &mut Cx) {
        let head = self.doc.selection.end();
        let count = self.doc.blocks().len();
        for step in 0..=count {
            let index = (head.block + step) % count;
            let text = &self.doc.blocks()[index].text;
            let words = spelling::wrong(text, cx);
            let next = words.iter().find(|word| step > 0 || word.start >= head.at);
            if let Some(word) = next {
                self.doc.place(Pos::new(index, word.start), false);
                self.doc.place(Pos::new(index, word.end), true);
                return;
            }
        }
    }

    // ------------------------------------------------------------ the list for `/`

    fn offers(&self) -> Vec<(&'static str, &'static str, Pick)> {
        let Some(slash) = &self.slash else {
            return Vec::new();
        };
        let head = self.doc.selection.head;
        let text = self.here().text.as_str();
        let Some(typed) = text.get(slash.at..head.at).and_then(|typed| typed.strip_prefix('/')) else {
            return Vec::new();
        };
        let mut all = choices();
        all.retain(|(_, title, _)| fits(title, typed));
        all
    }

    fn choose(&mut self, index: usize, cx: &mut Cx) {
        let pick = self.offers().get(index).map(|(.., pick)| pick.clone());
        let (Some(slash), Some(pick)) = (self.slash.take(), pick) else {
            return;
        };
        let at = self.doc.selection.head.at;
        self.doc.replace(slash.at..at, "");
        let Some(me) = self.me else {
            return;
        };
        match pick {
            Pick::Kind(BlockKind::Columns) => {
                let mut blocks = vec![Block::new(BlockKind::Columns, "")];
                for _ in 0..2 {
                    blocks.push(Block::new(BlockKind::Column { share: 1. }, "").indented(1));
                    blocks.push(Block::default().indented(2));
                }
                self.doc.insert_blocks(blocks);
            }
            Pick::Kind(kind) if kind.has_text() => self.doc.turn_into(kind),
            Pick::Kind(kind) => {
                let table = matches!(kind, BlockKind::Table(_));
                let block = Block::new(kind, "");
                let id = block.id;
                self.doc.insert_blocks(vec![block]);
                if table {
                    self.enter_cell(id, 0, 0, cx);
                }
            }
            Pick::Image | Pick::File => {
                let panel = match pick {
                    Pick::Image => OpenPanel::files().types(&["png", "jpg", "jpeg", "gif", "webp", "heic", "svg"]),
                    _ => OpenPanel::files(),
                };
                cx.open_panel(panel.multiple().sheet(), &me, |this: &mut Editor, e, cx| {
                    let files = (0..e.paths.len()).map(|index| PathBuf::from(&e.paths[index])).collect();
                    this.add_files(files, cx);
                });
            }
            Pick::Page | Pick::Database => {
                let id = self.id.clone();
                let database = matches!(pick, Pick::Database);
                let made = self.library.update(cx, |library, _| {
                    library.attempt("make the page", |workspace| match database {
                        true => workspace.add_database(Some(&id), ""),
                        false => workspace.add_page(Some(&id), ""),
                    })
                });
                if let Some(id) = made {
                    let kind = match database {
                        true => BlockKind::Database { id: id.clone(), view: None },
                        false => BlockKind::Page { id: id.clone() },
                    };
                    self.doc.insert_blocks(vec![Block::new(kind, "")]);
                    self.flush(cx);
                    if !database {
                        shell::open(id);
                    }
                }
            }
            Pick::Link => {
                let library = self.library;
                let Some(anchor) = self.caret(cx) else {
                    return;
                };
                ask::page(anchor, library, cx, move |id, cx| {
                    let title = library.read(cx).workspace.node(&id).map(|node| node.title().to_owned());
                    me.update(cx, |this: &mut Editor, cx| {
                        let style = Style { link: Some(format!("page:{id}")), ..Style::default() };
                        let link = RichText::styled(title.unwrap_or_default(), style);
                        this.doc.paste(&markdown::write_inline(&link));
                        this.touched(cx);
                        this.take_keys(cx);
                    });
                });
            }
            Pick::Base => {
                let kind = BlockKind::Code { language: "base".into() };
                self.doc.insert_blocks(vec![Block::new(kind, "views:\n  - type: table\n    name: Table")]);
            }
            Pick::Today => {
                let day = quire_core::date::Stamp::today();
                let label = quire_core::date::written(day.date);
                let style = Style { link: Some(format!("date:{day}")), ..Style::default() };
                self.doc.paste(&markdown::write_inline(&RichText::styled(label, style)));
            }
        }
        self.touched(cx);
    }

    // ------------------------------------------------------------ places

    fn typeface(&self, cx: &mut Cx) -> (Font, f32) {
        let node = self.library.read(cx).workspace.node(&self.id);
        let own = node.map(|node| (node.look.typeface, node.look.small_text)).unwrap_or_default();
        (look::font(own.0), if own.1 { 0.87 } else { 1. })
    }

    fn face(&self, block: &Block, look: Look, cx: &mut Cx) -> Face {
        let (font, scale) = self.typeface(cx);
        let ink = block.color.map_or(look.label(), |color| look.ink(color));
        let sized = |size: f32| Face::new(font, (size * scale).round(), ink);
        let mono = |size: f32| Face::new(look::font(Typeface::Mono), (size * scale).round(), ink);
        match &block.kind {
            BlockKind::Heading { level, .. } => {
                let (size, weight) = [(27., 700), (21., 600), (17., 600)][(*level as usize - 1).min(2)];
                let mut face = sized(size).weight(weight);
                face.line = (size * scale * 1.3).round();
                face
            }
            BlockKind::Code { .. } => mono(13.),
            BlockKind::Equation => mono(14.),
            BlockKind::Image { .. } => Face { color: look.secondary(), ..sized(13.) },
            BlockKind::Todo { checked: true } => Face { color: look.tertiary(), struck: true, ..sized(look::BODY) },
            _ => sized(look::BODY),
        }
    }

    /// How wide the text of a block is that has `room` for itself and what stands before it.
    fn room(kind: &BlockKind, room: f32) -> f32 {
        let taken = match kind {
            kind if kind.is_list() || kind.fold().is_some() => INDENT,
            BlockKind::Quote => 16.,
            BlockKind::Callout { .. } => 58.,
            BlockKind::Code { .. } | BlockKind::Equation => 32.,
            _ => 0.,
        };
        (room - taken).max(40.)
    }

    /// How much room a block has, given what it is in.
    fn room_of(&self, index: usize) -> f32 {
        let blocks = self.doc.blocks();
        let mut room = self.width;
        let mut depth = blocks[index].indent;
        let mut above = quire_core::block::parent(blocks, index);
        while let Some(up) = above {
            if let BlockKind::Column { share } = blocks[up].kind
                && let Some(all) = quire_core::block::parent(blocks, up)
            {
                room = self.column_width(all, share, self.room_of(all));
                depth = blocks[index].indent - blocks[up].indent - 1;
                return room - depth as f32 * INDENT;
            }
            above = quire_core::block::parent(blocks, up);
        }
        room -= depth as f32 * INDENT;
        room
    }

    fn column_width(&self, all: usize, share: f32, room: f32) -> f32 {
        let shares = self.columns_of(all).map(|(_, share)| share).collect::<Vec<_>>();
        let gaps = 28. * (shares.len().max(1) - 1) as f32;
        (room - gaps) * share / shares.iter().sum::<f32>().max(0.01)
    }

    fn columns_of(&self, all: usize) -> impl Iterator<Item = (usize, f32)> + '_ {
        let blocks = self.doc.blocks();
        let depth = blocks[all].indent + 1;
        subtree(blocks, all).filter_map(move |index| match blocks[index].kind {
            BlockKind::Column { share } if blocks[index].indent == depth => Some((index, share)),
            _ => None,
        })
    }

    fn flow_of(&mut self, index: usize, cx: &mut Cx) -> Rc<Flow> {
        let look = Look::of(cx);
        let width = self.room_of(index);
        self.lay(index, width, look, cx)
    }

    fn lay(&mut self, index: usize, room: f32, look: Look, cx: &mut Cx) -> Rc<Flow> {
        let block = &self.doc.blocks()[index];
        let id = block.id;
        let face = self.face(block, look, cx);
        let head = self.doc.selection.head;
        let here = self.focused && self.cell.is_none() && head.block == index && !self.selecting;
        let marks = if here { self.doc.marks() } else { Vec::new() };
        let text = match &block.kind {
            BlockKind::Code { language } => code::colored(block.text.as_str(), language),
            _ => block.text.clone(),
        };
        let width = Self::room(&block.kind, room);
        let open = here.then_some(head.at);
        self.lay_text((id, 0, 0), text, marks, face, width, open, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn lay_text(
        &mut self,
        key: (BlockId, usize, usize),
        text: RichText,
        marks: Vec<Mark>,
        face: Face,
        width: f32,
        open: Option<usize>,
        cx: &mut Cx,
    ) -> Rc<Flow> {
        // What the caret does matters only to equations, which also may come later.
        let math = text.runs().iter().any(|run| run.style.math);
        let open = open.filter(|_| math);
        if let Some(laid) = self.laid.get(&key)
            && !math
            && (laid.face, laid.width) == (face, width)
            && laid.marks == marks
            && laid.text == text
        {
            return laid.flow.clone();
        }
        let flow = Rc::new(Flow::new(&text, &marks, face, width, open, cx));
        self.laid.insert(key, Laid { text, marks, face, width, flow: flow.clone() });
        flow
    }

    fn flow_here(&mut self, cx: &mut Cx) -> Rc<Flow> {
        let look = Look::of(cx);
        if let Some(cell) = &self.cell {
            let (block, row, column) = (cell.block, cell.row, cell.column);
            let index = self.doc.index_of(block).unwrap_or(0);
            let room = self.room_of(index);
            return self.lay_cell(index, row, column, room, look, cx);
        }
        self.flow_of(self.doc.selection.head.block, cx)
    }

    fn lay_cell(&mut self, index: usize, row: usize, column: usize, room: f32, look: Look, cx: &mut Cx) -> Rc<Flow> {
        let block = &self.doc.blocks()[index];
        let BlockKind::Table(table) = &block.kind else {
            unreachable!("only tables have cells");
        };
        let id = block.id;
        let bold = (table.header_row && row == 0) || (table.header_column && column == 0);
        let width = room * table.width(column) / 100. - 20.;
        let text = table.rows[row][column].clone();
        let (font, _) = self.typeface(cx);
        let mut face = Face::new(font, 14., look.label()).weight(if bold { 600 } else { 400 });
        face.line = 21.;
        let here = self.cell.as_ref().filter(|cell| cell.block == id && (cell.row, cell.column) == (row, column));
        let marks = here.map(|cell| cell.text.marks()).unwrap_or_default();
        let open = here.map(|cell| cell.text.selection.head.at);
        self.lay_text((id, row, column), text, marks, face, width.max(30.), open, cx)
    }

    /// The key of the node with the text that the caret is in.
    fn key_here(&self) -> String {
        match &self.cell {
            Some(cell) => format!("c{}-{}-{}", cell.block.0, cell.row, cell.column),
            None => format!("t{}", self.here().id.0),
        }
    }

    /// Where the caret is in the window.
    pub fn caret(&mut self, cx: &mut Cx) -> Option<Rect> {
        let place = cx.anchor(&self.key_here())?;
        let at = self.text().selection.head.at;
        let passed = self.text().marks_passed();
        let caret = self.flow_here(cx).caret(at, passed);
        Some(Rect::new(place.x + caret.x, place.y + caret.y, 2., caret.h))
    }

    /// Once what was changed has been drawn: brings the caret into view, and tells AppKit of it.
    fn settle(&mut self, cx: &mut Cx) {
        let Some(me) = self.me else {
            return;
        };
        let timer = cx.after(Duration::from_millis(24), &me, |this: &mut Editor, cx| {
            this.timers.clear();
            let caret = this.caret(cx);
            this.tell(caret);
            let Some(caret) = caret.filter(|_| !this.selecting) else {
                return;
            };
            let window = cx.window_size();
            let scroll = cx.scroll("page");
            let (top, bottom) = (70., window.h - 40.);
            let by = if caret.y < top {
                caret.y - top
            } else if caret.y + caret.h > bottom {
                caret.y + caret.h - bottom
            } else {
                return;
            };
            let y = (scroll.offset.y + by).max(0.);
            cx.scroll_to("page", pt(0., y), false);
        });
        self.timers = vec![timer];
    }

    fn tell(&self, caret: Option<Rect>) {
        let text = self.here().text.as_str();
        let selection = self.text().selection;
        let (start, end) = match selection.start().block == selection.end().block {
            true => (selection.start().at, selection.end().at),
            false => (selection.head.at, selection.head.at),
        };
        let units = |range: Range<usize>| to_utf16(text, range.start)..to_utf16(text, range.end);
        typing::tell(Told {
            text: text.to_owned(),
            selected: units(start..end),
            marked: self.marked.clone().map(units),
            caret,
        });
    }

    // ------------------------------------------------------------ the pointer

    fn press(&mut self, id: BlockId, flow: &Flow, e: &Event, cx: &mut Cx) {
        let Some(index) = self.doc.index_of(id) else {
            return;
        };
        self.leave_cell();
        self.slash = None;
        self.goal = None;
        self.selecting = true;
        let pos = Pos::new(index, flow.hit(e.pos));
        match e.clicks {
            0 | 1 => self.doc.place(pos, e.mods.shift),
            2 => self.doc.select_word(pos),
            _ => self.doc.select_block(index),
        }
        self.take_keys(cx);
    }

    /// Goes on selecting to wherever the pointer is, also in another block.
    fn drag(&mut self, e: &Event, cx: &mut Cx) {
        if e.phase == Phase::Ended {
            self.selecting = false;
            self.settle(cx);
            return;
        }
        if e.phase != Phase::Changed {
            return;
        }
        let Some((index, place)) = self.block_at(e.window_pos, cx) else {
            return;
        };
        if self.doc.blocks()[index].kind.has_text() {
            let flow = self.flow_of(index, cx);
            let at = flow.hit(pt(e.window_pos.x - place.x, e.window_pos.y - place.y));
            self.doc.place(Pos::new(index, at), true);
        } else {
            let from = self.doc.selection.anchor.block;
            self.doc.pick(from, index);
        }
    }

    /// The block at a height of the window, or the nearest that there is, and where it is.
    fn block_at(&self, point: Point, cx: &mut Cx) -> Option<(usize, Rect)> {
        let shown = visible(self.doc.blocks());
        let mut best: Option<(f32, usize, Rect)> = None;
        for (index, block) in self.doc.blocks().iter().enumerate() {
            if !shown[index] || block.kind.is_layout() {
                continue;
            }
            let Some(place) = cx.anchor(&format!("t{}", block.id.0)) else {
                continue;
            };
            let off = |at: f32, from: f32, length: f32| (from - at).max(at - from - length).max(0.);
            let far = off(point.y, place.y, place.h) * 8. + off(point.x, place.x, place.w);
            if best.as_ref().is_none_or(|(least, ..)| far < *least) {
                best = Some((far, index, place));
            }
        }
        best.map(|(_, index, place)| (index, place))
    }

    fn move_block(&mut self, id: BlockId, e: &Event, cx: &mut Cx) {
        match e.phase {
            Phase::Began => self.moving = Some(Moving { block: id, to: None }),
            Phase::Changed => {
                let over = self.block_at(e.window_pos, cx);
                let to = over.map(|(index, place)| {
                    (self.doc.blocks()[index].id, e.window_pos.y > place.y + place.h / 2.)
                });
                if let Some(moving) = &mut self.moving {
                    moving.to = to;
                }
            }
            _ => {
                let Some(Moving { block, to: Some((target, below)) }) = self.moving.take() else {
                    return;
                };
                let (Some(from), Some(to)) = (self.doc.index_of(block), self.doc.index_of(target)) else {
                    return;
                };
                let range = self.doc.moved_with(from);
                if range.contains(&to) {
                    return;
                }
                let indent = self.doc.blocks()[to].indent;
                let to = if below { subtree(self.doc.blocks(), to).end } else { to };
                self.doc.move_range(range, to, indent);
                self.touched(cx);
            }
        }
    }

    fn block_menu(&mut self, id: BlockId, cx: &mut Cx) {
        let Some(index) = self.doc.index_of(id) else {
            return;
        };
        if !self.doc.selected_blocks().contains(&index) {
            self.leave_cell();
            self.doc.pick(index, index);
        }
        let mut kinds = Menu::new("Turn Into");
        for (icon, title, pick) in choices() {
            if let Pick::Kind(kind) = pick
                && kind.has_text()
            {
                kinds = kinds
                    .action(title, move |this: &mut Editor, _, cx| {
                        this.doc.turn_into(kind.clone());
                        this.touched(cx);
                    })
                    .icon(icon);
            }
        }
        let act = |name: &'static str| move |this: &mut Editor, _: &Event, cx: &mut Cx| this.command(name, false, cx);
        let ask = |name: &'static str| {
            move |this: &mut Editor, _: &Event, cx: &mut Cx| {
                this.ask(name, cx);
            }
        };
        let mut menu = Menu::new("")
            .action("Cut", act("cut:"))
            .icon("scissors")
            .action("Copy", act("copy:"))
            .icon("doc.on.doc")
            .action("Paste", act("paste:"))
            .icon("doc.on.clipboard")
            .separator()
            .submenu(kinds)
            .submenu(self.color_menu(false, "Text Colour"))
            .submenu(self.color_menu(true, "Background"));
        let kind = self.doc.blocks()[index].kind.clone();
        if let BlockKind::Code { language } = &kind {
            let mut languages = Menu::new("Language");
            for name in LANGUAGES {
                languages = languages
                    .action(if name.is_empty() { "None" } else { name }, move |this: &mut Editor, _, cx| {
                        this.doc.change_block(id, |block| {
                            block.kind = BlockKind::Code { language: name.into() };
                        });
                        this.touched(cx);
                    });
                if name == language {
                    languages = languages.icon("checkmark");
                }
            }
            menu = menu.separator().submenu(languages);
        }
        if let BlockKind::Callout { .. } = &kind {
            let mut icons = Menu::new("Icon");
            for icon in ["💡", "ℹ️", "⚠️", "❗️", "✅", "❓", "📌", "🔥", "💬", "⭐️"] {
                icons = icons.action(icon, move |this: &mut Editor, _, cx| {
                    this.doc.change_block(id, |block| block.kind = BlockKind::Callout { icon: icon.into() });
                    this.touched(cx);
                });
            }
            menu = menu.separator().submenu(icons);
        }
        menu = menu
            .separator()
            .action("Duplicate", ask("Duplicate"))
            .icon("plus.square.on.square")
            .action("Move Up", ask("MoveUp"))
            .icon("arrow.up")
            .action("Move Down", ask("MoveDown"))
            .icon("arrow.down")
            .separator()
            .action("Delete", |this: &mut Editor, _, cx| {
                this.doc.delete_blocks();
                this.touched(cx);
            })
            .icon("trash");
        cx.context_menu(menu);
    }

    fn text_menu(&mut self, id: BlockId, flow: &Flow, e: &Event, cx: &mut Cx) {
        let Some(index) = self.doc.index_of(id) else {
            return;
        };
        let at = flow.hit(e.pos);
        let block = &self.doc.blocks()[index];
        let wrong = spelling::wrong(&block.text, cx);
        let word = wrong.iter().find(|word| word.start <= at && at <= word.end).cloned();
        let Some(word) = word.filter(|_| self.doc.selection.is_caret()) else {
            return self.block_menu(id, cx);
        };
        let shown = self.doc.blocks()[index].text.as_str()[word.clone()].to_owned();
        let mut menu = Menu::new("");
        for guess in spelling::guesses(&shown) {
            let (title, word) = (guess.clone(), word.clone());
            menu = menu.action(&title, move |this: &mut Editor, _, cx| {
                this.doc.place(Pos::new(index, word.start), false);
                this.doc.replace(word.clone(), &guess);
                this.touched(cx);
            });
        }
        let known = shown.clone();
        menu = menu
            .separator()
            .action("Ignore Spelling", move |_: &mut Editor, _, _| spelling::ignore(&shown))
            .action("Learn Spelling", move |_: &mut Editor, _, _| spelling::learn(&known))
            .separator()
            .action("Block…", move |this: &mut Editor, _, cx| this.block_menu(id, cx));
        cx.context_menu(menu);
    }

    fn table_menu(&mut self, id: BlockId, row: usize, column: usize, cx: &mut Cx) {
        let index = self.doc.index_of(id);
        let Some(BlockKind::Table(table)) = index.map(|index| &self.doc.blocks()[index].kind) else {
            return;
        };
        let (heads, first) = (table.header_row, table.header_column);
        let empty = vec![RichText::new(); table.columns()];
        let (above, below) = (empty.clone(), empty);
        cx.context_menu(
            Menu::new("")
                .action("Insert Row Above", move |this: &mut Editor, _, cx| {
                    let cells = above.clone();
                    this.change_table(id, cx, |table| table.rows.insert(row, cells));
                })
                .icon("arrow.up.to.line")
                .action("Insert Row Below", move |this: &mut Editor, _, cx| {
                    let cells = below.clone();
                    this.change_table(id, cx, |table| table.rows.insert(row + 1, cells));
                })
                .icon("arrow.down.to.line")
                .action("Insert Column Before", move |this: &mut Editor, _, cx| {
                    this.change_table(id, cx, |table| table.insert_column(column));
                })
                .icon("arrow.left.to.line")
                .action("Insert Column After", move |this: &mut Editor, _, cx| {
                    this.change_table(id, cx, |table| table.insert_column(column + 1));
                })
                .icon("arrow.right.to.line")
                .separator()
                .action("Header Row", move |this: &mut Editor, _, cx| {
                    this.change_table(id, cx, |table| table.header_row = !heads);
                })
                .icon(if heads { "checkmark" } else { "tablecells" })
                .action("Header Column", move |this: &mut Editor, _, cx| {
                    this.change_table(id, cx, |table| table.header_column = !first);
                })
                .icon(if first { "checkmark" } else { "tablecells" })
                .separator()
                .action("Delete Row", move |this: &mut Editor, _, cx| {
                    this.change_table(id, cx, |table| {
                        if table.rows.len() > 1 {
                            table.rows.remove(row);
                        }
                    });
                })
                .icon("trash")
                .action("Delete Column", move |this: &mut Editor, _, cx| {
                    this.change_table(id, cx, |table| table.remove_column(column));
                })
                .icon("trash")
                .separator()
                .action("Block…", move |this: &mut Editor, _, cx| this.block_menu(id, cx)),
        );
    }

    // ------------------------------------------------------------ databases in a page

    fn embed(&mut self, id: BlockId, database: &str, view: Option<String>, cx: &mut Cx) -> Entity<Records> {
        if let Some((known, records)) = self.embeds.get(&id)
            && known == database
        {
            return *records;
        }
        let records = Records::open(self.library, database, view, cx);
        let host = self.id.clone();
        records.update(cx, |records, _| records.host = host);
        self.embeds.insert(id, (database.to_owned(), records));
        records
    }

    /// Reads a query, if it is not known yet, and says what is wrong with it.
    fn query(&mut self, id: BlockId, language: &str, source: &str, cx: &mut Cx) -> Option<String> {
        let known = format!("{language}\n{source}");
        if let Some((read, fault)) = self.queries.get(&id)
            && *read == known
        {
            return fault.clone();
        }
        let (name, host) = (format!("inline:{}", id.0), self.id.clone());
        let read = self.library.update(cx, |library, _| library.workspace.set_inline(&name, &host, language, source));
        let fault = read.err();
        self.queries.insert(id, (known, fault.clone()));
        fault
    }

    // ------------------------------------------------------------ drawing

    /// The blocks in a range, which are all within `room`. `top` is where they start.
    fn draw_range(&mut self, range: Range<usize>, base: usize, room: f32, top: &mut f32, look: Look, cx: &mut Cx) -> Vec<Node> {
        let shown = visible(self.doc.blocks());
        let mut out = Vec::new();
        // Text that cannot be seen is one empty space, however much there is of it.
        let mut blank = 0.;
        let mut index = range.start;
        while index < range.end {
            if !shown[index] {
                index += 1;
                continue;
            }
            let block = &self.doc.blocks()[index];
            let depth = block.indent.saturating_sub(base);
            let own = room - depth as f32 * INDENT;
            let first = index == 0;
            let space = match &block.kind {
                BlockKind::Heading { level, .. } if !first => [22., 18., 14.][(*level as usize - 1).min(2)],
                _ => 0.,
            };
            if block.kind == BlockKind::Columns {
                let end = subtree(self.doc.blocks(), index).end;
                let columns: Vec<(usize, f32)> = self.columns_of(index).collect();
                let mut sides = row().gap(28).items_start().py(4);
                let start = *top;
                let mut lowest = start;
                for (column, share) in columns {
                    let width = self.column_width(index, share, own);
                    let inner = column + 1..subtree(self.doc.blocks(), column).end;
                    let depth = self.doc.blocks()[column].indent + 1;
                    let mut down = start;
                    let nodes = self.draw_range(inner, depth, width, &mut down, look, cx);
                    sides = sides.child(col().w(width).children(nodes));
                    lowest = lowest.max(down);
                }
                if blank > 0. {
                    out.push(col().h(std::mem::take(&mut blank)));
                }
                out.push(sides.pl(depth as f32 * INDENT));
                *top = lowest + 8.;
                index = end;
                continue;
            }
            let flow = block.kind.has_text().then(|| self.lay(index, own, look, cx));
            let kind = self.doc.blocks()[index].kind.clone();
            let is_text = !matches!(
                kind,
                BlockKind::Image { .. } | BlockKind::Bookmark { .. } | BlockKind::File { .. } | BlockKind::Equation | BlockKind::Code { .. }
            );
            if let Some(flow) = flow.as_ref().filter(|_| is_text) {
                let pad = if matches!(kind, BlockKind::Callout { .. }) { 24. } else { 0. };
                let height = flow.height + 5. + space + pad;
                let here = self.focused && self.doc.selection.head.block == index;
                if !here && (*top + height < self.seen.0 - SPARE || *top > self.seen.1 + SPARE) {
                    blank += height;
                    *top += height;
                    index += 1;
                    continue;
                }
                *top += height;
            } else {
                // Not known before it is drawn, but near enough to tell what is far away.
                *top += 60.;
            }
            if blank > 0. {
                out.push(col().h(std::mem::take(&mut blank)));
            }
            let content = self.draw_block(index, flow, own, look, cx);
            out.push(self.frame(index, depth, space, content, look));
            index += 1;
        }
        if blank > 0. {
            out.push(col().h(blank));
        }
        out
    }

    /// What is around every block: its place, its handle, and where another would go.
    fn frame(&self, index: usize, depth: usize, space: f32, content: Node, look: Look) -> Node {
        let block = &self.doc.blocks()[index];
        let id = block.id;
        let picked = self.doc.picked().is_some_and(|picked| picked.contains(&index));
        let target = self.moving.as_ref().and_then(|moving| moving.to).filter(|(to, _)| *to == id);
        let handle = self.hovered == Some(id) || self.moving.as_ref().is_some_and(|moving| moving.block == id);
        let left = depth as f32 * INDENT;
        let line = |top: bool| {
            let line = col().absolute().left(left).right(0).h(2).rounded(1).bg(look.accent);
            if top { line.top(-1.) } else { line.bottom(-1.) }
        };
        let grip = button(sign_grip(look))
            .key(format!("grip{}", id.0))
            .absolute()
            .left(left - 25.)
            .top(space + 1.)
            .w(18)
            .h(24)
            .rounded(5)
            .items_center()
            .justify_center()
            .hover(move |node| node.bg(look.hover()))
            .cursor(Cursor::Grab)
            .label("Move or change this block")
            .on_drag(move |this: &mut Editor, e, cx| this.move_block(id, e, cx))
            .on_click(move |this: &mut Editor, _, cx| this.block_menu(id, cx));
        stack()
            .key(format!("b{}", id.0))
            .w_full()
            .shrink(0.)
            .on_hover(move |this: &mut Editor, e, _| {
                if e.value > 0. {
                    this.hovered = Some(id);
                } else if this.hovered == Some(id) {
                    this.hovered = None;
                }
            })
            // The handle is outside the text, and is not to go away on the way there.
            .child(
                col()
                    .w_full()
                    .pt(space)
                    .pl(left)
                    .pb(5)
                    .child(content.when(picked, |node| node.bg(look.selection()).rounded(5))),
            )
            .child(handle.then_some(grip))
            .child(target.map(|(_, below)| line(!below)))
    }

    /// The text of a block, with the caret and what is selected.
    fn draw_text(&mut self, index: usize, flow: &Rc<Flow>, look: Look, cx: &mut Cx) -> Node {
        let block = &self.doc.blocks()[index];
        let (id, kind) = (block.id, block.kind.clone());
        let ink = self.face(block, look, cx).color;
        let selected = self
            .doc
            .selected()
            .find(|(at, _)| *at == index && self.cell.is_none())
            .map(|(_, range)| range)
            .filter(|_| !self.doc.selection.is_caret() && self.doc.picked().is_none());
        let wrong = match kind.is_verbatim() || !prefs::get().spelling {
            true => Vec::new(),
            false => spelling::wrong(&self.doc.blocks()[index].text, cx),
        };
        let head = self.doc.selection.head;
        let here = self.focused && self.cell.is_none() && head.block == index;
        // Not while it is typed.
        let wrong: Vec<_> = wrong.into_iter().filter(|word| !(here && word.end == head.at)).collect();
        let caret = (here && self.doc.selection.is_caret()).then(|| flow.caret(head.at, self.doc.marks_passed()));
        let hint = (self.doc.blocks()[index].text.is_empty()).then(|| self.hint(index, here)).flatten();
        let (one, two, three) = (flow.clone(), flow.clone(), flow.clone());
        let mut shape = stack()
            .key(format!("t{}", id.0))
            .w_full()
            .h(flow.height)
            .cursor(Cursor::Text)
            .on_press(move |this: &mut Editor, e, cx| this.press(id, &one, e, cx))
            .on_drag(|this: &mut Editor, e, cx| this.drag(e, cx))
            .on_click(move |this: &mut Editor, e, cx| {
                this.selecting = false;
                if let Some(link) = two.link(e.pos).filter(|_| e.clicks == 1 && !e.mods.shift) {
                    this.follow(&link, cx);
                }
                this.settle(cx);
            })
            .on_right_click(move |this: &mut Editor, e, cx| this.text_menu(id, &three, e, cx))
            .child(flow.draw(look, selected, &wrong, ink));
        if let Some(hint) = hint {
            let face = self.face(&self.doc.blocks()[index], look, cx);
            let says = text(hint).size(face.size).weight(face.weight).font(face.font).color(look.tertiary());
            shape = shape.child(row().absolute().left(0).top(0).h(face.line).items_center().passthrough().child(says));
        }
        if let Some(marked) = self.marked.clone().filter(|_| here) {
            let (from, to) = (flow.caret(marked.start, 0), flow.caret(marked.end, 0));
            let width = if to.y == from.y { to.x - from.x } else { 20. };
            shape = shape.child(col().absolute().left(from.x).top(from.y + from.h - 4.).w(width).h(1.5).bg(look.label()));
        }
        shape.child(caret.map(|caret| caret_node(caret, look)))
    }

    fn hint(&self, index: usize, here: bool) -> Option<String> {
        let alone = self.doc.blocks().len() == 1;
        Some(match &self.doc.blocks()[index].kind {
            BlockKind::Paragraph if here || alone => "Type “/” for blocks".into(),
            BlockKind::Heading { level, .. } => format!("Heading {level}"),
            BlockKind::Todo { .. } if here => "To-do".into(),
            BlockKind::Bullet | BlockKind::Numbered if here => "List".into(),
            BlockKind::Toggle { .. } => "Toggle".into(),
            BlockKind::Quote if here => "Quote".into(),
            BlockKind::Callout { .. } if here => "Callout".into(),
            BlockKind::Equation => "An equation as LaTeX has it".into(),
            BlockKind::Image { .. } if here => "Caption".into(),
            _ => return None,
        })
    }

    fn draw_block(&mut self, index: usize, flow: Option<Rc<Flow>>, room: f32, look: Look, cx: &mut Cx) -> Node {
        let block = self.doc.blocks()[index].clone();
        let id = block.id;
        let here = self.focused && self.cell.is_none() && self.doc.selection.head.block == index;
        let fill = block.background.map(|color| look.wash(color));
        let words = flow.as_ref().map(|flow| self.draw_text(index, flow, look, cx));
        let marked = |mark: Node, words: Node, line: f32| {
            row()
                .w(room)
                .items_start()
                .child(row().w(INDENT).h(line).shrink(0.).items_center().child(mark))
                .child(col().w(room - INDENT).child(words))
        };
        let line = self.face(&block, look, cx).line;
        let node = match (&block.kind, words) {
            (BlockKind::Bullet, Some(words)) => {
                let sign = ["•", "◦", "▪"][block.indent % 3];
                marked(text(sign).size(17).color(look.label()).ml(6), words, line)
            }
            (BlockKind::Numbered, Some(words)) => {
                let number = format!("{}.", ordinal(self.doc.blocks(), index));
                marked(text(number).size(14.5).font(Font::TABULAR).color(look.label()).ml(2).lines(1), words, line)
            }
            (BlockKind::Todo { checked }, Some(words)) => {
                let on = *checked;
                let shape = tick(on, look)
                    .label(if on { "Done" } else { "To do" })
                    .ax(Role::Checkbox)
                    .on_click(move |this: &mut Editor, _, cx| this.tick(id, cx));
                marked(shape, words, line)
            }
            (BlockKind::Toggle { .. } | BlockKind::Heading { toggle: Some(_), .. }, Some(words)) => {
                let open = block.kind.fold() == Some(true);
                let arrow = button(symbol("chevron.right").size(11).weight(700).color(look.secondary()))
                    .key(format!("fold{}", id.0))
                    .w(20)
                    .h(20)
                    .rounded(5)
                    .items_center()
                    .justify_center()
                    .rotate(if open { 90. } else { 0. })
                    .transition(Spring::SNAPPY)
                    .label(if open { "Fold" } else { "Unfold" })
                    .on_click(move |this: &mut Editor, _, cx| {
                        if let Some(index) = this.doc.index_of(id) {
                            this.doc.set_open(index, !open);
                            this.touched(cx);
                        }
                    });
                marked(arrow, words, line)
            }
            (BlockKind::Quote, Some(words)) => {
                row().w(room).child(col().w(3).rounded(2).bg(look.label().alpha(0.5)).mr(13)).child(words.w(room - 16.))
            }
            (BlockKind::Callout { icon }, Some(words)) => {
                let shown = markdown::callout_icon(icon);
                let sign = look::icon(shown, &PathBuf::new(), 20., look);
                return row()
                    .w(room)
                    .p(12)
                    .gap(10)
                    .rounded(10)
                    .bg(fill.unwrap_or(look.inset()))
                    .items_start()
                    .child(sign)
                    .child(words.w(room - 58.));
            }
            (BlockKind::Code { language }, Some(words)) => return self.draw_code(&block, language, words, room, here, look, cx),
            (BlockKind::Equation, Some(words)) => return self.draw_equation(&block, words, room, here, look, cx),
            (BlockKind::Image { source, width }, Some(words)) => {
                return self.draw_image(&block, source, *width, words, room, here, look, cx);
            }
            (BlockKind::File { source }, Some(words)) => {
                let file = self.library.read(cx).workspace.root().join(source);
                return row()
                    .w(room)
                    .p(9)
                    .gap(8)
                    .rounded(8)
                    .bg(look.inset())
                    .items_center()
                    .child(look::sign("doc", 18., look.secondary()))
                    .child(words.w(room - 80.))
                    .child(look::small_button("arrow.up.forward.square", "Open", look).on_click(
                        move |_: &mut Editor, _, cx| cx.open_url(&format!("file://{}", encode(&file.to_string_lossy()))),
                    ));
            }
            (BlockKind::Bookmark { url, description }, Some(words)) => {
                let to = url.clone();
                return col()
                    .w(room)
                    .p(12)
                    .gap(3)
                    .rounded(10)
                    .border(1, look.line())
                    .child(words.w(room - 24.))
                    .child((!description.is_empty()).then(|| text(description).size(13).color(look.secondary()).lines(2)))
                    .child(
                        text(url)
                            .size(12)
                            .color(look.accent)
                            .truncate()
                            .cursor(Cursor::Pointer)
                            .on_click(move |_: &mut Editor, _, cx| cx.open_url(&to)),
                    );
            }
            (_, Some(words)) => row().w(room).child(words.w(room)),
            (BlockKind::Divider, None) => col().w(room).py(11).child(col().h(1).w_full().bg(look.line())),
            (BlockKind::Table(table), None) => return self.draw_table(index, id, &table.clone(), room, look, cx),
            (BlockKind::Page { id: page }, None) => self.draw_link(page, room, look, cx),
            (BlockKind::Database { id: database, view: shown }, None) => {
                let there = self.library.read(cx).workspace.node(database).is_some();
                if !there {
                    text("This database is not there any more.").size(13).color(look.secondary())
                } else {
                    let records = self.embed(id, database, shown.clone(), cx);
                    records.update_if(cx, |records, _| records.fit(room));
                    col().w(room).child(view(&records))
                }
            }
            (BlockKind::Contents, None) => self.draw_contents(room, look),
            _ => col().h(4),
        };
        let frame = node.when(fill.is_some(), |node| node.bg(fill.unwrap_or(Color::TRANSPARENT)).rounded(6));
        if block.kind.has_text() {
            return frame;
        }
        // What has no text is a place for the caret all the same.
        frame
            .key(format!("t{}", id.0))
            .when(here, |node| node.border(2, look.accent.alpha(0.6)).rounded(6))
            .on_right_click(move |this: &mut Editor, _, cx| this.block_menu(id, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_code(&mut self, block: &Block, language: &str, words: Node, room: f32, here: bool, look: Look, cx: &mut Cx) -> Node {
        let id = block.id;
        let label = if language.is_empty() { "Plain" } else { language };
        let source = block.text.as_str().to_owned();
        let bar = row()
            .h(22)
            .items_center()
            .child(text(label).size(11.5).color(look.secondary()))
            .child(spacer())
            .child(look::small_button("doc.on.doc", "Copy", look).on_click(move |_: &mut Editor, _, _| {
                pasteboard::general().set(&[Item::Text(&source)]);
            }));
        let own = col()
            .w(room)
            .px(16)
            .pt(6)
            .pb(14)
            .rounded(10)
            .bg(block.background.map_or(look.inset(), |color| look.wash(color)))
            .child(bar)
            .child(words);
        if Dialect::of(language).is_none() {
            return own;
        }
        let fault = self.query(id, language, block.text.as_str(), cx);
        let name = format!("inline:{}", id.0);
        let result = if let Some(fault) = fault {
            text(fault).size(13).color(look.alarm()).py(4)
        } else if let Some(found) = self.library.read(cx).workspace.found_tasks(&name).map(<[_]>::to_vec) {
            self.draw_tasks(&found, room, look, cx)
        } else {
            let records = self.embed(id, &name, None, cx);
            records.update_if(cx, |records, _| records.fit(room));
            view(&records)
        };
        // The query itself is only there while it is written.
        col().w(room).gap(6).child((here || block.text.is_empty()).then_some(own)).child(result).when(!here, |node| {
            node.on_right_click(move |this: &mut Editor, _, cx| this.block_menu(id, cx)).child(
                row().justify_end().child(
                    look::small_button("chevron.left.forwardslash.chevron.right", "Edit Query", look).on_click(
                        move |this: &mut Editor, _, cx| {
                            if let Some(index) = this.doc.index_of(id) {
                                this.doc.place(Pos::new(index, usize::MAX), false);
                                this.take_keys(cx);
                            }
                        },
                    ),
                ),
            )
        })
    }

    fn draw_tasks(&mut self, groups: &[quire_core::tasks::TaskGroup], room: f32, look: Look, cx: &mut Cx) -> Node {
        let mut out = col().w(room).gap(2);
        let mut left = TASKS;
        for group in groups {
            out = out.child(group.title.as_ref().map(|title| text(title).size(14).weight(600).color(look.label()).pt(8)));
            for task in group.tasks.iter().take(left) {
                left -= 1;
                let (page, todo) = (task.page.clone(), task.todo.clone());
                let to = task.page.clone();
                let done = todo.done;
                let shown = task.text.without_comments();
                let face = Face::new(Font::SYSTEM, look::BODY, if done { look.tertiary() } else { look.label() });
                let face = Face { struck: done, ..face };
                let width = room - 30. - task.depth as f32 * 22.;
                let shape = tick(done, look).on_click(move |this: &mut Editor, _, cx| {
                    this.library.update(cx, |library, _| {
                        library.attempt("tick that off", |workspace| workspace.tick(&page, &todo, !done));
                        library.round += 1;
                    });
                });
                let words = crate::flow::plain(&shown, face, width, look, cx);
                out = out.child(
                    row()
                        .pl(task.depth as f32 * 22.)
                        .items_start()
                        .child(row().w(INDENT).h(23).items_center().child(shape))
                        .child(col().w(width).cursor(Cursor::Pointer).child(words).on_click(
                            move |_: &mut Editor, _, _| shell::open(to.clone()),
                        )),
                );
            }
        }
        if groups.iter().all(|group| group.tasks.is_empty()) {
            out = out.child(text("No tasks match.").size(13).color(look.secondary()));
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_equation(&mut self, block: &Block, words: Node, room: f32, here: bool, look: Look, cx: &mut Cx) -> Node {
        let id = block.id;
        let source = block.text.as_str();
        let shape = tex::drawn(source, true, cx).map(|drawn| {
            let scale = (room / drawn.width).min(1.15);
            image(drawn.file.as_path())
                .tint(look.label())
                .contain()
                .w(drawn.width * scale)
                .h((drawn.height + drawn.depth) * scale)
        });
        let fault = tex::fault(source, true);
        let edits = here || source.is_empty() || (shape.is_none() && fault.is_none());
        col()
            .w(room)
            .py(8)
            .gap(8)
            .items_center()
            .child(edits.then(|| col().w(room).p(16).rounded(10).bg(look.inset()).child(words)))
            .child(shape.map(|shape| {
                shape.cursor(Cursor::Pointer).on_click(move |this: &mut Editor, _, cx| {
                    if let Some(index) = this.doc.index_of(id) {
                        this.leave_cell();
                        this.doc.place(Pos::new(index, usize::MAX), false);
                        this.take_keys(cx);
                    }
                })
            }))
            .child(fault.map(|(says, command)| {
                col()
                    .w(room)
                    .gap(4)
                    .child(text(says).size(12.5).color(look.alarm()))
                    .child(command.map(|command| text(command).size(12).mono().color(look.secondary())))
            }))
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_image(&mut self, block: &Block, source: &str, width: Option<f32>, words: Node, room: f32, here: bool, look: Look, cx: &mut Cx) -> Node {
        let id = block.id;
        if source.contains("://") {
            // Nothing is fetched without being asked for.
            let to = source.to_owned();
            return col()
                .w(room)
                .p(12)
                .rounded(10)
                .bg(look.inset())
                .child(text(source).size(13).color(look.accent).truncate())
                .on_click(move |_: &mut Editor, _, cx| cx.open_url(&to));
        }
        let file = self.library.read(cx).workspace.root().join(source);
        let (w, h) = image_size(&file.to_string_lossy()).unwrap_or((3, 2));
        let share = width.unwrap_or_else(|| (w as f32 / 2. / room).min(1.));
        let wide = (room * share).max(40.);
        let grip = col()
            .key(format!("size{}", id.0))
            .absolute()
            .right(4)
            .top(0)
            .bottom(0)
            .w(14)
            .cursor(Cursor::ResizeX)
            .justify_center()
            .items_center()
            .child(col().w(5).h(36).rounded(3).bg(rgba(0x000000a0)).border(1, rgba(0xffffffb0)))
            .on_drag(move |this: &mut Editor, e, cx| {
                match e.phase {
                    Phase::Began => this.sizing = Some((id, share - e.window_pos.x / room)),
                    Phase::Changed => {
                        let Some((_, from)) = this.sizing.filter(|(own, _)| *own == id) else {
                            return;
                        };
                        let wanted = (from + e.window_pos.x / room).clamp(0.08, 1.);
                        this.doc.change_block(id, |block| {
                            if let BlockKind::Image { width, .. } = &mut block.kind {
                                *width = Some((wanted * 100.).round() / 100.);
                            }
                        });
                    }
                    _ => this.sizing = None,
                }
                this.touched(cx);
            });
        let index = self.doc.index_of(id).unwrap_or(0);
        let picture = stack()
            .w(wide)
            .h(wide * h as f32 / w.max(1) as f32)
            .child(image(file.as_path()).size_full().rounded(8))
            .child((self.hovered == Some(id)).then_some(grip))
            .on_press(move |this: &mut Editor, _, cx| {
                this.leave_cell();
                this.doc.pick(index, index);
                this.take_keys(cx);
            })
            .on_right_click(move |this: &mut Editor, _, cx| this.block_menu(id, cx));
        let caption = !block.text.is_empty() || here;
        col().w(room).gap(4).py(4).child(picture).child(caption.then_some(words))
    }

    fn draw_link(&self, page: &str, room: f32, look: Look, cx: &mut Cx) -> Node {
        let workspace = &self.library.read(cx).workspace;
        let Some(node) = workspace.node(page) else {
            return text("This page is not there any more.").size(14).color(look.secondary());
        };
        let to = page.to_owned();
        row()
            .w(room)
            .h(28)
            .px(4)
            .gap(7)
            .rounded(6)
            .items_center()
            .hover(move |node| node.bg(look.hover()))
            .cursor(Cursor::Pointer)
            .child(look::page_icon(node, workspace.root(), 19., look))
            .child(text(node.title()).size(look::BODY).weight(500).color(look.label()).truncate())
            .on_click(move |_: &mut Editor, _, _| shell::open(to.clone()))
    }

    fn draw_contents(&self, room: f32, look: Look) -> Node {
        let heads = self.doc.blocks().iter().filter_map(|block| match block.kind {
            BlockKind::Heading { level, .. } => Some((block.id, level, block.text.as_str().to_owned())),
            _ => None,
        });
        let rows = heads.map(|(id, level, title)| {
            text(title)
                .size(14)
                .color(look.secondary())
                .truncate()
                .pl(f32::from(level - 1) * 18.)
                .py(3)
                .cursor(Cursor::Pointer)
                .on_click(move |this: &mut Editor, _, cx| {
                    if let Some(index) = this.doc.index_of(id) {
                        this.doc.place(Pos::new(index, 0), false);
                        this.take_keys(cx);
                        this.settle(cx);
                    }
                })
        });
        col().w(room).children(rows)
    }

    fn draw_table(&mut self, index: usize, id: BlockId, table: &Table, room: f32, look: Look, cx: &mut Cx) -> Node {
        let mut rows = Vec::new();
        for (row_at, cells) in table.rows.iter().enumerate() {
            let mut line = row().w(room).items_stretch();
            for column in 0..cells.len() {
                let flow = self.lay_cell(index, row_at, column, room, look, cx);
                let active = self
                    .cell
                    .as_ref()
                    .filter(|cell| cell.block == id && (cell.row, cell.column) == (row_at, column) && self.focused);
                let caret = active.filter(|cell| cell.text.selection.is_caret()).map(|cell| {
                    caret_node(flow.caret(cell.text.selection.head.at, cell.text.marks_passed()), look)
                });
                let selected = active.map(|cell| cell.text.selection).filter(|selection| !selection.is_caret());
                let selected = selected.map(|Selection { anchor, head }| anchor.at.min(head.at)..anchor.at.max(head.at));
                let heads = (table.header_row && row_at == 0) || (table.header_column && column == 0);
                let (one, two) = (flow.clone(), flow.clone());
                let last = column + 1 == cells.len();
                let edge = col()
                    .key(format!("edge{}-{row_at}-{column}", id.0))
                    .absolute()
                    .right(-4.)
                    .top(0)
                    .bottom(0)
                    .w(8)
                    .cursor(Cursor::ResizeX)
                    .on_drag(move |this: &mut Editor, e, cx| this.move_edge(id, column, room, e, cx));
                let own = stack()
                    .key(format!("c{}-{row_at}-{column}", id.0))
                    .w_full()
                    .h(flow.height)
                    .child(flow.draw(look, selected, &[], look.label()))
                    .child(caret);
                let own = stack()
                    .w(room * table.width(column) / 100.)
                    .px(10)
                    .py(6)
                    .border_b(1, look.line())
                    .when(!last, |node| node.border_r(1, look.line()))
                    .when(heads, |node| node.bg(look.inset()))
                    .cursor(Cursor::Text)
                    .on_press(move |this: &mut Editor, e, cx| {
                        let known = this.cell.as_ref().is_some_and(|cell| {
                            cell.block == id && (cell.row, cell.column) == (row_at, column)
                        });
                        if known || this.enter_cell(id, row_at, column, cx) {
                            let at = one.hit(pt(e.pos.x - 10., e.pos.y - 6.));
                            match e.clicks {
                                0 | 1 => this.text_mut().place(Pos::new(0, at), e.mods.shift && known),
                                2 => this.text_mut().select_word(Pos::new(0, at)),
                                _ => this.text_mut().select_block(0),
                            }
                            this.take_keys(cx);
                        }
                    })
                    .on_drag(move |this: &mut Editor, e, _| {
                        if e.phase == Phase::Changed {
                            let at = two.hit(pt(e.pos.x - 10., e.pos.y - 6.));
                            this.text_mut().place(Pos::new(0, at), true);
                        }
                    })
                    .on_right_click(move |this: &mut Editor, _, cx| this.table_menu(id, row_at, column, cx))
                    .child(own)
                    .child((!last).then_some(edge));
                line = line.child(own);
            }
            rows.push(line);
        }
        let more = self.hovered == Some(id);
        let add = |name: &str, says: &str| look::small_button(name, says, look);
        let count = (table.rows.len(), table.columns());
        let bar = row()
            .h(26)
            .gap(2)
            .items_center()
            .child(more.then(|| {
                add("plus.rectangle", "Add Row").on_click(move |this: &mut Editor, _, cx| {
                    this.change_table(id, cx, |table| table.rows.push(vec![RichText::new(); count.1]));
                })
            }))
            .child(more.then(|| {
                add("plus.rectangle.portrait", "Add Column").on_click(move |this: &mut Editor, _, cx| {
                    this.change_table(id, cx, |table| table.insert_column(count.1));
                })
            }));
        col()
            .key(format!("t{}", id.0))
            .w(room)
            .child(col().w(room).rounded(8).border(1, look.line()).clip().children(rows))
            .child(bar)
    }

    fn move_edge(&mut self, id: BlockId, column: usize, room: f32, e: &Event, cx: &mut Cx) {
        let table = self.doc.index_of(id).and_then(|index| match &self.doc.blocks()[index].kind {
            BlockKind::Table(table) => Some(table.clone()),
            _ => None,
        });
        match (e.phase, table) {
            (Phase::Began, Some(table)) => {
                self.leave_cell();
                self.edge = Some((id, column, table));
            }
            (Phase::Changed, Some(_)) => {
                let Some((_, _, before)) = self.edge.clone().filter(|(own, at, _)| (*own, *at) == (id, column)) else {
                    return;
                };
                let share = (e.pos.x - 4.) / room * 100.;
                self.doc.change_block(id, |block| {
                    if let BlockKind::Table(table) = &mut block.kind {
                        table.move_edge(&before, column, share);
                    }
                });
                self.touched(cx);
            }
            _ => self.edge = None,
        }
    }

    /// The list for `/`, below the caret.
    fn draw_slash(&mut self, look: Look, cx: &mut Cx) -> Option<Node> {
        let chosen = self.slash.as_ref()?.chosen;
        let offers = self.offers();
        let caret = self.caret(cx)?;
        let body = cx.anchor("body")?;
        // On the side with more room, and no taller than that. What the page cuts off loses its shadow too.
        let below = cx.window_size().h - caret.y - caret.h - 20.;
        let above = caret.y - PAGE_TOP - 20.;
        let wanted = (offers.len() as f32 * 26. + 12.).min(320.);
        let under = below >= wanted || below >= above;
        let height = wanted.min(if under { below } else { above }).max(38.);
        let y = caret.y - body.y;
        let top = if under { y + caret.h + 6. } else { y - height - 6. };
        let left = (caret.x - body.x).min(self.width - 250.).max(0.);
        let rows = offers.iter().enumerate().map(|(index, (icon, title, _))| {
            look::menu_row(icon, title, index == chosen, look)
                .shrink(0.)
                .on_hover(move |this: &mut Editor, e, _| {
                    if e.value > 0. && let Some(slash) = &mut this.slash {
                        slash.chosen = index;
                    }
                })
                .on_press(move |this: &mut Editor, _, cx| {
                    this.choose(index, cx);
                    this.take_keys(cx);
                })
        });
        let from = (chosen as f32 * 26. + 32. - height).max(0.);
        cx.scroll_to("slash", pt(0., from), false);
        let list = col().key("slash").scroll_y().size_full().p(6).children(rows);
        Some(look::floating(250., height, list).absolute().left(left).top(top))
    }

    /// The buttons over what is selected.
    fn draw_bar(&mut self, look: Look, cx: &mut Cx) -> Option<Node> {
        let selection = self.text().selection;
        if !self.focused || self.selecting || selection.is_caret() || self.text().picked().is_some() {
            return None;
        }
        let start = selection.start();
        let key = match &self.cell {
            Some(_) => self.key_here(),
            None => format!("t{}", self.doc.blocks()[start.block].id.0),
        };
        let place = cx.anchor(&key)?;
        let body = cx.anchor("body")?;
        let flow = match &self.cell {
            Some(_) => self.flow_here(cx),
            None => self.flow_of(start.block, cx),
        };
        let caret = flow.caret(start.at, 0);
        let buttons: [(&str, &str, &str, fn(&mut Style) -> &mut bool); 6] = [
            ("bold", "Bold", "Bold", |style| &mut style.bold),
            ("italic", "Italic", "Italic", |style| &mut style.italic),
            ("underline", "Underline", "Underline", |style| &mut style.underline),
            ("strikethrough", "Strikethrough", "Strikethrough", |style| &mut style.strike),
            ("chevron.left.forwardslash.chevron.right", "Code", "InlineCode", |style| &mut style.code),
            ("function", "Equation", "InlineEquation", |style| &mut style.math),
        ];
        let square = |name: &str, says: &str, on: bool| {
            row()
                .w(30)
                .h(28)
                .rounded(8)
                .items_center()
                .justify_center()
                .hover(move |node| node.bg(look.hover()))
                .tooltip(says)
                .label(says)
                .child(symbol(name).size(13).weight(600).color(if on { look.accent } else { look.label() }))
        };
        let mut bar = row().px(5).h(38).gap(1).items_center();
        for (icon, says, id, flag) in buttons {
            let on = self.text().has_style(flag);
            bar = bar.child(square(icon, says, on).on_press(move |this: &mut Editor, _, cx| {
                this.ask(id, cx);
                this.take_keys(cx);
            }));
        }
        bar = bar
            .child(square("link", "Link", false).on_click(|this: &mut Editor, _, cx| this.add_link(cx)))
            .child(square("paintbrush.pointed", "Text Colour", false).on_click(|this: &mut Editor, _, cx| {
                this.take_keys(cx);
                cx.context_menu(this.color_menu(false, ""));
            }))
            .child(square("highlighter", "Background", false).on_click(|this: &mut Editor, _, cx| {
                this.take_keys(cx);
                cx.context_menu(this.color_menu(true, ""));
            }));
        let left = (place.x - body.x + caret.x - 20.).min(self.width - 292.).max(0.);
        // Over the selection, or under it at the very top of the window.
        let over = place.y + caret.y - 46.;
        let top = if over < PAGE_TOP + 8. { place.y + caret.y + caret.h + 8. } else { over } - body.y;
        Some(look::floating(292., 38., bar).absolute().left(left).top(top))
    }
}

impl View for Editor {
    fn render(&mut self, cx: &mut Cx) -> Node {
        self.catch_up(cx);
        let look = Look::of(cx);
        if self.laid.len() > 4000 {
            self.laid.clear();
        }
        let count = self.doc.blocks().len();
        let mut top = 0.;
        let blocks = self.draw_range(0..count, 0, self.width, &mut top, look, cx);
        let (slash, bar) = (self.draw_slash(look, cx), self.draw_bar(look, cx));
        stack()
            .key("body")
            .w(self.width)
            .child(col().w(self.width).children(blocks).child(
                // Below the last line there is always room to go on.
                col().w_full().h(180).cursor(Cursor::Text).on_press(|this: &mut Editor, _, cx| {
                    this.leave_cell();
                    this.doc.start_below();
                    this.take_keys(cx);
                    this.touched(cx);
                }),
            ))
            .child(bar)
            .child(slash)
    }
}

/// What it calls its own Markdown among what is copied.
pub const OWN: &str = "co.shoze.quire.markdown";

/// Where the toolbar ends and the page can be seen.
const PAGE_TOP: f32 = 52.;

const LANGUAGES: [&str; 19] = [
    "", "bash", "c", "cpp", "css", "go", "html", "java", "javascript", "json", "kotlin", "markdown", "python",
    "ruby", "rust", "sql", "swift", "typescript", "yaml",
];

fn sign_grip(look: Look) -> Node {
    symbol("line.3.horizontal").size(12).color(look.tertiary())
}

/// A circle to tick.
pub fn tick(on: bool, look: Look) -> Node {
    let (name, color) = if on { ("checkmark.circle.fill", look.accent) } else { ("circle", look.tertiary()) };
    row().w(20).h(20).items_center().justify_center().cursor(Cursor::Pointer).child(symbol(name).size(16).color(color))
}

fn caret_node(caret: Rect, look: Look) -> Node {
    let height = (caret.h * 0.86).min(caret.h);
    col()
        .absolute()
        .left(caret.x - 1.)
        .top(caret.y + (caret.h - height) / 2.)
        .w(2)
        .h(height)
        .rounded(1)
        .bg(look.accent)
        .passthrough()
        .breathe(1.1, 0.)
}

/// A path as an address has it.
pub fn encode(path: &str) -> String {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte);
    let part = |byte: u8| if plain(byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") };
    path.bytes().map(part).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_found_by_what_is_typed() {
        assert!(fits("Heading 1", "head"));
        assert!(fits("Heading 1", "h1"));
        assert!(fits("To-do List", "tl"));
        assert!(!fits("Quote", "x"));
    }

    #[test]
    fn paths_become_addresses() {
        assert_eq!(encode("/a b/ä.md"), "/a%20b/%C3%A4.md");
    }
}
