//! The sidebar of the Settings window, with a field to find settings by, as in System Settings.
//!
//! NativeGPUI brings the sidebar itself. Its rows have one line and a plain icon, so a table of our own
//! goes in their place.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use block2::RcBlock;
use gpui::{App, AsyncWindowContext, Window};
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityStaticTextRole, NSAppearance, NSAppearanceCustomization,
    NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSBackgroundStyle, NSBezierPath, NSColor,
    NSControl, NSControlSize, NSControlTextEditingDelegate, NSScrollView, NSSearchField,
    NSSearchFieldDelegate, NSSplitViewController, NSSplitViewItemAccessoryViewController,
    NSStringDrawing, NSTableCellView, NSTableColumn, NSTableRowView, NSTableView,
    NSTableViewColumnAutoresizingStyle, NSTableViewDataSource, NSTableViewDelegate,
    NSTableViewStyle, NSTextFieldDelegate, NSTextView, NSView, NSWindow,
};
use objc2_foundation::{
    NSArray, NSIndexSet, NSInteger, NSNotification, NSPoint, NSRect, NSString, ns_string,
};
use quire_core::Color;

use crate::ink::{Icon, Icons, attributes, rect};
use crate::{theme, tiles};

pub const WIDTH: f64 = 215.;
/// Around the field.
const ABOVE: f64 = 0.;
const BELOW: f64 = 10.;
const SIDE: f64 = 10.;
/// How high a row is, and one that says which page it is on as well.
const ROW: f64 = 32.;
const TALL: f64 = 44.;
/// The square behind a symbol.
const SQUARE: f64 = 20.;
const CORNER: f64 = 5.;
const GAP: f64 = 7.;
/// What the arrow at the end of what was found takes.
const ARROW: f64 = 12.;

/// A page of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pane {
    General,
    Sidebar,
    Fonts,
    Colors,
    Permissions,
    About,
}

impl Pane {
    /// In the order of the sidebar.
    const ALL: [Self; 6] = [
        Self::General,
        Self::Sidebar,
        Self::Fonts,
        Self::Colors,
        Self::Permissions,
        Self::About,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Sidebar => "Sidebar",
            Self::Fonts => "Fonts",
            Self::Colors => "Colours",
            Self::Permissions => "Permissions",
            Self::About => "About",
        }
    }

    fn symbol(self) -> &'static str {
        match self {
            Self::General => "gear",
            Self::Sidebar => "sidebar.left",
            Self::Fonts => "textformat",
            Self::Colors => "paintpalette.fill",
            Self::Permissions => "hand.raised.fill",
            Self::About => "info",
        }
    }

    fn color(self) -> Color {
        match self {
            Self::General => Color::Gray,
            Self::Sidebar => Color::Blue,
            Self::Fonts => Color::Blue,
            Self::Colors => Color::Green,
            Self::Permissions => Color::Red,
            Self::About => Color::Gray,
        }
    }

    /// What else one may look for it by.
    fn words(self) -> &'static str {
        match self {
            Self::General => "",
            Self::Sidebar => "",
            Self::Fonts => "typeface text",
            Self::Colors => "colors",
            Self::Permissions => "allow privacy access",
            Self::About => "version quire",
        }
    }
}

/// What can be set, or read, on a page.
struct Setting {
    pane: Pane,
    title: &'static str,
    /// What else one may look for it by, also as Americans spell it.
    words: &'static str,
}

const fn setting(pane: Pane, title: &'static str, words: &'static str) -> Setting {
    Setting { pane, title, words }
}

/// Those of a page are in the order of its rows, which is how the row is known that was looked for.
const SETTINGS: [Setting; 28] = [
    setting(
        Pane::General,
        "Look",
        "appearance light dark mode theme system",
    ),
    setting(Pane::General, "Icon of New Pages", "emoji symbol default"),
    setting(Pane::General, "Icon of New Database Entries", "emoji symbol default rows pages"),
    setting(
        Pane::General,
        "Check Spelling",
        "spellcheck writing typing errors mistakes misspelled dictionary",
    ),
    setting(
        Pane::General,
        "Check for Updates",
        "new release upgrade latest",
    ),
    setting(Pane::General, "Check Automatically", "updates upgrade"),
    setting(
        Pane::General,
        "Check When Opened",
        "updates upgrade launch start opening",
    ),
    setting(
        Pane::General,
        "Install Automatically",
        "updates upgrade download",
    ),
    setting(
        Pane::Sidebar,
        "Calendar and Tasks",
        "large big buttons tiles",
    ),
    setting(
        Pane::Sidebar,
        "Favourites",
        "large big buttons tiles favorites",
    ),
    setting(
        Pane::Sidebar,
        "Numbers on Buttons",
        "large big tiles counts badges",
    ),
    setting(Pane::Fonts, "System Font", "typeface sans san francisco"),
    setting(Pane::Fonts, "Serif Font", "typeface new york"),
    setting(
        Pane::Fonts,
        "Mono Font",
        "typeface monospace monospaced code menlo",
    ),
    setting(
        Pane::Colors,
        "Text and Tag Colours",
        "colors backgrounds icons reset light dark mode grey gray brown orange yellow green blue purple pink red",
    ),
    setting(Pane::Colors, "Inline Code", "color text red"),
    setting(Pane::Colors, "Inline Code Background", "color fill none"),
    setting(Pane::Colors, "Kitty Themes", "color scheme import terminal conf"),
    setting(
        Pane::Permissions,
        "Notifications",
        "reminders alerts remind",
    ),
    setting(Pane::Permissions, "Calendars", "apple calendar events"),
    setting(Pane::About, "ben", "made by maker author developer credits website shoze"),
    setting(Pane::About, "GPUI", "made with github zed open source"),
    setting(Pane::About, "NativeGPUI", "made with github open source"),
    setting(
        Pane::About,
        "Sparkle",
        "made with github open source updates",
    ),
    setting(Pane::About, "Alex", TESTER),
    setting(Pane::About, "Ben", TESTER),
    setting(Pane::About, "Laura", TESTER),
    setting(Pane::About, "Luiggi", TESTER),
];
const TESTER: &str = "early beta testers thanks credits website";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Page(Pane),
    /// The index of a setting.
    Found(usize),
    /// Says that there is nothing to be found.
    Nothing,
}

impl Row {
    fn height(self) -> f64 {
        match self {
            Self::Found(_) => TALL,
            Self::Page(_) | Self::Nothing => ROW,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Page(pane) => pane.title(),
            Self::Found(index) => SETTINGS[index].title,
            Self::Nothing => "No Results",
        }
    }

    /// Where it leads to: a page, and which of its rows.
    fn goal(self) -> Option<(Pane, Option<usize>)> {
        match self {
            Self::Page(pane) => Some((pane, None)),
            Self::Found(index) => {
                let pane = SETTINGS[index].pane;
                let before = SETTINGS[..index].iter().filter(|other| other.pane == pane);
                Some((pane, Some(before.count())))
            }
            Self::Nothing => None,
        }
    }
}

/// What the sidebar shows for what was typed: all pages for nothing. Else those come first that have it
/// in their name, pages before settings.
fn find(typed: &str) -> Vec<Row> {
    fn words(text: &str) -> Vec<String> {
        let words = text.split(|letter: char| !letter.is_alphanumeric());
        words
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    }
    let sought = words(typed);
    if typed.trim().is_empty() {
        return Pane::ALL.map(Row::Page).into();
    }
    let has = |texts: &[&str]| {
        let there: Vec<String> = texts.iter().flat_map(|text| words(text)).collect();
        !sought.is_empty()
            && sought
                .iter()
                .all(|word| there.iter().any(|other| other.starts_with(word)))
    };
    let pages = Pane::ALL
        .into_iter()
        .filter(|pane| has(&[pane.title(), pane.words()]))
        .map(Row::Page);
    let (named, others): (Vec<usize>, Vec<usize>) =
        (0..SETTINGS.len()).partition(|index| has(&[SETTINGS[*index].title]));
    let others = others.into_iter().filter(|index| {
        let Setting { pane, title, words } = SETTINGS[*index];
        has(&[title, words, pane.title()])
    });
    let mut rows: Vec<Row> = pages
        .chain(named.into_iter().chain(others).map(Row::Found))
        .collect();
    if rows.is_empty() {
        rows.push(Row::Nothing);
    }
    rows
}

/// The row an arrow leads to. It stops at the ends.
fn step(from: Option<usize>, count: usize, down: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (from, down) {
        (None, _) => 0,
        (Some(from), true) => (from + 1).min(last),
        (Some(from), false) => from.saturating_sub(1),
    })
}

#[derive(Clone, Copy, Debug)]
pub enum SidebarEvent {
    /// A page is to be shown, and which of its rows was looked for.
    Show(Pane, Option<usize>),
    /// The field has been left.
    Left,
}

type Tell = Rc<dyn Fn(SidebarEvent, &mut Window, &mut App)>;

pub struct SettingsSidebar(Retained<Finder>);

impl Drop for SettingsSidebar {
    fn drop(&mut self) {
        // The window may draw once more after its view is gone.
        if let Some(Parts { field, table }) = self.0.ivars().parts.get() {
            unsafe {
                field.setDelegate(None);
                field.setTarget(None);
                table.setDataSource(None);
                table.setDelegate(None);
            }
        }
    }
}

impl SettingsSidebar {
    /// Fills the sidebar that NativeGPUI has made in this window.
    pub fn install(
        host: &NSWindow,
        pane: Pane,
        window: &Window,
        cx: &App,
        tell: impl Fn(SidebarEvent, &mut Window, &mut App) + 'static,
    ) -> Option<Self> {
        let finder = Finder::new(host.mtm(), pane, (window.to_async(cx), Rc::new(tell)));
        finder.settle(host)?;
        Some(Self(finder))
    }

    /// Has it say which page is shown. What was looked for goes on to be there if it leads to it.
    pub fn show(&self, pane: Pane) {
        self.0.ivars().pane.set(pane);
        let leads = self
            .0
            .chosen()
            .and_then(Row::goal)
            .is_some_and(|(to, _)| to == pane);
        if !leads {
            self.0.clear();
        }
    }

    /// Goes one row up or down.
    pub fn walk(&self, down: bool) {
        self.0.walk(down);
    }

    /// Has the field take the keys.
    pub fn search(&self) {
        if let Some(parts) = self.0.ivars().parts.get() {
            unsafe { parts.field.selectText(None) };
        }
    }

    /// The window has come to the front, or left it.
    pub fn refresh(&self) {
        self.0.refresh();
    }
}

struct Parts {
    field: Retained<NSSearchField>,
    table: Retained<NSTableView>,
}

struct Ivars {
    parts: OnceCell<Parts>,
    rows: RefCell<Vec<Row>>,
    /// The one that is shown.
    pane: Cell<Pane>,
    /// While it is not the person who picks a row.
    quiet: Cell<bool>,
    icons: Icons,
    tell: (AsyncWindowContext, Tell),
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireSettingsFinder"]
    #[ivars = Ivars]
    struct Finder;

    impl Finder {
        /// The field was emptied with its button.
        #[unsafe(method(quireSearch:))]
        fn searched(&self, _: &NSSearchField) {
            self.look();
        }
    }

    unsafe impl NSObjectProtocol for Finder {}

    unsafe impl NSControlTextEditingDelegate for Finder {
        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, _: &NSNotification) {
            self.look();
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _: &NSControl, _: &NSTextView, command: Sel) -> bool {
            self.command(command)
        }
    }

    unsafe impl NSTextFieldDelegate for Finder {}

    unsafe impl NSSearchFieldDelegate for Finder {}

    unsafe impl NSTableViewDataSource for Finder {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn count(&self, _: &NSTableView) -> NSInteger {
            self.ivars().rows.borrow().len() as NSInteger
        }
    }

    unsafe impl NSTableViewDelegate for Finder {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view(
            &self,
            _: &NSTableView,
            _: Option<&NSTableColumn>,
            index: NSInteger,
        ) -> Option<Retained<NSView>> {
            let entry = self.row(index).map(|row| Entry::new(self, row));
            entry.map(|entry| Retained::into_super(Retained::into_super(entry)))
        }

        #[unsafe(method_id(tableView:rowViewForRow:))]
        fn row_view(&self, _: &NSTableView, _: NSInteger) -> Option<Retained<NSTableRowView>> {
            let view = Line::alloc(self.mtm()).set_ivars(());
            let view: Retained<Line> = unsafe { msg_send![super(view), initWithFrame: NSRect::ZERO] };
            Some(Retained::into_super(view))
        }

        #[unsafe(method(tableView:heightOfRow:))]
        fn height(&self, _: &NSTableView, index: NSInteger) -> f64 {
            self.row(index).map_or(ROW, Row::height)
        }

        #[unsafe(method(tableView:shouldSelectRow:))]
        fn may_select(&self, _: &NSTableView, index: NSInteger) -> bool {
            self.row(index).is_some_and(|row| row != Row::Nothing)
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selected(&self, _: &NSNotification) {
            if self.ivars().quiet.get() {
                return;
            }
            if let Some((pane, place)) = self.chosen().and_then(Row::goal) {
                self.ivars().pane.set(pane);
                self.tell(SidebarEvent::Show(pane, place));
            }
        }
    }
);

impl Finder {
    fn new(main: MainThreadMarker, pane: Pane, tell: (AsyncWindowContext, Tell)) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Ivars {
            parts: OnceCell::new(),
            rows: RefCell::new(find("")),
            pane: Cell::new(pane),
            quiet: Cell::new(false),
            icons: Icons::default(),
            tell,
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };

        let field = NSSearchField::new(main);
        field.setPlaceholderString(Some(ns_string!("Search Settings")));
        field.setControlSize(NSControlSize::Large);
        let table = NSTableView::new(main);
        let column = NSTableColumn::initWithIdentifier(
            NSTableColumn::alloc(main),
            ns_string!("QuireSettings"),
        );
        table.addTableColumn(&column);
        table.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::LastColumnOnlyAutoresizingStyle,
        );
        table.setHeaderView(None);
        table.setStyle(NSTableViewStyle::SourceList);
        table.setBackgroundColor(&NSColor::clearColor());
        table.setAllowsEmptySelection(true);
        // The keys stay with the page, or with the field.
        table.setRefusesFirstResponder(true);
        table.setAccessibilityLabel(Some(ns_string!("Settings")));
        // SAFETY: The method takes the field, and all of them only point back weakly.
        unsafe {
            field.setDelegate(Some(ProtocolObject::from_ref(&*this)));
            field.setTarget(Some(this.as_ref()));
            field.setAction(Some(sel!(quireSearch:)));
            table.setDataSource(Some(ProtocolObject::from_ref(&*this)));
            table.setDelegate(Some(ProtocolObject::from_ref(&*this)));
        }
        this.ivars().parts.set(Parts { field, table }).ok();
        this
    }

    /// Goes where the rows of NativeGPUI are, with the field above, under which they scroll.
    fn settle(&self, window: &NSWindow) -> Option<()> {
        let Parts { field, table } = self.ivars().parts.get()?;
        let split = window
            .contentViewController()?
            .downcast::<NSSplitViewController>()
            .ok()?;
        let item = split.splitViewItems().firstObject()?;
        let scroll = item
            .viewController(self.mtm())
            .view()
            .downcast::<NSScrollView>()
            .ok()?;
        scroll.setDocumentView(Some(table));
        let top = NSSplitViewItemAccessoryViewController::new(self.mtm());
        top.setAutomaticallyAppliesContentInsets(false);
        top.setView(&framed(field));
        soften(&top);
        item.addTopAlignedAccessoryViewController(&top);
        // There is no button that would bring it back.
        item.setCanCollapse(false);
        item.setMaximumThickness(WIDTH);
        table.reloadData();
        // Only then does it know how much of it the field covers.
        split.view().layoutSubtreeIfNeeded();
        table.sizeLastColumnToFit();
        self.point();
        Some(())
    }

    fn row(&self, index: NSInteger) -> Option<Row> {
        self.ivars()
            .rows
            .borrow()
            .get(usize::try_from(index).ok()?)
            .copied()
    }

    fn chosen(&self) -> Option<Row> {
        self.row(self.ivars().parts.get()?.table.selectedRow())
    }

    fn typed(&self) -> String {
        let field = self
            .ivars()
            .parts
            .get()
            .map(|parts| parts.field.stringValue().to_string());
        field.unwrap_or_default()
    }

    /// Shows what there is for what was typed.
    fn look(&self) {
        let rows = find(&self.typed());
        if *self.ivars().rows.borrow() == rows {
            return;
        }
        let all = rows == find("");
        self.ivars().rows.replace(rows);
        if let Some(parts) = self.ivars().parts.get() {
            self.quietly(|| {
                parts.table.reloadData();
                unsafe { parts.table.deselectAll(None) };
            });
            // It may have been further down among other rows.
            parts.table.layoutSubtreeIfNeeded();
            reveal(&parts.table, 0);
        }
        if all {
            self.point();
            // The row that was looked for need not stand out any more.
            self.tell(SidebarEvent::Show(self.ivars().pane.get(), None));
        }
    }

    fn clear(&self) {
        if let Some(parts) = self.ivars().parts.get() {
            parts.field.setStringValue(&NSString::new());
        }
        self.look();
        self.point();
    }

    /// Marks the page that is shown.
    fn point(&self) {
        let shown = Row::Page(self.ivars().pane.get());
        let at = self
            .ivars()
            .rows
            .borrow()
            .iter()
            .position(|row| *row == shown);
        self.quietly(|| self.choose(at));
    }

    fn quietly(&self, act: impl FnOnce()) {
        let before = self.ivars().quiet.replace(true);
        act();
        self.ivars().quiet.set(before);
    }

    fn choose(&self, index: Option<usize>) {
        if let (Some(parts), Some(index)) = (self.ivars().parts.get(), index) {
            let rows = NSIndexSet::indexSetWithIndex(index);
            parts
                .table
                .selectRowIndexes_byExtendingSelection(&rows, false);
            reveal(&parts.table, index);
        }
    }

    fn walk(&self, down: bool) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        let from = usize::try_from(parts.table.selectedRow()).ok();
        let rows = self.ivars().rows.borrow().clone();
        if rows != [Row::Nothing] {
            self.choose(step(from, rows.len(), down));
        }
    }

    /// Whether the field is to leave a command alone, as it was for the rows.
    fn command(&self, command: Sel) -> bool {
        if command == sel!(moveUp:) || command == sel!(moveDown:) {
            self.walk(command == sel!(moveDown:));
        } else if command == sel!(insertNewline:) {
            if self.chosen().is_none() {
                self.walk(true);
            }
        } else if command == sel!(cancelOperation:) {
            if self.typed().is_empty() {
                self.tell(SidebarEvent::Left);
            } else {
                self.clear();
            }
        } else {
            return false;
        }
        true
    }

    fn refresh(&self) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        for index in 0..parts.table.numberOfRows() {
            if let Some(line) = parts.table.rowViewAtRow_makeIfNecessary(index, false) {
                line.setEmphasized(true);
                line.subviews()
                    .iter()
                    .for_each(|cell| cell.setNeedsDisplay(true));
            }
        }
    }

    fn tell(&self, event: SidebarEvent) {
        let (cx, tell) = self.ivars().tell.clone();
        // AppKit is still in the middle of what led here.
        cx.spawn(async move |cx| {
            cx.update(|window, cx| tell(event, window, cx)).ok();
        })
        .detach();
    }

    // ------------------------------------------------------------ drawing

    fn draw(&self, row: Row, within: NSRect, marked: bool) {
        let (ink, faint) = if marked {
            let white = NSColor::alternateSelectedControlTextColor();
            let faint = white.colorWithAlphaComponent(0.8);
            (white, faint)
        } else {
            (NSColor::labelColor(), NSColor::secondaryLabelColor())
        };
        let (width, height) = (within.size.width, within.size.height);
        let Some((pane, place)) = row.goal() else {
            return write(row.title(), rect(0., 0., width, height), 13., &faint);
        };
        let middle = |side: f64| (height - side) / 2.;
        let square = rect(0., middle(SQUARE), SQUARE, SQUARE);
        badge(pane, square, &self.ivars().icons);
        let left = SQUARE + GAP;
        let mut right = width;
        if !self.typed().trim().is_empty() {
            right -= ARROW;
            let arrow = rect(right, middle(ARROW), ARROW, ARROW);
            self.ivars()
                .icons
                .draw(&Icon::Symbol("chevron.right"), arrow, 11., &faint);
            right -= GAP;
        }
        if place.is_none() {
            return write(row.title(), rect(left, 0., right - left, height), 13., &ink);
        }
        write(row.title(), rect(left, 5., right - left, 18.), 13., &ink);
        write(
            pane.title(),
            rect(left, 22., right - left, 16.),
            11.,
            &faint,
        );
    }
}

/// With room around it.
fn framed(field: &NSSearchField) -> Retained<NSView> {
    let high = field.fittingSize().height;
    let frame = rect(0., 0., WIDTH, high + ABOVE + BELOW);
    let around = NSView::initWithFrame(NSView::alloc(field.mtm()), frame);
    around.addSubview(field);
    field.setTranslatesAutoresizingMaskIntoConstraints(false);
    around
        .heightAnchor()
        .constraintEqualToConstant(frame.size.height)
        .setActive(true);
    for (own, edge, gap) in [
        (field.leadingAnchor(), around.leadingAnchor(), SIDE),
        (field.trailingAnchor(), around.trailingAnchor(), -SIDE),
    ] {
        own.constraintEqualToAnchor_constant(&edge, gap)
            .setActive(true);
    }
    field
        .topAnchor()
        .constraintEqualToAnchor_constant(&around.topAnchor(), ABOVE)
        .setActive(true);
    around
}

/// Has rows fade under the field, where there would be a line otherwise. New in macOS 26.1.
fn soften(top: &NSSplitViewItemAccessoryViewController) {
    if let Some(style) = AnyClass::get(c"NSScrollEdgeEffectStyle")
        && top.respondsToSelector(sel!(setPreferredScrollEdgeEffectStyle:))
    {
        // SAFETY: Whoever has the one has the other.
        unsafe {
            let soft: Retained<AnyObject> = msg_send![style, softStyle];
            let _: () = msg_send![top, setPreferredScrollEdgeEffectStyle: &*soft];
        }
    }
}

/// Scrolls as little as it takes to have a row in sight, below the field. AppKit's own way of doing so
/// goes too far when the rows have just changed.
fn reveal(table: &NSTableView, index: usize) {
    let Some(scroll) = table.enclosingScrollView() else {
        return;
    };
    let clip = scroll.contentView();
    let (row, seen) = (table.rectOfRow(index as NSInteger), clip.bounds());
    let covered = scroll.contentInsets().top;
    let highest = row.origin.y - covered;
    let lowest = row.origin.y + row.size.height + BELOW - seen.size.height;
    let to = match index {
        0 => -covered,
        _ => seen.origin.y.max(lowest).min(highest),
    };
    clip.scrollToPoint(NSPoint::new(0., to));
    scroll.reflectScrolledClipView(&clip);
}

/// The symbol of a page, white on its colour.
fn badge(pane: Pane, within: NSRect, icons: &Icons) {
    let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(within, CORNER, CORNER);
    tiles::shine(&theme::own_color(pane.color()), &path, (0.22, 0.), 90.);
    icons.draw_solid(
        &Icon::Symbol(pane.symbol()),
        within,
        12.,
        &NSColor::whiteColor(),
    );
}

/// A line of text, in the middle from top to bottom.
fn write(text: &str, within: NSRect, size: f64, color: &NSColor) {
    let (text, look) = (NSString::from_str(text), attributes(size, color));
    let height = unsafe { text.sizeWithAttributes(Some(&look)) }.height;
    let y = within.origin.y + (within.size.height - height) / 2.;
    let into = rect(within.origin.x, y, within.size.width, height);
    unsafe { text.drawInRect_withAttributes(into, Some(&look)) };
}

define_class!(
    /// Marks a row in the accent colour also while the keys are with the page.
    #[unsafe(super(NSTableRowView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireSettingsLine"]
    #[ivars = ()]
    struct Line;

    impl Line {
        #[unsafe(method(setEmphasized:))]
        fn set_emphasized(&self, _: bool) {
            let key = self.window().is_some_and(|window| window.isKeyWindow());
            let _: () = unsafe { msg_send![super(self), setEmphasized: key] };
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn moved(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidMoveToWindow] };
            self.setEmphasized(true);
        }
    }
);

struct CellIvars {
    finder: Weak<Finder>,
    row: Row,
}

define_class!(
    #[unsafe(super(NSTableCellView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireSettingsCell"]
    #[ivars = CellIvars]
    struct Entry;

    impl Entry {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        // What is behind the sidebar is not to shine through the colours.
        #[unsafe(method(allowsVibrancy))]
        fn allows_vibrancy(&self) -> bool {
            false
        }

        #[unsafe(method(setBackgroundStyle:))]
        fn set_background_style(&self, style: NSBackgroundStyle) {
            let _: () = unsafe { msg_send![super(self), setBackgroundStyle: style] };
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            // SAFETY: It is only asked how it looks.
            let line = unsafe { self.superview() };
            let line = line.and_then(|line| line.downcast::<NSTableRowView>().ok());
            let marked = line.is_some_and(|line| line.isSelected() && line.isEmphasized());
            let (Some(finder), row, within) = (self.ivars().finder.load(), self.ivars().row, self.bounds())
            else {
                return;
            };
            // In a sidebar the colours of text are made to shine through, which these rows do not.
            let plain = unsafe { [NSAppearanceNameAqua, NSAppearanceNameDarkAqua] };
            let name = self.effectiveAppearance().bestMatchFromAppearancesWithNames(&NSArray::from_slice(&plain));
            match name.and_then(|name| NSAppearance::appearanceNamed(&name)) {
                Some(plain) => {
                    let draw = RcBlock::new(move || finder.draw(row, within, marked));
                    plain.performAsCurrentDrawingAppearance(&draw);
                }
                None => finder.draw(row, within, marked),
            }
        }
    }
);

impl Entry {
    fn new(finder: &Finder, row: Row) -> Retained<Self> {
        let ivars = CellIvars {
            finder: Weak::new(finder),
            row,
        };
        let this = Self::alloc(finder.mtm()).set_ivars(ivars);
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setAccessibilityElement(true);
        this.setAccessibilityRole(Some(unsafe { NSAccessibilityStaticTextRole }));
        let page = row
            .goal()
            .and_then(|(pane, place)| place.map(|_| pane.title()));
        let title = page.map_or(row.title().to_owned(), |page| {
            format!("{}, {page}", row.title())
        });
        let title = NSString::from_str(&title);
        this.setAccessibilityLabel(Some(&title));
        // SAFETY: Text can be the value of anything.
        unsafe { this.setAccessibilityValue(Some(title.as_ref() as &AnyObject)) };
        this
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(typed: &str) -> Vec<&'static str> {
        find(typed).into_iter().map(Row::title).collect()
    }

    #[test]
    fn all_pages_are_there_without_anything_typed() {
        assert_eq!(find(""), Pane::ALL.map(Row::Page));
        assert_eq!(find("  "), Pane::ALL.map(Row::Page));
    }

    #[test]
    fn pages_come_first_and_then_what_has_it_in_its_name() {
        assert_eq!(
            titles("font"),
            ["Fonts", "System Font", "Serif Font", "Mono Font"]
        );
        assert_eq!(titles("calendar"), ["Calendar and Tasks", "Calendars"]);
        assert_eq!(
            titles("Sidebar"),
            [
                "Sidebar",
                "Calendar and Tasks",
                "Favourites",
                "Numbers on Buttons"
            ]
        );
    }

    #[test]
    fn other_words_and_american_spelling_find_it_too() {
        assert_eq!(titles("dark"), ["Look", "Text and Tag Colours"]);
        assert_eq!(titles("favorites"), ["Favourites"]);
        assert_eq!(
            titles("color"),
            ["Colours", "Text and Tag Colours", "Inline Code", "Inline Code Background", "Kitty Themes"]
        );
        assert_eq!(titles("big num"), ["Numbers on Buttons"]);
        assert_eq!(titles("version"), ["About"]);
        assert_eq!(titles("xyz"), ["No Results"]);
        assert_eq!(titles("?"), ["No Results"]);
    }

    #[test]
    fn a_setting_leads_to_its_row() {
        assert_eq!(find("numbers")[0].goal(), Some((Pane::Sidebar, Some(2))));
        assert_eq!(find("inline")[0].goal(), Some((Pane::Colors, Some(1))));
        assert_eq!(Row::Page(Pane::Fonts).goal(), Some((Pane::Fonts, None)));
        assert_eq!(Row::Nothing.goal(), None);
    }

    #[test]
    fn arrows_stop_at_the_ends() {
        assert_eq!(step(None, 3, true), Some(0));
        assert_eq!(step(Some(0), 3, false), Some(0));
        assert_eq!(step(Some(1), 3, true), Some(2));
        assert_eq!(step(Some(2), 3, true), Some(2));
        assert_eq!(step(None, 0, true), None);
    }
}
