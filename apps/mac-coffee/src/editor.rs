//! The text of a page: its blocks, the caret, and what each key does. How that changes the text is the
//! core's to know; this shows it, and turns points and keys into places and changes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use coffee::pasteboard::{self, Item};
use coffee::*;
use objc2::AnyThread;
use objc2_app_kit::NSImage;
use objc2_foundation::NSString;
use quire_core::block::{Table, ordinal, parent, subtree, visible};
use quire_core::edit::{Document, Found, Pos, Selection, Unit};
use quire_core::latex::Problem;
use quire_core::marks::Mark;
use quire_core::date::{self, Stamp};
use quire_core::query::Dialect;
use quire_core::store::{Node as Page, Typeface};
use quire_core::{Block, BlockId, BlockKind, Color as Ink, RichText, Style, code, markdown};

use crate::colors::{self, System};
use crate::flow::{Badge, Face, Flow};
use crate::library::Library;
use crate::look::{self, Look};
use crate::records::Records;
use crate::tex::Drawn;
use crate::typing::{self, Input, Told, from_utf16, to_utf16};
use crate::{finding, prefs, shell, spelling, tex};

/// How much further in each level is.
const INDENT: f32 = 26.;
/// How far a block's handle hangs out into the margin.
const GRIP: f32 = 46.;
const BLINK: Duration = Duration::from_millis(530);
/// Text this far outside the window is laid out, but not drawn.
const SPARE: f32 = 700.;
/// How long after a change the page is written.
const SOON: Duration = Duration::from_millis(500);

/// A cell of a table that is being written in.
struct Cell {
    block: BlockId,
    row: usize,
    column: usize,
    text: Document,
}

/// The list that comes up for a `/`, an `@` or a `[[`.
struct Popup {
    /// Where what opened it is in the text, and which text that is.
    at: usize,
    within: String,
    trigger: char,
    chosen: usize,
    /// Whether the `[[` was not typed, but put there to ask which page a link is to lead to.
    asked: bool,
    /// The link that this one is to take the place of.
    was: Option<RichText>,
    /// Whether it asks for a view of a database.
    views: bool,
}

/// What stands before a line of that list.
#[derive(Clone)]
enum Sign {
    /// The icon that a page has of its own.
    Own(String),
    Symbol(&'static str),
    Letters(&'static str),
    Tinted(&'static str, Ink),
}

/// A line of that list.
#[derive(Clone)]
struct Offer {
    icon: Sign,
    title: String,
    /// What its shortcut is, or which day.
    detail: String,
    pick: Pick,
}

/// The area between where the pointer was pressed beside the text and where it is held, seen from the top left of
/// the text, so that it moves along with the page.
#[derive(Clone, Copy)]
struct Band {
    from: Point,
    /// The block there, which may not be drawn any more by the time the page has moved on.
    block: usize,
    /// Nowhere until the pointer has moved, as it is only a click so far.
    to: Option<Point>,
    /// Whether it started below all blocks, where a click starts a new line.
    below: bool,
}

/// Where a link is typed, in place of the bar over a selection.
struct LinkField {
    /// What is to lead there, and which text that is in.
    range: Range<usize>,
    block: usize,
    within: String,
    typed: String,
}

pub struct Find {
    pub words: String,
    pub with: String,
    pub replaces: bool,
    pub found: Vec<Found>,
    pub shown: usize,
    /// The field that is to be given the keys.
    pub asks: std::cell::Cell<Option<finding::Field>>,
}

/// Blocks that are being dragged by the handle of one.
struct Moving {
    block: BlockId,
    /// Which block they would go to, and on which side of it.
    to: Option<(BlockId, Side)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Above,
    Below,
    /// Beside it, in a column of its own.
    Before,
    After,
}

/// A text as it was laid out, and what for.
struct Laid {
    text: RichText,
    marks: Vec<Mark>,
    badges: Vec<Badge>,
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
    /// What it was at when that failed, which has been told.
    failed: Option<u64>,
    round: u64,
    cell: Option<Cell>,
    laid: HashMap<(BlockId, usize, usize), Laid>,
    marked: Option<Range<usize>>,
    pub focused: bool,
    /// Where the caret would be in a line long enough, while it goes up and down.
    goal: Option<f32>,
    selecting: bool,
    /// Which button of the bar over a selection the pointer is over.
    bar_over: Option<usize>,
    hovered: Option<BlockId>,
    moving: Option<Moving>,
    popup: Option<Popup>,
    link: Option<LinkField>,
    band: Option<Band>,
    /// How large pictures are, in points.
    sizes: RefCell<HashMap<PathBuf, Option<(f32, f32)>>>,
    /// The block with a link that was asked for in the `/` menu. Return makes a page of it.
    apart: Option<BlockId>,
    /// Whether the caret is seen just now, and what has it blink.
    caret_on: bool,
    blink: Option<Timer>,
    /// Whether it is known how far down the block that is drawn next is.
    known: bool,
    pub find: Option<Find>,
    embeds: HashMap<BlockId, (String, Entity<Records>)>,
    /// The parts of queries as they were last read, and what is wrong with them.
    queries: HashMap<BlockId, (String, Option<String>)>,
    /// How many of the tasks that queries found are shown, where that is more than at first.
    limits: HashMap<BlockId, usize>,
    /// The last equation of each block that worked.
    worked: HashMap<BlockId, Drawn>,
    /// The edge between two columns of a table that the pointer is over.
    near_edge: Option<(BlockId, usize)>,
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
    Subpage,
    /// Asks which page it is to lead to.
    Link,
    Database,
    /// Asks which database is to be shown.
    View,
    Query,
    Mention { id: String, title: String },
    /// A database that there is, as one of its views shows it.
    Shown { id: String, view: Option<String> },
    Date(Stamp),
    Color(Option<Ink>, bool),
}

fn choices() -> Vec<Offer> {
    let offer = |icon, title: &str, id: &str, pick| Offer {
        icon,
        title: title.to_owned(),
        detail: prefs::get().keybinds.shown(id).unwrap_or_default(),
        pick,
    };
    let heading = |letters, title, id, level| {
        offer(Sign::Letters(letters), title, id, Pick::Kind(BlockKind::Heading { level, toggle: None }))
    };
    let kind = |symbol, title, id, kind| offer(Sign::Symbol(symbol), title, id, Pick::Kind(kind));
    let other = |symbol, title, pick| offer(Sign::Symbol(symbol), title, "", pick);
    let toggle = BlockKind::Heading { level: 2, toggle: Some(true) };
    vec![
        kind("text.alignleft", "Text", "PlainText", BlockKind::Paragraph),
        heading("H1", "Heading 1", "Heading1", 1),
        heading("H2", "Heading 2", "Heading2", 2),
        heading("H3", "Heading 3", "Heading3", 3),
        kind("checkmark.square", "To-do List", "TodoList", BlockKind::Todo { checked: false }),
        kind("list.bullet", "Bulleted List", "BulletList", BlockKind::Bullet),
        kind("list.number", "Numbered List", "NumberedList", BlockKind::Numbered),
        kind("chevron.right.circle", "Toggle List", "ToggleList", BlockKind::Toggle { open: true }),
        kind("chevron.right.square", "Toggle Heading", "", toggle),
        kind("text.quote", "Quote", "QuoteBlock", BlockKind::Quote),
        kind("exclamationmark.bubble", "Callout", "CalloutBlock", BlockKind::Callout { icon: "💡".into() }),
        kind("curlybraces", "Code", "CodeBlock", BlockKind::Code { language: String::new() }),
        kind("function", "Equation", "", BlockKind::Equation),
        kind("minus", "Divider", "", BlockKind::Divider),
        kind("tablecells", "Table", "", BlockKind::Table(Table::new(3, 3))),
        kind("rectangle.split.2x1", "Columns", "", BlockKind::Columns),
        kind("list.bullet.indent", "Table of Contents", "", BlockKind::Contents),
        other("photo", "Image", Pick::Image),
        other("paperclip", "File", Pick::File),
        other("doc.badge.plus", "Page", Pick::Subpage),
        other("arrow.up.right", "Link to Page", Pick::Link),
        other("tablecells.badge.ellipsis", "Database", Pick::Database),
        other("rectangle.on.rectangle", "View of a Database", Pick::View),
        other("text.magnifyingglass", "Query of Notes", Pick::Query),
    ]
}

fn color_choices(typed: &str) -> Vec<Offer> {
    // Colours would crowd the list, so they wait to be asked for.
    if typed.len() < 2 {
        return Vec::new();
    }
    let both = Ink::ALL.into_iter().flat_map(|color| [(color, false), (color, true)]);
    let offer = |(color, background): (Ink, bool)| Offer {
        icon: Sign::Tinted(if background { "a.square.fill" } else { "character" }, color),
        title: if background { format!("{} Background", color.label()) } else { color.label().to_owned() },
        detail: String::new(),
        pick: Pick::Color(Some(color), background),
    };
    both.map(offer).collect()
}

/// Whether something of the `/` menu can be in a cell, which has only text.
fn fits_in_cell(pick: &Pick) -> bool {
    match pick {
        Pick::Kind(BlockKind::Code { .. } | BlockKind::Equation) | Pick::Link | Pick::Color(..) => true,
        Pick::Kind(kind) => Document::fits_in_cell(kind),
        _ => false,
    }
}

/// How well a name fits what was typed, less being better: where that is in it, or whether it at least has
/// all of its letters.
pub fn matches(text: &str, typed: &str) -> Option<usize> {
    let (text, typed) = (text.to_lowercase(), typed.to_lowercase());
    if let Some(at) = text.find(&typed) {
        return Some(at);
    }
    let mut rest = text.chars();
    typed.chars().filter(|c| !c.is_whitespace()).all(|wanted| rest.any(|c| c == wanted)).then_some(1000)
}

/// Whether what is before a place is code or an equation, and stays as it is typed.
fn is_source(block: &Block, at: usize) -> bool {
    let before = at.checked_sub(1).and_then(|before| block.text.style_of(before));
    before.is_some_and(|(_, style)| style.code || style.math)
}

/// Whether a link leads to a page, be it one that is yet to be made.
fn is_mention(link: &str) -> bool {
    ["page:", "wiki:"].iter().any(|kind| link.starts_with(kind))
}

/// Opens an address that is in a file. Only these: a link in a file from elsewhere must not start other
/// things.
pub fn open_link(link: &str, cx: &mut Cx) {
    if may_open(link) {
        cx.open_url(link);
    }
}

fn may_open(link: &str) -> bool {
    ["https://", "http://", "mailto:"].iter().any(|scheme| link.starts_with(scheme))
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
            failed: None,
            round,
            cell: None,
            laid: HashMap::new(),
            marked: None,
            focused: false,
            goal: None,
            selecting: false,
            bar_over: None,
            hovered: None,
            moving: None,
            popup: None,
            link: None,
            band: None,
            sizes: RefCell::default(),
            apart: None,
            caret_on: true,
            blink: None,
            known: true,
            find: None,
            embeds: HashMap::new(),
            queries: HashMap::new(),
            limits: HashMap::new(),
            worked: HashMap::new(),
            near_edge: None,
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

    /// Writes the page, if there is anything new in it. What cannot be written stays here, for when it can
    /// be, and that is only told once.
    pub fn flush(&mut self, cx: &mut Cx) {
        self.save = None;
        let revision = self.doc.revision();
        if revision == self.saved {
            return;
        }
        let again = self.failed == Some(revision);
        let (id, blocks) = (self.id.clone(), self.doc.blocks().to_vec());
        let done = self.library.update(cx, |library, _| {
            library.attempt_again(again, "save the page", |workspace| workspace.save_blocks(&id, &blocks))
        });
        match done {
            Some(_) => (self.saved, self.failed) = (revision, None),
            None => self.failed = Some(revision),
        }
    }

    /// Shows the caret, and starts it blinking afresh.
    fn wake(&mut self, cx: &mut Cx) {
        self.caret_on = true;
        if let Some(me) = self.me.filter(|_| self.focused) {
            self.blink = Some(cx.every(BLINK, &me, |this: &mut Editor, _| this.caret_on = !this.caret_on));
        }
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
            self.save = Some(cx.after(SOON, &me, |this: &mut Editor, cx| {
                // Letters that are still being put together are not written yet.
                if this.marked.is_none() {
                    this.flush(cx);
                }
            }));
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
            self.doc.place(selection.anchor, false);
            self.doc.place(selection.head, true);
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
    pub fn take_keys(&mut self, cx: &mut Cx) {
        let Some(me) = self.me else {
            return;
        };
        self.focused = true;
        self.wake(cx);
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

    /// Starts a line at the top of the page, as Return in the title does.
    pub fn enter_from_title(&mut self, cx: &mut Cx) {
        self.start(cx);
        let first = &self.doc.blocks()[0];
        if !first.text.is_empty() || !first.kind.has_text() {
            self.doc.enter();
            self.doc.place(Pos::default(), false);
        }
        self.touched(cx);
    }

    /// How large a picture is by itself, in points, so that one from a sharp screen is not twice as large as what it
    /// shows.
    fn size_of(&self, path: &Path) -> Option<(f32, f32)> {
        *self.sizes.borrow_mut().entry(path.to_owned()).or_insert_with(|| {
            let (wide, high) = image_size(&path.to_string_lossy())?;
            let own = NSImage::initByReferencingFile(NSImage::alloc(), &NSString::from_str(&path.to_string_lossy()));
            let own = own.map(|image| image.size()).filter(|size| size.width > 0. && size.height > 0.);
            Some(own.map_or((wide as f32, high as f32), |size| (size.width as f32, size.height as f32)))
        })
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
                if on {
                    self.link = None;
                    self.wake(cx);
                } else {
                    if self.leave_popup() {
                        self.touched(cx);
                    }
                    self.marked = None;
                    self.blink = None;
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
                self.close_link(&text, cx);
                self.open_popup(&text);
            }
            Input::Command(name, shift) => return self.command(&name, shift, cx),
        }
        self.goal = None;
        self.narrow(cx);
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
        if self.popup.is_some() {
            let count = self.offers(cx).len().max(1);
            let popup = self.popup.as_mut().expect("there is one");
            match name {
                "moveUp:" => return popup.chosen = (popup.chosen + count - 1) % count,
                "moveDown:" => return popup.chosen = (popup.chosen + 1) % count,
                "insertNewline:" | "insertTab:" => {
                    let chosen = popup.chosen.min(count - 1);
                    return self.choose(chosen, cx);
                }
                "cancelOperation:" => {
                    if self.leave_popup() {
                        self.touched(cx);
                    }
                    return;
                }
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
            "deleteToBeginningOfLine:" => self.erase_to_line_start(cx),
            "deleteToBeginningOfParagraph:" => self.text_mut().erase(Unit::Block, false),
            "deleteToEndOfLine:" | "deleteToEndOfParagraph:" => self.text_mut().erase(Unit::Block, true),
            "insertNewline:" if shift => self.text_mut().break_line(),
            "insertNewline:" if self.cell.is_some() => return self.step_cell(1, 0, cx),
            "insertNewline:" => match &self.here().kind {
                BlockKind::Page { id } | BlockKind::Database { id, .. } => {
                    shell::open(id.clone());
                    return;
                }
                _ if self.stands_apart(cx) => self.doc.set_apart(),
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
        self.narrow(cx);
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

    fn erase_to_line_start(&mut self, cx: &mut Cx) {
        let head = self.text().selection.head;
        let start = self.flow_here(cx).line_ends(head.at).start;
        let whole = start == 0 || !self.text().selection.is_caret() || self.text().picked().is_some();
        match start {
            _ if whole => self.text_mut().erase(Unit::Block, false),
            // At the start of a line, what is before it is the end of the one above.
            start if start == head.at => self.text_mut().erase(Unit::Character, false),
            start => {
                self.text_mut().place(Pos { at: start, ..head }, true);
                self.text_mut().erase(Unit::Block, false);
            }
        }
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
        let (rows, columns) = (table.rows.len(), table.columns());
        let to = match right {
            0 => Some((row as isize + down, column)),
            _ => {
                let at = (row * columns + column).checked_add_signed(right);
                if at == Some(rows * columns) {
                    // Tab in the last cell adds a row.
                    self.doc.change_block(block, |block| {
                        if let BlockKind::Table(table) = &mut block.kind {
                            table.rows.push(vec![RichText::new(); columns]);
                        }
                    });
                }
                at.map(|at| ((at / columns) as isize, at % columns))
            }
        };
        let rows = self.table(index).map_or(0, |table| table.rows.len()) as isize;
        match to.filter(|(row, _)| (0..rows).contains(row)) {
            Some((row, column)) => {
                self.enter_cell(block, row as usize, column, cx);
                self.text_mut().place(Pos::new(0, usize::MAX), false);
            }
            None => {
                self.leave_cell();
            }
        }
        self.touched(cx);
    }

    fn table(&self, index: usize) -> Option<&Table> {
        match &self.doc.blocks().get(index)?.kind {
            BlockKind::Table(table) => Some(table),
            _ => None,
        }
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
                let find = self.find.get_or_insert_with(|| Find {
                    words: String::new(),
                    with: String::new(),
                    replaces: false,
                    found: Vec::new(),
                    shown: 0,
                    asks: Default::default(),
                });
                find.replaces |= id == "ReplaceInPage";
                find.asks.set(Some(finding::Field::Words));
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

    /// Has the bar over a selection make way for a field to type a link in: for what is selected, or for the
    /// link that the caret is in.
    fn add_link(&mut self, cx: &mut Cx) {
        let selection = self.text().selection;
        let (start, end) = (selection.start(), selection.end());
        let (range, typed) = match self.text().link_at(end) {
            Some((range, link)) if selection.is_caret() => (range, link),
            found if start.block == end.block && start != end => {
                (start.at..end.at, found.map(|(_, link)| link).unwrap_or_default())
            }
            _ => return,
        };
        self.link = Some(LinkField { range, block: start.block, within: self.key_here(), typed });
        cx.focus("link");
    }

    /// Gives the keys back to the page.
    fn leave_link(&mut self, cx: &mut Cx) -> Option<LinkField> {
        let field = self.link.take()?;
        self.take_keys(cx);
        Some(field)
    }

    fn finish_link(&mut self, cx: &mut Cx) {
        let Some(LinkField { range, block, within, typed }) = self.leave_link(cx) else {
            return;
        };
        if within != self.key_here() {
            return;
        }
        let address = match typed.trim().to_owned() {
            address if address.is_empty() || address.contains(':') => address,
            address => format!("https://{address}"),
        };
        let text = self.text_mut();
        text.place(Pos::new(block, range.start), false);
        text.place(Pos::new(block, range.end), true);
        let link = Some(address).filter(|address| !address.is_empty());
        text.restyle(|style| style.link = link.clone());
        text.place(Pos::new(block, range.end), false);
        self.touched(cx);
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
        // None has a tick if the text has several.
        let current = self.me.as_ref().zip(self.text().color(background));
        look::colors_menu(name, current, move |this: &mut Editor, color, cx| {
            // In a table, all of the cell, unless there is a selection.
            if this.cell.is_some() && this.text().selection.is_caret() {
                this.text_mut().select_block(0);
            }
            this.color(color, background, cx);
        })
    }

    fn follow(&mut self, link: &str, cx: &mut Cx) {
        if link.starts_with("wiki:") {
            // A link to a page that is not there makes it.
            self.flush(cx);
            let page = self.id.clone();
            let made = self.library.update(cx, |library, _| {
                library.attempt("make the page", |workspace| workspace.make_wanted(&page, link))
            });
            if let Some(id) = made {
                shell::open(id);
            }
        } else if let Some(id) = quire_core::links::page_of(link) {
            self.flush(cx);
            shell::open(id.to_owned());
        } else {
            open_link(link, cx);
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

    /// Shows or hides where to type what is to be put in place of what is found.
    pub fn show_replace(&mut self, on: bool) {
        if let Some(find) = &mut self.find {
            find.replaces = on;
            find.asks.set(Some(finding::Field::Words));
        }
    }

    pub fn find_step(&mut self, forward: bool, cx: &mut Cx) {
        // The page may have changed since.
        self.look_for(cx);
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
            // It may be folded away in something.
            let mut up = parent(self.doc.blocks(), found.block);
            while let Some(index) = up {
                if self.doc.blocks()[index].kind.fold() == Some(false) {
                    self.doc.set_open(index, true);
                }
                up = parent(self.doc.blocks(), index);
            }
            self.doc.place(at(range.start), false);
            self.doc.place(at(range.end), true);
            self.settle(cx);
        }
    }

    /// Puts what is to be there instead in the place that is shown, or in all of them.
    pub fn replace_found(&mut self, all: bool, cx: &mut Cx) {
        // The page may have changed since.
        self.look_for(cx);
        let Some(find) = self.find.as_ref().filter(|find| !find.found.is_empty()) else {
            return;
        };
        let with = find.with.clone();
        let these = if all { find.found.clone() } else { vec![find.found[find.shown].clone()] };
        self.doc.replace_found(&these, &with);
        self.touched(cx);
        self.look_for(cx);
        // On to the next, and not to what has just been put there if that has the same words in it.
        let last = &these[0];
        let past = (last.block, last.cell, last.range.start + with.len());
        if let Some(find) = &mut self.find {
            let next = find.found.iter().position(|found| (found.block, found.cell, found.range.start) >= past);
            find.shown = next.filter(|_| !all).unwrap_or(0);
        }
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

    // ------------------------------------------------------------ the list for `/`, `@` and `[[`

    /// Brings up the list for what was just typed, if it is something that has one.
    fn open_popup(&mut self, typed: &str) {
        let head = self.text().selection.head;
        let block = self.here();
        let Some(trigger) = typed.chars().next().filter(|c| matches!(c, '/' | '@' | '[')) else {
            return;
        };
        let text = &block.text.as_str()[..head.at];
        let link = trigger == '[';
        let mark = if link { "[[" } else { &typed[..trigger.len_utf8()] };
        if block.kind.is_verbatim() || !text.ends_with(mark) || is_source(block, head.at) {
            return;
        }
        let at = head.at - mark.len();
        // `and/or` and `me@home` are only text.
        let before = text[..at].chars().next_back();
        if link || before.is_none_or(char::is_whitespace) {
            let within = self.key_here();
            self.popup = Some(Popup { at, within, trigger, chosen: 0, asked: false, was: None, views: false });
        }
    }

    /// Makes a link of `[[Name]]` once it is typed to its end.
    fn close_link(&mut self, typed: &str, cx: &mut Cx) {
        let head = self.text().selection.head;
        let block = self.here();
        let text = &block.text.as_str()[..head.at];
        if !typed.ends_with(']') || !text.ends_with("]]") || block.kind.is_verbatim() || is_source(block, head.at) {
            return;
        }
        let Some(start) = text.rfind("[[").filter(|start| text.len() - start > 4) else {
            return;
        };
        let workspace = &self.library.read(cx).workspace;
        let link = markdown::read_inline(&workspace.understand(&self.id, &format!(" {}", &text[start..])));
        let Some(run) = link.runs().last().filter(|run| run.style.link.is_some()) else {
            return;
        };
        let (label, link) = (link.as_str().trim().to_owned(), run.style.link.clone().unwrap_or_default());
        self.popup = None;
        let text = self.text_mut();
        text.replace(start..head.at, "");
        text.restyle(|style| style.link = Some(link.clone()));
        text.insert_plain(&label);
        text.restyle(|style| style.link = None);
    }

    /// What was typed after what opened the list, while the caret is still there.
    fn asked(&self) -> Option<&str> {
        let popup = self.popup.as_ref().filter(|popup| popup.within == self.key_here())?;
        let text = self.here().text.as_str();
        let start = popup.at + popup.trigger.len_utf8();
        let held = self.text().selection.is_caret() && text.get(popup.at..)?.starts_with(popup.trigger);
        // Of `[[` only the first is the trigger.
        held.then(|| text.get(start..self.text().selection.head.at).map(|text| text.trim_start_matches('[')))?
    }

    /// Closes the list once what was typed no longer leads anywhere.
    fn narrow(&mut self, cx: &mut Cx) {
        if self.popup.is_none() {
            return;
        }
        let none = self.offers(cx).is_empty();
        let gone = self.asked().is_none_or(|typed| none && typed.contains(' ') || typed.len() > 40);
        if gone {
            self.popup = None;
        } else if let Some(popup) = &mut self.popup {
            popup.chosen = 0;
        }
    }

    fn offers(&self, cx: &mut Cx) -> Vec<Offer> {
        let (Some(popup), Some(typed)) = (&self.popup, self.asked()) else {
            return Vec::new();
        };
        let workspace = &self.library.read(cx).workspace;
        let sign = |node: &Page| match &node.look.icon {
            Some(own) => Sign::Own(own.clone()),
            None => Sign::Symbol(if node.is_database() { "tablecells" } else { "doc.text" }),
        };
        let mut found: Vec<(usize, Offer)> = Vec::new();
        if popup.views {
            for node in workspace.nodes() {
                for (index, view) in node.database.iter().flat_map(|database| database.views.iter().enumerate()) {
                    let Some(score) = matches(&format!("{} {}", node.title(), view.name), typed) else {
                        continue;
                    };
                    let view_of = (index > 0).then(|| view.id.clone());
                    let pick = Pick::Shown { id: node.row.id.clone(), view: view_of };
                    let (title, detail) = (node.title().to_owned(), view.name.clone());
                    found.push((score, Offer { icon: sign(node), title, detail, pick }));
                }
            }
            found.sort_by(|(_, a), (_, b)| a.title.cmp(&b.title));
        } else if popup.trigger == '/' {
            let all = choices().into_iter().chain(color_choices(typed));
            let all = all.filter(|offer| self.cell.is_none() || fits_in_cell(&offer.pick));
            found.extend(all.filter_map(|offer| Some((matches(&offer.title, typed)?, offer))));
        } else {
            // `[[` is only for pages.
            let days = [("Today", 0), ("Tomorrow", 1), ("Yesterday", -1), ("Next Week", 7)];
            for (title, days) in days.into_iter().filter(|_| popup.trigger == '@') {
                if let Some(score) = matches(title, typed) {
                    let day = Stamp::today().date + chrono::Duration::days(days);
                    let (icon, detail) = (Sign::Symbol("calendar"), date::written(day));
                    let pick = Pick::Date(Stamp::day(day));
                    found.push((score, Offer { icon, title: title.to_owned(), detail, pick }));
                }
            }
            for node in workspace.nodes().filter(|node| node.row.id != self.id) {
                if let Some(score) = matches(node.title(), typed) {
                    let title = node.title().to_owned();
                    let pick = Pick::Mention { id: node.row.id.clone(), title: title.clone() };
                    found.push((score + 1, Offer { icon: sign(node), title, detail: String::new(), pick }));
                }
            }
            found.sort_by(|(_, a), (_, b)| a.title.cmp(&b.title));
        }
        found.sort_by_key(|(score, _)| *score);
        found.truncate(40);
        found.into_iter().map(|(_, offer)| offer).collect()
    }

    /// Asks which page a link is to lead to, in the same list that `[[` brings up.
    fn ask_for_page(&mut self, was: Option<RichText>) {
        let (at, within) = (self.text().selection.head.at, self.key_here());
        self.text_mut().insert_plain("[[");
        self.popup = Some(Popup { at, within, trigger: '[', chosen: 0, asked: true, was, views: false });
    }

    /// Closes the list. What was only typed for it goes away again, and what that took the place of
    /// comes back.
    fn leave_popup(&mut self) -> bool {
        let here = self.key_here();
        let Some(popup) = self.popup.take().filter(|popup| popup.asked) else {
            return false;
        };
        let head = self.text().selection.head;
        if popup.within != here || head.at <= popup.at {
            return false;
        }
        self.text_mut().replace(popup.at..head.at, "");
        if let Some(was) = popup.was {
            let text = self.text_mut();
            let id = text.blocks()[head.block].id;
            text.change_block(id, |block| block.text.replace_with(popup.at..popup.at, &was));
        }
        true
    }

    /// Whether the link that the caret is after is to be a block of its own: one to a page within this
    /// one, which it would be the next time the page is read, or one that was asked for as such.
    fn stands_apart(&self, cx: &mut Cx) -> bool {
        self.doc.lone_link().is_some_and(|id| {
            let node = self.library.read(cx).workspace.node(id);
            let within = node.is_some_and(|node| node.parent.as_ref() == Some(&self.id) && !node.is_database());
            within || self.apart == Some(self.here().id)
        })
    }

    /// Puts in a link with a space after it, to go on behind.
    fn mention(&mut self, label: &str, link: String) {
        let text = self.text_mut();
        text.restyle(|style| style.link = Some(link.clone()));
        text.insert_plain(label);
        text.restyle(|style| style.link = None);
        text.insert_plain(" ");
    }

    fn choose(&mut self, index: usize, cx: &mut Cx) {
        let pick = self.offers(cx).into_iter().nth(index).map(|offer| offer.pick);
        let (Some(popup), Some(pick)) = (self.popup.take(), pick) else {
            return;
        };
        let at = self.text().selection.head.at;
        self.text_mut().replace(popup.at..at.max(popup.at), "");
        let Some(me) = self.me else {
            return;
        };
        match pick {
            Pick::Kind(BlockKind::Code { .. }) if self.cell.is_some() => {
                self.text_mut().toggle_style(|style| &mut style.code);
            }
            Pick::Kind(BlockKind::Equation) if self.cell.is_some() => {
                self.text_mut().toggle_style(|style| &mut style.math);
            }
            Pick::Kind(BlockKind::Columns) => {
                let mut blocks = vec![Block::new(BlockKind::Columns, "")];
                for _ in 0..2 {
                    blocks.push(Block::new(BlockKind::Column { share: 1. }, "").indented(1));
                    blocks.push(Block::default().indented(2));
                }
                self.doc.insert_blocks(blocks);
                // One starts in the first of them.
                let last = self.doc.selection.head.block;
                self.doc.place(Pos::new(last - 2, 0), false);
            }
            Pick::Kind(kind) if kind.has_text() && (self.here().text.is_empty() || !kind.is_verbatim()) => {
                self.text_mut().turn_into(kind);
            }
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
            Pick::Subpage | Pick::Database => {
                let id = self.id.clone();
                let database = matches!(pick, Pick::Database);
                let made = self.library.update(cx, |library, _| {
                    library.attempt("make the page", |workspace| match database {
                        true => workspace.add_database(Some(&id), "New Database"),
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
            Pick::Link => self.ask_for_page(None),
            Pick::View => {
                self.ask_for_page(None);
                if let Some(popup) = &mut self.popup {
                    popup.views = true;
                }
            }
            Pick::Shown { id, view } => {
                self.doc.insert_blocks(vec![Block::new(BlockKind::Database { id, view }, "")]);
                self.flush(cx);
            }
            Pick::Query => {
                let kind = BlockKind::Code { language: "base".into() };
                // With the caret after it, what it finds is there to be seen.
                self.doc.insert_blocks(vec![Block::new(kind, ALL_NOTES), Block::default()]);
            }
            Pick::Color(color, background) => self.text_mut().set_block_color(color, background),
            Pick::Mention { id, title } => {
                self.apart = popup.asked.then(|| self.here().id);
                self.mention(&title, format!("page:{id}"));
            }
            Pick::Date(day) => self.mention(&date::written(day.date), format!("date:{day}")),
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
        let mut face = match &block.kind {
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
        };
        face.line = tex::line_height(&block.text, face.size, face.line);
        face
    }

    /// How wide the text of a block is that has `room` for itself and what stands before it.
    fn room(kind: &BlockKind, room: f32) -> f32 {
        let taken = match kind {
            kind if kind.is_list() || kind.fold().is_some() => INDENT,
            BlockKind::Quote => 18.,
            BlockKind::Callout { .. } => 32. + SIGN + 12.,
            BlockKind::Code { .. } => 32.,
            BlockKind::Equation => 50.,
            BlockKind::Bookmark { .. } => 26.,
            BlockKind::File { .. } => 50. + text_advance(SHOW, 12., 400, Font::SYSTEM),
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
                return room - depth as f32 * INDENT - Self::pad(&blocks[index]) * 2.;
            }
            above = quire_core::block::parent(blocks, up);
        }
        room - depth as f32 * INDENT - Self::pad(&blocks[index]) * 2.
    }

    /// What a block has around it for the colour behind it.
    fn pad(block: &Block) -> f32 {
        let boxed = matches!(block.kind, BlockKind::Callout { .. });
        if block.background.is_some() && !boxed { 4. } else { 0. }
    }

    fn column_width(&self, all: usize, share: f32, room: f32) -> f32 {
        let shares = self.columns_of(all).map(|(_, share)| share).collect::<Vec<_>>();
        let gaps = GRIP * (shares.len().max(1) - 1) as f32;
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
        let badges = self.badges(&text, cx);
        if let Some(laid) = self.laid.get(&key)
            && !math
            && (laid.face, laid.width) == (face, width)
            && laid.marks == marks
            && laid.text == text
            && laid.badges == badges
        {
            return laid.flow.clone();
        }
        let flow = Rc::new(Flow::new(&text, &marks, &badges, face, width, open, cx));
        self.laid.insert(key, Laid { text, marks, badges, face, width, flow: flow.clone() });
        flow
    }

    /// The icons before links to pages.
    fn badges(&self, text: &RichText, cx: &mut Cx) -> Vec<Badge> {
        if text.runs().iter().all(|run| run.style.link.is_none()) {
            return Vec::new();
        }
        let workspace = &self.library.read(cx).workspace;
        let mut before = None;
        let found = text.ranges().filter_map(|(range, style)| {
            let link = style.link.as_ref();
            // A link may be split into runs of different styles.
            if std::mem::replace(&mut before, link) == link {
                return None;
            }
            let node = workspace.node(quire_core::links::page_of(link?)?)?;
            let icon = node.look.icon.clone();
            Some(Badge { at: range.start, icon, database: node.is_database(), root: workspace.root().into() })
        });
        found.collect()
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
        let width = room * table.width(column) / 100. - 17.;
        let text = table.rows[row][column].clone();
        let mut face = Face::new(Font::SYSTEM, CELL, look.label()).weight(if bold { 600 } else { 400 });
        face.line = tex::line_height(&text, face.size, face.line);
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
        self.wake(cx);
        let timer = cx.after(Duration::from_millis(24), &me, |this: &mut Editor, cx| {
            this.timers.clear();
            let caret = this.caret(cx);
            this.tell(caret);
            let Some(caret) = caret.filter(|_| !this.selecting) else {
                return;
            };
            let window = cx.window_size();
            let scroll = cx.scroll("page");
            let (top, bottom) = (80., window.h - 40.);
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
        if self.leave_popup() {
            self.touched(cx);
        }
        self.leave_cell();
        self.goal = None;
        // What leads to a page does so at once. Other links are as easily clicked while writing.
        let link = flow.link(e.pos).filter(|_| e.clicks <= 1 && !e.mods.shift);
        if let Some(link) = link.filter(|link| e.mods.cmd || is_mention(link)) {
            return self.follow(&link, cx);
        }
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
        self.scroll_past(e.window_pos, cx);
    }

    /// Dragging past an edge brings more of the page into view.
    fn scroll_past(&self, at: Point, cx: &mut Cx) {
        let page = cx.scroll("page");
        let by = match at.y {
            y if y < shell::top() + 20. => -12.,
            y if y > cx.window_size().h - 20. => 12.,
            _ => return,
        };
        let most = (page.content.h - page.viewport.h).max(0.);
        cx.scroll_to("page", pt(page.offset.x, (page.offset.y + by).clamp(0., most)), false);
    }

    /// Pressed on the page, but not in the text: from the space on either side of it, one selects whole blocks.
    /// Below a short page, all of the window is there to go on writing in.
    pub fn press_beside(&mut self, at: Point, cx: &mut Cx) {
        let Some(body) = cx.anchor("body") else {
            return;
        };
        let beside = !(body.x..body.x + body.w).contains(&at.x);
        if beside || at.y > body.y + body.h {
            self.start_band(at, !beside, cx);
        }
    }

    fn start_band(&mut self, at: Point, below: bool, cx: &mut Cx) {
        let (Some(body), Some((block, _))) = (cx.anchor("body"), self.block_at(at, cx)) else {
            return;
        };
        self.take_keys(cx);
        if self.leave_popup() {
            self.touched(cx);
        }
        self.leave_cell();
        self.goal = None;
        self.band = Some(Band { from: pt(at.x - body.x, at.y - body.y), block, to: None, below });
        self.selecting = true;
    }

    /// Selects the blocks that the band is over.
    pub fn drag_band(&mut self, e: &Event, cx: &mut Cx) {
        /// Less is only an unsteady click.
        const LEAST: f32 = 4.;
        let Some(mut band) = self.band else {
            return;
        };
        if e.phase != Phase::Changed {
            if e.phase == Phase::Ended {
                self.release_band(cx);
            }
            return;
        }
        let (Some(body), Some((block, place))) = (cx.anchor("body"), self.block_at(e.window_pos, cx)) else {
            return;
        };
        let to = pt(e.window_pos.x - body.x, e.window_pos.y - body.y);
        if band.to.is_none() && (to.y - band.from.y).abs().max((to.x - band.from.x).abs()) < LEAST {
            return;
        }
        band.to = Some(to);
        self.band = Some(band);
        let (top, bottom) = (band.from.y.min(to.y) + body.y, band.from.y.max(to.y) + body.y);
        if block != band.block || (place.y < bottom && top < place.y + place.h) {
            self.doc.pick(band.block, block);
        } else {
            self.unpick();
        }
        self.scroll_past(e.window_pos, cx);
    }

    fn unpick(&mut self) {
        if self.doc.picked().is_some() {
            self.doc.place(self.doc.selection.head, false);
        }
    }

    /// The button is let go of, perhaps without the pointer having moved at all.
    pub fn release_band(&mut self, cx: &mut Cx) {
        let Some(band) = self.band.take() else {
            return;
        };
        self.selecting = false;
        match band {
            Band { to: None, below: true, .. } => {
                self.doc.start_below();
                self.touched(cx);
            }
            Band { to: None, .. } => self.unpick(),
            _ => {}
        }
        self.settle(cx);
    }

    fn draw_band(&self, look: Look) -> Option<Node> {
        let Band { from, to: Some(to), .. } = self.band? else {
            return None;
        };
        let band = col().absolute().left(from.x.min(to.x)).top(from.y.min(to.y));
        let band = band.w((to.x - from.x).abs()).h((to.y - from.y).abs()).passthrough();
        Some(band.bg(look.accent.alpha(0.08)).border(1, look.accent.alpha(0.4)))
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
                let to = self.side_at(e.window_pos, cx);
                if let Some(moving) = &mut self.moving {
                    moving.to = to;
                }
            }
            _ => {
                let Some(Moving { block, to: Some((target, side)) }) = self.moving.take() else {
                    return;
                };
                self.leave_cell();
                let (Some(from), Some(target)) = (self.doc.index_of(block), self.doc.index_of(target)) else {
                    return;
                };
                let range = self.doc.moved_with(from);
                if range.contains(&target) {
                    return;
                }
                let indent = self.doc.blocks()[target].indent;
                match side {
                    Side::Above => self.doc.move_range(range, target, indent),
                    // Below something that is folded out is within it.
                    Side::Below if self.doc.blocks()[target].kind.fold() == Some(true) => {
                        self.doc.move_range(range, target + 1, indent + 1);
                    }
                    Side::Below => {
                        let end = subtree(self.doc.blocks(), target).end;
                        self.doc.move_range(range, end, indent);
                    }
                    Side::Before => self.doc.move_beside(range, target, false),
                    Side::After => self.doc.move_beside(range, target, true),
                }
                self.touched(cx);
            }
        }
    }

    /// Which block something dragged is over, and on which side of it.
    fn side_at(&self, at: Point, cx: &mut Cx) -> Option<(BlockId, Side)> {
        let shown = visible(self.doc.blocks());
        let mut beside = None;
        for (index, block) in self.doc.blocks().iter().enumerate() {
            if !shown[index] || block.kind.is_layout() {
                continue;
            }
            let Some(place) = cx.anchor(&format!("b{}", block.id.0)) else {
                continue;
            };
            if !(place.y..place.y + place.h).contains(&at.y) || !(place.x..place.x + place.w).contains(&at.x) {
                continue;
            }
            let left = place.x + GRIP;
            let edge = ((place.w - GRIP) * 0.15).min(36.);
            let side = match at {
                at if at.x < place.x + 14. => Side::Before,
                at if at.x > place.x + place.w - edge => Side::After,
                at if at.y < place.y + place.h / 2. => Side::Above,
                _ => Side::Below,
            };
            if at.x >= left {
                return Some((block.id, side));
            }
            // Its handle is beside it, where the pointer still is when a block is dragged straight up or
            // down. What is there may also be the end of the column before.
            beside = Some((block.id, side));
        }
        beside
    }

    fn block_menu(&mut self, id: BlockId, cx: &mut Cx) {
        let Some(index) = self.doc.index_of(id) else {
            return;
        };
        if !self.doc.selected_blocks().contains(&index) {
            self.leave_cell();
            self.doc.pick(index, index);
        }
        let menu = self.edit_menu(Menu::new(""));
        cx.context_menu(self.about_block(menu, index));
    }

    fn edit_menu(&self, menu: Menu) -> Menu {
        let act = |name: &'static str| move |this: &mut Editor, _: &Event, cx: &mut Cx| this.command(name, false, cx);
        menu.action("Cut", act("cut:"))
            .icon("scissors")
            .action("Copy", act("copy:"))
            .icon("doc.on.doc")
            .action("Paste", act("paste:"))
            .icon("doc.on.clipboard")
            .separator()
    }

    fn about_block(&self, menu: Menu, index: usize) -> Menu {
        let mut kinds = Menu::new("Turn Into");
        for Offer { icon, title, pick, .. } in choices() {
            if let Pick::Kind(kind) = pick
                && kind.has_text()
            {
                let icon = if let Sign::Symbol(name) = icon { name } else { "textformat.size" };
                kinds = kinds
                    .action(&title, move |this: &mut Editor, _, cx| {
                        this.doc.turn_into(kind.clone());
                        this.touched(cx);
                    })
                    .icon(icon);
            }
        }
        let ask = |name: &'static str| {
            move |this: &mut Editor, _: &Event, cx: &mut Cx| {
                this.ask(name, cx);
            }
        };
        let mut menu = menu
            .submenu(kinds)
            .icon("arrow.triangle.2.circlepath")
            .submenu(self.color_menu(false, "Text Colour"))
            .icon("character")
            .submenu(self.color_menu(true, "Background"))
            .icon("a.square.fill");
        let block = &self.doc.blocks()[index];
        let id = block.id;
        if let (BlockKind::Image { source, width }, Some(me)) = (&block.kind, self.me) {
            let (source, width) = (source.clone(), *width);
            let choice = |menu: Menu, title: &str, share: Option<f32>| {
                let on = match (width, share) {
                    (Some(width), Some(share)) => (width - share).abs() < 0.01,
                    (width, share) => width == share,
                };
                let set = move |this: &mut Editor, _: &Event, cx: &mut Cx| {
                    this.doc.change_block(id, |block| {
                        if let BlockKind::Image { width, .. } = &mut block.kind {
                            *width = share;
                        }
                    });
                    this.touched(cx);
                };
                menu.action(title, set).checked(&me, move |_: &Editor| on)
            };
            let sizes = choice(Menu::new("Width"), "Automatic", None).separator();
            let sizes = [25, 50, 75, 100].into_iter().fold(sizes, |menu, percent| {
                choice(menu, &format!("{percent}%"), Some(percent as f32 / 100.))
            });
            menu = menu.submenu(sizes).icon("arrow.left.and.right");
            if !is_web(&source) {
                menu = menu
                    .action("Save Image As…", move |this: &mut Editor, _, cx| this.save_picture(&source, cx))
                    .icon("square.and.arrow.down");
            }
        }
        if let Some(url) = web_link(block).filter(|_| block.kind == BlockKind::Paragraph) {
            menu = menu
                .action("Show as Bookmark", move |this: &mut Editor, _, cx| {
                    this.doc.change_block(id, |block| {
                        if block.text.as_str().trim() == url {
                            block.text = RichText::new();
                        }
                        block.kind = BlockKind::Bookmark { url: url.clone(), description: String::new() };
                    });
                    this.touched(cx);
                })
                .icon("bookmark");
        }
        menu.separator()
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
            .icon("trash")
    }

    fn save_picture(&mut self, source: &str, cx: &mut Cx) {
        let Some(me) = self.me else {
            return;
        };
        let picture = self.library.read(cx).workspace.root().join(source);
        let name = picture.file_name().unwrap_or_default().to_string_lossy().into_owned();
        cx.save_panel(SavePanel::new().name(&name), &me, move |this: &mut Editor, e, cx| {
            if e.paths.is_empty() {
                return;
            }
            let to = PathBuf::from(&e.paths[0]);
            this.library.update(cx, |library, _| {
                library.attempt("save the picture", |_| {
                    // Copied onto itself, there would be nothing left of it.
                    if to.canonicalize().ok() == Some(picture.canonicalize()?) {
                        return Ok(());
                    }
                    std::fs::copy(&picture, &to).map(|_| ())
                })
            });
        });
    }

    /// The menu of a block of code with what it can be written in.
    fn language_menu(&mut self, id: BlockId, cx: &mut Cx) {
        let language = |name: &str| match name {
            "Plain Text" => String::new(),
            "SQL Query" => "sqlseal".into(),
            name => name.to_lowercase(),
        };
        let menu = LANGUAGES.into_iter().fold(Menu::new(""), |menu, name| {
            menu.action(name, move |this: &mut Editor, _, cx| {
                this.doc.change_block(id, |block| block.kind = BlockKind::Code { language: language(name) });
                this.touched(cx);
            })
        });
        cx.context_menu(menu);
    }

    fn callout_menu(&mut self, id: BlockId, cx: &mut Cx) {
        let menu = CALLOUTS.into_iter().fold(Menu::new(""), |menu, icon| {
            menu.action(icon, move |this: &mut Editor, _, cx| {
                this.doc.change_block(id, |block| block.kind = BlockKind::Callout { icon: icon.into() });
                this.touched(cx);
            })
        });
        cx.context_menu(menu);
    }

    /// What there is to do about a word that is spelt wrong.
    fn spelling_menu(&self, menu: Menu, text: &str, word: Range<usize>) -> Menu {
        let shown = text[word.clone()].to_owned();
        let guesses = spelling::guesses(&shown);
        let none = guesses.is_empty();
        let mut menu = guesses.into_iter().fold(menu, |menu, guess| {
            let (title, word) = (guess.clone(), word.clone());
            menu.action(&title, move |this: &mut Editor, _, cx| {
                let block = this.text().selection.head.block;
                this.text_mut().place(Pos::new(block, word.start), false);
                this.text_mut().replace(word.clone(), &guess);
                this.touched(cx);
            })
        });
        if none {
            menu = menu.section_header("No Guesses Found");
        }
        let known = shown.clone();
        menu.separator()
            .action("Ignore Spelling", move |_: &mut Editor, _, _| spelling::ignore(&shown))
            .action("Learn Spelling", move |_: &mut Editor, _, _| spelling::learn(&known))
            .separator()
    }

    /// What there is to do about a link.
    fn link_menu(&self, menu: Menu, range: Range<usize>, link: &str) -> Menu {
        let mention = is_mention(link);
        let dated = link.starts_with("date:");
        let mut menu = menu;
        if !dated {
            let (to, own) = (link.to_owned(), range.clone());
            let open = if mention { "Open Page" } else { "Open Link" };
            menu = menu
                .action(open, move |this: &mut Editor, _, cx| this.follow(&to, cx))
                .icon("arrow.up.right")
                .action("Change Link…", move |this: &mut Editor, _, cx| {
                    let block = this.text().selection.head.block;
                    this.text_mut().place(Pos::new(block, own.start), false);
                    if !mention {
                        return this.add_link(cx);
                    }
                    let was = this.text().blocks()[block].text.slice(own.clone());
                    this.text_mut().replace(own.clone(), "");
                    this.text_mut().restyle(|style| style.link = None);
                    this.ask_for_page(Some(was));
                    this.touched(cx);
                })
                .icon("pencil");
        }
        if !dated && !mention {
            let to = link.to_owned();
            menu = menu
                .action("Copy Link", move |_: &mut Editor, _, _| {
                    pasteboard::general().set(&[Item::Text(&to)]);
                })
                .icon("link");
        }
        menu.action("Remove Link", move |this: &mut Editor, _, cx| {
            let block = this.text().selection.head.block;
            this.text_mut().place(Pos::new(block, range.start), false);
            this.text_mut().place(Pos::new(block, range.end), true);
            this.text_mut().restyle(|style| style.link = None);
            this.text_mut().place(Pos::new(block, range.end), false);
            this.touched(cx);
        })
        .icon("xmark")
        .separator()
    }

    /// What there is to do about the word and the link at a place in a text.
    fn words_menu(&self, text: &RichText, at: usize, prose: bool, cx: &mut Cx) -> Menu {
        let mut menu = Menu::new("");
        let wrong = if prose && prefs::get().spelling { spelling::wrong(text, cx) } else { Vec::new() };
        if let Some(word) = wrong.into_iter().find(|word| word.start <= at && at <= word.end) {
            menu = self.spelling_menu(menu, text.as_str(), word);
        }
        let mut found: Option<(Range<usize>, String)> = None;
        for (range, style) in text.ranges() {
            match (&mut found, &style.link) {
                // A link may be split into runs of different styles.
                (Some((own, link)), Some(next)) if link == next && own.end == range.start => own.end = range.end,
                (Some((own, _)), _) if own.contains(&at) => break,
                (_, Some(link)) => found = Some((range, link.clone())),
                _ => {}
            }
        }
        match found.filter(|(range, _)| range.contains(&at)) {
            Some((range, link)) => self.link_menu(menu, range, &link),
            None => menu,
        }
    }

    fn text_menu(&mut self, id: BlockId, flow: &Flow, e: &Event, cx: &mut Cx) {
        let Some(index) = self.doc.index_of(id) else {
            return;
        };
        let at = flow.hit(e.pos);
        // What is selected stays so, if that is what was clicked.
        let within = self.cell.is_none() && self.doc.selected().any(|(own, range)| own == index && range.contains(&at));
        if (self.doc.selection.is_caret() || !within) && self.doc.picked().is_none() {
            self.leave_cell();
            self.doc.place(Pos::new(index, at), false);
        }
        self.take_keys(cx);
        let block = &self.doc.blocks()[index];
        let (text, prose) = (block.text.clone(), !block.kind.is_verbatim());
        let menu = self.words_menu(&text, at, prose, cx);
        let menu = self.edit_menu(menu);
        cx.context_menu(self.about_block(menu, index));
    }

    fn table_menu(&mut self, id: BlockId, row: usize, column: usize, at: usize, cx: &mut Cx) {
        let index = self.doc.index_of(id);
        let Some(BlockKind::Table(table)) = index.map(|index| self.doc.blocks()[index].kind.clone()) else {
            return;
        };
        let known = self.cell.as_ref().is_some_and(|cell| cell.block == id && (cell.row, cell.column) == (row, column));
        if !known && self.enter_cell(id, row, column, cx) {
            self.text_mut().place(Pos::new(0, at), false);
            self.take_keys(cx);
        }
        let Some(me) = self.me else {
            return;
        };
        let (heads, first) = (table.header_row, table.header_column);
        let (one_row, one_column) = (table.rows.len() < 2, table.columns() < 2);
        let empty = vec![RichText::new(); table.columns()];
        let (above, below) = (empty.clone(), empty);
        let menu = self.words_menu(&table.rows[row][column], at, true, cx);
        let mut menu = self
            .edit_menu(menu)
            .submenu(self.color_menu(false, "Text Colour"))
            .icon("character")
            .submenu(self.color_menu(true, "Background"))
            .icon("a.square.fill")
            .separator()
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
            .checked(&me, move |_: &Editor| heads)
            .action("Header Column", move |this: &mut Editor, _, cx| {
                this.change_table(id, cx, |table| table.header_column = !first);
            })
            .checked(&me, move |_: &Editor| first);
        if !table.widths.is_empty() {
            menu = menu.action("Even Column Widths", move |this: &mut Editor, _, cx| {
                this.change_table(id, cx, |table| table.widths.clear());
            });
        }
        let menu = menu
            .separator()
            .action(&format!("Delete Row {}", row + 1), move |this: &mut Editor, _, cx| {
                this.change_table(id, cx, |table| {
                    if table.rows.len() > 1 {
                        table.rows.remove(row);
                    }
                });
            })
            .icon("trash")
            .enabled(&me, move |_: &Editor| !one_row)
            .action(&format!("Delete Column {}", column + 1), move |this: &mut Editor, _, cx| {
                this.change_table(id, cx, |table| table.remove_column(column));
            })
            .icon("trash")
            .enabled(&me, move |_: &Editor| !one_column);
        cx.context_menu(menu);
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
            let own = room - depth as f32 * INDENT - Self::pad(block) * 2.;
            let first = index == 0;
            let space = match &block.kind {
                _ if first => 0.,
                BlockKind::Heading { level, .. } => [22., 16., 10.][(*level as usize - 1).min(2)],
                BlockKind::Callout { .. }
                | BlockKind::Code { .. }
                | BlockKind::Equation
                | BlockKind::Image { .. }
                | BlockKind::Table(_)
                | BlockKind::Bookmark { .. } => 6.,
                _ => 1.,
            };
            if block.kind == BlockKind::Columns {
                let end = subtree(self.doc.blocks(), index).end;
                let columns: Vec<(usize, f32)> = self.columns_of(index).collect();
                let mut sides = row().gap(GRIP).items_start();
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
                *top = lowest;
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
                let pad = if matches!(kind, BlockKind::Callout { .. }) { 32. } else { 0. };
                let height = flow.height + 4. + space + pad;
                let here = self.focused && self.doc.selection.head.block == index;
                // It can only be further down than it seems to be.
                let above = self.known && *top + height < self.seen.0 - SPARE;
                if !here && (above || *top > self.seen.1 + SPARE) {
                    blank += height;
                    *top += height;
                    index += 1;
                    continue;
                }
                *top += height;
            } else {
                // How tall it is is only known once it was drawn.
                let key = format!("b{}", self.doc.blocks()[index].id.0);
                match cx.rect(&key) {
                    Some(place) => *top += place.h,
                    None => self.known = false,
                }
            }
            if blank > 0. {
                out.push(col().h(std::mem::take(&mut blank)));
            }
            let content = self.draw_block(index, flow, own, look, cx);
            out.push(self.frame(index, depth, space, room, content, look));
            index += 1;
        }
        if blank > 0. {
            out.push(col().h(blank));
        }
        out
    }

    /// What is around every block: its place, its handle, and where another would go. It reaches out into the
    /// margin, for the handle to stay in reach.
    fn frame(&self, index: usize, depth: usize, space: f32, room: f32, content: Node, look: Look) -> Node {
        let block = &self.doc.blocks()[index];
        let id = block.id;
        let boxed = matches!(block.kind, BlockKind::Callout { .. });
        let fill = block.background.filter(|_| !boxed).map(|color| look.wash(color));
        let target = self.moving.as_ref().and_then(|moving| moving.to).filter(|(to, _)| *to == id);
        let shows = self.hovered == Some(id) || self.moving.as_ref().is_some_and(|moving| moving.block == id);
        let line = || col().absolute().rounded(1.5).bg(look.accent).passthrough();
        let line = target.map(|(_, side)| match side {
            Side::Above => line().left(GRIP).right(0).top(space - 2.).h(3),
            Side::Below => line().left(GRIP).right(0).bottom(-2.).h(3),
            Side::Before => line().top(0).bottom(0).left(GRIP - 6.).w(3),
            Side::After => line().top(0).bottom(0).right(-6.).w(3),
        });
        let picked = self.doc.picked().filter(|picked| picked.contains(&index)).map(|picked| {
            // One goes on where the other ends.
            let goes_on = |other: Option<usize>| other.is_some_and(|other| picked.contains(&other));
            let (over, under) = (goes_on(index.checked_sub(1)), goes_on(self.next_shown(index)));
            col()
                .absolute()
                .left(GRIP - 6.)
                .right(-6.)
                .top(if over { 0. } else { space })
                .bottom(0)
                .clip()
                .passthrough()
                .child(
                    col()
                        .absolute()
                        .left(0)
                        .right(0)
                        .top(if over { -8. } else { 0. })
                        .bottom(if under { -8. } else { 0. })
                        .rounded(6)
                        .bg(look.accent.alpha(0.16)),
                )
        });
        stack()
            .key(format!("b{}", id.0))
            .ml(-GRIP)
            .w(room + GRIP)
            .shrink(0.)
            .on_hover(move |this: &mut Editor, e, _| {
                if e.value > 0. {
                    this.hovered = Some(id);
                } else if this.hovered == Some(id) {
                    this.hovered = None;
                }
            })
            .child(picked)
            .child(col().w_full().pt(space).pl(GRIP + depth as f32 * INDENT).child(match fill {
                Some(fill) => col().w_full().px(4).py(2).rounded(6).bg(fill).child(content),
                None => col().w_full().py(2).child(content),
            }))
            .child(shows.then(|| self.handle(index, depth, space, look)))
            .child(line)
    }

    fn next_shown(&self, index: usize) -> Option<usize> {
        let blocks = self.doc.blocks();
        let shut = blocks[index].kind.fold() == Some(false);
        let next = if shut { subtree(blocks, index).end } else { index + 1 };
        (next < blocks.len()).then_some(next)
    }

    /// Whether a block is among what is selected, or has the caret.
    fn covers(&self, index: usize) -> bool {
        let selection = self.doc.selection;
        self.focused && self.cell.is_none() && (selection.start().block..=selection.end().block).contains(&index)
    }

    /// Whether the caret is in a block, or a selection that does not leave it.
    fn writes(&self, index: usize) -> bool {
        self.covers(index) && self.doc.selection.start().block == self.doc.selection.end().block
    }

    /// Whether a query is there to be read, and not only what it found.
    fn shows_source(&self, index: usize) -> bool {
        let id = self.doc.blocks()[index].id;
        self.writes(index) || self.queries.get(&id).is_none_or(|(_, fault)| fault.is_some())
    }

    /// Where the first line of a block is, for the handle to be beside it: how far down it starts, and how
    /// high it is. Without one, the handle belongs in the middle of the block.
    fn first_line(&self, index: usize) -> Option<(f32, f32)> {
        let block = &self.doc.blocks()[index];
        let line = self.laid.get(&(block.id, 0, 0)).map_or(23., |laid| laid.flow.caret(0, 0).h);
        Some(match &block.kind {
            BlockKind::Divider | BlockKind::File { .. } | BlockKind::Page { .. } => return None,
            BlockKind::Code { language } if Dialect::of(language).is_some() && !self.shows_source(index) => (8., 18.),
            // The title over the records.
            BlockKind::Database { .. } if self.embeds.contains_key(&block.id) => (7., 24.),
            BlockKind::Database { .. } => return None,
            BlockKind::Equation if self.writes(index) => (21., line),
            BlockKind::Equation => return None,
            BlockKind::Callout { .. } => (16., line),
            // The line with the language.
            BlockKind::Code { .. } => (14., 16.),
            BlockKind::Bookmark { .. } => (13., line),
            BlockKind::Table(_) => (7., 21.),
            _ => (0., line),
        })
    }

    /// What shows beside a block under the pointer: a plus for another below it, and a grip to drag it by or
    /// to select it with.
    fn handle(&self, index: usize, depth: usize, space: f32, look: Look) -> Node {
        let id = self.doc.blocks()[index].id;
        let part = |name: &str| {
            button(symbol(name).size(12).color(look.tertiary()))
                .w(20)
                .h(22)
                .rounded(6)
                .items_center()
                .justify_center()
                .hover(move |node| node.bg(look.hover()))
        };
        let plus = part("plus").key(format!("add{}", id.0)).label("Add a block below").on_click(
            move |this: &mut Editor, _, cx| {
                let Some(index) = this.doc.index_of(id) else {
                    return;
                };
                this.leave_cell();
                this.take_keys(cx);
                this.doc.place(Pos::new(index, usize::MAX), false);
                let block = &this.doc.blocks()[index];
                if !(block.kind == BlockKind::Paragraph && block.text.is_empty()) {
                    this.doc.insert_blocks(vec![Block::default()]);
                }
                this.doc.insert_plain("/");
                this.open_popup("/");
                this.touched(cx);
            },
        );
        let grip = part("line.3.horizontal")
            .key(format!("grip{}", id.0))
            .cursor(Cursor::Grab)
            .label("Move or change this block")
            .on_drag(move |this: &mut Editor, e, cx| this.move_block(id, e, cx))
            .on_click(move |this: &mut Editor, e, cx| {
                let Some(index) = this.doc.index_of(id) else {
                    return;
                };
                this.leave_cell();
                // With Shift, all from where the selection started.
                let from = if e.mods.shift { this.doc.pick_start() } else { index };
                this.doc.pick(from, index);
                this.take_keys(cx);
            })
            .on_right_click(move |this: &mut Editor, _, cx| this.block_menu(id, cx));
        let both = row().absolute().left(depth as f32 * INDENT).items_center().child(plus).child(grip);
        match self.first_line(index) {
            Some((down, height)) => both.top(space + 2. + down).h(height),
            None => both.top(space).bottom(0),
        }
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
        let (one, two) = (flow.clone(), flow.clone());
        let mut shape = stack()
            .key(format!("t{}", id.0))
            .w_full()
            .h(flow.height)
            .cursor(Cursor::Text)
            .on_press(move |this: &mut Editor, e, cx| this.press(id, &one, e, cx))
            .on_drag(|this: &mut Editor, e, cx| this.drag(e, cx))
            .on_click(move |this: &mut Editor, _, cx| {
                this.selecting = false;
                this.settle(cx);
            })
            .on_right_click(move |this: &mut Editor, e, cx| this.text_menu(id, &two, e, cx))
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
        let size = self.face(&self.doc.blocks()[index], look, cx).size;
        shape.child(caret.filter(|_| self.caret_on).map(|caret| caret_node(caret, size, look)))
    }

    fn hint(&self, index: usize, here: bool) -> Option<String> {
        let alone = self.doc.blocks().len() == 1;
        Some(match &self.doc.blocks()[index].kind {
            BlockKind::Paragraph if here || alone => "Write, or press / for blocks and @ to mention".into(),
            BlockKind::Heading { level, .. } => format!("Heading {level}"),
            BlockKind::Todo { .. } => "To-do".into(),
            BlockKind::Bullet | BlockKind::Numbered => "List".into(),
            BlockKind::Toggle { .. } => "Toggle".into(),
            BlockKind::Quote => "Quote".into(),
            BlockKind::Callout { .. } => "Callout".into(),
            BlockKind::Code { .. } => "Code".into(),
            BlockKind::Equation if here => r"LaTeX, such as \int_0^1 x^2 \, dx".into(),
            BlockKind::Equation => "Equation".into(),
            BlockKind::Image { .. } if here => "Caption".into(),
            _ => return None,
        })
    }

    /// What stands before a block's text, if anything.
    fn marker(&self, index: usize, look: Look) -> Option<Node> {
        let blocks = self.doc.blocks();
        let block = &blocks[index];
        let id = block.id;
        let mut depth = 0;
        let mut at = index;
        while let Some(up) = quire_core::block::parent(blocks, at) {
            if std::mem::discriminant(&blocks[up].kind) != std::mem::discriminant(&block.kind) {
                break;
            }
            depth += 1;
            at = up;
        }
        Some(match &block.kind {
            BlockKind::Bullet => {
                let dot = col().w(5).h(5).ml(7);
                match depth % 3 {
                    0 => dot.rounded_full().bg(look.label()),
                    1 => dot.rounded_full().border(1, look.label()),
                    _ => dot.bg(look.label()),
                }
            }
            BlockKind::Numbered => {
                let number = ordinal(blocks, index);
                let says = match depth % 3 {
                    0 => number.to_string(),
                    1 => letters(number),
                    _ => roman(number),
                };
                text(format!("{says}.")).size(look::BODY).color(look.label()).ml(2).lines(1)
            }
            BlockKind::Todo { checked } => tick(*checked, look)
                .label(if *checked { "Done" } else { "To do" })
                .ax(Role::Checkbox)
                .on_click(move |this: &mut Editor, _, cx| this.tick(id, cx)),
            kind => {
                let open = kind.fold()?;
                let name = if open { "chevron.down" } else { "chevron.right" };
                row()
                    .key(format!("fold{}", id.0))
                    .size_full()
                    .pl(4)
                    .items_center()
                    .cursor(Cursor::Pointer)
                    .label(if open { "Fold" } else { "Unfold" })
                    .child(symbol(name).size(11).weight(600).color(look.secondary()))
                    .on_click(move |this: &mut Editor, _, cx| {
                        if let Some(index) = this.doc.index_of(id) {
                            this.doc.set_open(index, !open);
                            this.touched(cx);
                        }
                    })
            }
        })
    }

    fn draw_block(&mut self, index: usize, flow: Option<Rc<Flow>>, room: f32, look: Look, cx: &mut Cx) -> Node {
        let block = self.doc.blocks()[index].clone();
        let id = block.id;
        let chosen = self.covers(index);
        let ring = |on: bool| if on { look.accent } else { Color::TRANSPARENT };
        let words = flow.as_ref().map(|flow| self.draw_text(index, flow, look, cx));
        let line = self.face(&block, look, cx).line;
        if let (Some(mark), Some(words)) = (self.marker(index, look), words) {
            return row()
                .w(room)
                .items_start()
                .child(row().w(INDENT).h(line).shrink(0.).items_center().child(mark))
                .child(col().w(room - INDENT).child(words));
        }
        let node = match (&block.kind, words) {
            (BlockKind::Quote, Some(words)) => {
                row().w(room).items_stretch().child(col().w(2).bg(look.label()).mr(16)).child(words.w(room - 18.))
            }
            (BlockKind::Callout { icon }, Some(words)) => {
                let shown = markdown::callout_icon(icon);
                return row()
                    .w(room)
                    .p(16)
                    .gap(12)
                    .rounded(CORNER)
                    .bg(block.background.map_or(look.inset(), |color| look.wash(color)))
                    .items_start()
                    .child(
                        row()
                            .key(format!("sign{}", id.0))
                            .w(SIGN)
                            .h(23)
                            .shrink(0.)
                            .items_center()
                            .cursor(Cursor::Pointer)
                            .child(text(shown).size(18).lines(1))
                            .on_click(move |this: &mut Editor, _, cx| this.callout_menu(id, cx)),
                    )
                    .child(words.w(room - 44. - SIGN));
            }
            (BlockKind::Code { language }, Some(words)) => {
                return self.draw_code(index, &block, language, words, room, look, cx);
            }
            (BlockKind::Equation, Some(words)) => return self.draw_equation(index, &block, words, room, look, cx),
            (BlockKind::Image { source, width }, Some(words)) => {
                // What is under a picture stands in the middle, unless it takes more than a line.
                let end = flow.as_ref().filter(|flow| flow.height <= line * 1.5).map(|flow| flow.caret(block.text.len(), 0).x);
                let words = match end {
                    Some(end) if !block.text.is_empty() => words.w((end + 2.).min(room)),
                    Some(_) => words.w(56),
                    None => words,
                };
                return self.draw_image(&block, source, *width, words, room, chosen, look, cx);
            }
            (BlockKind::File { source }, Some(words)) => {
                let file = self.library.read(cx).workspace.root().join(source);
                return row()
                    .w(room)
                    .px(8)
                    .py(4)
                    .gap(8)
                    .rounded(6)
                    .bg(look.inset())
                    .border(1, ring(chosen))
                    .items_center()
                    .child(symbol("paperclip").size(14).color(look.secondary()))
                    .child(words.grow())
                    .child(
                        text(SHOW)
                            .size(12)
                            .color(look.accent)
                            .lines(1)
                            .cursor(Cursor::Pointer)
                            .on_click(move |_: &mut Editor, _, _| shell::reveal(&file)),
                    );
            }
            (BlockKind::Bookmark { url, description }, Some(words)) => {
                let to = url.clone();
                return col()
                    .w(room)
                    .p(12)
                    .gap(4)
                    .rounded(CORNER)
                    .border(1, if chosen { look.accent } else { look.line() })
                    .child(words.w(room - 26.))
                    .child((!description.is_empty()).then(|| text(description).size(12).color(look.secondary()).lines(2)))
                    .child(
                        text(url)
                            .size(12)
                            .color(look.accent)
                            .truncate()
                            .cursor(Cursor::Pointer)
                            .on_click(move |_: &mut Editor, _, cx| open_link(&to, cx)),
                    );
            }
            (_, Some(words)) => return row().w(room).child(words.w(room)),
            (BlockKind::Divider, None) => {
                let (high, color) = if chosen { (2., look.accent) } else { (1., look.line()) };
                col().w(room).h(17).justify_center().child(col().h(high).w_full().bg(color))
            }
            (BlockKind::Table(table), None) => {
                return self.draw_table(index, id, &table.clone(), room, chosen, look, cx);
            }
            (BlockKind::Page { id: page }, None) => self.draw_link(page, Some(room), chosen, look, cx),
            (BlockKind::Database { id: database, view: shown }, None) => {
                if self.library.read(cx).workspace.node(database).is_none() {
                    self.draw_link(database, Some(room), chosen, look, cx)
                } else {
                    let records = self.embed(id, database, shown.clone(), cx);
                    records.update_if(cx, |records, _| records.fit(room));
                    let title = row().w(room).pb(4).child(self.draw_link(database, None, chosen, look, cx));
                    col().w(room).py(4).child(title).child(view(&records))
                }
            }
            (BlockKind::Contents, None) => self.draw_contents(room, chosen, look),
            _ => col().h(4),
        };
        if block.kind.has_text() {
            return node;
        }
        // What has no text is a place for the caret all the same.
        node.key(format!("t{}", id.0)).on_right_click(move |this: &mut Editor, _, cx| this.block_menu(id, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_code(
        &mut self,
        index: usize,
        block: &Block,
        language: &str,
        words: Node,
        room: f32,
        look: Look,
        cx: &mut Cx,
    ) -> Node {
        let id = block.id;
        let label = if language.is_empty() { "Plain Text" } else { language };
        let source = block.text.as_str().to_owned();
        let small = |says: &str| text(says).size(11).color(look.secondary()).lines(1).cursor(Cursor::Pointer);
        let bar = row()
            .h(20)
            .pb(4)
            .items_center()
            .child(
                small(label)
                    .key(format!("language{}", id.0))
                    .on_click(move |this: &mut Editor, _, cx| this.language_menu(id, cx)),
            )
            .child(spacer())
            .child(
                small("Copy").key(format!("copy{}", id.0)).hover(move |node| node.color(look.label())).on_click(
                    move |_: &mut Editor, _, _| {
                        pasteboard::general().set(&[Item::Text(&source)]);
                    },
                ),
            );
        let own = col()
            .w(room)
            .px(16)
            // What is left in a line of code below its text makes up for the rest.
            .pt(14)
            .pb(11)
            .rounded(CORNER)
            .bg(look.inset())
            .child(bar)
            .child(words);
        let Some(dialect) = Dialect::of(language) else {
            return own;
        };
        let fault = self.query(id, language, block.text.as_str(), cx);
        if let Some(fault) = fault {
            let caution = colors::resolve(System::Ink(Ink::Orange), look.dark);
            return col().w(room).gap(8).child(own).child(
                row()
                    .px(4)
                    .gap(8)
                    .items_center()
                    .child(symbol("exclamationmark.triangle").size(13).color(caution))
                    .child(text(fault).size(12).line_height(1.6).color(look.secondary()).w(room - 30.)),
            );
        }
        let found = self.draw_found(id, room, look, cx);
        if self.writes(index) {
            return col().w(room).gap(8).child(own).child(found);
        }
        // The query itself is only there while it is written.
        let name = match dialect {
            Dialect::Dataview => "Dataview Query",
            Dialect::Sql => "SQL Query",
            Dialect::Base => "Query",
        };
        let line = row()
            .key(format!("query{}", id.0))
            .gap(6)
            .px(4)
            .py(2)
            .rounded(6)
            .items_center()
            .cursor(Cursor::Pointer)
            .hover(move |node| node.bg(look.hover()))
            .child(symbol("text.magnifyingglass").size(12).color(look.secondary()))
            .child(text(name).size(12).color(look.secondary()))
            .on_click(move |this: &mut Editor, _, cx| {
                if let Some(index) = this.doc.index_of(id) {
                    this.leave_cell();
                    // The text opens where this line is, so the page need not move.
                    this.doc.place(Pos::new(index, 0), false);
                    this.take_keys(cx);
                }
            });
        col()
            .w(room)
            .py(4)
            .rounded(6)
            .when(self.covers(index), |node| node.bg(look.selection()))
            .child(row().pb(4).child(line))
            .child(found)
            .on_right_click(move |this: &mut Editor, _, cx| this.block_menu(id, cx))
    }

    /// What a query found: the rows of a table, or tasks by the pages they are on or whatever else they are
    /// grouped by.
    fn draw_found(&mut self, id: BlockId, room: f32, look: Look, cx: &mut Cx) -> Node {
        let name = format!("inline:{}", id.0);
        let Some(groups) = self.library.read(cx).workspace.found_tasks(&name).map(<[_]>::to_vec) else {
            let records = self.embed(id, &name, None, cx);
            records.update_if(cx, |records, _| records.fit(room));
            return view(&records);
        };
        let all: usize = groups.iter().map(|group| group.tasks.len()).sum();
        let limit = self.limits.get(&id).copied().unwrap_or(TASKS);
        let mut left = limit;
        let mut out = col().w(room);
        for (index, group) in groups.iter().enumerate() {
            if left == 0 {
                break;
            }
            let shown = &group.tasks[..group.tasks.len().min(left)];
            left -= shown.len();
            let mut own = col().w(room).when(index > 0, |node| node.pt(8));
            if let Some(title) = &group.title {
                let page = group.page.clone();
                let workspace = &self.library.read(cx).workspace;
                let icon = page.as_deref().and_then(|id| workspace.node(id));
                let icon = icon.map(|node| look::page_icon(node, workspace.root(), 15., look));
                let head = row()
                    .key(format!("group{}-{index}", id.0))
                    .h(24)
                    .gap(6)
                    .px(4)
                    .rounded(6)
                    .items_center()
                    .child(icon)
                    .child(text(title).size(look::BODY).weight(600).color(look.label()).truncate())
                    .child(text(group.count).size(look::BODY).color(look.tertiary()).lines(1));
                let head = match page {
                    Some(page) => head
                        .cursor(Cursor::Pointer)
                        .hover(move |node| node.bg(look.hover()))
                        .on_click(move |this: &mut Editor, _, cx| this.follow(&format!("page:{page}"), cx)),
                    None => head,
                };
                own = own.child(row().pb(2).child(head));
            }
            for task in shown {
                own = own.child(self.draw_task(id, task, room, look, cx));
            }
            out = out.child(own);
        }
        let more = all.saturating_sub(limit);
        let note = |says: &str, color: Color| text(says).size(13).color(color).px(4);
        out.child((all == 0).then(|| note("No tasks found.", look.secondary()))).child((more > 0).then(|| {
            note(&format!("Show {more} More"), look.accent).pt(4).cursor(Cursor::Pointer).on_click(
                move |this: &mut Editor, _, _| *this.limits.entry(id).or_insert(TASKS) += 5 * TASKS,
            )
        }))
    }

    /// One of them. A click on its box ticks it off where it is, and one on its text leads there, or to where a
    /// link in it does.
    fn draw_task(&mut self, id: BlockId, task: &quire_core::tasks::Task, room: f32, look: Look, cx: &mut Cx) -> Node {
        let done = task.todo.done;
        let line = Block::new(BlockKind::Todo { checked: done }, task.text.clone());
        let face = self.face(&line, look, cx);
        let before = INDENT + 4.;
        let width = room - before - task.depth as f32 * INDENT;
        let badges = self.badges(&task.text, cx);
        let flow = Flow::new(&task.text, &[], &badges, face, width, None, cx);
        let key = format!("{}-{}-{}", id.0, task.page, task.todo.index);
        let (page, todo) = (task.page.clone(), task.todo.clone());
        let shape = tick(done, look).label(if done { "Done" } else { "To do" }).ax(Role::Checkbox).on_click(
            move |this: &mut Editor, _, cx| {
                // It may be on this very page.
                this.flush(cx);
                this.library.update(cx, |library, _| {
                    library.attempt("save the page", |workspace| workspace.tick(&page, &todo, !done));
                    // Or on one that is open beside it.
                    library.round += 1;
                });
            },
        );
        let to = task.page.clone();
        let words = flow.draw(look, None, &[], face.color);
        row()
            .py(2)
            .pl(task.depth as f32 * INDENT)
            .items_start()
            .child(row().w(before).h(face.line).pl(4).shrink(0.).items_center().child(shape))
            .child(
                col()
                    .key(format!("task{key}"))
                    .w(width)
                    .rounded(6)
                    .cursor(Cursor::Pointer)
                    .hover(move |node| node.bg(look.hover()))
                    .child(words)
                    .on_click(move |this: &mut Editor, e, cx| {
                        let link = flow.link(e.pos);
                        this.follow(&link.unwrap_or_else(|| format!("page:{to}")), cx);
                    }),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_equation(
        &mut self,
        index: usize,
        block: &Block,
        words: Node,
        room: f32,
        look: Look,
        cx: &mut Cx,
    ) -> Node {
        let id = block.id;
        let source = block.text.as_str();
        let empty = source.trim().is_empty();
        let size = if self.typeface(cx).1 < 1. { look::BODY * 0.87 } else { look::BODY };
        let ink = block.color.map_or(look.label(), |color| look.ink(color));
        let drawn = tex::drawn(source, true, cx).map(|drawn| drawn.beside(size));
        if let Some(drawn) = &drawn {
            self.worked.insert(id, drawn.clone());
        }
        let shape = |drawn: Drawn| {
            let (w, h) = drawn.frame();
            let by = ((room - 26.) / w).min(1.);
            image(drawn.file.as_path()).tint(ink).contain().w(w * by).h(h * by)
        };
        let problem = tex::problem(source, true);
        let frame = col().w(room).p(12).rounded(CORNER);
        // It stands in the middle while it is not written, unless it takes more than a line.
        let line = self.laid.get(&(id, 0, 0)).filter(|laid| laid.flow.height <= laid.face.line * 1.5);
        let wide = line.map(|laid| laid.flow.caret(block.text.len(), 0).x + 2.);
        let middle = |words: Node| match wide {
            Some(wide) => row().w_full().justify_center().child(words.w(if empty { 70. } else { wide })),
            None => words,
        };
        if !self.writes(index) {
            return match (drawn, problem) {
                (Some(drawn), _) => frame
                    .key(format!("t{}", id.0))
                    .items_center()
                    .when(self.covers(index), |node| node.bg(look.selection()))
                    .child(shape(drawn))
                    .on_press(move |this: &mut Editor, _, cx| {
                        if let Some(index) = this.doc.index_of(id) {
                            this.leave_cell();
                            this.doc.place(Pos::new(index, usize::MAX), false);
                            this.take_keys(cx);
                        }
                    })
                    .on_right_click(move |this: &mut Editor, _, cx| this.block_menu(id, cx)),
                (None, Some(problem)) => {
                    // Once is enough to say what to install, however many equations want it.
                    let said = problem.wants_install()
                        && self.doc.blocks()[..index].iter().any(|block| {
                            block.kind == BlockKind::Equation
                                && tex::problem(block.text.as_str(), true).as_ref() == Some(&problem)
                        });
                    let says = (!said).then(|| notice(&problem, room - 24., look));
                    frame.gap(8).bg(look.inset()).child(middle(words)).child(says)
                }
                _ => frame.child(middle(words)),
            };
        }
        // What worked last stays in sight, faintly, while what is typed does not work yet.
        let old = self.worked.get(&id).filter(|_| !empty && drawn.is_none()).cloned();
        let faint = if problem.is_some() { 0.35 } else { 1. };
        frame
            .gap(12)
            .border(1, look.line())
            .child(col().w_full().rounded(6).bg(look.inset()).px(12).py(8).child(words))
            .child(drawn.map(|drawn| row().w_full().justify_center().child(shape(drawn))))
            .child(old.map(|drawn| row().w_full().justify_center().opacity(faint).child(shape(drawn))))
            .child(problem.map(|problem| notice(&problem, room - 26., look)))
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_image(
        &mut self,
        block: &Block,
        source: &str,
        width: Option<f32>,
        words: Node,
        room: f32,
        chosen: bool,
        look: Look,
        cx: &mut Cx,
    ) -> Node {
        let id = block.id;
        if is_web(source) {
            // Coffee has no pictures from the web.
            let to = source.to_owned();
            return col()
                .w(room)
                .p(12)
                .rounded(CORNER)
                .bg(look.inset())
                .child(text(source).size(13).color(look.accent).truncate())
                .on_click(move |_: &mut Editor, _, cx| open_link(&to, cx));
        }
        let index = self.doc.index_of(id).unwrap_or(0);
        let file = self.library.read(cx).workspace.root().join(source);
        let picture = match self.size_of(&file) {
            Some((w, h)) => {
                // As large as it is, but not so tall that hardly anything else is to be seen, unless it was
                // asked to be. The frame is only ever as wide as the picture.
                let most = if width.is_none() { w * (TALLEST / h).min(1.) + 4. } else { f32::INFINITY };
                let wide = (room * width.unwrap_or(1.).clamp(0.1, 1.)).min(most);
                stack().w(wide).h((wide - 4.) * h / w + 4.).child(image(file.as_path()).size_full())
            }
            None => row().p(16).bg(look.inset()).child(
                text("This picture cannot be shown").size(13).color(look.secondary()),
            ),
        };
        let picture = picture
            .key(format!("picture{}", id.0))
            .rounded(CORNER)
            .clip()
            .border(2, if chosen { look.accent } else { Color::TRANSPARENT })
            .on_press(move |this: &mut Editor, e, cx| {
                this.leave_cell();
                this.doc.place(Pos::new(index, 0), e.mods.shift);
                this.take_keys(cx);
            })
            .on_right_click(move |this: &mut Editor, _, cx| this.block_menu(id, cx));
        let caption = !block.text.is_empty() || chosen;
        col().w(room).gap(4).items_center().child(picture).child(caption.then_some(words))
    }

    /// A page as a line of its own, over the whole room if there is one given.
    fn draw_link(&self, page: &str, room: Option<f32>, chosen: bool, look: Look, cx: &mut Cx) -> Node {
        let workspace = &self.library.read(cx).workspace;
        let node = workspace.node(page);
        let title = node.map_or("This page is gone", |node| node.title()).to_owned();
        let icon = match node {
            Some(node) => look::page_icon(node, workspace.root(), 16., look),
            None => look::sign("doc.text", 16., look.secondary()),
        };
        let to = page.to_owned();
        let line = match room {
            Some(room) => row().w(room),
            None => row().shrink(1.),
        };
        line
            .h(30)
            .px(4)
            .gap(8)
            .rounded(6)
            .items_center()
            .when(chosen, |node| node.bg(look.selection()))
            .hover(move |node| node.bg(look.hover()))
            .cursor(Cursor::Pointer)
            .child(icon)
            .child(text(title).size(look::BODY).weight(500).color(look.label()).truncate())
            .on_click(move |this: &mut Editor, _, cx| this.follow(&format!("page:{to}"), cx))
    }

    fn draw_contents(&self, room: f32, chosen: bool, look: Look) -> Node {
        let heads = self.doc.blocks().iter().filter_map(|block| match block.kind {
            BlockKind::Heading { level, .. } => Some((block.id, level, block.text.as_str().to_owned())),
            _ => None,
        });
        let heads: Vec<_> = heads.filter(|(_, _, title)| !title.is_empty()).collect();
        let says = |title: &str| text(title).size(14).color(look.secondary()).truncate();
        let none = heads.is_empty().then(|| says("The headings of this page will be listed here").h(23));
        let rows = heads.into_iter().map(|(id, level, title)| {
            row()
                .key(format!("contents{}", id.0))
                .h(26.4)
                .items_center()
                .pl(f32::from(level - 1) * 18.)
                .cursor(Cursor::Pointer)
                .child(says(&title))
                .on_click(move |this: &mut Editor, _, cx| {
                    if let Some(index) = this.doc.index_of(id) {
                        this.doc.place(Pos::new(index, 0), false);
                        this.take_keys(cx);
                        this.settle(cx);
                    }
                })
        });
        col().w(room).rounded(6).when(chosen, |node| node.bg(look.selection())).children(rows).child(none)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_table(
        &mut self,
        index: usize,
        id: BlockId,
        table: &Table,
        room: f32,
        chosen: bool,
        look: Look,
        cx: &mut Cx,
    ) -> Node {
        let mut rows = Vec::new();
        for (row_at, cells) in table.rows.iter().enumerate() {
            let mut line = row().w(room - 2.).items_stretch().when(row_at > 0, |node| node.border_t(1, look.line()));
            for column in 0..cells.len() {
                let flow = self.lay_cell(index, row_at, column, room, look, cx);
                let active = self
                    .cell
                    .as_ref()
                    .filter(|cell| cell.block == id && (cell.row, cell.column) == (row_at, column) && self.focused);
                let caret = active.filter(|cell| cell.text.selection.is_caret() && self.caret_on).map(|cell| {
                    caret_node(flow.caret(cell.text.selection.head.at, cell.text.marks_passed()), CELL, look)
                });
                let typed = active.map(|cell| cell.text.selection.head.at);
                let selected = active.map(|cell| cell.text.selection).filter(|selection| !selection.is_caret());
                let selected = selected.map(|Selection { anchor, head }| anchor.at.min(head.at)..anchor.at.max(head.at));
                let heads = (table.header_row && row_at == 0) || (table.header_column && column == 0);
                let wrong = if prefs::get().spelling { spelling::wrong(&cells[column], cx) } else { Vec::new() };
                // Not while it is typed.
                let wrong: Vec<_> = wrong.into_iter().filter(|word| typed != Some(word.end)).collect();
                let (one, two, three) = (flow.clone(), flow.clone(), flow.clone());
                let own = stack()
                    .key(format!("c{}-{row_at}-{column}", id.0))
                    .w_full()
                    .h(flow.height)
                    .child(flow.draw(look, selected, &wrong, look.label()))
                    .child(caret);
                // The text begins at the padding, and after the line at its left if there is one.
                let left = if column > 0 { 9. } else { 8. };
                let own = stack()
                    .w((room - 2.) * table.width(column) / 100.)
                    .min_h(33)
                    .px(8)
                    .py(6)
                    .when(column > 0, |node| node.border_l(1, look.line()))
                    .when(heads, |node| node.bg(look.inset()))
                    .cursor(Cursor::Text)
                    .on_press(move |this: &mut Editor, e, cx| {
                        let known = this.cell.as_ref().is_some_and(|cell| {
                            cell.block == id && (cell.row, cell.column) == (row_at, column)
                        });
                        if known || this.enter_cell(id, row_at, column, cx) {
                            let at = one.hit(pt(e.pos.x - left, e.pos.y - 6.));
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
                            let at = two.hit(pt(e.pos.x - left, e.pos.y - 6.));
                            this.text_mut().place(Pos::new(0, at), true);
                        }
                    })
                    .on_right_click(move |this: &mut Editor, e, cx| {
                        let at = three.hit(pt(e.pos.x - left, e.pos.y - 6.));
                        this.table_menu(id, row_at, column, at, cx);
                    })
                    .child(own);
                line = line.child(own);
            }
            rows.push(line);
        }
        let mut past = 0.;
        let edges: Vec<Node> = (0..table.columns().saturating_sub(1))
            .map(|column| {
                past += (room - 2.) * table.width(column) / 100.;
                self.draw_edge(id, column, past + 1., room, look)
            })
            .collect();
        let edge = if chosen { look.accent } else { look.line() };
        stack()
            .key(format!("t{}", id.0))
            .w(room)
            .child(col().w(room).rounded(6).border(1, edge).clip().children(rows))
            .children(edges)
    }

    /// The edge between two columns, which can be dragged. A double click makes all as wide as another.
    fn draw_edge(&self, id: BlockId, column: usize, past: f32, room: f32, look: Look) -> Node {
        let held = self.edge.as_ref().is_some_and(|(own, at, _)| (*own, *at) == (id, column));
        let color = match held {
            true => look.accent,
            false if self.near_edge == Some((id, column)) => look.accent.alpha(0.6),
            false => Color::TRANSPARENT,
        };
        row()
            .key(format!("edge{}-{column}", id.0))
            .absolute()
            .top(0)
            .bottom(0)
            .left(past - 4.)
            .w(8)
            .justify_center()
            .items_stretch()
            .cursor(Cursor::ResizeX)
            .child(col().w(2).bg(color))
            .on_hover(move |this: &mut Editor, e, _| {
                if e.value > 0. {
                    this.near_edge = Some((id, column));
                } else if this.near_edge == Some((id, column)) {
                    this.near_edge = None;
                }
            })
            .on_press(move |this: &mut Editor, e, cx| {
                if e.clicks == 2 {
                    this.change_table(id, cx, |table| table.widths.clear());
                }
            })
            .on_drag(move |this: &mut Editor, e, cx| this.move_edge(id, column, room, e, cx))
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

    /// The list for `/`, `@` or `[[`, below the caret.
    fn draw_popup(&mut self, look: Look, cx: &mut Cx) -> Option<Node> {
        /// Between the list and the line it belongs to.
        const GAP: f32 = 4.;
        let chosen = self.popup.as_ref()?.chosen;
        let offers = self.offers(cx);
        let root = self.library.read(cx).workspace.root().to_owned();
        // It stays where what opened it is.
        let (at, place) = (self.popup.as_ref()?.at, cx.anchor(&self.key_here())?);
        let start = self.flow_here(cx).caret(at, 0);
        let body = cx.anchor("body")?;
        let y = place.y + start.y;
        // All of them are in groups, with a line between them, as in a menu.
        let grouped = self.popup.as_ref()?.trigger == '/' && self.asked().is_some_and(str::is_empty);
        let apart = |index: usize| grouped && index > 0 && starts_group(&offers[index].pick);
        let lines = |upto: usize| (0..upto).filter(|&index| apart(index)).count() as f32 * APART;
        let count = offers.len();
        let wanted = (count.max(1) as f32 * 24. + lines(count) + 10.).min(360.);
        // As a menu does, it goes up where there is more room than below. However short it is, or it would change
        // sides while it is narrowed.
        let below = cx.window_size().h - 12. - y - start.h - GAP;
        let above = y - GAP - 60.;
        let (top, height) = if below >= 360. || below >= above {
            (y + start.h + GAP, wanted.min(below.max(100.)))
        } else {
            let height = wanted.min(above);
            (y - GAP - height, height)
        };
        let top = (top - body.y).round();
        let left = (place.x + start.x - body.x).round();
        let none = offers.is_empty().then(|| text("Nothing found").size(13).color(look.secondary()).h(24).px(9).py(4));
        let rows = offers.iter().enumerate().map(|(index, offer)| {
            let strong = if index == chosen { Color::WHITE } else { look.label() };
            let icon = match &offer.icon {
                Sign::Own(icon) => look::icon(icon, &root, 17., look),
                Sign::Symbol(name) => look::sign(name, 17., strong),
                // A colour of its own could be lost on the accent colour.
                Sign::Tinted(name, color) => {
                    look::sign(name, 17., if index == chosen { strong } else { look.ink(*color) })
                }
                Sign::Letters(letters) => {
                    let letters = text(letters).size(11).weight(700).color(strong);
                    row().w(17).h(17).shrink(0.).items_center().justify_center().child(letters)
                }
            };
            let own = look::pick_row(icon, &offer.title, &offer.detail, index == chosen, look)
                .shrink(0.)
                .on_hover(move |this: &mut Editor, e, _| {
                    if e.value > 0. && let Some(popup) = &mut this.popup {
                        popup.chosen = index;
                    }
                })
                .on_press(move |this: &mut Editor, _, cx| {
                    this.choose(index, cx);
                    this.take_keys(cx);
                });
            let line = || row().h(APART).px(9).items_center().shrink(0.).child(row().grow().h(1).bg(look.line()));
            col().shrink(0.).child(apart(index).then(line)).child(own)
        });
        let from = (chosen as f32 * 24. + lines(count.min(chosen + 1)) + 34. - height).max(0.);
        cx.scroll_to("popup", pt(0., from), false);
        let list = col().key("popup").scroll_y().size_full().p(5).child(none).children(rows);
        Some(look::floating(13., 270., height, list).absolute().left(left).top(top))
    }

    /// What there is around the selection, seen from the top left of the text.
    fn selected_bounds(&mut self, cx: &mut Cx) -> Option<Rect> {
        let body = cx.anchor("body")?;
        let mut all: Option<Rect> = None;
        let mut add = |place: Rect, rects: Vec<Rect>| {
            for rect in rects {
                let (x, y) = (place.x - body.x + rect.x, place.y - body.y + rect.y);
                all = Some(match all {
                    Some(all) => {
                        let (left, top) = (all.x.min(x), all.y.min(y));
                        let (right, bottom) = ((all.x + all.w).max(x + rect.w), (all.y + all.h).max(y + rect.h));
                        Rect::new(left, top, right - left, bottom - top)
                    }
                    None => Rect::new(x, y, rect.w, rect.h),
                });
            }
        };
        if self.cell.is_some() {
            let selection = self.text().selection;
            let range = selection.start().at..selection.end().at;
            add(cx.anchor(&self.key_here())?, self.flow_here(cx).boxes(&range));
            return all;
        }
        let selection = self.doc.selection;
        let (start, end) = (selection.start(), selection.end());
        for index in start.block..=end.block {
            // What is far away is not drawn, and has no place.
            let id = self.doc.blocks()[index].id.0;
            let Some(place) = cx.anchor(&format!("t{id}")) else {
                continue;
            };
            let from = if index == start.block { start.at } else { 0 };
            let to = if index == end.block { end.at } else { self.doc.blocks()[index].text.len() };
            let rects = self.flow_of(index, cx).boxes(&(from..to));
            add(place, rects);
        }
        all
    }

    /// Whether what is selected is only what was looked for, and is to be seen.
    fn is_found(&self) -> bool {
        let Some(found) = self.find.as_ref().and_then(|find| find.found.get(find.shown)) else {
            return false;
        };
        let (start, end) = (self.doc.selection.start(), self.doc.selection.end());
        let at = |at| Pos::new(found.block, at);
        self.cell.is_none() && start == at(found.range.start) && end == at(found.range.end)
    }

    /// Opens the menu for the colour of the text, or for the one behind it, below its button.
    fn pick_color(&mut self, background: bool, cx: &mut Cx) {
        self.take_keys(cx);
        let menu = self.color_menu(background, "");
        match cx.anchor(if background { "marker" } else { "pen" }) {
            Some(button) => cx.pop_up_menu(menu, Rect::new(button.x, button.y + button.h + 4., 0., 0.), None),
            None => cx.context_menu(menu),
        }
    }

    /// Where to put the bar over a selection, seen from the top left of the text: in the middle above what is
    /// selected, or below it if the toolbar is there. Nowhere if nothing of it is to be seen.
    fn bar_place(&self, selected: Rect, cx: &mut Cx) -> Option<Point> {
        /// Between the bar and the selection.
        const GAP: f32 = 8.;
        /// What is left free above it, for the toolbar, and below and beside it.
        const TOP: f32 = 56.;
        const AROUND: f32 = 12.;
        let body = cx.anchor("body")?;
        let window = cx.window_size();
        let (first, last) = (body.y + selected.y, body.y + selected.y + selected.h);
        let (highest, lowest) = (TOP, window.h - AROUND - BAR_HEIGHT);
        if last <= highest || first >= window.h {
            return None;
        }
        let (above, below) = (first - GAP - BAR_HEIGHT, last + GAP);
        let top = match () {
            () if above >= highest => above,
            () if below <= lowest => below,
            () => highest,
        };
        let page = cx.anchor("page").map_or((body.x, body.x + self.width), |page| (page.x, page.x + page.w));
        let left = body.x + selected.x + selected.w / 2. - BAR_WIDTH / 2.;
        let left = left.min(page.1 - AROUND - BAR_WIDTH).max(page.0 + AROUND);
        Some(pt((left - body.x).round(), (top - body.y).round()))
    }

    /// The field that a link is typed in, on the same glass as the buttons that it is there instead of.
    fn draw_link_field(&mut self, look: Look, cx: &mut Cx) -> Option<Node> {
        let LinkField { range, block, within, typed } = self.link.as_ref()?;
        let (range, block, within, typed) = (range.clone(), *block, within.clone(), typed.clone());
        let (place, body) = (cx.anchor(&within)?, cx.anchor("body")?);
        let flow = if self.cell.is_some() { self.flow_here(cx) } else { self.flow_of(block, cx) };
        let boxes = flow.boxes(&range).into_iter();
        let selected = boxes.reduce(|all, next| {
            let (left, right) = (all.x.min(next.x), (all.x + all.w).max(next.x + next.w));
            Rect::new(left, all.y, right - left, next.y + next.h - all.y)
        })?;
        let (x, y) = (place.x - body.x + selected.x, place.y - body.y + selected.y);
        let at = self.bar_place(Rect::new(x, y, selected.w, selected.h), cx)?;
        let field = input(&typed)
            .key("link")
            .placeholder("Paste or type a link")
            .size(13)
            .color(look.label())
            .grow()
            .on_change(|this: &mut Editor, e, _| {
                if let Some(link) = &mut this.link {
                    link.typed = e.text.to_owned();
                }
            })
            .on_key("enter", |this: &mut Editor, _, cx| this.finish_link(cx))
            .on_key("escape", |this: &mut Editor, _, cx| {
                this.leave_link(cx);
            });
        let sign = symbol("link").size(15).weight(500).color(look.label());
        let sign = row().w(BAR_BUTTON).h(BAR_HEIGHT).shrink(0.).items_center().justify_center().child(sign);
        let bar = row().pl(BAR_EDGE).pr(12).h(BAR_HEIGHT).items_center().child(sign).child(field.ml(-6));
        let place = look::floating(BAR_HEIGHT / 2., BAR_WIDTH, BAR_HEIGHT, bar).absolute();
        Some(place.left(at.x).top(at.y))
    }

    /// The bar over a selection, for styling it with the mouse: a capsule of glass with thin lines between its
    /// buttons, as the one that an iPhone has there.
    fn draw_bar(&mut self, look: Look, cx: &mut Cx) -> Option<Node> {
        if self.link.is_some() {
            return self.draw_link_field(look, cx);
        }
        let selection = self.text().selection;
        let verbatim = self.cell.is_none() && self.doc.blocks()[selection.start().block].kind.is_verbatim();
        let hidden = selection.is_caret() || verbatim || self.text().picked().is_some() || self.is_found();
        if !self.focused || self.selecting || hidden {
            return None;
        }
        let selected = self.selected_bounds(cx)?;
        let at = self.bar_place(selected, cx)?;

        let over = self.bar_over;
        let button = |index: usize, says: &str, sign: Node| {
            // The one that the pointer is over is parted from the others by what is behind it.
            let next = over.is_some_and(|over| over == index || over == index + 1);
            let line = (index < 8 && !next).then(|| {
                col().absolute().left(BAR_BUTTON - 0.5).top((BAR_HEIGHT - 14.) / 2.).w(1).h(14).bg(look.line())
            });
            let behind = (over == Some(index)).then(|| {
                let (high, wide) = (28., BAR_BUTTON - 2.);
                let place = col().absolute().left(1).top((BAR_HEIGHT - high) / 2.).w(wide).h(high);
                place.rounded(high / 2.).bg(look.label().alpha(0.08))
            });
            stack()
                .w(BAR_BUTTON)
                .h(BAR_HEIGHT)
                .tooltip(says)
                .label(says)
                .on_hover(move |this: &mut Editor, e, _| {
                    if e.value > 0. {
                        this.bar_over = Some(index);
                    } else if this.bar_over == Some(index) {
                        this.bar_over = None;
                    }
                })
                .child(behind)
                .child(line)
                .child(row().size_full().items_center().justify_center().child(sign))
        };
        let sign = |name: &str, on: bool| {
            symbol(name).size(15).weight(500).color(if on { look.accent } else { look.label() })
        };
        type Flag = fn(&mut Style) -> &mut bool;
        let flags: [(&str, &str, &str, Flag); 6] = [
            ("bold", "Bold", "Bold", |style| &mut style.bold),
            ("italic", "Italic", "Italic", |style| &mut style.italic),
            ("underline", "Underline", "Underline", |style| &mut style.underline),
            ("strikethrough", "Strikethrough", "Strikethrough", |style| &mut style.strike),
            ("chevron.left.forwardslash.chevron.right", "Code", "InlineCode", |style| &mut style.code),
            ("function", "Equation", "InlineEquation", |style| &mut style.math),
        ];
        let mut bar = row().px(BAR_EDGE).h(BAR_HEIGHT);
        for (index, (icon, says, id, flag)) in flags.into_iter().enumerate() {
            let on = self.text().has_style(flag);
            bar = bar.child(button(index, says, sign(icon, on)).on_press(move |this: &mut Editor, _, cx| {
                this.ask(id, cx);
                this.take_keys(cx);
            }));
        }
        // Without a colour of its own, the text gets what a pen and a marker mostly have.
        let paint = |background, usual| look.ink(self.text().color(background).flatten().unwrap_or(usual));
        let letter = |size: f32, color: Color| text("A").size(size).weight(500).color(color);
        let pen = stack()
            .w(24)
            .h(24)
            .child(row().absolute().left(0).top(-2).size_full().items_center().justify_center().child(letter(14., look.label())))
            .child(col().absolute().left(5).top(18.5).w(14).h(3).rounded(1.5).bg(paint(false, Ink::Red)));
        let marker = paint(true, Ink::Yellow);
        // Whether black is easier to read on it than white, by how bright each part looks.
        let bright = 0.299 * marker.r + 0.587 * marker.g + 0.114 * marker.b > 170. / 255.;
        let on_it = if bright { Color::BLACK.alpha(0.85) } else { Color::WHITE };
        let patch = row().w(17).h(17).rounded(4.5).bg(marker).items_center().justify_center().child(letter(12.5, on_it));
        bar = bar
            .child(button(6, "Link", sign("link", false)).on_press(|this: &mut Editor, _, cx| this.add_link(cx)))
            .child(button(7, "Text Colour", pen).key("pen").on_press(|this: &mut Editor, _, cx| {
                this.pick_color(false, cx);
            }))
            .child(button(8, "Background", patch).key("marker").on_press(|this: &mut Editor, _, cx| {
                this.pick_color(true, cx);
            }));
        let place = look::floating(BAR_HEIGHT / 2., BAR_WIDTH, BAR_HEIGHT, bar).absolute();
        Some(place.left(at.x).top(at.y))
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
        self.known = true;
        let blocks = self.draw_range(0..count, 0, self.width, &mut top, look, cx);
        let (popup, bar) = (self.draw_popup(look, cx), self.draw_bar(look, cx));
        stack()
            .key("body")
            .w(self.width)
            .child(col().w(self.width).children(blocks).child(
                // Below the last line there is always room to go on.
                col()
                    .w_full()
                    .h(160)
                    .cursor(Cursor::Text)
                    .on_press(|this: &mut Editor, e, cx| this.start_band(e.window_pos, true, cx))
                    .on_drag(|this: &mut Editor, e, cx| this.drag_band(e, cx))
                    .on_click(|this: &mut Editor, _, cx| this.release_band(cx)),
            ))
            .child(self.draw_band(look))
            .child(bar)
            .child(popup)
    }
}

/// Says why an equation is not shown, and what to run if something is to be installed.
fn notice(problem: &Problem, room: f32, look: Look) -> Node {
    let install = problem.wants_install();
    let small = |says: &str| text(says).size(12).line_height(1.6).color(look.secondary());
    let button = |says: &str| small(says).color(look.accent).lines(1).cursor(Cursor::Pointer);
    let sign = if install { "shippingbox" } else { "exclamationmark.triangle" };
    let command = problem.command().map(|command| {
        let copied = command.clone();
        row()
            .w(room)
            .gap(12)
            .px(8)
            .py(4)
            .rounded(6)
            .bg(look.inset())
            .items_center()
            .child(small(&command).font(look::font(Typeface::Mono)).grow())
            .child(button("Copy").on_click(move |_: &mut Editor, _, _| {
                pasteboard::general().set(&[Item::Text(&copied)]);
            }))
    });
    let hint = command.is_some().then(|| small("Run this in Terminal, then come back to Quire:"));
    let own = col()
        .w(room)
        .gap(8)
        .child(
            row()
                .gap(8)
                .items_center()
                .child(symbol(sign).size(13).color(look.secondary()))
                .child(small(&problem.text()).w(room - 24.)),
        )
        .child(hint)
        .child(command);
    let again = install.then(|| {
        let get = (*problem == Problem::NoLatex).then(|| {
            button("Get BasicTeX").on_click(|_: &mut Editor, _, cx| cx.open_url(quire_core::latex::SITE))
        });
        row().gap(16).child(button("Try Again").on_click(|_: &mut Editor, _, cx| tex::retry(cx))).child(get)
    });
    own.child(again)
}

/// What a query of notes begins with.
const ALL_NOTES: &str = "\
filters:
  and:
    - file.ext == \"md\"
views:
  - type: table
    name: Table
    order:
      - file.name";

/// Whether a group of the list starts with this.
fn starts_group(pick: &Pick) -> bool {
    use BlockKind::{Quote, Table, Todo};
    matches!(pick, Pick::Kind(Todo { .. } | Quote | Table(_)) | Pick::Image | Pick::Subpage)
}

/// The bar over a selection, with its nine buttons. A field gets as much room.
const BAR_HEIGHT: f32 = 36.;
const BAR_BUTTON: f32 = 38.;
const BAR_EDGE: f32 = 4.;
const BAR_WIDTH: f32 = 2. * BAR_EDGE + 9. * BAR_BUTTON;

/// How much room a line takes that parts two groups of the list.
const APART: f32 = 11.;

/// Around what is set into a page, such as a picture or a block of code.
const CORNER: f32 = 8.;

/// What it calls its own Markdown among what is copied.
pub const OWN: &str = "co.shoze.quire.markdown";

/// Where the toolbar ends and the page can be seen.
/// How tall a picture is at the most, unless it was made larger.
const TALLEST: f32 = 400.;
/// How large the text in a table is.
const CELL: f32 = 14.;
/// How wide the icon of a callout is.
const SIGN: f32 = 23.;
/// How many tasks a list of them shows at first.
const TASKS: usize = 100;
const SHOW: &str = "Show in Finder";

const LANGUAGES: [&str; 25] = [
    "Plain Text", "Bash", "C", "C++", "CSS", "Diff", "Go", "HTML", "Java", "JavaScript", "JSON", "Kotlin",
    "Markdown", "PHP", "Python", "Ruby", "Rust", "SQL", "Swift", "TOML", "TypeScript", "YAML", "Base", "Dataview",
    "SQL Query",
];

const CALLOUTS: [&str; 12] = ["💡", "ℹ️", "✅", "⚠️", "❗️", "❓", "📌", "🔥", "🎯", "⭐️", "📝", "🚧"];

fn is_web(address: &str) -> bool {
    address.starts_with("https://") || address.starts_with("http://")
}

/// The first web address a block links to, or is.
fn web_link(block: &Block) -> Option<String> {
    let own = block.text.as_str().trim();
    let linked = block.text.runs().iter().find_map(|run| run.style.link.clone().filter(|link| is_web(link)));
    linked.or_else(|| (is_web(own) && !own.contains(char::is_whitespace)).then(|| own.to_owned()))
}

fn letters(mut number: usize) -> String {
    let mut out = Vec::new();
    while number > 0 {
        number -= 1;
        out.push(char::from(b'a' + (number % 26) as u8));
        number /= 26;
    }
    out.iter().rev().collect()
}

fn roman(mut number: usize) -> String {
    const PARTS: [(usize, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    for (size, text) in PARTS {
        while number >= size {
            out += text;
            number -= size;
        }
    }
    out
}

/// A circle to tick. A ticked one is as the system's are, white on the accent; the symbol by itself would let
/// through what is under it.
pub fn tick(on: bool, look: Look) -> Node {
    let own = stack().w(17).h(17).shrink(0.).cursor(Cursor::Pointer);
    if !on {
        return own.child(sign("circle", look.tertiary()));
    }
    own.child(col().absolute().left(4).top(4).w(9).h(9).rounded_full().bg(Color::WHITE))
        .child(sign("checkmark.circle.fill", look.accent))
}

fn sign(name: &str, color: Color) -> Node {
    row().w(17).h(17).items_center().justify_center().child(symbol(name).size(17. * 0.88).color(color))
}

fn caret_node(caret: Rect, size: f32, look: Look) -> Node {
    let inset = ((caret.h - size) / 2. - 2.).max(0.);
    col()
        .key("caret")
        .absolute()
        .left(caret.x - 0.5)
        .top(caret.y + inset)
        .w(2)
        .h(caret.h - inset * 2.)
        .rounded(1)
        .bg(look.accent)
        .passthrough()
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
        assert_eq!(matches("Heading 1", "head"), Some(0));
        assert_eq!(matches("Toggle Heading", "head"), Some(7));
        // All of the letters, though not in a row, come after everything else.
        assert_eq!(matches("Heading 1", "h1"), Some(1000));
        assert_eq!(matches("Quote", "x"), None);
    }

    #[test]
    fn a_link_in_a_file_starts_nothing_but_the_browser_and_mail() {
        assert!(["https://a.b", "http://a.b", "mailto:a@b.c"].into_iter().all(may_open));
        assert!(!["ssh://a.b", "file:///etc", "quire://x", "javascript:0"].into_iter().any(may_open));
    }

    #[test]
    fn paths_become_addresses() {
        assert_eq!(encode("/a b/ä.md"), "/a%20b/%C3%A4.md");
    }
}
