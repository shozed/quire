//! The body of a page: its blocks on screen, and the keys and clicks that change them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle,
    Focusable, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels, Point,
    Render, ScrollHandle, SharedString, Size, Task, UTF16Selection, Window, canvas, div, img, point,
    prelude::*, px, relative, size,
};
use native_gpui::tokens::SystemColor;
use native_gpui::{
    MenuEntry, TrackingMode, focus_gpui, native_button, native_search_field, native_segmented,
    native_text_field,
};
use objc2::AnyThread;
use objc2_app_kit::NSImage;
use objc2_foundation::NSString;
use quire_core::block::{Table, ordinal, parent, subtree, visible, written};
use quire_core::date::Stamp;
use quire_core::edit::{Document, Found, Pos, Selection, Unit, ticked};
use quire_core::marks::Mark;
use quire_core::query::Dialect;
use quire_core::store::Typeface;
use quire_core::{Block, BlockId, BlockKind, Color, RichText, Style, code, markdown};

use crate::drop_down;
use crate::field::{from_utf16, to_utf16};
use crate::follow::follow;
use crate::ink::{Icon, icon_of};
use crate::keys::*;
use crate::library::Library;
use crate::line::{Badge, Face, Laid, Look, Math, TextLine, text_line};
use crate::menu::{Menu, colors, menu_on, plain_menu_on};
use crate::page::small_icon;
use crate::pick_list::{Dress, List, ListEvent, Row, pick_list};
use crate::prefs;
use crate::records::{Records, RecordsEvent};
use crate::spelling::{self, Mend, Spelling};
use crate::style_bar::{self, Sign};
use crate::tex::{self, Problem, Shown, Tones};
use crate::theme;

/// How far a block's handle hangs out into the margin.
const GRIP: Pixels = px(46.);
const INDENT: f32 = 26.;
/// How long after the last change a page is written.
const SAVE_AFTER: Duration = Duration::from_millis(500);
const BLINK: Duration = Duration::from_millis(530);

pub enum EditorEvent {
    Open(String),
    /// The caret went up out of the page, to its title.
    LeftTop,
}

/// Looking for words on the page.
struct Finding {
    typed: String,
    hits: Vec<Found>,
    at: usize,
    /// Set for its field to be given the focus.
    asks: std::cell::Cell<bool>,
    /// What is to be there instead, once that was asked for.
    new: Option<String>,
    /// The same for the field of that.
    asks_new: std::cell::Cell<bool>,
    /// What was selected when this was asked for. The page keeps its focus while AppKit's field has
    /// the keys, so this tells whether something was selected since.
    over: Selection,
}

impl Finding {
    fn instead(&self, _: &App) -> String {
        self.new.clone().unwrap_or_default()
    }
}

struct Embed {
    database: String,
    records: Entity<Records>,
    /// The language and the text of the query that this is, as they were last read.
    query: Option<(String, String)>,
    /// What is wrong with that.
    fault: Option<String>,
    _events: gpui::Subscription,
}

/// A word that is wrong, and where it is.
struct Misspelt {
    block: BlockId,
    /// In a table, the row and the column.
    cell: Option<(usize, usize)>,
    /// All of the text it is in.
    text: RichText,
    word: Range<usize>,
}

/// A link, and the part of a block that it covers.
#[derive(Clone)]
struct Linked {
    block: BlockId,
    range: Range<usize>,
    link: String,
}

/// Blocks on their way somewhere else, by the first and the last of them.
#[derive(Clone)]
struct Dragged {
    block: BlockId,
    last: BlockId,
    text: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .max_w(px(320.))
            .rounded_md()
            .bg(theme::paper().opacity(0.9))
            .border_1()
            .border_color(theme::separator())
            .shadow_md()
            .text_size(theme::BODY)
            .text_color(theme::label())
            .truncate()
            .child(self.text.clone())
    }
}

/// The area between where the pointer was pressed and where it is held.
#[derive(Clone, Copy)]
struct Band {
    from: Point<Pixels>,
    /// How far the page was scrolled then.
    scrolled: Point<Pixels>,
    /// Nowhere until the pointer has moved, as it is only a click so far.
    to: Option<Point<Pixels>>,
    /// Whether it started below all blocks, where a click starts a new line.
    below: bool,
}

impl Band {
    /// Where it started, which moves along with the page.
    fn start(&self, scrolled: Point<Pixels>) -> Point<Pixels> {
        self.from + (scrolled - self.scrolled)
    }

    fn bounds(&self, scrolled: Point<Pixels>) -> Option<Bounds<Pixels>> {
        let (one, other) = (self.start(scrolled), self.to?);
        Some(Bounds::from_corners(one.min(&other), one.max(&other)))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Above,
    Below,
    Before,
    After,
}

#[derive(Clone, PartialEq)]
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
    Page { id: String, title: String },
    /// A database that there is, as one of its views shows it.
    Shown { id: String, view: Option<String> },
    Date(Stamp),
    Color(Option<Color>, bool),
}

#[derive(Clone)]
struct Choice {
    icon: Icon,
    title: SharedString,
    /// What its shortcut is, or which day.
    detail: SharedString,
    pick: Pick,
}

/// A list beside the caret that narrows as one types.
struct Popup {
    /// Where the `/`, `@` or `[[` that opened it is.
    from: Pos,
    trigger: char,
    index: usize,
    /// Whether the `/` menu typed the trigger, which then goes away again if nothing is picked.
    asked: bool,
    /// The link that another one is being chosen for.
    was: Option<RichText>,
    /// Whether it is about databases, one of which will be shown here.
    views: bool,
}

/// A cell being written in.
struct Cell {
    block: BlockId,
    row: usize,
    column: usize,
    /// The page meanwhile. The editor's own document is that of the cell.
    outer: Document,
}

/// The edge of a column being dragged.
struct Resizing {
    block: BlockId,
    column: usize,
    /// Where the pointer was, and how wide the table is.
    from: Pixels,
    width: Pixels,
    before: Table,
    /// How the table would be if it was let go now.
    now: Table,
}

/// The small bar where a link's address is typed.
struct LinkBar {
    range: Range<usize>,
    block: BlockId,
    typed: String,
    /// Has the keys as far as GPUI knows, so that none of them are for the page.
    focus: FocusHandle,
    /// Where the selection starts once its field, which is one of AppKit, is given them. It goes on to
    /// the end of the text.
    asks: std::cell::Cell<Option<usize>>,
}

pub struct Editor {
    library: Entity<Library>,
    page: String,
    document: Document,
    focus: FocusHandle,
    pub scroll: ScrollHandle,
    marked: Option<Range<usize>>,
    laid: Rc<RefCell<HashMap<BlockId, Laid>>>,
    rows: Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>,
    selecting: bool,
    /// What is being spanned from outside the text, which selects whole blocks.
    band: Option<Band>,
    /// Where the first of a row of clicks went. The marks it brings up move the text under the next.
    pressed: Pos,
    /// The Markdown marks on show, and the block that they are in.
    marks: Option<(BlockId, Vec<Mark>)>,
    /// The x a run of ups and downs aims for.
    goal: Option<Pixels>,
    popup: Option<Popup>,
    /// The block with a link that was asked for in the `/` menu. Return makes a page of it.
    apart: Option<BlockId>,
    /// The link under the pointer, as of the last right click.
    linked: Option<Linked>,
    cell: Option<Cell>,
    resizing: Option<Resizing>,
    /// That the last right click was in a cell, so that it is not for the page.
    in_cell: bool,
    /// Where the tables are.
    frames: Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>,
    link: Option<LinkBar>,
    finding: Option<Finding>,
    /// How wide pictures are by themselves, by where they are.
    sizes: RefCell<HashMap<PathBuf, Option<Size<Pixels>>>>,
    /// The databases shown on the page, by their blocks.
    embeds: HashMap<BlockId, Embed>,
    drop: Option<(BlockId, Side)>,
    /// Set when the caret should be brought into view once it has been laid out.
    reveal: bool,
    /// That it was put off once, since the text the caret is in had yet to take the place of a table.
    reveal_late: bool,
    caret_on: bool,
    blink: Option<Task<()>>,
    /// Pixels to a point of the screen the page was last drawn on.
    scale: f32,
    /// How far from the top the find bar is.
    pub find_below: Pixels,
    /// What is known of the spelling of each block, or of the cells of a table.
    spelling: Spelling<(BlockId, usize)>,
    /// Where something was typed last, if nothing was done since, and the revision that it made.
    typed: Option<Pos>,
    seen: u64,
    /// The word that is wrong under the pointer, as of the last right click.
    misspelt: Option<Misspelt>,
    /// The cells of tables, by row and column, as they were last drawn.
    cells: Rc<RefCell<HashMap<(BlockId, usize, usize), Laid>>>,
    saved: u64,
    /// Could not be saved, which has been told.
    failed: Option<u64>,
    save: Option<Task<()>>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn choices() -> Vec<Choice> {
    let heading = |letters, title: &'static str, detail: &'static str, level| Choice {
        icon: Icon::Letters(letters),
        title: title.into(),
        detail: detail.into(),
        pick: Pick::Kind(BlockKind::Heading { level, toggle: None }),
    };
    let kind = |symbol: &'static str, title: &'static str, detail: &'static str, kind| Choice {
        icon: Icon::Symbol(symbol),
        title: title.into(),
        detail: detail.into(),
        pick: Pick::Kind(kind),
    };
    let other = |symbol, title: &'static str, pick| Choice {
        icon: Icon::Symbol(symbol),
        title: title.into(),
        detail: SharedString::default(),
        pick,
    };
    vec![
        kind("text.alignleft", "Text", "⌥⌘0", BlockKind::Paragraph),
        heading("H1", "Heading 1", "⌥⌘1", 1),
        heading("H2", "Heading 2", "⌥⌘2", 2),
        heading("H3", "Heading 3", "⌥⌘3", 3),
        kind(
            "checkmark.square",
            "To-do List",
            "⌥⌘4",
            BlockKind::Todo { checked: false },
        ),
        kind("list.bullet", "Bulleted List", "⌥⌘5", BlockKind::Bullet),
        kind("list.number", "Numbered List", "⌥⌘6", BlockKind::Numbered),
        kind(
            "chevron.right.circle",
            "Toggle List",
            "⌥⌘7",
            BlockKind::Toggle { open: true },
        ),
        kind(
            "chevron.right.square",
            "Toggle Heading",
            "",
            BlockKind::Heading {
                level: 2,
                toggle: Some(true),
            },
        ),
        kind("text.quote", "Quote", "", BlockKind::Quote),
        kind(
            "exclamationmark.bubble",
            "Callout",
            "",
            BlockKind::Callout { icon: "💡".into() },
        ),
        kind(
            "curlybraces",
            "Code",
            "⌥⌘8",
            BlockKind::Code {
                language: String::new(),
            },
        ),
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

/// Whether the letters of `query` are found in `text` in order, and how good a match that is.
pub fn matches(text: &str, query: &str) -> Option<usize> {
    let (text, query) = (text.to_lowercase(), query.to_lowercase());
    if let Some(at) = text.find(&query) {
        return Some(at);
    }
    let mut rest = text.chars();
    query
        .chars()
        .filter(|c| !c.is_whitespace())
        .all(|wanted| rest.any(|c| c == wanted))
        .then_some(1000)
}

impl Editor {
    pub fn new(
        library: Entity<Library>,
        page: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let equations = tex::shared(cx);
        let subscriptions = vec![
            cx.on_focus(&focus, window, |editor, _, cx| editor.wake(cx)),
            cx.on_blur(&focus, window, |editor, _, cx| {
                editor.blink = None;
                editor.leave_popup();
                editor.save_now(cx);
                cx.notify();
            }),
            cx.observe(&library, |_, _, cx| cx.notify()),
            cx.observe(&equations, |_, _, cx| cx.notify()),
            cx.on_release(Self::drop_queries),
            // Back from Terminal, what was missing may be there.
            cx.observe_window_activation(window, |_, window, cx| {
                if window.is_window_active() {
                    tex::retry(cx);
                }
            }),
        ];
        let blocks = library.read(cx).workspace.blocks(page);
        Self {
            library,
            page: page.to_owned(),
            document: Document::new(blocks),
            focus,
            scroll: ScrollHandle::new(),
            marked: None,
            laid: Rc::default(),
            rows: Rc::default(),
            selecting: false,
            band: None,
            pressed: Pos::default(),
            marks: None,
            goal: None,
            popup: None,
            apart: None,
            linked: None,
            cell: None,
            resizing: None,
            in_cell: false,
            frames: Rc::default(),
            link: None,
            finding: None,
            sizes: RefCell::default(),
            embeds: HashMap::new(),
            drop: None,
            reveal: false,
            reveal_late: false,
            caret_on: true,
            blink: None,
            scale: window.scale_factor(),
            find_below: px(60.),
            spelling: Spelling::default(),
            typed: None,
            seen: 0,
            misspelt: None,
            cells: Rc::default(),
            saved: 0,
            failed: None,
            save: None,
            _subscriptions: subscriptions,
        }
    }

    /// Reads the page again after it changed on disk, unless there is something here to save.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.saved != self.whole().revision() {
            return self.save_now(cx);
        }
        let blocks = self.library.read(cx).workspace.blocks(&self.page);
        // The file does not have the empty lines at the end.
        let (new, old) = (written(&blocks), written(self.whole().blocks()));
        let same = new.len() == old.len() && new.iter().zip(&old).all(|(new, old)| new.same_as(old));
        if !same {
            self.leave_cell();
            let selection = self.document.selection;
            // Blocks that are selected as a whole stay so, if they are still the same ones.
            let picked = self.document.picked_ends().filter(|_| {
                let range = self.document.picked().unwrap_or_default();
                let old = self.document.blocks().get(range.clone()).unwrap_or_default();
                blocks.get(range).is_some_and(|new| new.iter().zip(old).all(|(new, old)| new.same_as(old)))
            });
            self.document = Document::new(blocks);
            self.document.place(selection.anchor, false);
            self.document.place(selection.head, true);
            if let Some((anchor, head)) = picked {
                self.document.pick(anchor, head);
            }
            self.saved = self.document.revision();
            cx.notify();
        }
    }

    pub fn save_now(&mut self, cx: &mut Context<Self>) {
        self.save = None;
        if self.saved == self.whole().revision() {
            return;
        }
        let revision = self.whole().revision();
        let page = self.page.clone();
        let blocks = self.whole().blocks().to_vec();
        let again = self.failed == Some(revision);
        let saved = self.library.update(cx, |library, cx| {
            library.attempt_again(again, "save the page", cx, |workspace| {
                workspace.save_blocks(&page, &blocks)
            })
        });
        // What could not be saved stays here, for when it can be.
        if saved.is_some() {
            self.saved = revision;
            self.failed = None;
        } else {
            self.failed = Some(revision);
        }
    }

    /// To be called after anything that may have changed the page or moved the caret.
    fn touched(&mut self, cx: &mut Context<Self>) {
        self.selecting = false;
        self.keep_cell();
        let revision = self.whole().revision();
        let changed = std::mem::replace(&mut self.seen, revision) != revision;
        self.typed = changed.then_some(self.document.selection.head);
        self.schedule_save(cx);
        self.reveal = true;
        self.wake(cx);
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.saved != self.whole().revision() {
            self.save = Some(cx.spawn(async move |editor, cx| {
                cx.background_executor().timer(SAVE_AFTER).await;
                editor.update(cx, |editor, cx| editor.save_now(cx)).ok();
            }));
        }
    }

    /// Shows the caret, and starts it blinking afresh.
    fn wake(&mut self, cx: &mut Context<Self>) {
        self.caret_on = true;
        self.blink = Some(cx.spawn(async move |editor, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let kept = editor.update(cx, |editor, cx| {
                    editor.caret_on = !editor.caret_on;
                    cx.notify();
                });
                if kept.is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn block(&self) -> &Block {
        &self.document.blocks()[self.document.selection.head.block]
    }

    pub fn focus_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.leave_cell();
        self.document.place(Pos::default(), false);
        self.touched(cx);
    }

    /// Splits what is left of a title onto the page, as Return in the title does.
    pub fn enter_from_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_start(window, cx);
        let first = &self.document.blocks()[0];
        if !first.text.is_empty() || !first.kind.has_text() {
            self.document.enter();
            self.document.place(Pos::default(), false);
        }
        self.touched(cx);
    }

    // ------------------------------------------------------------ pointing

    fn pos_at(&self, place: Point<Pixels>) -> Pos {
        let laid = self.laid.borrow();
        let rows = self.rows.borrow();
        let mut best: Option<(f32, Pos)> = None;
        for (index, block) in self.whole().blocks().iter().enumerate() {
            let Some(bounds) = laid
                .get(&block.id)
                .map(|laid| laid.bounds)
                .or_else(|| rows.get(&block.id).copied())
            else {
                continue;
            };
            let gap = |at: Pixels, from: Pixels, to: Pixels| {
                f32::from((from - at).max(at - to).max(px(0.)))
            };
            // The right row matters most; then, among columns, the right one.
            let distance = gap(place.y, bounds.top(), bounds.bottom()) * 1000.
                + gap(place.x, bounds.left(), bounds.right());
            if best.is_none_or(|(least, _)| distance < least) {
                let at = laid
                    .get(&block.id)
                    .map_or(0, |laid| laid.offset_at(place));
                best = Some((distance, Pos::new(index, at)));
            }
        }
        best.map(|(_, pos)| pos).unwrap_or_default()
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.leave_popup();
        self.link = None;
        self.leave_cell();
        self.goal = None;
        let mut pos = self.pos_at(event.position);
        if event.click_count > 1 {
            pos = self.pressed;
        }
        let (hit, end_of_hit) = {
            let block = &self.document.blocks()[pos.block];
            (block.id, block.text.len())
        };
        // The source of an equation takes its place as the caret goes there, so that moving the
        // pointer on does not select what happens to appear under it.
        let turns = match self.laid.borrow().get(&hit) {
            Some(laid) => laid.over_equation(event.position),
            None => {
                let equation = self.document.blocks()[pos.block].kind == BlockKind::Equation;
                if equation {
                    pos.at = end_of_hit;
                }
                equation
            }
        };
        self.pressed = pos;
        // Below all that is there, a click starts a new line. The last block need not be the lowest
        // when there are columns.
        let past = {
            let rows = self.rows.borrow();
            let shown = self.document.blocks().iter().filter_map(|block| rows.get(&block.id));
            let bottom = shown.map(|row| row.bottom()).reduce(Pixels::max);
            bottom.is_some_and(|bottom| event.position.y > bottom + px(8.))
        };
        if past {
            return self.start_band(event.position, true, cx);
        }
        if let Some((range, link)) = self.document.link_at(pos)
            && event.click_count == 1
            && !event.modifiers.shift
        {
            let within = self
                .laid
                .borrow()
                .get(&self.document.blocks()[pos.block].id)
                .is_some_and(|laid| {
                    laid.boxes(range).iter().any(|row| row.contains(&event.position))
                });
            if within && (event.modifiers.platform || is_mention(&link)) {
                return self.follow(&link, cx);
            }
        }
        match event.click_count {
            2 => self.document.select_word(pos),
            3.. => self.document.select_block(pos.block),
            _ => {
                self.document.place(pos, event.modifiers.shift);
                self.selecting = !turns;
            }
        }
        self.wake(cx);
    }

    /// Pressed on the page, but not in the text: from the space on either side of it, one selects whole
    /// blocks.
    pub fn press_beside(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.rows.borrow().values().copied().reduce(|all, row| all.union(&row));
        let is_beside = text.is_some_and(|text| !(text.left()..text.right()).contains(&event.position.x));
        if !is_beside {
            return;
        }
        window.focus(&self.focus, cx);
        // Or what is around the page would take the keys for itself, and Delete would do nothing.
        window.prevent_default();
        self.leave_popup();
        self.link = None;
        self.leave_cell();
        self.goal = None;
        self.start_band(event.position, false, cx);
    }

    /// Selects all of a block, as a click on a picture does.
    fn take(&mut self, block: BlockId, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.document.index_of(block) else {
            return;
        };
        window.focus(&self.focus, cx);
        self.leave_popup();
        self.link = None;
        self.leave_cell();
        self.goal = None;
        let from = if extend { self.document.pick_start() } else { index };
        self.document.pick(from, index);
        self.wake(cx);
    }

    fn start_band(&mut self, from: Point<Pixels>, below: bool, cx: &mut Context<Self>) {
        self.band = Some(Band { from, scrolled: self.scroll.offset(), to: None, below });
        self.selecting = true;
        cx.notify();
    }

    /// Selects the blocks that the band is over, as far as `to`.
    fn span(&mut self, mut band: Band, to: Point<Pixels>) {
        /// Less is only an unsteady click.
        const LEAST: Pixels = px(4.);
        let from = band.start(self.scroll.offset());
        if band.to.is_none() && (to.y - from.y).abs().max((to.x - from.x).abs()) < LEAST {
            return;
        }
        band.to = Some(to);
        self.band = Some(band);
        let (top, bottom) = (from.y.min(to.y), from.y.max(to.y));
        let touches = self.rows.borrow().values().any(|row| row.top() < bottom && top < row.bottom());
        if touches {
            self.document.pick(self.pos_at(from).block, self.pos_at(to).block);
        } else {
            self.unpick();
        }
    }

    fn unpick(&mut self) {
        if self.document.picked().is_some() {
            self.document.place(self.document.selection.head, false);
        }
    }

    pub fn released(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        self.selecting = false;
        match self.band.take() {
            Some(Band { to: None, below: true, .. }) => {
                self.document.start_below();
                self.touched(cx);
            }
            Some(Band { to: None, .. }) => self.unpick(),
            _ => {}
        }
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            return self.released(window, cx);
        }
        match self.band {
            Some(band) => self.span(band, event.position),
            None => {
                let head = self.pos_in(event.position);
                self.document.place(head, true);
            }
        }
        let view = self.scroll.bounds();
        // Dragging past an edge brings more of the page into view.
        let past = if event.position.y < view.top() + px(20.) {
            px(12.)
        } else if event.position.y > view.bottom() - px(20.) {
            px(-12.)
        } else {
            px(0.)
        };
        if past != px(0.) && self.band.is_none_or(|band| band.to.is_some()) {
            self.scroll_by(past);
        }
        cx.notify();
    }

    /// The area that is spanned, over all else on the page.
    fn draw_band(&self) -> Option<impl IntoElement + use<>> {
        let band = self.band.filter(|band| band.to.is_some())?;
        let scroll = self.scroll.clone();
        let area = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                if let Some(bounds) = band.bounds(scroll.offset()) {
                    let ink = theme::accent();
                    window.paint_quad(gpui::fill(bounds, ink.opacity(0.08)));
                    window.paint_quad(gpui::outline(bounds, ink.opacity(0.4), gpui::BorderStyle::Solid));
                }
            },
        );
        Some(area.absolute().size_0())
    }

    fn scroll_by(&self, distance: Pixels) {
        let offset = self.scroll.offset();
        let least = -self.scroll.max_offset().y;
        let y = (offset.y + distance).clamp(least.min(px(0.)), px(0.));
        self.scroll.set_offset(point(offset.x, y));
    }

    fn follow(&mut self, link: &str, cx: &mut Context<Self>) {
        if link.starts_with("wiki:") {
            // A link to a page that is not there makes it.
            self.save_now(cx);
            let page = self.page.clone();
            let made = self.library.update(cx, |library, cx| {
                library.attempt("make the page", cx, |workspace| workspace.make_wanted(&page, link))
            });
            if let Some(id) = made {
                cx.emit(EditorEvent::Open(id));
            }
        } else if let Some(id) = quire_core::links::page_of(link) {
            self.save_now(cx);
            cx.emit(EditorEvent::Open(id.to_owned()));
        } else if ["https://", "http://", "mailto:"]
            .iter()
            .any(|scheme| link.starts_with(scheme))
        {
            // Only these: a link in a file from elsewhere must not start other things.
            cx.open_url(link);
        }
    }

    // ------------------------------------------------------------ keys

    fn go(&mut self, unit: Unit, forward: bool, extend: bool, cx: &mut Context<Self>) {
        self.goal = None;
        self.document.go(unit, forward, extend);
        self.narrow(cx);
        self.touched(cx);
    }

    /// Where the row of text with the caret starts or ends, if that is not where its block does.
    fn row_edge(&self, end: bool) -> Option<usize> {
        let head = self.document.selection.head;
        let block = &self.document.blocks()[head.block];
        let laid = self.laid.borrow();
        let laid = laid.get(&block.id)?;
        let row = laid.point_of(head.at).y;
        let x = if end { laid.bounds.right() } else { laid.bounds.left() };
        let mut edge = laid.offset_at(point(x, row + laid.line_height / 2.));
        // Where a row wraps is also where the next one starts, and that is where the caret would be.
        if end && laid.point_of(edge).y > row {
            let edge_of_next = Pos::new(head.block, edge);
            edge = self.document.step_from(edge_of_next, Unit::Character, false).at;
        }
        let own = if end { block.text.len() } else { 0 };
        (edge != own).then_some(edge)
    }

    fn go_in_row(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        let Some(edge) = self.row_edge(end) else {
            return self.go(Unit::Block, end, extend, cx);
        };
        self.goal = None;
        let block = self.document.selection.head.block;
        self.document.place(Pos::new(block, edge), extend);
        self.narrow(cx);
        self.touched(cx);
    }

    fn erase_to_row_start(&mut self, cx: &mut Context<Self>) {
        let head = self.document.selection.head;
        match self.row_edge(false).filter(|_| self.document.selection.is_caret()) {
            None => self.erase(Unit::Block, false, cx),
            // At the start of a row, what is before it is the end of the one above.
            Some(edge) if edge == head.at => self.erase(Unit::Character, false, cx),
            Some(edge) => {
                self.document.place(Pos::new(head.block, edge), true);
                self.erase(Unit::Block, false, cx);
            }
        }
    }

    fn vertical(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        if self.popup.is_some() && !extend {
            return self.step_popup(down, cx);
        }
        if extend && self.document.picked().is_some() {
            self.document.pick_on(down);
            return self.touched(cx);
        }
        let head = self.document.selection.head;
        let target = {
            let laid = self.laid.borrow();
            let here = laid.get(&self.document.blocks()[head.block].id);
            let caret = here.map(|here| here.point_of(head.at));
            let goal = self.goal.or(caret.map(|caret| caret.x)).unwrap_or_default();
            self.goal = Some(goal);
            let inside = here.zip(caret).and_then(|(here, caret)| {
                let y = caret.y + here.line_height * if down { 1.5 } else { -0.5 };
                (here.bounds.top()..here.bounds.bottom())
                    .contains(&y)
                    .then(|| Pos::new(head.block, here.offset_at(point(goal, y))))
            });
            inside.or_else(|| {
                let edge = Pos::new(head.block, 0);
                let edge = if down {
                    self.document.step_from(edge, Unit::Block, true)
                } else {
                    edge
                };
                let next = self.document.step_from(edge, Unit::Character, down);
                if next.block == head.block {
                    return None;
                }
                let at = laid.get(&self.document.blocks()[next.block].id).map(|next| {
                    let y = if down {
                        next.bounds.top() + px(1.)
                    } else {
                        next.bounds.bottom() - px(1.)
                    };
                    next.offset_at(point(goal, y))
                });
                Some(Pos::new(next.block, at.unwrap_or(0)))
            })
        };
        let below = down && !extend && self.document.is_shut_in();
        match target {
            Some(pos) => self.document.place(pos, extend),
            None if self.cell.is_some() => {
                if !extend {
                    self.step_cell(if down { 1 } else { -1 }, 0, cx);
                }
                return;
            }
            None if below => self.document.start_below(),
            None if !down && !extend => cx.emit(EditorEvent::LeftTop),
            None => self.document.go(Unit::Block, down, extend),
        }
        self.touched(cx);
    }

    fn page_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        let pos = if end {
            Pos::new(usize::MAX, usize::MAX)
        } else {
            Pos::default()
        };
        self.document.place(pos, extend);
        self.touched(cx);
    }

    fn erase(&mut self, unit: Unit, forward: bool, cx: &mut Context<Self>) {
        self.goal = None;
        self.document.erase(unit, forward);
        self.narrow(cx);
        self.touched(cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return cx.propagate();
        }
        if self.popup.is_some() {
            let list = self.popup_choices(cx);
            let index = self.popup.as_ref().map_or(0, |popup| popup.index);
            if let Some(choice) = list.get(index).cloned() {
                return self.choose(choice.pick, window, cx);
            }
            self.popup = None;
        }
        if self.cell.is_some() {
            return self.step_cell(1, 0, cx);
        }
        match &self.block().kind {
            BlockKind::Page { id } | BlockKind::Database { id, .. } => {
                let link = format!("page:{id}");
                return self.follow(&link, cx);
            }
            _ if self.stands_apart(cx) => self.document.set_apart(),
            _ => self.document.enter(),
        }
        self.touched(cx);
    }

    /// Whether the link that the caret is after is to be a block of its own: one to a page within this
    /// one, which it would be the next time the page is read, or one that was asked for as such.
    fn stands_apart(&self, cx: &App) -> bool {
        self.document.lone_link().is_some_and(|id| {
            let node = self.library.read(cx).workspace.node(id);
            let within = node.is_some_and(|node| {
                node.parent.as_ref() == Some(&self.page) && !node.is_database()
            });
            within || self.apart == Some(self.block().id)
        })
    }

    /// Closes the list. What was only typed for it goes away again, and what that took the place of
    /// comes back.
    fn leave_popup(&mut self) -> bool {
        let Some(popup) = self.popup.take().filter(|popup| popup.asked) else {
            return false;
        };
        let head = self.document.selection.head;
        if head.block != popup.from.block || head.at <= popup.from.at {
            return false;
        }
        self.document.replace(popup.from.at..head.at, "");
        if let Some(was) = popup.was {
            let id = self.block().id;
            self.document.change_block(id, |block| {
                block.text.replace_with(popup.from.at..popup.from.at, &was);
            });
        }
        true
    }

    fn escape(&mut self, cx: &mut Context<Self>) {
        if self.popup.is_some() {
            if self.leave_popup() {
                return self.touched(cx);
            }
        } else if self.leave_cell() {
            return self.touched(cx);
        } else {
            // Takes the whole block, or all that something is selected in, as a first step to moving or
            // deleting it.
            let (from, to) = (self.document.pick_start(), self.document.selection.head.block);
            if self.document.picked().is_none() {
                self.document.pick(from, to);
            }
        }
        cx.notify();
    }

    fn tab(&mut self, inward: bool, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            return self.step_cell(0, if inward { 1 } else { -1 }, cx);
        }
        if matches!(self.block().kind, BlockKind::Code { .. }) && inward {
            self.document.insert_plain("    ");
        } else {
            self.document.indent(inward);
        }
        self.touched(cx);
    }

    fn toggle_done(&mut self, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            let Pos { at, .. } = self.document.selection.head;
            let block = self.block();
            let line = block.text.as_str()[..at].rfind('\n').map_or(0, |end| end + 1);
            if let Some((_, text)) = ticked(&block.text, line) {
                let id = block.id;
                self.document.change_block(id, |block| block.text = text);
                self.touched(cx);
            }
            return;
        }
        let index = self.document.selection.head.block;
        let block = self.block();
        let id = block.id;
        match block.kind {
            BlockKind::Todo { checked } => self.document.change_block(id, |block| {
                block.kind = BlockKind::Todo { checked: !checked };
            }),
            _ => {
                if let Some(open) = block.kind.fold() {
                    self.document.set_open(index, !open);
                }
            }
        }
        self.touched(cx);
    }

    fn style(&mut self, flag: fn(&mut Style) -> &mut bool, cx: &mut Context<Self>) {
        self.document.toggle_style(flag);
        self.touched(cx);
    }

    fn turn(&mut self, kind: BlockKind, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            // The lines of a cell know themselves what they are.
            self.document.turn_into(kind);
            return self.touched(cx);
        }
        // Asking for what it already is makes it plain again.
        let same = std::mem::discriminant(&self.block().kind) == std::mem::discriminant(&kind)
            && match (&self.block().kind, &kind) {
                (BlockKind::Heading { level: a, .. }, BlockKind::Heading { level: b, .. }) => a == b,
                _ => true,
            };
        let kind = if same { BlockKind::Paragraph } else { kind };
        self.document.turn_into(kind);
        self.touched(cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.document.copy();
        if !text.is_empty() {
            // Other pages and other apps know pages by their names.
            let workspace = &self.library.read(cx).workspace;
            let text = workspace.markdown_of(Some(&self.page), &text);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        self.copy(cx);
        // Of a picture without a caption there is no text to be selected, but the block may be.
        if !self.document.selection.is_caret() || self.document.picked().is_some() {
            self.document.erase(Unit::Character, false);
        } else if !self.block().kind.has_text() {
            self.document.delete_blocks();
        }
        self.touched(cx);
    }

    fn paste(&mut self, plain: bool, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let text = item.text().filter(|text| !text.is_empty());
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) if text.is_none() => {
                    let extension = image.format.mime_type().rsplit('/').next().unwrap_or("png");
                    let extension = extension.split('+').next().unwrap_or("png").to_owned();
                    let bytes = image.bytes.clone();
                    let source = self.library.update(cx, |library, cx| {
                        library.attempt("keep the picture", cx, |workspace| {
                            workspace.attach_bytes(&extension, &bytes, &self.page)
                        })
                    });
                    if let Some(source) = source {
                        // A cell cannot hold it, so it goes below the table.
                        self.leave_cell();
                        let kind = BlockKind::Image {
                            source,
                            width: None,
                        };
                        self.document.insert_blocks(vec![Block::new(kind, "")]);
                    }
                    return self.touched(cx);
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    return self.add_files(paths.paths().to_vec(), cx);
                }
                _ => {}
            }
        }
        if let Some(text) = text {
            if plain {
                self.document.insert_plain(&text);
            } else {
                let text = self.library.read(cx).workspace.understand(&self.page, &text);
                self.document.paste(&text);
            }
            self.touched(cx);
        }
    }

    fn add_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut blocks = Vec::new();
        for path in paths {
            let kept = self.library.update(cx, |library, cx| {
                library.attempt("copy the file", cx, |workspace| workspace.attach(&path, &self.page))
            });
            let Some(source) = kept else {
                continue;
            };
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            blocks.push(if is_picture(&source) {
                let kind = BlockKind::Image {
                    source,
                    width: None,
                };
                Block::new(kind, "")
            } else {
                Block::new(BlockKind::File { source }, name.as_ref())
            });
        }
        self.leave_cell();
        self.document.insert_blocks(blocks);
        self.touched(cx);
    }

    fn ask_for_files(&mut self, pictures: bool, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(if pictures { "Insert Image" } else { "Insert File" }.into()),
        });
        cx.spawn(async move |editor, cx| {
            if let Ok(Ok(Some(paths))) = asked.await {
                editor
                    .update(cx, |editor, cx| editor.add_files(paths, cx))
                    .ok();
            }
        })
        .detach();
    }

    // ------------------------------------------------------------ the list beside the caret

    fn query(&self) -> Option<String> {
        let popup = self.popup.as_ref()?;
        let head = self.document.selection.head;
        let text = self.document.blocks().get(popup.from.block)?.text.as_str();
        let start = popup.from.at + popup.trigger.len_utf8();
        let held = head.block == popup.from.block
            && head.at >= start
            && text.get(popup.from.at..)?.starts_with(popup.trigger);
        // Of `[[` only the first is the trigger.
        held.then(|| text.get(start..head.at).map(|text| text.trim_start_matches('[').to_owned()))?
    }

    fn popup_choices(&self, cx: &App) -> Vec<Choice> {
        let (Some(popup), Some(query)) = (&self.popup, self.query()) else {
            return Vec::new();
        };
        let mut found: Vec<(usize, Choice)> = Vec::new();
        if popup.views {
            let workspace = &self.library.read(cx).workspace;
            for node in workspace.nodes() {
                let Some(database) = &node.database else {
                    continue;
                };
                for (index, view) in database.views.iter().enumerate() {
                    if let Some(score) = matches(&format!("{} {}", node.title(), view.name), &query) {
                        let choice = Choice {
                            icon: icon_of(node, workspace),
                            title: node.title().to_owned().into(),
                            detail: view.name.clone().into(),
                            pick: Pick::Shown {
                                id: node.row.id.clone(),
                                view: (index > 0).then(|| view.id.clone()),
                            },
                        };
                        found.push((score, choice));
                    }
                }
            }
            found.sort_by(|(_, a), (_, b)| a.title.cmp(&b.title));
        } else if popup.trigger == '/' {
            let all = choices().into_iter().chain(color_choices(&query));
            let in_cell = self.cell.is_some();
            for choice in all.filter(|choice| !in_cell || fits_in_cell(&choice.pick)) {
                if let Some(score) = matches(&choice.title, &query) {
                    found.push((score, choice));
                }
            }
        } else {
            let today = Stamp::today();
            let days = [("Today", 0), ("Tomorrow", 1), ("Yesterday", -1), ("Next Week", 7)];
            // `[[` is only for pages.
            for (title, days) in days.into_iter().filter(|_| popup.trigger == '@') {
                if let Some(score) = matches(title, &query) {
                    let date = today.date + chrono::Duration::days(days);
                    let choice = Choice {
                        icon: Icon::Symbol("calendar"),
                        title: title.into(),
                        detail: date.format("%-d %B %Y").to_string().into(),
                        pick: Pick::Date(Stamp::day(date)),
                    };
                    found.push((score, choice));
                }
            }
            let workspace = &self.library.read(cx).workspace;
            for node in workspace.nodes() {
                if node.row.id == self.page {
                    continue;
                }
                if let Some(score) = matches(node.title(), &query) {
                    let choice = Choice {
                        icon: icon_of(node, workspace),
                        title: node.title().to_owned().into(),
                        detail: SharedString::default(),
                        pick: Pick::Page {
                            id: node.row.id.clone(),
                            title: node.title().to_owned(),
                        },
                    };
                    found.push((score + 1, choice));
                }
            }
            found.sort_by(|(_, a), (_, b)| a.title.cmp(&b.title));
        }
        found.sort_by_key(|(score, _)| *score);
        found.truncate(40);
        found.into_iter().map(|(_, choice)| choice).collect()
    }

    fn step_popup(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.popup_choices(cx).len().max(1);
        if let Some(popup) = &mut self.popup {
            popup.index = (popup.index + if down { 1 } else { count - 1 }) % count;
        }
        cx.notify();
    }

    /// Closes the list once what was typed no longer leads anywhere.
    fn narrow(&mut self, cx: &App) {
        if self.popup.is_some() {
            let none = self.popup_choices(cx).is_empty();
            let gone = self
                .query()
                .is_none_or(|query| none && query.contains(' ') || query.len() > 40);
            if gone {
                self.popup = None;
            } else if let Some(popup) = &mut self.popup {
                popup.index = 0;
            }
        }
    }

    fn open_popup(&mut self, typed: &str) {
        let head = self.document.selection.head;
        let block = &self.document.blocks()[head.block];
        let Some(trigger) = typed.chars().next().filter(|c| matches!(c, '/' | '@' | '[')) else {
            return;
        };
        let text = &block.text.as_str()[..head.at];
        let link = trigger == '[';
        let mark = if link { "[[" } else { &typed[..trigger.len_utf8()] };
        if block.kind.is_verbatim() || !text.ends_with(mark) || is_source(block, head.at) {
            return;
        }
        let from = Pos::new(head.block, head.at - mark.len());
        // `and/or` and `me@home` are only text.
        let before = text[..from.at].chars().next_back();
        if link || before.is_none_or(char::is_whitespace) {
            self.popup = Some(Popup {
                from,
                trigger,
                index: 0,
                asked: false,
                was: None,
                views: false,
            });
        }
    }

    /// Makes a link of `[[Name]]` once it is typed to its end.
    fn close_link(&mut self, typed: &str, cx: &App) {
        let head = self.document.selection.head;
        let block = &self.document.blocks()[head.block];
        let text = &block.text.as_str()[..head.at];
        if !typed.ends_with(']')
            || !text.ends_with("]]")
            || block.kind.is_verbatim()
            || is_source(block, head.at)
        {
            return;
        }
        let Some(start) = text.rfind("[[").filter(|start| text.len() - start > 4) else {
            return;
        };
        let workspace = &self.library.read(cx).workspace;
        let link = markdown::read_inline(&workspace.understand(&self.page, &format!(" {}", &text[start..])));
        let Some(run) = link.runs().last().filter(|run| run.style.link.is_some()) else {
            return;
        };
        let (label, link) = (link.as_str().trim().to_owned(), run.style.link.clone().unwrap_or_default());
        self.popup = None;
        self.document.replace(start..head.at, "");
        self.document.restyle(|style| style.link = Some(link.clone()));
        self.document.insert_plain(&label);
        self.document.restyle(|style| style.link = None);
    }

    fn choose(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let mut asked = false;
        if let Some(popup) = self.popup.take() {
            asked = popup.asked;
            let end = self.document.selection.head.at;
            self.document.replace(popup.from.at..end.max(popup.from.at), "");
        }
        window.focus(&self.focus, cx);
        match pick {
            Pick::Kind(BlockKind::Code { .. }) if self.cell.is_some() => {
                self.document.toggle_style(|style| &mut style.code);
            }
            Pick::Kind(BlockKind::Equation) if self.cell.is_some() => {
                self.document.toggle_style(|style| &mut style.math);
            }
            Pick::Kind(kind) => {
                let table = matches!(kind, BlockKind::Table(_));
                self.put(kind);
                if table {
                    // The caret is on the table or just after it: writing goes into its first cell.
                    let head = self.document.selection.head.block;
                    let id = self.document.blocks()[..=head]
                        .iter()
                        .rev()
                        .find(|block| matches!(block.kind, BlockKind::Table(_)))
                        .map(|block| block.id);
                    self.touched(cx);
                    if let Some(id) = id {
                        self.edit_cell(id, 0, 0, None, cx);
                    }
                    return;
                }
            }
            Pick::Color(color, background) => self.document.set_block_color(color, background),
            Pick::Link => self.ask_for_page(None),
            Pick::View => {
                self.ask_for_page(None);
                if let Some(popup) = &mut self.popup {
                    popup.views = true;
                }
            }
            Pick::Shown { id, view } => {
                self.document.insert_blocks(vec![Block::new(BlockKind::Database { id, view }, "")]);
                self.save_now(cx);
            }
            Pick::Image => self.ask_for_files(true, cx),
            Pick::File => self.ask_for_files(false, cx),
            Pick::Subpage | Pick::Database => {
                let database = pick == Pick::Database;
                let page = self.page.clone();
                let title = if database { "New Database" } else { "" };
                let made = self.library.update(cx, |library, cx| {
                    library.attempt("make a page", cx, |workspace| {
                        if database {
                            workspace.add_database(Some(&page), title)
                        } else {
                            workspace.add_page(Some(&page), title)
                        }
                    })
                });
                if let Some(id) = made {
                    let kind = if database {
                        BlockKind::Database {
                            id: id.clone(),
                            view: None,
                        }
                    } else {
                        BlockKind::Page { id: id.clone() }
                    };
                    self.document.insert_blocks(vec![Block::new(kind, title)]);
                    self.save_now(cx);
                    if !database {
                        cx.emit(EditorEvent::Open(id));
                    }
                }
            }
            Pick::Query => {
                let kind = BlockKind::Code { language: "base".into() };
                // With the caret after it, what it finds is there to be seen.
                self.document.insert_blocks(vec![Block::new(kind, ALL_NOTES), Block::default()]);
            }
            Pick::Page { id, title } => {
                self.apart = asked.then(|| self.block().id);
                self.mention(&title, format!("page:{id}"));
            }
            Pick::Date(day) => {
                let label = day.date.format("%-d %B %Y").to_string();
                self.mention(&label, format!("date:{day}"));
            }
        }
        self.touched(cx);
    }

    fn ask_for_page(&mut self, was: Option<RichText>) {
        let from = self.document.selection.head;
        self.document.insert_plain("[[");
        self.popup = Some(Popup { from, trigger: '[', index: 0, asked: true, was, views: false });
    }

    fn mention(&mut self, text: &str, link: String) {
        self.document.restyle(|style| style.link = Some(link.clone()));
        self.document.insert_plain(text);
        self.document.restyle(|style| style.link = None);
        self.document.insert_plain(" ");
    }

    fn put(&mut self, kind: BlockKind) {
        let empty = self.block().text.is_empty();
        match kind {
            BlockKind::Columns => {
                let column = || {
                    let column = Block::new(BlockKind::Column { share: 1. }, "");
                    [column.indented(1), Block::default().indented(2)]
                };
                let mut blocks = vec![Block::new(BlockKind::Columns, "")];
                blocks.extend(column());
                blocks.extend(column());
                self.document.insert_blocks(blocks);
                // One starts in the first of them.
                let last = self.document.selection.head.block;
                self.document.place(Pos::new(last - 2, 0), false);
            }
            kind if kind.has_text() && (empty || !kind.is_verbatim()) => {
                self.document.turn_into(kind);
            }
            kind => self.document.insert_blocks(vec![Block::new(kind, "")]),
        }
    }

    // ------------------------------------------------------------ links

    fn link_under(&self, place: Point<Pixels>) -> Option<Linked> {
        let pos = self.pos_in(place);
        let (range, link) = self.document.link_at(pos)?;
        let block = self.document.blocks()[pos.block].id;
        let laid = self.laid.borrow();
        let within = laid.get(&block)?.boxes(range.clone()).iter().any(|row| row.contains(&place));
        within.then_some(Linked { block, range, link })
    }

    fn act_on_link(&mut self, act: LinkAct, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Linked { block, range, link }) = self.linked.take() else {
            return;
        };
        let Some(index) = self.document.index_of(block) else {
            return;
        };
        let (start, end) = (Pos::new(index, range.start), Pos::new(index, range.end));
        match act {
            LinkAct::Open => self.follow(&link, cx),
            LinkAct::Copy => cx.write_to_clipboard(ClipboardItem::new_string(link)),
            LinkAct::Change if is_mention(&link) => {
                window.focus(&self.focus, cx);
                let was = self.document.blocks()[index].text.slice(range.clone());
                self.document.place(start, false);
                self.document.replace(range, "");
                self.document.restyle(|style| style.link = None);
                self.ask_for_page(Some(was));
                self.touched(cx);
            }
            LinkAct::Change => {
                self.document.place(start, false);
                self.open_link(window, cx);
            }
            LinkAct::Remove => {
                self.document.place(start, false);
                self.document.place(end, true);
                self.document.restyle(|style| style.link = None);
                self.document.place(end, false);
                self.touched(cx);
            }
        }
    }

    fn open_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.document.selection;
        let (start, end) = (selection.start(), selection.end());
        let (range, address) = match self.document.link_at(end) {
            Some((range, link)) if selection.is_caret() => (range, link),
            found if start.block == end.block && start != end => {
                (start.at..end.at, found.map(|(_, link)| link).unwrap_or_default())
            }
            _ => return,
        };
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.link = Some(LinkBar {
            range,
            block: self.document.blocks()[end.block].id,
            typed: address,
            focus,
            asks: Some(0).into(),
        });
        cx.notify();
    }

    /// Gives the keys back to the page.
    fn leave_link(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<LinkBar> {
        let bar = self.link.take()?;
        focus_gpui(window);
        window.focus(&self.focus, cx);
        cx.notify();
        Some(bar)
    }

    fn finish_link(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = self.leave_link(window, cx) else {
            return;
        };
        let Some(block) = self.document.index_of(bar.block) else {
            return;
        };
        let address = match address.trim().to_owned() {
            address if address.is_empty() || address.contains(':') => address,
            address => format!("https://{address}"),
        };
        self.document.place(Pos::new(block, bar.range.start), false);
        self.document.place(Pos::new(block, bar.range.end), true);
        let link = Some(address).filter(|address| !address.is_empty());
        self.document.restyle(|style| style.link = link.clone());
        self.document.place(Pos::new(block, bar.range.end), false);
        self.touched(cx);
    }

    // ------------------------------------------------------------ databases on the page

    fn embed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut wanted = Vec::new();
        for block in self.whole().blocks() {
            match &block.kind {
                BlockKind::Database { id, view } => {
                    wanted.push((block.id, id.clone(), view.clone(), None));
                }
                BlockKind::Code { language } if is_query(language) => {
                    let id = format!("inline:{}", block.id.0);
                    let query = (language.clone(), block.text.as_str().to_owned());
                    wanted.push((block.id, id, None, Some(query)));
                }
                _ => {}
            }
        }
        let gone = self.embeds.extract_if(|block, embed| {
            !wanted.iter().any(|(wanted, id, ..)| wanted == block && *id == embed.database)
        });
        let gone: Vec<Embed> = gone.map(|(_, embed)| embed).collect();
        for embed in gone.iter().filter(|embed| embed.query.is_some()) {
            self.library.update(cx, |library, _| library.workspace.drop_inline(&embed.database));
        }
        for (block, database, view, query) in wanted {
            let fault = query.and_then(|query| self.read_query(block, &database, query, cx));
            if self.embeds.contains_key(&block) {
                continue;
            }
            let (library, page) = (self.library.clone(), self.page.clone());
            let records = cx.new(|cx| Records::new(library, &database, &page, view, window, cx));
            let events = cx.subscribe(&records, move |editor, _, event, cx| match event {
                RecordsEvent::Open(id) => editor.follow(&format!("page:{id}"), cx),
                RecordsEvent::Viewed(new) => {
                    let block = editor.whole().blocks().iter().find(|one| one.id == block);
                    // A query has no place for this.
                    let Some(BlockKind::Database { .. }) = block.map(|block| &block.kind) else {
                        return;
                    };
                    let id = block.map(|block| block.id);
                    editor.whole_mut().change_block(id.unwrap_or(BlockId(0)), |block| {
                        if let BlockKind::Database { view, .. } = &mut block.kind {
                            *view = Some(new.clone());
                        }
                    });
                    editor.schedule_save(cx);
                }
            });
            let (query, fault) = fault.unzip();
            let fault = fault.flatten();
            let embed = Embed { database, records, query, fault, _events: events };
            self.embeds.insert(block, embed);
        }
    }

    /// Has a query and its text say the same, whichever of them has changed. For one that is new
    /// here, this gives what was read and what is wrong with it.
    fn read_query(
        &mut self,
        block: BlockId,
        id: &str,
        query: (String, String),
        cx: &mut Context<Self>,
    ) -> Option<((String, String), Option<String>)> {
        let known = self.embeds.get(&block).and_then(|embed| embed.query.clone());
        if known.as_ref() == Some(&query) {
            let now = self.library.read(cx).workspace.inline_source(id);
            if let Some(now) = now.filter(|now| *now != query.1).map(str::to_owned) {
                // Something was changed in the table, such as how it is sorted.
                self.whole_mut().change_block(block, |block| block.text = now.clone().into());
                if let Some(embed) = self.embeds.get_mut(&block) {
                    embed.query = Some((query.0, now));
                }
                self.schedule_save(cx);
            }
            return None;
        }
        let page = self.page.clone();
        let read = self.library.update(cx, |library, _| {
            library.workspace.set_inline(id, &page, &query.0, &query.1)
        });
        let fault = read.err();
        match self.embeds.get_mut(&block) {
            Some(embed) => {
                (embed.query, embed.fault) = (Some(query), fault);
                None
            }
            None => Some((query, fault)),
        }
    }

    /// Lets go of the queries on the page, which are only there while it is open.
    fn drop_queries(&mut self, cx: &mut App) {
        let queries = self.embeds.drain().filter(|(_, embed)| embed.query.is_some());
        let queries: Vec<String> = queries.map(|(_, embed)| embed.database).collect();
        self.library.update(cx, |library, _| {
            queries.iter().for_each(|id| library.workspace.drop_inline(id));
        });
    }

    /// A query shows what it finds, and above that its text while the caret is in it.
    fn draw_query(
        &self,
        index: usize,
        language: &str,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let block = &self.whole().blocks()[index];
        let id = block.id;
        let selection = self.whole().selection;
        let covered = focused
            && self.cell.is_none()
            && (selection.start().block..=selection.end().block).contains(&index);
        let writing = covered && selection.start().block == selection.end().block;
        let Some(embed) = self.embeds.get(&id) else {
            return self.draw_code(index, language, focused, cx);
        };
        let fault = embed.fault.clone().map(|fault| {
            div()
                .flex()
                .gap_2()
                .px_1()
                .text_size(px(12.))
                .text_color(theme::secondary())
                .child(theme::symbol("exclamationmark.triangle", px(13.), SystemColor::SystemOrange))
                .child(div().flex_1().min_w_0().child(fault))
        });
        if writing || fault.is_some() {
            let found = fault.is_none().then(|| embed.records.clone());
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .child(self.draw_code(index, language, focused, cx))
                .children(fault)
                .children(found)
                .into_any_element();
        }
        // The caret goes to the block as a whole.
        self.laid.borrow_mut().remove(&id);
        let name = match Dialect::of(language) {
            Some(Dialect::Dataview) => "Dataview Query",
            Some(Dialect::Sql) => "SQL Query",
            _ => "Query",
        };
        let line = div()
            .id(("query", id.0))
            .flex()
            .items_center()
            .gap(px(6.))
            .px_1()
            .py(px(2.))
            .rounded_md()
            .cursor(CursorStyle::PointingHand)
            .hover(|style| style.bg(theme::hover()))
            .text_size(px(12.))
            .text_color(theme::secondary())
            .child(theme::symbol("text.magnifyingglass", px(12.), SystemColor::SecondaryLabel))
            .child(name)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |editor, _, window, cx| {
                if let Some(index) = editor.outside().index_of(id) {
                    window.focus(&editor.focus, cx);
                    // The text opens where this line is, so the page need not move.
                    editor.outside().place(Pos::new(index, 0), false);
                    editor.touched(cx);
                }
            }));
        div()
            .py_1()
            .rounded_md()
            .when(covered, |frame| frame.bg(theme::selection()))
            .child(div().flex().pb_1().child(line))
            .child(embed.records.clone())
            .into_any_element()
    }

    // ------------------------------------------------------------ finding

    pub fn open_find(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let over = self.document.selection;
        let finding = self.finding.get_or_insert_with(|| Finding {
            typed: String::new(),
            hits: Vec::new(),
            at: 0,
            asks: Default::default(),
            new: None,
            asks_new: Default::default(),
            over,
        });
        finding.over = over;
        finding.asks.set(true);
        cx.notify();
    }

    /// Shows or hides where to type what is to be put in place of what is found.
    fn show_replace(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(finding) = &mut self.finding {
            finding.new = on.then(|| finding.new.take().unwrap_or_default());
            finding.asks.set(true);
        }
        cx.notify();
    }

    pub fn open_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(window, cx);
        self.show_replace(true, cx);
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finding = None;
        focus_gpui(window);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        self.leave_cell();
        let Some(finding) = &mut self.finding else {
            return;
        };
        let query = finding.typed.clone();
        finding.hits = self.document.find(&query);
        finding.at = 0;
        self.show_hit(cx);
    }

    /// Puts what is to be there instead in the place that is shown, or in all of them.
    fn replace_hits(&mut self, all: bool, cx: &mut Context<Self>) {
        let at = self.finding.as_ref().map_or(0, |finding| finding.at);
        // The page may have changed since.
        self.find(cx);
        let Some(finding) = self.finding.as_ref().filter(|finding| !finding.hits.is_empty()) else {
            return;
        };
        let new = finding.instead(cx);
        let hits = if all { finding.hits.clone() } else { vec![finding.hits[at.min(finding.hits.len() - 1)].clone()] };
        self.document.replace_found(&hits, &new);
        self.touched(cx);
        self.find(cx);
        // On to the next, and not to what has just been put there if that has the same words in it.
        let last = &hits[0];
        let past = (last.block, last.cell, last.range.start + new.len());
        if let Some(finding) = &mut self.finding {
            let next = finding.hits.iter().position(|hit| (hit.block, hit.cell, hit.range.start) >= past);
            finding.at = next.filter(|_| !all).unwrap_or(0);
        }
        self.show_hit(cx);
    }

    pub fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        // The page may have changed since.
        let at = self.finding.as_ref().map_or(0, |finding| finding.at);
        self.find(cx);
        if let Some(finding) = &mut self.finding
            && !finding.hits.is_empty()
        {
            let count = finding.hits.len();
            finding.at = (at + if forward { 1 } else { count - 1 }) % count;
        }
        self.show_hit(cx);
    }

    fn show_hit(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let hit = self
            .finding
            .as_ref()
            .and_then(|finding| finding.hits.get(finding.at).cloned());
        // In a table, the cell shows it.
        if let Some(Found { block, cell, range }) = hit {
            self.select_shown(block, if cell.is_some() { 0..0 } else { range });
            self.reveal = true;
        }
    }

    /// Selects a part of a block, and opens what it is folded away in.
    fn select_shown(&mut self, block: usize, range: Range<usize>) {
        let mut up = parent(self.document.blocks(), block);
        while let Some(index) = up {
            if self.document.blocks()[index].kind.fold() == Some(false) {
                self.document.set_open(index, true);
            }
            up = parent(self.document.blocks(), index);
        }
        self.document.place(Pos::new(block, range.start), false);
        self.document.place(Pos::new(block, range.end), true);
    }

    fn draw_find(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let finding = self.finding.as_ref()?;
        let view = self.scroll.bounds();
        // Beside another page, there may be less room.
        let width = px(420.).min(view.size.width - px(16.));
        let place = point((view.right() - px(20.) - width).max(view.left() + px(8.)), view.top() + self.find_below);
        let found = finding.hits.len();
        let count = match (found, finding.typed.is_empty()) {
            (_, true) => String::new(),
            (0, _) => "Not found".to_owned(),
            _ => format!("{} of {found}", finding.at + 1),
        };
        let mut field = native_search_field("find-field", &finding.typed)
            .placeholder("Find on This Page")
            .stretch()
            .on_change(cx.listener(|editor, typed: &String, _, cx| {
                if let Some(finding) = &mut editor.finding {
                    finding.typed.clone_from(typed);
                }
                editor.find(cx);
            }))
            .on_submit(cx.listener(|editor, _: &String, _, cx| editor.find_step(true, cx)))
            .on_cancel(cx.listener(|editor, _: &String, window, cx| editor.close_find(window, cx)))
            .on_command(&["insertTab:", "insertBacktab:"], {
                let editor = cx.entity();
                move |_, _, _, cx| {
                    editor.update(cx, |editor, cx| {
                        if let Some(finding) = &editor.finding {
                            finding.asks_new.set(finding.new.is_some());
                            cx.notify();
                        }
                    });
                }
            });
        if finding.asks.take() {
            field = field.editing(0..finding.typed.chars().count());
        }
        let steps = native_segmented("find-steps", usize::MAX)
            .symbols(["chevron.left", "chevron.right"])
            .tracking_mode(TrackingMode::Momentary)
            .enabled(found > 0)
            .on_change(cx.listener(|editor, step: &usize, _, cx| editor.find_step(*step == 1, cx)));
        let done = native_button("find-done", "Done")
            .on_click(cx.listener(|editor, _, window, cx| editor.close_find(window, cx)));
        let open = finding.new.is_some();
        let more = div()
            .id("find-more")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded_md()
            .hover(|style| style.bg(theme::hover()))
            .child(theme::symbol_weighted(
                if open { "chevron.down" } else { "chevron.right" },
                px(10.),
                FontWeight::SEMIBOLD,
                SystemColor::SecondaryLabel,
            ))
            .on_click(cx.listener(move |editor, _, _, cx| editor.show_replace(!open, cx)));
        let instead = finding.new.as_ref().map(|new| {
            let mut field = native_text_field("replace-field", new)
                .placeholder("Replace With")
                .stretch()
                .on_change(cx.listener(|editor, typed: &String, _, cx| {
                    if let Some(finding) = &mut editor.finding {
                        finding.new = Some(typed.clone());
                    }
                    cx.notify();
                }))
                .on_submit(cx.listener(|editor, _: &String, _, cx| {
                    editor.replace_hits(false, cx);
                    // For Return to be pressed again.
                    if let Some(finding) = &editor.finding {
                        finding.asks_new.set(true);
                    }
                }))
                .on_cancel(cx.listener(|editor, _: &String, window, cx| editor.close_find(window, cx)))
                .on_command(&["insertTab:", "insertBacktab:"], {
                    let editor = cx.entity();
                    move |_, _, _, cx| {
                        editor.update(cx, |editor, cx| {
                            if let Some(finding) = &editor.finding {
                                finding.asks.set(true);
                                cx.notify();
                            }
                        });
                    }
                });
            if finding.asks_new.take() {
                field = field.editing(0..new.chars().count());
            }
            let button = |id: &'static str, title: &'static str, all: bool| {
                native_button(id, title)
                    .enabled(found > 0)
                    .on_click(cx.listener(move |editor, _, _, cx| editor.replace_hits(all, cx)))
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                // Below the field for what is looked for.
                .pl(px(28.))
                .child(div().flex_1().min_w_0().child(field))
                .child(button("replace", "Replace", false))
                .child(button("replace-all", "All", true))
        });
        let row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(more)
            .child(div().flex_1().min_w_0().child(field))
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(theme::secondary())
                    .child(count),
            )
            .child(steps)
            .child(done);
        let content = panel().w(width).p_2().flex().flex_col().gap_2().child(row).children(instead);
        Some(floating(place, content.into_any_element()))
    }

    // ------------------------------------------------------------ spelling

    fn misspelt_under(&self, place: Point<Pixels>) -> Option<Misspelt> {
        let Pos { block, .. } = self.pos_at(place);
        let block = &self.whole().blocks()[block];
        let BlockKind::Table(table) = &block.kind else {
            let laid = self.laid.borrow();
            let laid = laid.get(&block.id).filter(|_| is_prose(&block.kind))?;
            let word = spelling::wrong_under(&block.text, laid, place)?;
            return Some(Misspelt { block: block.id, cell: None, text: block.text.clone(), word });
        };
        let cells = self.cells.borrow();
        table.rows.iter().enumerate().find_map(|(row, cells_of)| {
            cells_of.iter().enumerate().find_map(|(column, text)| {
                let laid = cells.get(&(block.id, row, column))?;
                let word = spelling::wrong_under(text, laid, place)?;
                Some(Misspelt { block: block.id, cell: Some((row, column)), text: text.clone(), word })
            })
        })
    }

    /// What there is to do about the word that was clicked last, if anything.
    fn spelling_menu(&self) -> Menu<Mend> {
        match &self.misspelt {
            Some(Misspelt { text, word, .. }) => spelling::menu(text, word.clone(), |mend| mend),
            None => Menu::new(),
        }
    }

    /// What there is to do about the word and the link that were clicked last.
    fn words_menu(&self) -> Menu<BlockAct> {
        let words = self.spelling_menu();
        let words = Menu {
            entries: words.entries,
            picks: words.picks.into_iter().map(|pick| pick.map(BlockAct::Mend)).collect(),
        };
        words.then(self.linked.as_ref().map_or_else(Menu::new, |linked| link_menu(&linked.link)))
    }

    fn mend(&mut self, mend: &Mend, cx: &mut Context<Self>) {
        let Some(Misspelt { block, cell, text, .. }) = self.misspelt.take() else {
            return;
        };
        let Mend::Replace(range, new) = mend else {
            return mend.apply(cx);
        };
        match cell {
            None => {
                if let Some(index) = self.document.index_of(block) {
                    self.document.place(Pos::new(index, range.start), false);
                    self.document.replace(range.clone(), new);
                }
            }
            Some(place) => {
                self.leave_cell();
                let mut text = text;
                text.replace(range.clone(), new);
                self.change_table(block, |table| {
                    let cells = table.rows.get_mut(place.0);
                    if let Some(cell) = cells.and_then(|cells| cells.get_mut(place.1)) {
                        *cell = text;
                    }
                });
            }
        }
        self.touched(cx);
        self.typed = None;
    }

    /// Selects the next word that is wrong, from the caret on and then from the start of the page.
    pub fn next_misspelt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_cell();
        let from = self.document.selection.end();
        let blocks = self.document.blocks();
        let count = blocks.len();
        let found = (0..=count).find_map(|step| {
            let index = (from.block + step) % count;
            let block = &blocks[index];
            let start = if step == 0 { from.at } else { 0 };
            let word = is_prose(&block.kind).then(|| spelling::next_wrong(&block.text, start))??;
            Some((index, word))
        });
        if let Some((index, word)) = found {
            window.focus(&self.focus, cx);
            self.select_shown(index, word);
            self.touched(cx);
        }
    }

    // ------------------------------------------------------------ tables

    /// The page itself, also while a cell on it is being written in.
    fn whole(&self) -> &Document {
        self.cell.as_ref().map_or(&self.document, |cell| &cell.outer)
    }

    fn whole_mut(&mut self) -> &mut Document {
        self.cell.as_mut().map_or(&mut self.document, |cell| &mut cell.outer)
    }

    /// The page, with no cell being written in any more.
    fn outside(&mut self) -> &mut Document {
        self.leave_cell();
        &mut self.document
    }

    /// Has the keys go to a cell, which is a small page of its own for that time: whatever styles, links
    /// and completes on a page does so in there.
    fn edit_cell(&mut self, block: BlockId, row: usize, column: usize, at: Option<usize>, cx: &mut Context<Self>) {
        self.leave_cell();
        let text = self.table(block).and_then(|table| table.rows.get(row)?.get(column)).cloned();
        let Some(text) = text else {
            return;
        };
        let mut document = Document::cell(text);
        document.place(Pos::new(0, at.unwrap_or(usize::MAX)), false);
        let outer = std::mem::replace(&mut self.document, document);
        self.cell = Some(Cell { block, row, column, outer });
        self.goal = None;
        self.typed = None;
        self.reveal = true;
        self.wake(cx);
    }

    /// Puts what was written in a cell into its table.
    fn keep_cell(&mut self) {
        let Some(Cell { block, row, column, .. }) = self.cell else {
            return;
        };
        let text = &self.document.blocks()[0].text;
        let known = self.table(block).and_then(|table| table.rows.get(row)?.get(column));
        if known.is_some_and(|known| known != text) {
            let text = text.clone();
            self.change_table(block, |table| table.rows[row][column] = text);
        }
    }

    /// Goes back to the page, with the caret on the table. Says whether there was a cell to leave.
    fn leave_cell(&mut self) -> bool {
        if self.cell.is_none() {
            return false;
        }
        self.leave_popup();
        self.keep_cell();
        if let Some(cell) = self.cell.take() {
            self.document = cell.outer;
            if let Some(index) = self.document.index_of(cell.block) {
                self.document.place(Pos::new(index, 0), false);
            }
        }
        self.link = None;
        self.linked = None;
        self.marks = None;
        self.marked = None;
        self.goal = None;
        self.typed = None;
        true
    }

    /// Goes on in a cell further down or further on, or back on the page if there is none.
    fn step_cell(&mut self, down: isize, on: isize, cx: &mut Context<Self>) {
        self.leave_popup();
        self.keep_cell();
        let Some(Cell { block, row, column, .. }) = self.cell else {
            return;
        };
        let to = if on == 0 {
            Some((row as isize + down, column))
        } else {
            self.next_cell(block, row, column, on > 0)
        };
        let rows = self.table(block).map_or(0, |table| table.rows.len()) as isize;
        match to.filter(|(row, _)| (0..rows).contains(row)) {
            Some((row, column)) => self.edit_cell(block, row as usize, column, None, cx),
            None => {
                self.leave_cell();
            }
        }
        self.touched(cx);
    }

    /// The place in a cell under the pointer, and whether a link to a page is there.
    fn place_in_cell(&self, (block, row, column): (BlockId, usize, usize), place: Point<Pixels>) -> (usize, Option<Linked>) {
        let cells = self.cells.borrow();
        let Some(laid) = cells.get(&(block, row, column)) else {
            return (usize::MAX, None);
        };
        let at = laid.offset_at(place);
        let text = self.table(block).and_then(|table| table.rows.get(row)?.get(column)).cloned();
        let link = Document::cell(text.unwrap_or_default()).link_at(Pos::new(0, at));
        let link = link.filter(|(range, _)| laid.boxes(range.clone()).iter().any(|row| row.contains(&place)));
        (at, link.map(|(range, link)| Linked { block, range, link }))
    }

    fn press_cell(
        &mut self,
        cell: (BlockId, usize, usize),
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (block, row, column) = cell;
        self.leave_popup();
        self.link = None;
        let (at, link) = self.place_in_cell(cell, event.position);
        let single = event.click_count == 1 && !event.modifiers.shift;
        if let Some(Linked { link, .. }) = link.filter(|_| single)
            && (is_mention(&link) || event.modifiers.platform)
        {
            return self.follow(&link, cx);
        }
        // The box of something to do is ticked, and not written in.
        let text = self.table(block).and_then(|table| table.rows.get(row)?.get(column));
        if let Some((mark, text)) = text.and_then(|text| ticked(text, at)).filter(|_| single) {
            let over = self.cells.borrow().get(&cell).is_some_and(|laid| {
                laid.boxes(mark).iter().any(|mark| mark.contains(&event.position))
            });
            if over {
                self.leave_cell();
                self.change_table(block, |table| table.rows[row][column] = text);
                return self.touched(cx);
            }
        }
        window.focus(&self.focus, cx);
        let here = self.cell.as_ref().is_some_and(|open| (open.block, open.row, open.column) == cell);
        if !here {
            self.edit_cell(block, row, column, Some(at), cx);
        }
        match event.click_count {
            2 => self.document.select_word(Pos::new(0, at)),
            3.. => self.document.select_block(0),
            _ => {
                self.document.place(Pos::new(0, at), event.modifiers.shift && here);
                self.selecting = true;
                self.band = None;
            }
        }
        self.wake(cx);
    }

    /// Before the menu of a cell opens, which is about what is selected in it or the place that was clicked.
    fn point_at_cell(&mut self, cell: (BlockId, usize, usize), place: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (block, row, column) = cell;
        let (at, link) = self.place_in_cell(cell, place);
        window.focus(&self.focus, cx);
        let here = self.cell.as_ref().is_some_and(|open| (open.block, open.row, open.column) == cell);
        let selection = self.document.selection;
        if !here {
            self.edit_cell(block, row, column, Some(at), cx);
        } else if selection.is_caret() || at < selection.start().at || selection.end().at < at {
            self.document.place(Pos::new(0, at), false);
        }
        let block = self.block().id;
        self.linked = link.map(|link| Linked { block, ..link });
        self.in_cell = true;
        cx.notify();
    }

    /// The place under the pointer in what is being written in.
    fn pos_in(&self, place: Point<Pixels>) -> Pos {
        if self.cell.is_none() {
            return self.pos_at(place);
        }
        let laid = self.laid.borrow();
        Pos::new(0, laid.get(&self.block().id).map_or(0, |laid| laid.offset_at(place)))
    }

    /// The text of a cell while it is written in, drawn as that of a block is.
    fn draw_cell(&self, key: (BlockId, usize), look: Look, focused: bool, cx: &mut Context<Self>) -> TextLine {
        let block = self.block();
        let (id, selection) = (block.id, self.document.selection);
        let head = selection.head.at;
        let math = self.math(&block.text, &look, self.math_at_caret(focused), cx);
        let badges = self.badges(&block.text, look.size, cx);
        let marks = self.marks.as_ref().filter(|(within, _)| *within == id);
        let marks = marks.map(|(_, marks)| marks.clone()).unwrap_or_default();
        let passed = selection.is_caret().then(|| (head, self.document.marks_passed()));
        let typed = self.typed.filter(|at| focused && *at == selection.head).map(|at| at.at);
        let wrong = self.spelling.wrong(key, &block.text, typed, cx.entity_id(), cx);
        let range = selection.start().at..selection.end().at;
        text_line(block.text.clone(), look)
            .math(math)
            .badges(badges)
            .marks(marks, passed)
            .wrong(wrong)
            .selected((!range.is_empty()).then_some(range))
            .caret((focused && self.caret_on && selection.is_caret()).then_some(head))
            .marked(self.marked.clone())
    }

    fn resize_moved(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            return self.resize_done(window, cx);
        }
        if let Some(resizing) = &mut self.resizing {
            let share = (event.position.x - resizing.from) / resizing.width.max(px(1.)) * 100.;
            let before = resizing.before.clone();
            resizing.now.move_edge(&before, resizing.column, share);
            cx.notify();
        }
    }

    fn resize_done(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(Resizing { block, now, before, .. }) = self.resizing.take()
            && now.widths != before.widths
        {
            self.change_table(block, |table| table.widths = now.widths);
            self.schedule_save(cx);
        }
        cx.notify();
    }

    fn table(&self, block: BlockId) -> Option<&Table> {
        match &self.whole().blocks()[self.whole().index_of(block)?].kind {
            BlockKind::Table(table) => Some(table),
            _ => None,
        }
    }

    fn change_table(&mut self, block: BlockId, change: impl FnOnce(&mut Table)) {
        self.whole_mut().change_block(block, |block| {
            if let BlockKind::Table(table) = &mut block.kind {
                change(table);
            }
        });
    }

    fn next_cell(
        &mut self,
        block: BlockId,
        row: usize,
        column: usize,
        forward: bool,
    ) -> Option<(isize, usize)> {
        let (rows, columns) = {
            let table = self.table(block)?;
            (table.rows.len(), table.columns())
        };
        let at = row * columns + column;
        let to = if forward {
            at + 1
        } else {
            at.checked_sub(1)?
        };
        if to == rows * columns {
            // Tab in the last cell adds a row.
            self.change_table(block, |table| table.rows.push(vec![RichText::new(); columns]));
        }
        Some(((to / columns) as isize, to % columns))
    }

    // ------------------------------------------------------------ dragging

    /// How wide a picture is by itself, in points, so that one from a sharp screen is not twice as
    /// large as what it shows.
    fn size_of(&self, path: &Path) -> Option<Size<Pixels>> {
        if let Some(size) = self.sizes.borrow().get(path) {
            return *size;
        }
        let file = NSString::from_str(&path.to_string_lossy());
        let picture = NSImage::initWithContentsOfFile(NSImage::alloc(), &file);
        let own = picture.map(|picture| picture.size());
        let own = own.filter(|own| own.width > 0. && own.height > 0.);
        let own = own.map(|own| size(px(own.width as f32), px(own.height as f32)));
        self.sizes.borrow_mut().insert(path.to_owned(), own);
        own
    }

    fn drag_over(&mut self, block: BlockId, place: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(row) = self.rows.borrow().get(&block).copied() else {
            return;
        };
        // Its handle is beside it, where the pointer still is when a block is dragged straight up or
        // down. What is there may also be the end of the column before.
        let margin = Bounds::new(point(row.left() - GRIP, row.top()), size(GRIP, row.size.height));
        let beside = margin.contains(&place)
            && !self.whole().blocks().iter().any(|other| {
                self.rows.borrow().get(&other.id).is_some_and(|row| row.contains(&place))
            });
        if !row.contains(&place) && !beside {
            if self.drop.is_some_and(|(over, _)| over == block) {
                self.drop = None;
                cx.notify();
            }
            return;
        }
        let edge = px(36.).min(row.size.width * 0.15);
        let side = if place.x < margin.left() + px(14.) {
            Side::Before
        } else if place.x > row.right() - edge {
            Side::After
        } else if place.y < row.center().y {
            Side::Above
        } else {
            Side::Below
        };
        if self.drop != Some((block, side)) {
            self.drop = Some((block, side));
            cx.notify();
        }
    }

    fn dropped(&mut self, dragged: &Dragged, cx: &mut Context<Self>) {
        self.leave_cell();
        let (Some((over, side)), Some(from), Some(last)) = (
            self.drop.take(),
            self.document.index_of(dragged.block),
            self.document.index_of(dragged.last),
        ) else {
            return cx.notify();
        };
        let Some(target) = self.document.index_of(over) else {
            return;
        };
        let range = from..last + 1;
        if range.contains(&target) {
            return cx.notify();
        }
        let indent = self.document.blocks()[target].indent;
        match side {
            Side::Above => self.document.move_range(range, target, indent),
            Side::Below => {
                let folds = self.document.blocks()[target].kind.fold() == Some(true);
                let own = subtree(self.document.blocks(), target);
                if folds {
                    self.document.move_range(range, target + 1, indent + 1);
                } else {
                    self.document.move_range(range, own.end, indent);
                }
            }
            Side::Before => self.document.move_beside(range, target, false),
            Side::After => self.document.move_beside(range, target, true),
        }
        self.touched(cx);
    }

    // ------------------------------------------------------------ drawing

    fn face(&self, cx: &App) -> (Face, bool) {
        let node = self.library.read(cx).workspace.node(&self.page);
        node.map_or((Face::System, false), |node| {
            let face = match node.look.typeface {
                Typeface::System => Face::System,
                Typeface::Serif => Face::Serif,
                Typeface::Mono => Face::Mono,
            };
            (face, node.look.small_text)
        })
    }

    fn look(&self, block: &Block, cx: &App) -> Look {
        let (face, small) = self.face(cx);
        let scale = if small { 0.87 } else { 1. };
        let sized = |size: f32| Look::new(px((size * scale).round()));
        let mut look = match &block.kind {
            BlockKind::Heading { level, .. } => {
                let (size, weight) = match level {
                    1 => (27., FontWeight::BOLD),
                    2 => (21., FontWeight::SEMIBOLD),
                    _ => (17., FontWeight::SEMIBOLD),
                };
                let mut look = sized(size).weight(weight);
                look.line_height = px((size * scale * 1.3).round());
                look
            }
            BlockKind::Code { .. } => sized(13.).face(Face::Mono),
            BlockKind::Equation => sized(14.).face(Face::Mono),
            BlockKind::Image { .. } => sized(13.).color(theme::secondary()),
            _ => sized(f32::from(theme::BODY)),
        };
        if !matches!(block.kind, BlockKind::Code { .. } | BlockKind::Equation) {
            look.face = face;
        }
        if let Some(color) = block.color {
            look.color = theme::ink(color);
        }
        if block.kind == (BlockKind::Todo { checked: true }) {
            look.color = theme::tertiary();
            look.struck = true;
        }
        look.line_height = tex::line_height(&block.text, &look, cx);
        look
    }

    // ------------------------------------------------------------ marks

    /// Brings up the marks around where the caret is now, but not while the button is held, or
    /// what is being selected would move away from under the pointer.
    fn show_marks(&mut self, focused: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            return;
        }
        let marks = focused
            .then(|| (self.block().id, self.document.marks()))
            .filter(|(_, marks)| !marks.is_empty());
        if self.marks != marks {
            self.marks = marks;
            // What floats beside the text is placed by where that was when last drawn.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    // ------------------------------------------------------------ equations

    /// The equation in a line of text that the caret is in, or at an end of.
    fn math_at_caret(&self, focused: bool) -> Option<Range<usize>> {
        let selection = self.document.selection;
        let (start, end) = (selection.start(), selection.end());
        if !focused || start.block != end.block {
            return None;
        }
        tex::within(&self.block().text)
            .map(|(range, _)| range)
            .find(|range| range.start <= start.at && end.at <= range.end)
    }

    /// What to draw in place of the equations in a text, but for the one being written.
    fn math(
        &self,
        text: &RichText,
        look: &Look,
        writing: Option<Range<usize>>,
        cx: &mut App,
    ) -> Vec<Math> {
        let found: Vec<_> = tex::within(text)
            .filter(|(range, _)| Some(range) != writing.as_ref())
            .collect();
        let math = found.into_iter().filter_map(|(range, style)| {
            let tones = Tones {
                size: look.size,
                color: style.color.map_or(look.color, theme::ink),
                scale: self.scale,
            };
            let drawn = match tex::show(&text.as_str()[range.clone()], false, tones, None, cx) {
                Shown::Waiting => return None,
                Shown::Drawn(drawn) => Some(drawn),
                Shown::Faulty(_) => None,
            };
            Some(Math { range, drawn })
        });
        math.collect()
    }

    /// The icons of the pages that a text links to.
    fn badges(&self, text: &RichText, size: Pixels, cx: &App) -> Vec<Badge> {
        let workspace = &self.library.read(cx).workspace;
        let mut before = None;
        let found = text.ranges().filter_map(|(range, style)| {
            let link = style.link.as_ref();
            // A link may be split into runs of different styles.
            if std::mem::replace(&mut before, link) == link {
                return None;
            }
            let node = workspace.node(quire_core::links::page_of(link?)?)?;
            let icon = small_icon(node, workspace.root(), Badge::side(size));
            Some(Badge::new(range.start, icon))
        });
        found.collect()
    }

    fn draw_code(
        &self,
        index: usize,
        language: &str,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown = if language.is_empty() {
            "Plain Text"
        } else {
            language
        };
        let source = self.whole().blocks()[index].text.as_str().to_owned();
        let id = self.whole().blocks()[index].id;
        div()
            .rounded_lg()
            .bg(theme::inset())
            .px_4()
            // What is left in a line of code below its text makes up for the rest.
            .pt(px(14.))
            .pb(px(11.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .line_height(px(16.))
                    .pb_1()
                    .text_size(px(11.))
                    .text_color(theme::secondary())
                    .child(
                        plain_menu_on(
                            ("language", id.0),
                            div()
                                .cursor(CursorStyle::PointingHand)
                                .child(shown.to_owned()),
                            |_| LANGUAGES.into_iter().map(MenuEntry::item).collect(),
                        )
                        .opens_on_click()
                        .on_select(cx.listener(move |editor, index: &usize, _, cx| {
                            let language = match *index {
                                0 => String::new(),
                                index => match LANGUAGES[index] {
                                        "SQL Query" => "sqlseal".into(),
                                        name => name.to_lowercase(),
                                    },
                            };
                            editor.outside().change_block(id, |block| {
                                block.kind = BlockKind::Code { language };
                            });
                            editor.touched(cx);
                        })),
                    )
                    .child(
                        div()
                            .id(("copy", id.0))
                            .cursor(CursorStyle::PointingHand)
                            .hover(|style| style.text_color(theme::label()))
                            .child("Copy")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(move |_, _, cx| {
                                let item = ClipboardItem::new_string(source.clone());
                                cx.write_to_clipboard(item);
                            }),
                    ),
            )
            .child(self.text(index, focused, cx))
            .into_any_element()
    }

    fn draw_equation(&self, index: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let block = &self.whole().blocks()[index];
        let id = block.id;
        let source = block.text.as_str();
        let selection = self.whole().selection;
        let covered = focused
            && self.cell.is_none()
            && (selection.start().block..=selection.end().block).contains(&index);
        let writing = covered && selection.start().block == selection.end().block;
        let (_, small) = self.face(cx);
        let tones = Tones {
            size: if small { theme::BODY * 0.87 } else { theme::BODY },
            color: block.color.map_or(theme::label(), theme::ink),
            scale: self.scale,
        };
        let shown = if source.trim().is_empty() {
            Shown::Waiting
        } else {
            tex::show(source, true, tones, writing.then_some(id.0), cx)
        };
        let frame = div().flex().flex_col().items_center().p_3().rounded_lg();
        if !writing {
            return match shown {
                Shown::Drawn(drawn) => {
                    // The caret goes to the block as a whole.
                    self.laid.borrow_mut().remove(&id);
                    frame
                        .when(covered, |frame| frame.bg(theme::selection()))
                        .child(drawn.element())
                        .into_any_element()
                }
                Shown::Waiting => frame.child(self.text(index, focused, cx)).into_any_element(),
                Shown::Faulty(problem) => {
                    // Once is enough to say what to install, however many equations want it.
                    let said = problem.wants_install()
                        && self.whole().blocks()[..index].iter().any(|block| {
                            block.kind == BlockKind::Equation
                                && tex::problem(block.text.as_str(), true, cx).as_ref()
                                    == Some(&problem)
                        });
                    frame
                        .gap_2()
                        .bg(theme::inset())
                        .child(self.text(index, focused, cx))
                        .when(!said, |frame| frame.child(notice(id, &problem)))
                        .into_any_element()
                }
            };
        }
        let empty = source.trim().is_empty();
        let (picture, problem) = match shown {
            Shown::Drawn(drawn) => (Some(drawn), None),
            Shown::Waiting => (tex::last(id.0, tones, cx).filter(|_| !empty), None),
            Shown::Faulty(problem) => (None, Some(problem)),
        };
        // What worked last stays in sight, faintly, while what is typed does not work yet.
        let old = problem.as_ref().and_then(|_| tex::last(id.0, tones, cx));
        frame
            .items_stretch()
            .gap_3()
            .border_1()
            .border_color(theme::separator())
            .child(
                div()
                    .rounded_md()
                    .bg(theme::inset())
                    .px_3()
                    .py_2()
                    .child(self.text(index, focused, cx)),
            )
            .children(picture.map(|drawn| div().flex().justify_center().child(drawn.element())))
            .children(
                old.map(|drawn| div().flex().justify_center().opacity(0.35).child(drawn.element())),
            )
            .children(problem.map(|problem| notice(id, &problem)))
            .into_any_element()
    }

    /// Below an equation being written within a line, what it comes to.
    fn draw_math(&self, focused: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let selection = self.document.selection;
        if !selection.is_caret() || self.popup.is_some() || self.link.is_some() {
            return None;
        }
        let block = self.block();
        let range = self.math_at_caret(focused)?;
        let look = self.look(block, cx);
        let tones = Tones {
            size: look.size,
            color: theme::label(),
            scale: self.scale,
        };
        let source = &block.text.as_str()[range.clone()];
        let content = match tex::show(source, false, tones, Some(block.id.0), cx) {
            Shown::Drawn(drawn) => drawn.element().into_any_element(),
            Shown::Waiting => tex::last(block.id.0, tones, cx)?.element().into_any_element(),
            Shown::Faulty(problem) => {
                div().max_w(px(420.)).child(notice(block.id, &problem)).into_any_element()
            }
        };
        let place = {
            let laid = self.laid.borrow();
            let line = laid.get(&block.id)?;
            line.point_of(range.start) + point(px(0.), line.line_height + px(4.))
        };
        let content = panel()
            .px_3()
            .py_2()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(content);
        Some(floating(place, content.into_any_element()))
    }

    fn placeholder(&self, index: usize, focused: bool) -> SharedString {
        let block = &self.whole().blocks()[index];
        let here = focused && self.cell.is_none() && self.whole().selection.head.block == index;
        match &block.kind {
            BlockKind::Paragraph if here || self.whole().blocks().len() == 1 => {
                "Write, or press / for blocks and @ to mention".into()
            }
            BlockKind::Paragraph => SharedString::default(),
            BlockKind::Heading { level, .. } => format!("Heading {level}").into(),
            BlockKind::Todo { .. } => "To-do".into(),
            BlockKind::Bullet | BlockKind::Numbered => "List".into(),
            BlockKind::Toggle { .. } => "Toggle".into(),
            BlockKind::Quote => "Quote".into(),
            BlockKind::Callout { .. } => "Callout".into(),
            BlockKind::Code { .. } => "Code".into(),
            BlockKind::Equation if here => r"LaTeX, such as \int_0^1 x^2 \, dx".into(),
            BlockKind::Equation => "Equation".into(),
            BlockKind::Image { .. } if here => "Caption".into(),
            _ => SharedString::default(),
        }
    }

    /// What is selected of a block's text.
    fn selected_in(&self, index: usize) -> Option<Range<usize>> {
        let selection = self.document.selection;
        let (from, to) = (selection.start(), selection.end());
        if selection.is_caret() || !(from.block..=to.block).contains(&index) {
            return None;
        }
        let start = if from.block == index { from.at } else { 0 };
        let end = if to.block == index {
            to.at
        } else {
            // One more, to show that the break after it is selected too.
            self.document.blocks()[index].text.len() + 1
        };
        Some(start..end)
    }

    /// Around all that is selected, as it was last painted.
    fn selected_bounds(&self) -> Option<Bounds<Pixels>> {
        let selection = self.document.selection;
        let (laid, rows) = (self.laid.borrow(), self.rows.borrow());
        (selection.start().block..=selection.end().block)
            .flat_map(|index| {
                let id = self.document.blocks()[index].id;
                match (laid.get(&id), self.selected_in(index)) {
                    (Some(laid), Some(range)) => laid.boxes(range),
                    _ => rows.get(&id).copied().into_iter().collect(),
                }
            })
            .reduce(|all, next| all.union(&next))
    }

    fn text(&self, index: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let block = &self.whole().blocks()[index];
        let selection = self.whole().selection;
        let picked = self.whole().picked().is_some();
        // While a cell is written in, nothing else is.
        let focused = focused && self.cell.is_none();
        // All of a block is shown as such, not by its text.
        let selected = self.selected_in(index).filter(|_| !picked && self.cell.is_none());
        let has_caret = focused
            && !picked
            && self.caret_on
            && selection.is_caret()
            && selection.head.block == index;
        let marked = self
            .marked
            .clone()
            .filter(|_| selection.head.block == index && self.cell.is_none());
        let laid = self.laid.clone();
        let id = block.id;
        let look = self.look(block, cx);
        let writing = self.math_at_caret(focused).filter(|_| selection.head.block == index);
        let math = self.math(&block.text, &look, writing, cx);
        let badges = self.badges(&block.text, look.size, cx);
        let marks = self.marks.as_ref().filter(|(within, _)| *within == id);
        let marks = marks.map(|(_, marks)| marks.clone()).unwrap_or_default();
        let head = selection.head;
        let passed = (selection.is_caret() && head.block == index && self.cell.is_none())
            .then(|| (head.at, self.document.marks_passed()));
        let wrong = if is_prose(&block.kind) {
            let typed = self.typed.filter(|at| focused && *at == head && head.block == index);
            let typed = typed.map(|at| at.at);
            self.spelling.wrong((id, 0), &block.text, typed, cx.entity_id(), cx)
        } else {
            Vec::new()
        };
        let text = match &block.kind {
            BlockKind::Code { language } => code::colored(block.text.as_str(), language),
            _ => block.text.clone(),
        };
        text_line(text, look)
            .wrong(wrong)
            .math(math)
            .badges(badges)
            .marks(marks, passed)
            .placeholder(self.placeholder(index, focused))
            .selected(selected)
            .caret(has_caret.then_some(selection.head.at))
            .marked(marked)
            .leading()
            .report(move |placed| {
                laid.borrow_mut().insert(id, placed);
            })
            .into_any_element()
    }

    /// What stands before a block's text, if anything.
    fn marker(&self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let block = &self.whole().blocks()[index];
        let id = block.id;
        let height = self.look(block, cx).line_height;
        let slot = || {
            div()
                .flex()
                .flex_none()
                .w(px(INDENT))
                .h(height)
                .items_center()
                .text_size(theme::BODY)
                .text_color(theme::label())
        };
        let depth = {
            let blocks = self.whole().blocks();
            let mut depth = 0;
            let mut at = index;
            while let Some(up) = parent(blocks, at) {
                if std::mem::discriminant(&blocks[up].kind) != std::mem::discriminant(&block.kind) {
                    break;
                }
                depth += 1;
                at = up;
            }
            depth
        };
        Some(match &block.kind {
            BlockKind::Bullet => {
                let dot = div().size(px(5.)).rounded_full();
                let dot = match depth % 3 {
                    0 => dot.bg(theme::label()),
                    1 => dot.border_1().border_color(theme::label()),
                    _ => dot.rounded_none().bg(theme::label()),
                };
                slot().pl(px(7.)).child(dot).into_any_element()
            }
            BlockKind::Numbered => {
                let number = ordinal(self.whole().blocks(), index);
                let text = match depth % 3 {
                    0 => number.to_string(),
                    1 => letters(number),
                    _ => roman(number),
                };
                slot().pl(px(2.)).child(format!("{text}.")).into_any_element()
            }
            BlockKind::Todo { checked } => {
                let checked = *checked;
                slot()
                    .id(("todo", id.0))
                    .cursor(CursorStyle::PointingHand)
                    .child(theme::tick(px(17.), checked))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |editor, _, _, cx| {
                        editor.outside().change_block(id, |block| {
                            block.kind = BlockKind::Todo { checked: !checked };
                        });
                        editor.touched(cx);
                    }))
                    .into_any_element()
            }
            kind => {
                let open = kind.fold()?;
                let name = if open { "chevron.down" } else { "chevron.right" };
                slot()
                    .id(("fold", id.0))
                    .cursor(CursorStyle::PointingHand)
                    .pl(px(4.))
                    .child(theme::symbol_weighted(
                        name,
                        px(11.),
                        FontWeight::SEMIBOLD,
                        SystemColor::SecondaryLabel,
                    ))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |editor, _, _, cx| {
                        if let Some(index) = editor.outside().index_of(id) {
                            editor.outside().set_open(index, !open);
                            editor.touched(cx);
                        }
                    }))
                    .into_any_element()
            }
        })
    }

    fn body(&self, index: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let block = &self.whole().blocks()[index];
        let id = block.id;
        let selection = self.whole().selection;
        let chosen = focused
            && (selection.start().block..=selection.end().block).contains(&index)
            && self.cell.is_none();
        let ring = |on: bool| {
            if on {
                theme::accent()
            } else {
                gpui::transparent_black()
            }
        };
        match &block.kind {
            BlockKind::Divider => div()
                .h(px(17.))
                .flex()
                .items_center()
                .child(
                    div()
                        .w_full()
                        .h(px(if chosen { 2. } else { 1. }))
                        .bg(if chosen { theme::accent() } else { theme::separator() }),
                )
                .into_any_element(),
            BlockKind::Quote => div()
                .pl_4()
                .border_l_2()
                .border_color(theme::label())
                .child(self.text(index, focused, cx))
                .into_any_element(),
            BlockKind::Callout { icon } => {
                let shown = markdown::callout_icon(icon).to_owned();
                div()
                    .flex()
                    .gap_3()
                    .p_4()
                    .rounded_lg()
                    .bg(block.background.map_or(theme::inset(), theme::wash))
                    .child(
                        plain_menu_on(
                            ("callout", id.0),
                            div()
                                .flex_none()
                                .text_size(px(18.))
                                .line_height(px(23.))
                                .cursor(CursorStyle::PointingHand)
                                .child(shown),
                            |_| CALLOUTS.into_iter().map(MenuEntry::item).collect(),
                        )
                        .opens_on_click()
                        .on_select(cx.listener(move |editor, index: &usize, _, cx| {
                            let icon = CALLOUTS[*index].to_owned();
                            editor.outside().change_block(id, |block| {
                                block.kind = BlockKind::Callout { icon };
                            });
                            editor.touched(cx);
                        })),
                    )
                    .child(div().flex_1().min_w_0().child(self.text(index, focused, cx)))
                    .into_any_element()
            }
            BlockKind::Code { language } if is_query(language) => {
                self.draw_query(index, &language.clone(), focused, cx)
            }
            BlockKind::Code { language } => self.draw_code(index, &language.clone(), focused, cx),
            BlockKind::Equation => self.draw_equation(index, focused, cx),
            BlockKind::Image { source, width } => {
                let source = source.clone();
                let web = is_web(&source);
                let (picture, own) = if web {
                    (img(SharedString::from(source)), None)
                } else {
                    let path = self.library.read(cx).workspace.root().join(&source);
                    let own = self.size_of(&path);
                    (img(path), own)
                };
                // As large as it is, but not so tall that hardly anything else is to be seen, unless
                // it was asked to be. The frame is only ever as wide as the picture.
                let most = own.filter(|_| width.is_none()).map(|own| {
                    own.width * f32::min(TALLEST / own.height, 1.) + px(4.)
                });
                let shape = own.map(|own| own.width / own.height);
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .w(relative(width.unwrap_or(1.).clamp(0.1, 1.)))
                            .when_some(most, |frame, most| frame.max_w(most))
                            .rounded_lg()
                            .overflow_hidden()
                            .border_2()
                            .border_color(ring(chosen))
                            .cursor(CursorStyle::Arrow)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |editor, event: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    editor.take(id, event.modifiers.shift, window, cx);
                                }),
                            )
                            // In one of its own, as its height goes by the width that is left.
                            .child(div().w_full().when_some(shape, |inner, shape| inner.aspect_ratio(shape)).child(
                                picture
                                    .w_full()
                                    .map(|picture| match shape {
                                        Some(_) => picture.h_full(),
                                        None => picture.max_h(TALLEST),
                                    })
                                    .object_fit(ObjectFit::Contain)
                                    .with_fallback(|| {
                                        div()
                                            .p_4()
                                            .bg(theme::inset())
                                            .text_color(theme::secondary())
                                            .text_size(px(13.))
                                            .child("This picture cannot be shown")
                                            .into_any_element()
                                    }),
                            )),
                    )
                    .when(chosen || !block.text.is_empty(), |figure| {
                        figure.child(self.text(index, focused, cx))
                    })
                    .into_any_element()
            }
            BlockKind::File { source } => {
                let path = self.library.read(cx).workspace.root().join(source);
                let shown = path.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(theme::inset())
                    .border_1()
                    .border_color(ring(chosen))
                    .child(theme::symbol("paperclip", px(14.), SystemColor::SecondaryLabel))
                    .child(div().flex_1().min_w_0().child(self.text(index, focused, cx)))
                    .child(
                        div()
                            .id(("reveal", id.0))
                            .cursor(CursorStyle::PointingHand)
                            .text_size(px(12.))
                            .text_color(theme::accent())
                            .child("Show in Finder")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, _, cx| cx.reveal_path(&shown)),
                    )
                    .into_any_element()
            }
            BlockKind::Bookmark { url, description } => {
                let link = url.clone();
                div()
                    .id(("bookmark", id.0))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(if chosen { theme::accent() } else { theme::separator() })
                    .child(self.text(index, focused, cx))
                    .when(!description.is_empty(), |card| {
                        card.child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::secondary())
                                .line_clamp(2)
                                .child(description.clone()),
                        )
                    })
                    .child(
                        div()
                            .id(("address", id.0))
                            .cursor(CursorStyle::PointingHand)
                            .text_size(px(12.))
                            .text_color(theme::accent())
                            .truncate()
                            .child(url.clone())
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |editor, _, _, cx| editor.follow(&link, cx))),
                    )
                    .into_any_element()
            }
            BlockKind::Page { id: page } | BlockKind::Database { id: page, .. } => {
                let library = self.library.read(cx);
                let node = library.workspace.node(page);
                let title = node.map_or("This page is gone", |node| node.title()).to_owned();
                let icon = node.map(|node| small_icon(node, library.workspace.root(), px(16.)));
                let database = node.is_some_and(|node| node.is_database());
                let link = format!("page:{page}");
                let line = div()
                    .id(("page", id.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_1()
                    .py(px(3.))
                    .rounded_md()
                    .cursor(CursorStyle::PointingHand)
                    .bg(if chosen { theme::selection() } else { ring(false) })
                    .hover(|style| style.bg(theme::hover()))
                    .text_size(theme::BODY)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::label())
                    .child(match icon {
                        Some(icon) => icon,
                        None => theme::symbol("doc.text", px(15.), SystemColor::SecondaryLabel),
                    })
                    .child(div().truncate().child(title))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |editor, _, _, cx| editor.follow(&link, cx)));
                match self.embeds.get(&id).filter(|_| database) {
                    Some(embed) => div()
                        .py_1()
                        .child(div().flex().pb_1().child(line))
                        .child(embed.records.clone())
                        .into_any_element(),
                    None => line.into_any_element(),
                }
            }
            BlockKind::Table(table) => self.draw_table(id, table, chosen, focused, cx),
            BlockKind::Contents => {
                let headings = self.whole().blocks().iter().filter_map(|block| {
                    let BlockKind::Heading { level, .. } = block.kind else {
                        return None;
                    };
                    Some((block.id, level, block.text.as_str().to_owned()))
                });
                let headings: Vec<_> = headings.filter(|(_, _, text)| !text.is_empty()).collect();
                let none = headings.is_empty();
                div()
                    .flex()
                    .flex_col()
                    .rounded_md()
                    .bg(if chosen { theme::selection() } else { ring(false) })
                    .text_size(px(14.))
                    .text_color(theme::secondary())
                    .children(headings.into_iter().map(|(heading, level, text)| {
                        div()
                            .id(("contents", heading.0))
                            .pl(px(f32::from(level - 1) * 18.))
                            .py(px(2.))
                            .cursor(CursorStyle::PointingHand)
                            .hover(|style| style.text_color(theme::label()))
                            .child(text)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |editor, _, window, cx| {
                                if let Some(index) = editor.outside().index_of(heading) {
                                    window.focus(&editor.focus, cx);
                                    editor.outside().place(Pos::new(index, 0), false);
                                    editor.touched(cx);
                                }
                            }))
                    }))
                    .when(none, |list| list.child("The headings of this page will be listed here"))
                    .into_any_element()
            }
            BlockKind::Columns | BlockKind::Column { .. } => div().into_any_element(),
            _ => self.text(index, focused, cx),
        }
    }

    fn draw_table(
        &self,
        id: BlockId,
        table: &Table,
        chosen: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // While a column is being resized, it is only drawn like that.
        let table = match &self.resizing {
            Some(resizing) if resizing.block == id => &resizing.now,
            _ => table,
        };
        let line = theme::separator();
        let frames = self.frames.clone();
        let mut past = 0.;
        let edges = (0..table.columns().saturating_sub(1)).map(|column| {
            past += table.width(column) / 100.;
            self.draw_edge(id, column, past, cx)
        });
        let edges: Vec<_> = edges.collect();
        let editor = cx.entity();
        div()
            .rounded_md()
            .border_1()
            .border_color(if chosen { theme::accent() } else { line })
            .overflow_hidden()
            .relative()
            .children(table.rows.iter().enumerate().map(|(row, cells)| {
                div()
                    .flex()
                    .when(row > 0, |cells| cells.border_t_1().border_color(line))
                    .children(cells.iter().enumerate().map(|(column, text)| {
                        let head = (table.header_row && row == 0)
                            || (table.header_column && column == 0);
                        let mut look = Look::new(px(14.));
                        if head {
                            look = look.weight(FontWeight::SEMIBOLD);
                        }
                        let editing = self.cell.as_ref().filter(|cell| {
                            cell.block == id && cell.row == row && cell.column == column
                        });
                        let content = match editing {
                            Some(_) => {
                                look.line_height = tex::line_height(&self.block().text, &look, cx);
                                let place = (id, 1 + row * table.columns() + column);
                                let (cells, laid, own) = (self.cells.clone(), self.laid.clone(), self.block().id);
                                self.draw_cell(place, look, focused, cx)
                                    .report(move |placed| {
                                        cells.borrow_mut().insert((id, row, column), placed.clone());
                                        laid.borrow_mut().insert(own, placed);
                                    })
                                    .into_any_element()
                            }
                            None => {
                                look.line_height = tex::line_height(text, &look, cx);
                                let math = self.math(text, &look, None, cx);
                                let place = (id, 1 + row * table.columns() + column);
                                let wrong = self.spelling.wrong(place, text, None, cx.entity_id(), cx);
                                let badges = self.badges(text, look.size, cx);
                                let cells = self.cells.clone();
                                let found = self.finding.as_ref().and_then(|finding| finding.hits.get(finding.at));
                                let found = found.filter(|found| {
                                    found.cell == Some((row, column))
                                        && self.whole().index_of(id) == Some(found.block)
                                });
                                text_line(text.clone(), look)
                                    .selected(found.map(|found| found.range.clone()))
                                    .math(math)
                                    .badges(badges)
                                    .wrong(wrong)
                                    .report(move |laid| {
                                        cells.borrow_mut().insert((id, row, column), laid);
                                    })
                                    .into_any_element()
                            }
                        };
                        let key = SharedString::from(format!("cell-{}-{row}-{column}", id.0));
                        let cell = div()
                            .id(key.clone())
                            .size_full()
                            .min_h(px(33.))
                            .px_2()
                            .py(px(6.))
                            .cursor(CursorStyle::IBeam)
                            .when(head, |cell| cell.bg(theme::inset()))
                            .child(content)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |editor, event, window, cx| {
                                    cx.stop_propagation();
                                    editor.press_cell((id, row, column), event, window, cx);
                                }),
                            );
                        let shape = TableShape {
                            rows: table.rows.len(),
                            columns: table.columns(),
                            header_row: table.header_row,
                            header_column: table.header_column,
                            sized: !table.widths.is_empty(),
                        };
                        let editor = editor.clone();
                        let menu = menu_on(
                            SharedString::from(format!("{key}-menu")),
                            cell,
                            move |cx| {
                                let editor = editor.read(cx);
                                editor.words_menu().then(edit_menu()).then(cell_menu(shape, row, column))
                            },
                            cx.listener(move |editor, act: &BlockAct, window, cx| match act {
                                BlockAct::Link(act) => editor.act_on_link(*act, window, cx),
                                BlockAct::Table(act) => {
                                    editor.leave_cell();
                                    editor.change_table(id, |table| change_table(table, *act, row, column));
                                    editor.touched(cx);
                                }
                                act => editor.act(act.clone(), cx),
                            }),
                        );
                        div()
                            .min_w_0()
                            .map(|cell| match table.widths.get(column) {
                                Some(width) => cell.flex_none().w(relative(width / 100.)),
                                None => cell.flex_1(),
                            })
                            // Before its menu asks what was clicked.
                            .capture_any_mouse_down(cx.listener(move |editor, event: &MouseDownEvent, window, cx| {
                                if event.button == MouseButton::Right {
                                    editor.point_at_cell((id, row, column), event.position, window, cx);
                                }
                            }))
                            .when(column > 0, |cell| cell.border_l_1().border_color(line))
                            .child(menu)
                    }))
            }))
            .child(
                canvas(
                    move |bounds, _, _| {
                        frames.borrow_mut().insert(id, bounds);
                    },
                    |_, _, _, _| (),
                )
                .absolute()
                .inset_0(),
            )
            .children(edges)
            .into_any_element()
    }

    /// The edge between two columns, which can be dragged. A double click makes all as wide as another.
    fn draw_edge(&self, id: BlockId, column: usize, past: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let held = self.resizing.as_ref().is_some_and(|resizing| (resizing.block, resizing.column) == (id, column));
        let group = SharedString::from(format!("edge-{}-{column}", id.0));
        let line = div().w(px(2.)).h_full();
        div()
            .id(group.clone())
            .group(group.clone())
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(past))
            .ml(px(-4.))
            .w(px(8.))
            .flex()
            .justify_center()
            .occlude()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(match held {
                true => line.bg(theme::accent()),
                false => line.group_hover(group, |line| line.bg(theme::accent().opacity(0.6))),
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |editor, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    editor.leave_cell();
                    if event.click_count == 2 {
                        editor.change_table(id, |table| table.widths.clear());
                        return editor.touched(cx);
                    }
                    let width = editor.frames.borrow().get(&id).map(|frame| frame.size.width);
                    if let (Some(width), Some(table)) = (width, editor.table(id).cloned()) {
                        let from = event.position.x;
                        let (before, now) = (table.clone(), table);
                        editor.resizing = Some(Resizing { block: id, column, from, width, before, now });
                    }
                    cx.notify();
                }),
            )
    }

    /// A block with its marker, its handle, and the line that shows where a drop would go.
    fn row(&self, index: usize, indent: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let block = &self.whole().blocks()[index];
        let id = block.id;
        let above = match &block.kind {
            _ if index == 0 => 0.,
            BlockKind::Heading { level: 1, .. } => 22.,
            BlockKind::Heading { level: 2, .. } => 16.,
            BlockKind::Heading { .. } => 10.,
            BlockKind::Callout { .. }
            | BlockKind::Code { .. }
            | BlockKind::Equation
            | BlockKind::Image { .. }
            | BlockKind::Table(_)
            | BlockKind::Bookmark { .. } => 6.,
            _ => 1.,
        };
        let boxed = matches!(block.kind, BlockKind::Callout { .. });
        let group = SharedString::from(format!("row-{}", id.0));
        let rows = self.rows.clone();
        let mark = self.drop.filter(|(over, _)| *over == id).map(|(_, side)| side);
        let line = div().absolute().bg(theme::accent()).rounded_full();
        let line = match mark {
            Some(Side::Above) => Some(line.left(GRIP).right_0().top(px(above - 2.)).h(px(3.))),
            Some(Side::Below) => Some(line.left(GRIP).right_0().bottom(px(-2.)).h(px(3.))),
            Some(Side::Before) => Some(line.top_0().bottom_0().left(GRIP - px(6.)).w(px(3.))),
            Some(Side::After) => Some(line.top_0().bottom_0().right(px(-6.)).w(px(3.))),
            None => None,
        };
        let beside = self.first_line(index, focused, cx);
        let picked = self.whole().picked().filter(|picked| picked.contains(&index)).map(|picked| {
            // One goes on where the other ends.
            let goes_on = |other: Option<usize>| other.is_some_and(|other| picked.contains(&other));
            let (over, under) = (goes_on(index.checked_sub(1)), goes_on(self.next_shown(index)));
            div()
                .absolute()
                .left(GRIP - px(6.))
                .right(px(-6.))
                .top(if over { px(0.) } else { px(above) })
                .bottom_0()
                .bg(theme::accent().opacity(0.16))
                .when(!over, |fill| fill.rounded_t(px(6.)))
                .when(!under, |fill| fill.rounded_b(px(6.)))
        });
        div()
            .id(("block", id.0))
            .group(group.clone())
            .relative()
            // The handle hangs in the margin, which has to count as the row for it to stay in reach.
            .ml(-GRIP)
            .pl(GRIP + px(indent as f32 * INDENT))
            // Space within the row, not around it, so that rows touch and a drop always finds one.
            .pt(px(above))
            .child(
                canvas(
                    move |bounds, _, _| {
                        rows.borrow_mut().insert(id, bounds);
                    },
                    |_, _, _, _| (),
                )
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .left(GRIP),
            )
            .children(picked)
            .child(
                div()
                    .relative()
                    .flex()
                    .py(px(2.))
                    .when_some(block.background.filter(|_| !boxed), |row, color| {
                        row.rounded_md().px_1().bg(theme::wash(color))
                    })
                    .child(self.handle(id, group, beside, cx))
                    .children(self.marker(index, cx))
                    .child(div().flex_1().min_w_0().child(self.body(index, focused, cx))),
            )
            .children(line)
            .on_drag_move::<Dragged>(cx.listener(
                move |editor, event: &gpui::DragMoveEvent<Dragged>, _, cx| {
                    editor.drag_over(id, event.event.position, cx);
                },
            ))
            .on_drop(cx.listener(|editor, dragged: &Dragged, window, cx| {
                // So that undo, or typing on, goes to the page.
                window.focus(&editor.focus, cx);
                editor.dropped(dragged, cx);
            }))
            .into_any_element()
    }

    fn next_shown(&self, index: usize) -> Option<usize> {
        let blocks = self.whole().blocks();
        let shut = blocks[index].kind.fold() == Some(false);
        let next = if shut { subtree(blocks, index).end } else { index + 1 };
        (next < blocks.len()).then_some(next)
    }

    /// Where the first line of a block is, for the handle to be beside it: how far down it starts, and
    /// how high it is. Without one, the handle belongs in the middle of the block.
    fn first_line(&self, index: usize, focused: bool, cx: &App) -> Option<(f32, Pixels)> {
        let block = &self.whole().blocks()[index];
        let height = self.look(block, cx).line_height;
        Some(match &block.kind {
            BlockKind::Divider | BlockKind::File { .. } | BlockKind::Page { .. } => return None,
            // The title over the records.
            BlockKind::Database { .. } if self.embeds.contains_key(&block.id) => (7., px(24.)),
            BlockKind::Code { language }
                if is_query(language) && !self.laid.borrow().contains_key(&block.id) =>
            {
                (8., px(18.))
            }
            BlockKind::Database { .. } => return None,
            BlockKind::Equation => {
                let selection = self.whole().selection;
                let (start, end) = (selection.start().block, selection.end().block);
                if !focused || self.cell.is_some() || start != index || end != index {
                    return None;
                }
                (21., height)
            }
            BlockKind::Callout { .. } => (16., height),
            // The line with the language.
            BlockKind::Code { .. } => (14., px(16.)),
            BlockKind::Bookmark { .. } => (13., height),
            BlockKind::Table(_) => (7., px(21.)),
            _ => (0., height),
        })
    }

    /// The grip that shows beside a block under the pointer: drag to move it, click for its menu.
    fn handle(
        &self,
        id: BlockId,
        group: SharedString,
        beside: Option<(f32, Pixels)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocks = self.whole().blocks();
        let index = self.whole().index_of(id).unwrap_or_default();
        let moved = self.whole().moved_with(index);
        let several = moved.len() > subtree(blocks, moved.start).len();
        let text = match blocks[index].text.as_str() {
            _ if several => format!("{} Blocks", moved.len()),
            "" => "Block".to_owned(),
            text => text.to_owned(),
        };
        let dragged = Dragged {
            block: blocks[moved.start].id,
            last: blocks[moved.end - 1].id,
            text: text.into(),
        };
        let button = |name: &'static str| {
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(20.))
                .h(px(22.))
                .rounded_md()
                .hover(|style| style.bg(theme::hover()))
                .child(theme::symbol(name, px(12.), SystemColor::TertiaryLabel))
        };
        div()
            .id(("handle", id.0))
            .absolute()
            .left(-GRIP)
            .map(|handle| match beside {
                Some((down, height)) => handle.top(px(2. + down)).h(height),
                None => handle.top_0().bottom_0(),
            })
            .flex()
            .items_center()
            .invisible()
            .group_hover(group, |style| style.visible())
            .child(
                button("plus")
                    .id(("add", id.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |editor, _, window, cx| {
                        let Some(index) = editor.outside().index_of(id) else {
                            return;
                        };
                        window.focus(&editor.focus, cx);
                        editor.outside().place(Pos::new(index, usize::MAX), false);
                        let block = &editor.outside().blocks()[index];
                        if !(block.kind == BlockKind::Paragraph && block.text.is_empty()) {
                            editor.outside().insert_blocks(vec![Block::default()]);
                        }
                        editor.outside().insert_plain("/");
                        editor.open_popup("/");
                        editor.touched(cx);
                    })),
            )
            .child(
                button("line.3.horizontal")
                    .id(("grip", id.0))
                    .cursor(CursorStyle::OpenHand)
                    .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |editor, event: &gpui::ClickEvent, window, cx| {
                        if let Some(index) = editor.outside().index_of(id) {
                            window.focus(&editor.focus, cx);
                            // With Shift, all from where the selection started.
                            let extend = event.modifiers().shift;
                            let from = if extend { editor.outside().pick_start() } else { index };
                            editor.outside().pick(from, index);
                            editor.wake(cx);
                        }
                    })),
            )
            .into_any_element()
    }

    fn act(&mut self, act: BlockAct, cx: &mut Context<Self>) {
        match act {
            BlockAct::SavePicture => return self.save_picture(cx),
            BlockAct::Mend(mend) => return self.mend(&mend, cx),
            _ => {}
        }
        let keeps = matches!(act, BlockAct::Copy | BlockAct::Turn(_) | BlockAct::Color(..));
        match act {
            BlockAct::Delete => self.document.delete_blocks(),
            BlockAct::Duplicate => self.document.duplicate(),
            BlockAct::Turn(kind) => self.document.turn_into(kind),
            BlockAct::Color(color, background) => {
                self.document.set_block_color(color, background);
            }
            BlockAct::Copy => self.copy(cx),
            BlockAct::Cut => self.cut(cx),
            BlockAct::Paste => self.paste(false, cx),
            BlockAct::Bookmark => {
                let block = self.block();
                if let Some(url) = web_link(block) {
                    let id = block.id;
                    self.document.change_block(id, |block| {
                        if block.text.as_str().trim() == url {
                            block.text = RichText::new();
                        }
                        block.kind = BlockKind::Bookmark {
                            url,
                            description: String::new(),
                        };
                    });
                }
            }
            BlockAct::Width(chosen) => {
                let id = self.block().id;
                self.document.change_block(id, |block| {
                    if let BlockKind::Image { width, .. } = &mut block.kind {
                        *width = chosen;
                    }
                });
            }
            BlockAct::SavePicture | BlockAct::Mend(_) | BlockAct::Link(_) | BlockAct::Table(_) => {}
            BlockAct::Up => self.document.move_blocks(false),
            BlockAct::Down => self.document.move_blocks(true),
        }
        let head = self.document.selection.head;
        if !keeps {
            self.document.place(head, false);
        }
        self.touched(cx);
    }

    fn save_picture(&mut self, cx: &mut Context<Self>) {
        let BlockKind::Image { source, .. } = &self.block().kind else {
            return;
        };
        let picture = self.library.read(cx).workspace.root().join(source);
        let name = picture.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let folder = std::env::home_dir().unwrap_or_default().join("Downloads");
        let asked = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |editor, cx| {
            let Ok(Ok(Some(to))) = asked.await else {
                return;
            };
            editor
                .update(cx, |editor, cx| {
                    editor.library.update(cx, |library, cx| {
                        library.attempt("save the picture", cx, |_| {
                            // Copied onto itself, there would be nothing left of it.
                            if to.canonicalize().ok() == Some(picture.canonicalize()?) {
                                return Ok(());
                            }
                            std::fs::copy(&picture, &to).map(|_| ())
                        })
                    });
                })
                .ok();
        })
        .detach();
    }

    fn draw(
        &self,
        range: Range<usize>,
        base: usize,
        shown: &[bool],
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let mut index = range.start;
        while index < range.end {
            let block = &self.whole().blocks()[index];
            if !shown[index] {
                index += 1;
                continue;
            }
            if block.kind != BlockKind::Columns {
                out.push(self.row(index, block.indent - base, focused, cx));
                index += 1;
                continue;
            }
            let own = subtree(self.whole().blocks(), index);
            let mut columns = Vec::new();
            let mut at = index + 1;
            while at < own.end {
                let column = subtree(self.whole().blocks(), at);
                let share = match self.whole().blocks()[at].kind {
                    BlockKind::Column { share } => share.max(0.1),
                    _ => 1.,
                };
                let inner = self.whole().blocks()[at].indent + 1;
                let content = self.draw(at + 1..column.end, inner, shown, focused, cx);
                let mut cell = div().min_w_0().flex_1().children(content);
                cell.style().flex_grow = Some(share);
                columns.push(cell);
                at = column.end;
            }
            out.push(
                div()
                    .flex()
                    .gap(GRIP)
                    .pl(px((block.indent - base) as f32 * INDENT))
                    .children(columns)
                    .into_any_element(),
            );
            index = own.end;
        }
        out
    }

    fn draw_popup(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        /// Between the list and the line it belongs to.
        const GAP: Pixels = px(4.);
        /// What is left free above it, for the toolbar, and below it.
        const TOP: Pixels = px(60.);
        const BOTTOM: Pixels = px(12.);
        const MOST: Pixels = px(360.);
        let popup = self.popup.as_ref()?;
        let laid = self.laid.borrow();
        let block = self.document.blocks().get(popup.from.block)?;
        let line = laid.get(&block.id)?;
        let grouped = popup.trigger == '/' && self.query().is_some_and(|query| query.is_empty());
        let rows = self.popup_choices(cx).into_iter().enumerate().map(|(index, choice)| Row {
            icon: choice.icon,
            title: choice.title.to_string(),
            detail: choice.detail.to_string(),
            below: String::new(),
            apart: grouped && index > 0 && starts_group(&choice.pick),
        });
        let list = List {
            dress: Dress::Menu,
            rows: rows.collect(),
            chosen: popup.index,
            none: "Nothing found",
        };
        let start = line.point_of(popup.from.at);
        let under = start.y + line.line_height + GAP;
        let wants = px(list.height()).min(MOST);
        let below = window.viewport_size().height - BOTTOM - under;
        let above = start.y - GAP - TOP;
        // As a menu does, it goes up where there is more room than below. However short it is, or it
        // would change sides while it is narrowed.
        let (top, height) = if MOST <= below || below >= above {
            (under, wants.min(below.max(px(100.))))
        } else {
            let height = wants.min(above);
            (start.y - GAP - height, height)
        };
        let place = point(start.x.round(), top.round());
        let told = cx.listener(|editor, event: &ListEvent, window, cx| match *event {
            ListEvent::Over(index) => {
                if let Some(popup) = &mut editor.popup {
                    popup.index = index;
                    cx.notify();
                }
            }
            ListEvent::Pick(index) => {
                if let Some(choice) = editor.popup_choices(cx).into_iter().nth(index) {
                    editor.choose(choice.pick, window, cx);
                }
            }
        });
        let list = div().occlude().w(px(270.)).h(height.round()).child(pick_list(list, told));
        Some(floating(place, list.into_any_element()))
    }

    /// The bar over a selection, for styling it with the mouse.
    fn draw_bar(&self, focused: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let selection = self.document.selection;
        let block = &self.document.blocks()[selection.start().block];
        if !focused || selection.is_caret() || self.selecting || block.kind.is_verbatim() {
            return None;
        }
        // A picture is mostly selected to be moved or taken away, and should be seen until then.
        let is_picture =
            |index: usize| matches!(self.document.blocks()[index].kind, BlockKind::Image { .. });
        if self.document.picked().is_some_and(|mut picked| picked.all(is_picture)) {
            return None;
        }
        // What was found is selected only to be seen, and so is what was selected before.
        let is_hit = |finding: &Finding| {
            if finding.over == selection {
                return true;
            }
            let hit = finding.hits.get(finding.at);
            let (start, end) = (selection.start(), selection.end());
            hit.is_some_and(|Found { block, range, .. }| {
                start == Pos::new(*block, range.start) && end == Pos::new(*block, range.end)
            })
        };
        if self.finding.as_ref().is_some_and(is_hit) {
            return None;
        }
        type Flag = fn(&mut Style) -> &mut bool;
        let flags: [(&str, Flag); 6] = [
            ("bold", |style| &mut style.bold),
            ("italic", |style| &mut style.italic),
            ("underline", |style| &mut style.underline),
            ("strikethrough", |style| &mut style.strike),
            ("chevron.left.forwardslash.chevron.right", |style| &mut style.code),
            ("function", |style| &mut style.math),
        ];
        let styles = flags.map(|(symbol, flag)| style_bar::Button {
            sign: Sign::Symbol(symbol),
            on: self.document.has_style(flag),
        });
        // Without a colour of its own, the text gets what a pen and a marker mostly have.
        let paint = |background, usual| {
            theme::dot(self.document.color(background).flatten().unwrap_or(usual))
        };
        let others = [
            Sign::Symbol("link"),
            Sign::Text(paint(false, Color::Red)),
            Sign::Background(paint(true, Color::Yellow)),
        ];
        let others = others.map(|sign| style_bar::Button { sign, on: false });
        let buttons: Vec<_> = styles.into_iter().chain(others).collect();
        let contents = style_bar::Contents::Buttons(buttons);
        let width = style_bar::WIDTH;
        let place = style_bar::place(self.selected_bounds()?, width, self.scroll.bounds())?;

        // These take the clicks, and are drawn by the bar over them.
        let button = || div().h_full().w(px(style_bar::BUTTON));
        let bar = div()
            .occlude()
            .relative()
            .flex()
            .w(px(width))
            .h(px(style_bar::HEIGHT))
            .px(px(style_bar::EDGE))
            .child(div().absolute().inset_0().child(style_bar::style_bar(contents)))
            .children(flags.into_iter().enumerate().map(|(index, (_, flag))| {
                button().id(("style", index)).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |editor, _, _, cx| {
                        cx.stop_propagation();
                        editor.style(flag, cx);
                    }),
                )
            }))
            .child(button().id("link").on_mouse_down(
                MouseButton::Left,
                cx.listener(|editor, _, window, cx| {
                    cx.stop_propagation();
                    editor.open_link(window, cx);
                }),
            ))
            .children([false, true].map(|background| {
                let index = 7 + usize::from(background);
                let left = place.x + px(style_bar::EDGE + index as f32 * style_bar::BUTTON);
                let area = size(px(style_bar::BUTTON), px(style_bar::HEIGHT));
                let area = Bounds::new(point(left, place.y), area);
                button().id(("color", index)).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |editor, _, window, cx| {
                        cx.stop_propagation();
                        editor.pick_color(background, area, window, cx);
                    }),
                )
            }))
            .into_any_element();
        Some(floating(place, bar))
    }

    /// Opens the menu for the colour of the text, or for the one behind it.
    fn pick_color(
        &self,
        background: bool,
        button: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.document.color(background);
        cx.spawn_in(window, async move |editor, cx| {
            // None is ticked if the text has several.
            let entries = Color::ALL.map(|color| {
                let entry = MenuEntry::item(color.label()).dot(theme::dot(color));
                entry.checked(current == Some(Some(color)))
            });
            let none = MenuEntry::item("Default").checked(current == Some(None));
            let entries: Vec<_> = std::iter::once(none).chain(entries).collect();
            let Some(row) = drop_down::ask(&entries, button) else {
                return;
            };
            let color = row.checked_sub(1).map(|row| Color::ALL[row]);
            let _ = editor.update(cx, |editor, cx| {
                editor.document.restyle(|style| {
                    *if background { &mut style.background } else { &mut style.color } = color;
                });
                editor.touched(cx);
            });
        })
        .detach();
    }

    /// Where the address of a link is typed, in place of the bar.
    fn draw_link(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.link.as_ref()?;
        let boxes = self.laid.borrow().get(&bar.block)?.boxes(bar.range.clone());
        let linked = boxes.into_iter().reduce(|all, next| all.union(&next))?;
        let Some(place) = style_bar::place(linked, style_bar::WIDTH, self.scroll.bounds()) else {
            // The field is gone while its text is scrolled away.
            bar.asks.set(Some(usize::MAX));
            return None;
        };
        let mut field = native_text_field("link-field", &bar.typed)
            .placeholder("Paste or type a link")
            .borderless()
            .font_size(13.)
            .stretch()
            .on_change(cx.listener(|editor, typed: &String, _, cx| {
                if let Some(bar) = &mut editor.link {
                    bar.typed.clone_from(typed);
                    cx.notify();
                }
            }))
            .on_submit(cx.listener(|editor, typed: &String, window, cx| {
                editor.finish_link(typed, window, cx);
            }))
            .on_cancel(cx.listener(|editor, _: &String, window, cx| {
                editor.leave_link(window, cx);
            }))
            // Tab has nowhere to go from here, and is taken for it to stay.
            .on_command(&["insertTab:", "insertBacktab:"], |_, _, _, _| {});
        if let Some(start) = bar.asks.take() {
            let end = bar.typed.chars().count();
            field = field.editing(start.min(end)..end);
        }
        let contents = style_bar::Contents::Field { symbol: "link" };
        let content = div()
            .id("link-bar")
            .track_focus(&bar.focus)
            .occlude()
            .relative()
            .flex()
            .items_center()
            .w(px(style_bar::WIDTH))
            .h(px(style_bar::HEIGHT))
            .pl(px(style_bar::FIELD_LEFT))
            .pr_3()
            // AppKit has the text above the middle of its field.
            .pt(px(8.))
            // A click beside the field takes the keys from it.
            .on_any_mouse_down(cx.listener(|editor, _, _, cx| {
                cx.stop_propagation();
                if let Some(bar) = &editor.link {
                    bar.asks.set(Some(usize::MAX));
                    cx.notify();
                }
            }))
            .on_mouse_down_out(cx.listener(|editor, _, window, cx| {
                editor.leave_link(window, cx);
            }))
            .child(div().absolute().inset_0().child(style_bar::style_bar(contents)))
            .child(field)
            .into_any_element();
        Some(floating(place, content))
    }

    fn bring_caret_into_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.reveal) {
            return;
        }
        let head = self.document.selection.head;
        let into = self.document.blocks()[head.block].id;
        let is_query = self.embeds.get(&into).is_some_and(|embed| embed.query.is_some());
        if is_query && !self.laid.borrow().contains_key(&into) && !self.reveal_late {
            self.reveal = true;
            self.reveal_late = true;
            return cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        self.reveal_late = false;
        let laid = self.laid.borrow();
        let rows = self.rows.borrow();
        let id = self.document.blocks()[head.block].id;
        let caret = match laid.get(&id) {
            Some(laid) => Bounds::new(laid.point_of(head.at), size(px(1.), laid.line_height)),
            None => {
                // A cell that has only just been gone to is where it was drawn before.
                let cells = self.cells.borrow();
                let cell = self.cell.as_ref().and_then(|cell| cells.get(&(cell.block, cell.row, cell.column)));
                match rows.get(&id).copied().or(cell.map(|cell| cell.bounds)) {
                    Some(row) => row,
                    None => return,
                }
            }
        };
        let view = self.scroll.bounds();
        // Clear of the toolbar, which the page scrolls under.
        let (top, bottom) = (view.top() + px(80.), view.bottom() - px(40.));
        if caret.top() < top {
            self.scroll_by(top - caret.top());
        } else if caret.bottom() > bottom {
            // Of what is higher than the window, the beginning is shown.
            self.scroll_by((bottom - caret.bottom()).max(top - caret.top()));
        }
    }
}

/// Whether what is before `at` is code or an equation, where nothing typed stands for other things.
fn is_source(block: &Block, at: usize) -> bool {
    at.checked_sub(1)
        .and_then(|before| block.text.style_of(before))
        .is_some_and(|(_, style)| style.code || style.math)
}

/// Says why an equation is not shown, and what to run if something is to be installed.
fn notice(id: BlockId, problem: &Problem) -> AnyElement {
    let install = problem.wants_install();
    let button = |name: &'static str, title: &'static str| {
        div()
            .id((name, id.0))
            .flex_none()
            .cursor(CursorStyle::PointingHand)
            .text_color(theme::accent())
            .child(title)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    };
    let command = problem.command().map(|command| {
        let copied = command.clone();
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(theme::inset())
            .child(div().flex_1().min_w_0().font_family(prefs::font(Face::Mono)).child(command))
            .child(button("copy-command", "Copy").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
            }))
    });
    let hint = command.is_some().then_some("Run this in Terminal, then come back to Quire:");
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap_2()
        .text_size(px(12.))
        .text_color(theme::secondary())
        .child(
            div()
                .flex()
                .gap_2()
                .child(theme::symbol(
                    if install { "shippingbox" } else { "exclamationmark.triangle" },
                    px(13.),
                    SystemColor::SecondaryLabel,
                ))
                .child(div().flex_1().min_w_0().child(problem.text())),
        )
        .children(hint)
        .children(command)
        .when(install, |notice| {
            notice.child(
                div()
                    .flex()
                    .gap_4()
                    .child(button("try-again", "Try Again").on_click(|_, _, cx| tex::retry(cx)))
                    .when(*problem == Problem::NoLatex, |row| {
                        row.child(
                            button("get-latex", "Get BasicTeX")
                                .on_click(|_, _, cx| cx.open_url(tex::BASICTEX)),
                        )
                    }),
            )
        })
        .into_any_element()
}

const CALLOUTS: [&str; 12] = [
    "💡", "ℹ️", "✅", "⚠️", "❗️", "❓", "📌", "🔥", "🎯", "⭐️", "📝", "🚧",
];

/// How tall a picture is at most, if no width was chosen for it.
const TALLEST: Pixels = px(400.);

/// A base of every note there is, to be narrowed down.
const ALL_NOTES: &str = "\
filters:
  and:
    - file.ext == \"md\"
views:
  - type: table
    name: Table
    order:
      - file.name";

const LANGUAGES: [&str; 25] = [
    "Plain Text", "Bash", "C", "C++", "CSS", "Diff", "Go", "HTML", "Java", "JavaScript", "JSON",
    "Kotlin", "Markdown", "PHP", "Python", "Ruby", "Rust", "SQL", "Swift", "TOML", "TypeScript",
    "YAML", "Base", "Dataview", "SQL Query",
];

/// Whether a code block says what notes to find, and shows them.
fn is_query(language: &str) -> bool {
    Dialect::of(language).is_some()
}

/// What a menu has to know of a table.
#[derive(Clone, Copy)]
struct TableShape {
    rows: usize,
    columns: usize,
    header_row: bool,
    header_column: bool,
    /// Whether any column was made wider or narrower.
    sized: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TableAct {
    RowAbove,
    RowBelow,
    ColumnBefore,
    ColumnAfter,
    HeaderRow,
    HeaderColumn,
    EvenColumns,
    DeleteRow,
    DeleteColumn,
}

fn cell_menu(table: TableShape, row: usize, column: usize) -> Menu<BlockAct> {
    use TableAct::*;
    let act = BlockAct::Table;
    let tint = |(color, background)| BlockAct::Color(color, background);
    let tints = color_menu();
    let tints = Menu { entries: tints.entries, picks: tints.picks.into_iter().map(|pick| pick.map(tint)).collect() };
    let (one_row, one_column) = (table.rows < 2, table.columns < 2);
    let delete = |title: String, only: bool| {
        let entry = MenuEntry::item(title).symbol("trash");
        if only { entry.disabled() } else { entry }
    };
    Menu::new()
        .then(tints)
        .separator()
        .item("Insert Row Above", "arrow.up.to.line", act(RowAbove))
        .item("Insert Row Below", "arrow.down.to.line", act(RowBelow))
        .item("Insert Column Before", "arrow.left.to.line", act(ColumnBefore))
        .item("Insert Column After", "arrow.right.to.line", act(ColumnAfter))
        .separator()
        .entry(MenuEntry::item("Header Row").checked(table.header_row), act(HeaderRow))
        .entry(MenuEntry::item("Header Column").checked(table.header_column), act(HeaderColumn))
        .when(table.sized, |menu| menu.item("Even Column Widths", "", act(EvenColumns)))
        .separator()
        .entry(delete(format!("Delete Row {}", row + 1), one_row), act(DeleteRow))
        .entry(delete(format!("Delete Column {}", column + 1), one_column), act(DeleteColumn))
}

fn change_table(table: &mut Table, act: TableAct, row: usize, column: usize) {
    let empty = vec![RichText::new(); table.columns()];
    match act {
        TableAct::RowAbove => table.rows.insert(row, empty),
        TableAct::RowBelow => table.rows.insert(row + 1, empty),
        TableAct::ColumnBefore => table.insert_column(column),
        TableAct::ColumnAfter => table.insert_column(column + 1),
        TableAct::HeaderRow => table.header_row = !table.header_row,
        TableAct::HeaderColumn => table.header_column = !table.header_column,
        TableAct::EvenColumns => table.widths.clear(),
        TableAct::DeleteRow if table.rows.len() > 1 => drop(table.rows.remove(row)),
        TableAct::DeleteColumn => table.remove_column(column),
        TableAct::DeleteRow => {}
    }
}

/// Whether something of the `/` menu can be in a cell, which has only text.
fn fits_in_cell(pick: &Pick) -> bool {
    match pick {
        Pick::Kind(BlockKind::Code { .. } | BlockKind::Equation) | Pick::Link | Pick::Color(..) => true,
        Pick::Kind(kind) => Document::fits_in_cell(kind),
        _ => false,
    }
}

fn is_picture(path: &str) -> bool {
    let extension = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "bmp", "tiff", "svg"].contains(&extension.as_str())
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
            out.push_str(text);
            number -= size;
        }
    }
    out
}

/// Whether a group of the list starts with this.
fn starts_group(pick: &Pick) -> bool {
    use BlockKind::{Quote, Table, Todo};
    matches!(pick, Pick::Kind(Todo { .. } | Quote | Table(_)) | Pick::Image | Pick::Subpage)
}

fn color_choices(query: &str) -> Vec<Choice> {
    // Colours would crowd the list, so they wait to be asked for.
    if query.len() < 2 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for color in Color::ALL {
        for background in [false, true] {
            let name = color.label();
            out.push(Choice {
                icon: Icon::Chosen(color_symbol(background).to_owned(), Some(color)),
                title: if background { format!("{name} Background") } else { name.to_owned() }.into(),
                detail: SharedString::default(),
                pick: Pick::Color(Some(color), background),
            });
        }
    }
    out
}

#[derive(Clone, PartialEq)]
enum BlockAct {
    Delete,
    Duplicate,
    Copy,
    Cut,
    Paste,
    Up,
    Down,
    Bookmark,
    /// Puts a copy of a picture somewhere else.
    SavePicture,
    /// About the word that was clicked.
    Mend(Mend),
    /// About the link that was clicked.
    Link(LinkAct),
    /// About the table that a cell is of.
    Table(TableAct),
    /// How wide a picture is, as a share of the page, or as wide as it is by itself.
    Width(Option<f32>),
    Turn(BlockKind),
    Color(Option<Color>, bool),
}

#[derive(Clone, Copy, PartialEq)]
enum LinkAct {
    Open,
    Change,
    Copy,
    Remove,
}

/// Whether a link leads to a page, be it one that is yet to be made.
fn is_mention(link: &str) -> bool {
    ["page:", "wiki:"].iter().any(|kind| link.starts_with(kind))
}

/// What there is to do about a link.
fn link_menu(link: &str) -> Menu<BlockAct> {
    let act = BlockAct::Link;
    let mention = is_mention(link);
    let dated = link.starts_with("date:");
    Menu::new()
        .when(!dated, |menu| {
            let open = if mention { "Open Page" } else { "Open Link" };
            menu.item(open, "arrow.up.right", act(LinkAct::Open)).item(
                "Change Link…",
                "pencil",
                act(LinkAct::Change),
            )
        })
        .when(!dated && !mention, |menu| menu.item("Copy Link", "link", act(LinkAct::Copy)))
        .item("Remove Link", "xmark", act(LinkAct::Remove))
        .separator()
}

/// A letter, or one on a patch of colour, as the bar over a selection has them.
fn color_symbol(background: bool) -> &'static str {
    if background { "a.square.fill" } else { "character" }
}

/// Text and background colours; the flag says which.
fn color_menu() -> Menu<(Option<Color>, bool)> {
    Menu::new()
        .submenu("Text Colour", color_symbol(false), colors(None, |color| (color, false)))
        .submenu("Background", color_symbol(true), colors(None, |color| (color, true)))
}

fn edit_menu() -> Menu<BlockAct> {
    Menu::new()
        .item("Cut", "scissors", BlockAct::Cut)
        .item("Copy", "doc.on.doc", BlockAct::Copy)
        .item("Paste", "doc.on.clipboard", BlockAct::Paste)
        .separator()
}

fn block_menu(block: Option<&Block>) -> Menu<BlockAct> {
    let kinds = choices().into_iter().fold(Menu::new(), |menu, choice| match choice.pick {
        Pick::Kind(kind) if kind.has_text() => {
            let symbol = match choice.icon {
                Icon::Symbol(symbol) => symbol,
                _ => "textformat.size",
            };
            menu.item(choice.title.to_string(), symbol, BlockAct::Turn(kind))
        }
        _ => menu,
    });
    let mut menu = Menu::new().submenu("Turn Into", "arrow.triangle.2.circlepath", kinds);
    let tints = color_menu();
    menu.entries.extend(tints.entries);
    let tint = |(color, background)| BlockAct::Color(color, background);
    menu.picks.extend(tints.picks.into_iter().map(|pick| pick.map(tint)));
    if let Some(Block {
        kind: BlockKind::Image { source, width },
        ..
    }) = block
    {
        let own = MenuEntry::item("Automatic").checked(width.is_none());
        let sizes = Menu::new().entry(own, BlockAct::Width(None)).separator();
        let sizes = sizes.each([25, 50, 75, 100], |menu, percent| {
            let share = percent as f32 / 100.;
            let on = width.is_some_and(|width| (width - share).abs() < 0.01);
            let entry = MenuEntry::item(format!("{percent}%")).checked(on);
            menu.entry(entry, BlockAct::Width(Some(share)))
        });
        menu = menu.submenu("Width", "arrow.left.and.right", sizes);
        if !is_web(source) {
            menu = menu.item("Save Image As…", "square.and.arrow.down", BlockAct::SavePicture);
        }
    }
    if block.is_some_and(|block| block.kind == BlockKind::Paragraph && web_link(block).is_some()) {
        menu = menu.item("Show as Bookmark", "bookmark", BlockAct::Bookmark);
    }
    menu.separator()
        .item("Duplicate", "plus.square.on.square", BlockAct::Duplicate)
        .item("Move Up", "arrow.up", BlockAct::Up)
        .item("Move Down", "arrow.down", BlockAct::Down)
        .separator()
        .item("Delete", "trash", BlockAct::Delete)
}

/// Whether the text of such a block is one to check the spelling of.
fn is_prose(kind: &BlockKind) -> bool {
    use BlockKind::{Bookmark, Code, Database, Equation, File, Page, Table};
    !matches!(
        kind,
        Code { .. } | Equation | File { .. } | Bookmark { .. } | Page { .. } | Database { .. } | Table(_)
    )
}

fn is_web(address: &str) -> bool {
    address.starts_with("https://") || address.starts_with("http://")
}

/// The first web address a block links to, or is.
fn web_link(block: &Block) -> Option<String> {
    let own = block.text.as_str().trim();
    let linked = block
        .text
        .runs()
        .iter()
        .find_map(|run| run.style.link.clone().filter(|link| is_web(link)));
    linked.or_else(|| (is_web(own) && !own.contains(char::is_whitespace)).then(|| own.to_owned()))
}

/// The look shared by everything that floats over a page.
/// What comes up over the page, rounded and shaded as the system's menus are.
pub fn panel() -> gpui::Div {
    let shade = |y: f32, blur: f32, dark: f32| gpui::BoxShadow {
        color: gpui::black().opacity(dark),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    div()
        .occlude()
        .p(px(5.))
        .rounded(px(13.))
        .bg(theme::raised())
        .border_1()
        .border_color(theme::separator())
        .shadow(vec![shade(8., 28., 0.2), shade(1., 3., 0.1)])
        .text_size(px(13.))
        .text_color(theme::label())
}

pub fn floating(place: Point<Pixels>, content: AnyElement) -> AnyElement {
    gpui::deferred(
        gpui::anchored()
            .position(place)
            .snap_to_window_with_margin(px(8.))
            .child(content),
    )
    .with_priority(1)
    .into_any_element()
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.block().text.as_str();
        let bytes = from_utf16(text, range.start)..from_utf16(text, range.end);
        *actual = Some(to_utf16(text, bytes.start)..to_utf16(text, bytes.end));
        text.get(bytes).map(str::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        // An input method sees one block at a time, the one with the caret.
        let selection = self.document.selection;
        let head = selection.head;
        let anchor = if selection.anchor.block == head.block {
            selection.anchor.at
        } else {
            head.at
        };
        let text = self.block().text.as_str();
        Some(UTF16Selection {
            range: to_utf16(text, anchor.min(head.at))..to_utf16(text, anchor.max(head.at)),
            reversed: head.at < anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let text = self.block().text.as_str();
        let marked = self.marked.as_ref()?;
        Some(to_utf16(text, marked.start)..to_utf16(text, marked.end))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goal = None;
        let text = self.block().text.as_str();
        let range = range
            .map(|range| from_utf16(text, range.start)..from_utf16(text, range.end))
            .or(self.marked.take());
        match range {
            Some(range) => self.document.replace(range, new),
            None => self.document.insert(new),
        }
        if self.popup.is_some() {
            self.narrow(cx);
        } else {
            self.open_popup(new);
        }
        self.close_link(new, cx);
        self.touched(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = self.document.selection;
        if selection.start().block != selection.end().block {
            self.document.erase(Unit::Character, false);
        }
        let selection = self.document.selection;
        let text = self.block().text.as_str();
        let range = range
            .map(|range| from_utf16(text, range.start)..from_utf16(text, range.end))
            .or(self.marked.clone())
            .unwrap_or(selection.start().at..selection.end().at);
        let start = range.start;
        self.document.replace(range, new);
        self.marked = (!new.is_empty()).then(|| start..start + new.len());
        if let Some(selected) = selected {
            let block = self.document.selection.head.block;
            let anchor = start + from_utf16(new, selected.start);
            let head = start + from_utf16(new, selected.end);
            self.document.place(Pos::new(block, anchor), false);
            self.document.place(Pos::new(block, head), true);
        }
        self.touched(cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let block = self.block();
        let laid = self.laid.borrow();
        let laid = laid.get(&block.id)?;
        let origin = laid.point_of(from_utf16(block.text.as_str(), range.start));
        Some(Bounds::new(origin, size(px(1.), laid.line_height)))
    }

    fn character_index_for_point(
        &mut self,
        place: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let block = self.block();
        let laid = self.laid.borrow();
        let at = laid.get(&block.id)?.offset_at(place);
        Some(to_utf16(block.text.as_str(), at))
    }
}

macro_rules! actions_on {
    ($element:expr, $cx:expr, $($action:ident => $act:expr),* $(,)?) => {
        $element$(.on_action($cx.listener(|editor: &mut Editor, _: &$action, window, cx| {
            // Keys pressed in a field on the page are not for the page itself.
            if !editor.focus.is_focused(window) {
                return cx.propagate();
            }
            let act: fn(&mut Editor, &mut Context<Editor>) = $act;
            act(editor, cx);
        })))*
    };
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scale = window.scale_factor();
        self.embed(window, cx);
        self.bring_caret_into_view(window, cx);
        // Something else has the keys now. AppKit has to know while the field is still there.
        if self.link.as_ref().is_some_and(|bar| !bar.focus.is_focused(window)) {
            self.link = None;
            focus_gpui(window);
        }
        let focused = self.focus.is_focused(window);
        self.show_marks(focused, window, cx);
        let shown = visible(self.whole().blocks());
        let count = self.whole().blocks().len();
        // Blocks that are gone must not catch clicks where they used to be.
        let live: std::collections::HashSet<BlockId> = self
            .document
            .blocks()
            .iter()
            .zip(&shown)
            .filter_map(|(block, shown)| shown.then_some(block.id))
            .chain(self.cell.is_some().then(|| self.block().id))
            .collect();
        self.laid.borrow_mut().retain(|id, _| live.contains(id));
        self.rows.borrow_mut().retain(|id, _| live.contains(id));
        let rows = self.draw(0..count, 0, &shown, focused, cx);
        let popup = self.draw_popup(window, cx);
        let bar = self.draw_link(cx).or_else(|| self.draw_bar(focused, cx));
        let math = self.draw_math(focused, cx);
        let entity = cx.entity();
        let focus = self.focus.clone();
        let heading = |level| BlockKind::Heading {
            level,
            toggle: None,
        };
        let page = div()
            .id("editor")
            .relative()
            .key_context("Editor")
            .track_focus(&self.focus)
            .w_full()
            .min_h(px(320.))
            .flex_1()
            .pb(px(160.))
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            // A quick click can be over before there is anything to follow the pointer.
            .on_mouse_up(MouseButton::Left, cx.listener(|editor, _, window, cx| editor.released(window, cx)))
            .on_drop(cx.listener(|editor, paths: &ExternalPaths, _, cx| {
                editor.add_files(paths.paths().to_vec(), cx);
            }))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(|editor, _: &AddLink, window, cx| {
                if editor.focus.is_focused(window) {
                    editor.open_link(window, cx);
                }
            }))
            // Before a table hears of it, whose menu asks for this.
            .capture_any_mouse_down(cx.listener(|editor, event: &MouseDownEvent, _, _| {
                if event.button == MouseButton::Right {
                    editor.misspelt = editor.misspelt_under(event.position);
                    editor.in_cell = false;
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|editor, event: &MouseDownEvent, window, cx| {
                    if editor.in_cell {
                        return;
                    }
                    window.focus(&editor.focus, cx);
                    editor.leave_cell();
                    let pos = editor.pos_at(event.position);
                    let selection = editor.document.selection;
                    let within = match editor.document.picked() {
                        Some(picked) => picked.contains(&pos.block),
                        None => !selection.is_caret() && selection.start() <= pos && pos <= selection.end(),
                    };
                    if !within {
                        let block = &editor.document.blocks()[pos.block];
                        let in_text = editor
                            .laid
                            .borrow()
                            .get(&block.id)
                            .is_some_and(|laid| laid.bounds.contains(&event.position));
                        if matches!(block.kind, BlockKind::Image { .. }) && !in_text {
                            editor.document.pick(pos.block, pos.block);
                        } else {
                            editor.document.place(pos, false);
                        }
                    }
                    editor.leave_popup();
                    editor.linked = editor.link_under(event.position);
                    let word = editor.misspelt.as_ref().filter(|found| found.cell.is_none());
                    // It shows what the corrections are for, as elsewhere on the Mac.
                    if let Some(word) = word.map(|found| found.word.clone()) {
                        editor.document.place(Pos::new(pos.block, word.start), false);
                        editor.document.place(Pos::new(pos.block, word.end), true);
                    }
                    cx.notify();
                }),
            )
            .on_action(cx.listener(move |editor, _: &Heading1, window, cx| {
                if editor.focus.is_focused(window) {
                    editor.turn(heading(1), cx);
                }
            }))
            .on_action(cx.listener(move |editor, _: &Heading2, window, cx| {
                if editor.focus.is_focused(window) {
                    editor.turn(heading(2), cx);
                }
            }))
            .on_action(cx.listener(move |editor, _: &Heading3, window, cx| {
                if editor.focus.is_focused(window) {
                    editor.turn(heading(3), cx);
                }
            }));
        let page = actions_on!(page, cx,
            Left => |e, cx| e.go(Unit::Character, false, false, cx),
            Right => |e, cx| e.go(Unit::Character, true, false, cx),
            SelectLeft => |e, cx| e.go(Unit::Character, false, true, cx),
            SelectRight => |e, cx| e.go(Unit::Character, true, true, cx),
            WordLeft => |e, cx| e.go(Unit::Word, false, false, cx),
            WordRight => |e, cx| e.go(Unit::Word, true, false, cx),
            SelectWordLeft => |e, cx| e.go(Unit::Word, false, true, cx),
            SelectWordRight => |e, cx| e.go(Unit::Word, true, true, cx),
            LineStart => |e, cx| e.go_in_row(false, false, cx),
            LineEnd => |e, cx| e.go_in_row(true, false, cx),
            SelectLineStart => |e, cx| e.go_in_row(false, true, cx),
            SelectLineEnd => |e, cx| e.go_in_row(true, true, cx),
            Up => |e, cx| e.vertical(false, false, cx),
            Down => |e, cx| e.vertical(true, false, cx),
            SelectUp => |e, cx| e.vertical(false, true, cx),
            SelectDown => |e, cx| e.vertical(true, true, cx),
            PageStart => |e, cx| e.page_edge(false, false, cx),
            PageEnd => |e, cx| e.page_edge(true, false, cx),
            SelectPageStart => |e, cx| e.page_edge(false, true, cx),
            SelectPageEnd => |e, cx| e.page_edge(true, true, cx),
            Backspace => |e, cx| e.erase(Unit::Character, false, cx),
            Delete => |e, cx| e.erase(Unit::Character, true, cx),
            DeleteWord => |e, cx| e.erase(Unit::Word, false, cx),
            DeleteToStart => |e, cx| e.erase_to_row_start(cx),
        );
        let page = actions_on!(page, cx,
            SoftEnter => |e, cx| { e.document.break_line(); e.touched(cx) },
            Tab => |e, cx| e.tab(true, cx),
            BackTab => |e, cx| e.tab(false, cx),
            Escape => |e, cx| e.escape(cx),
            SelectAll => |e, cx| { e.document.select_all(); cx.notify() },
            Copy => |e, cx| e.copy(cx),
            Cut => |e, cx| e.cut(cx),
            Paste => |e, cx| e.paste(false, cx),
            PastePlain => |e, cx| e.paste(true, cx),
            Undo => |e, cx| {
                // With nothing more to undo in a cell, it goes on with the page.
                if !e.document.undo() && e.leave_cell() {
                    e.document.undo();
                }
                e.touched(cx)
            },
            Redo => |e, cx| { e.document.redo(); e.touched(cx) },
            ToggleDone => |e, cx| e.toggle_done(cx),
            Bold => |e, cx| e.style(|s| &mut s.bold, cx),
            Italic => |e, cx| e.style(|s| &mut s.italic, cx),
            Underline => |e, cx| e.style(|s| &mut s.underline, cx),
            Strikethrough => |e, cx| e.style(|s| &mut s.strike, cx),
            InlineCode => |e, cx| e.style(|s| &mut s.code, cx),
            InlineEquation => |e, cx| e.style(|s| &mut s.math, cx),
            PlainText => |e, cx| { e.document.turn_into(BlockKind::Paragraph); e.touched(cx) },
            TodoList => |e, cx| e.turn(BlockKind::Todo { checked: false }, cx),
            BulletList => |e, cx| e.turn(BlockKind::Bullet, cx),
            NumberedList => |e, cx| e.turn(BlockKind::Numbered, cx),
            ToggleList => |e, cx| e.turn(BlockKind::Toggle { open: true }, cx),
            QuoteBlock => |e, cx| e.turn(BlockKind::Quote, cx),
            CalloutBlock => |e, cx| e.turn(BlockKind::Callout { icon: "💡".into() }, cx),
            CodeBlock => |e, cx| e.turn(BlockKind::Code { language: String::new() }, cx),
            MoveUp => |e, cx| { e.document.move_blocks(false); e.touched(cx) },
            MoveDown => |e, cx| { e.document.move_blocks(true); e.touched(cx) },
            Duplicate => |e, cx| { e.document.duplicate(); e.touched(cx) },
        );
        let find = self.draw_find(cx);
        let menus = cx.entity();
        let page = page
            .children(rows)
            .children(popup)
            .children(bar)
            .children(math)
            .children(find)
            .children(self.draw_band())
            .when(self.selecting, |page| page.child(follow(cx, Self::mouse_move, Self::released)))
            .when(self.resizing.is_some(), |page| {
                page.child(follow(cx, Self::resize_moved, Self::resize_done))
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        let handler = ElementInputHandler::new(bounds, entity);
                        window.handle_input(&focus, handler, cx);
                    },
                )
                .absolute()
                .inset_0(),
            );
        menu_on(
            "page-menu",
            page,
            move |cx| {
                let editor = menus.read(cx);
                editor.words_menu().then(edit_menu()).then(block_menu(Some(editor.block())))
            },
            cx.listener(|editor, act: &BlockAct, window, cx| match act {
                BlockAct::Link(act) => editor.act_on_link(*act, window, cx),
                act => editor.act(act.clone(), cx),
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_rows_pick_what_they_say() {
        fn titles(entries: &[MenuEntry], out: &mut Vec<Option<String>>) {
            for entry in entries {
                match entry {
                    MenuEntry::Item { title, submenu, .. } => {
                        out.push(submenu.is_empty().then(|| title.clone()));
                        titles(submenu, out);
                    }
                    _ => out.push(None),
                }
            }
        }
        let menu = block_menu(Some(&Block::paragraph("two")));
        let mut rows = Vec::new();
        titles(&menu.entries, &mut rows);
        assert_eq!(rows.len(), menu.picks.len());
        for (row, pick) in rows.iter().zip(&menu.picks) {
            assert_eq!(row.is_some(), pick.is_some(), "{row:?}");
        }
        let picked = |title: &str| {
            let at = rows.iter().position(|row| row.as_deref() == Some(title));
            menu.picks[at.unwrap()].clone().unwrap()
        };
        assert!(matches!(
            picked("Heading 1"),
            BlockAct::Turn(BlockKind::Heading { level: 1, .. })
        ));
        assert!(matches!(picked("Duplicate"), BlockAct::Duplicate));
        assert!(matches!(picked("Move Up"), BlockAct::Up));
        assert!(matches!(picked("Delete"), BlockAct::Delete));
    }

    #[test]
    fn list_numbers() {
        assert_eq!([letters(1), letters(26), letters(27)], ["a", "z", "aa"]);
        assert_eq!([roman(4), roman(9), roman(1994)], ["iv", "ix", "mcmxciv"]);
    }

    #[test]
    fn matching_prefers_whole_words() {
        assert_eq!(matches("Heading 1", "head"), Some(0));
        assert_eq!(matches("Heading 1", "h1"), Some(1000));
        assert_eq!(matches("Heading 1", "xyz"), None);
    }
}
