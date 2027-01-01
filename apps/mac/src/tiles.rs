//! Large buttons in the sidebar, two beside each other, as Reminders has them.
//!
//! NativeGPUI has rows of text only. So the buttons of a group are one row to it, and what it has AppKit
//! ask about a row is asked here first: how high that is, what is in it, and whether it can be selected.
//! That is also how the plain row of Home gets to say what comes up next.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::OnceLock;

use block2::RcBlock;
use native_gpui::MenuEntry;
use objc2::ffi::class_addMethod;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityButtonRole, NSAnimationContext, NSBezierPath, NSColor,
    NSColorSpace, NSEvent, NSEventModifierFlags, NSGradient, NSOutlineView, NSStringDrawing,
    NSTableColumn, NSView, NSViewBoundsDidChangeNotification, NSWindow,
};
use objc2_foundation::{
    NSArray, NSIndexSet, NSNotification, NSNotificationCenter, NSPoint, NSRect, NSSize, NSString,
};
use objc2_quartz_core::{CAGradientLayer, CATransaction};
use quire_core::Color;

use crate::agenda::Next;
use crate::ink::{Icon, Icons, Look, attributes, contains, rect, rounded, semibold};
use crate::{drop_down, nesting, row_end, theme};

const HEIGHT: f64 = 60.;
/// Between two of them, and to the edges of the sidebar.
const GAP: f64 = 6.;
const MARGIN: f64 = 14.;
/// Above and below all of a group.
const AROUND: f64 = 5.;
const RADIUS: f64 = 11.;
/// How far from the top of the window the sidebar scrolls out of sight, under the buttons there, and from
/// where on it is all to be seen. AppKit has rows of text go like that, but hardly anything so bright.
const GONE: f64 = 16.;
const SEEN: f64 = 54.;
/// The ring around the one that is open.
const RING: f64 = 3.;
const PADDING: f64 = 10.;
const ICON: f64 = 22.;
/// What the icon of a card is on.
const DISC: f64 = 24.;

/// Those of favourites that have none of their own. The calendar and the tasks have two others, and Home is
/// orange.
const COLORS: [Color; 4] = [Color::Orange, Color::Green, Color::Purple, Color::Pink];

/// A colour for each of these ids. It goes by the id, so that it stays when others come and go, but for as
/// long as there are enough, no two have the same.
pub fn turns<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<Color> {
    let mut taken: Vec<Color> = Vec::new();
    for id in ids {
        let first = id
            .bytes()
            .fold(0, |sum, byte| (sum * 31 + usize::from(byte)) % 65_521);
        let mut from = COLORS
            .iter()
            .cycle()
            .skip(first % COLORS.len())
            .take(COLORS.len());
        let free = from.find(|color| !taken.contains(color));
        taken.push(*free.unwrap_or(&COLORS[first % COLORS.len()]));
    }
    taken
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub id: String,
    pub title: String,
    pub icon: Icon,
    pub color: Color,
    pub count: Option<usize>,
    /// Whether it is what the window shows.
    pub open: bool,
    /// Whether it is across all of the sidebar, above the others.
    pub wide: bool,
    /// What it says comes up next.
    pub next: Option<Next>,
    /// Whether it is grey, with its colour behind the icon only, unless it is open.
    pub card: bool,
}

pub enum TileEvent {
    Open,
    /// An entry of its menu, by its place there.
    Picked(usize),
}

type Entries = Rc<dyn Fn(&str) -> Vec<MenuEntry>>;
type Tell = Rc<dyn Fn(&str, TileEvent)>;

#[derive(Default)]
struct Tiles {
    /// The buttons of each row that has some, by what NativeGPUI has for the id of that row.
    rows: HashMap<u64, Vec<Tile>>,
    /// The plain row that says what comes up next, if there is one.
    next: Option<(u64, Next)>,
    asked: Option<(Entries, Tell)>,
    /// What AppKit adds to the height that it is told for the name of a group.
    added: f64,
    /// Tells when the sidebar scrolls.
    watch: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

thread_local! {
    static TILES: RefCell<Tiles> = RefCell::default();
}

type Height = unsafe extern "C-unwind" fn(&AnyObject, Sel, &NSOutlineView, &AnyObject) -> f64;
type May = unsafe extern "C-unwind" fn(&AnyObject, Sel, &NSOutlineView, &AnyObject) -> Bool;
type Writer =
    unsafe extern "C-unwind" fn(&AnyObject, Sel, &NSOutlineView, &AnyObject) -> *mut AnyObject;
type View = unsafe extern "C-unwind" fn(
    &AnyObject,
    Sel,
    &NSOutlineView,
    Option<&NSTableColumn>,
    &AnyObject,
) -> *mut NSView;

/// How NativeGPUI itself answers what is in a row, whether it can be selected, and what is dragged.
static THEIRS: OnceLock<(View, May, Writer)> = OnceLock::new();

/// The number that NativeGPUI has for the row with this id.
fn key(id: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    id.hash(&mut hasher);
    hasher.finish()
}

fn key_of(item: &AnyObject) -> u64 {
    // SAFETY: Its items are numbers.
    unsafe { msg_send![item, unsignedLongLongValue] }
}

/// The buttons of a row, if that is what it has.
fn tiles_of(item: &AnyObject) -> Option<Vec<Tile>> {
    TILES.with_borrow(|tiles| tiles.rows.get(&key_of(item)).cloned())
}

/// Has a plain row say what comes up next, if it is the one for that.
fn end_row(cell: &NSView, item: &AnyObject) {
    TILES.with_borrow(|tiles| {
        let next = tiles.next.as_ref().filter(|(row, _)| *row == key_of(item));
        row_end::show(cell, next.map(|(_, next)| next));
    });
}

/// To be called when there is a sidebar, of which the second row is the name of a group. `entries` are those
/// of the menu of a button, and `tell` hears of what is done with one.
pub fn install(
    window: &NSWindow,
    entries: impl Fn(&str) -> Vec<MenuEntry> + 'static,
    tell: impl Fn(&str, TileEvent) + 'static,
) {
    TILES.with_borrow_mut(|tiles| tiles.asked = Some((Rc::new(entries), Rc::new(tell))));
    let outline = nesting::outline(window);
    let group = || {
        outline
            .as_ref()
            .map_or(0., |outline| outline.rectOfRow(1).size.height)
    };
    let usual = group();
    THEIRS.get_or_init(|| {
        let class = AnyClass::get(c"NGSidebarReorderSource").expect("the sidebar has been made");
        let find = |selector| {
            class
                .instance_method(selector)
                .expect("it is asked about rows")
        };
        let view = find(sel!(outlineView:viewForTableColumn:item:));
        let may = find(sel!(outlineView:shouldSelectItem:));
        let writer = find(sel!(outlineView:pasteboardWriterForItem:));
        // SAFETY: These are of the types that AppKit declares for these methods. All are only called on
        // the main thread, so not before this is done.
        unsafe {
            class_addMethod(
                std::ptr::from_ref(class).cast_mut(),
                sel!(outlineView:heightOfRowByItem:),
                std::mem::transmute::<Height, Imp>(height),
                c"d@:@@".as_ptr(),
            );
            (
                std::mem::transmute::<Imp, View>(view.set_implementation(std::mem::transmute::<
                    View,
                    Imp,
                >(
                    view_for
                ))),
                std::mem::transmute::<Imp, May>(may.set_implementation(std::mem::transmute::<
                    May,
                    Imp,
                >(
                    may_select
                ))),
                std::mem::transmute::<Imp, Writer>(
                    writer.set_implementation(std::mem::transmute::<Writer, Imp>(write)),
                ),
            )
        }
    });
    // AppKit finds out what a delegate answers only when it is given one.
    if let Some(outline) = &outline {
        let delegate = unsafe { outline.delegate() };
        unsafe {
            outline.setDelegate(None);
            outline.setDelegate(delegate.as_deref());
        }
        outline.reloadData();
        follow_scrolling(outline);
    }
    // Names of groups are to stay as high as they were before AppKit asked.
    let added = group() - usual;
    TILES.with_borrow_mut(|tiles| tiles.added = added);
}

/// To be called before the sidebar is filled, with the buttons of each row that has some, and the plain row
/// that says what comes up next.
pub fn fill(
    rows: impl IntoIterator<Item = (&'static str, Vec<Tile>)>,
    next: Option<(&str, Next)>,
) {
    let rows = rows
        .into_iter()
        .map(|(id, tiles)| (key(id), tiles))
        .collect();
    TILES.with_borrow_mut(|tiles| {
        tiles.rows = rows;
        tiles.next = next.map(|(id, next)| (key(id), next));
    });
}

/// And after it, for the rows that were there before.
pub fn refresh(window: &NSWindow) {
    let Some(outline) = nesting::outline(window) else {
        return;
    };
    for row in 0..outline.numberOfRows() {
        let Some(item) = outline.itemAtRow(row) else {
            continue;
        };
        let Some(tiles) = tiles_of(&item) else {
            if let Some(cell) = outline.viewAtColumn_row_makeIfNecessary(0, row, false) {
                end_row(&cell, &item);
            }
            continue;
        };
        let high = height_of(&tiles);
        if let Some(view) = outline.viewAtColumn_row_makeIfNecessary(0, row, false)
            && let Some(grid) = view.downcast_ref::<Grid>()
        {
            grid.show(tiles);
        }
        let was = outline.rectOfRow(row).size.height - outline.intercellSpacing().height;
        if (was - high).abs() > 0.5 {
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(0.);
            outline
                .noteHeightOfRowsWithIndexesChanged(&NSIndexSet::indexSetWithIndex(row as usize));
            NSAnimationContext::endGrouping();
        }
    }
}

fn height_of(tiles: &[Tile]) -> f64 {
    let wide = tiles.first().is_some_and(|tile| tile.wide);
    let ends = (0..tiles.len()).map(|index| place(index, tiles.len(), wide, 0.));
    ends.fold(0., |end, place| f64::max(end, place.origin.y + place.size.height)) + AROUND
}

/// Where one of so many buttons goes in a row that is `width` wide. With `wide`, the first is across all of
/// it, above the others.
fn place(index: usize, count: usize, wide: bool, width: f64) -> NSRect {
    let full = width - 2. * MARGIN;
    if wide && index == 0 {
        return rect(MARGIN, AROUND, full, HEIGHT);
    }
    let (index, top) = match wide {
        true => (index - 1, AROUND + HEIGHT + GAP),
        false => (index, AROUND),
    };
    let half = (full - GAP) / 2.;
    // One alone below that is as wide.
    let own = if wide && count == 2 { full } else { half };
    let (across, down) = ((index % 2) as f64, (index / 2) as f64);
    rect(
        MARGIN + across * (half + GAP),
        top + down * (HEIGHT + GAP),
        own,
        HEIGHT,
    )
}

unsafe extern "C-unwind" fn height(
    this: &AnyObject,
    _: Sel,
    outline: &NSOutlineView,
    item: &AnyObject,
) -> f64 {
    if let Some(tiles) = tiles_of(item) {
        return height_of(&tiles);
    }
    // SAFETY: NativeGPUI answers this for all of its items.
    let group: bool = unsafe { msg_send![this, outlineView: outline, isGroupItem: item] };
    let added = if group {
        TILES.with_borrow(|tiles| tiles.added)
    } else {
        0.
    };
    (outline.rowHeight() - added).max(1.)
}

unsafe extern "C-unwind" fn view_for(
    this: &AnyObject,
    selector: Sel,
    outline: &NSOutlineView,
    column: Option<&NSTableColumn>,
    item: &AnyObject,
) -> *mut NSView {
    let Some(tiles) = tiles_of(item) else {
        let cell = unsafe { (THEIRS.wait().0)(this, selector, outline, column, item) };
        // SAFETY: It is a view, or there is none.
        if let Some(cell) = unsafe { cell.as_ref() } {
            end_row(cell, item);
        }
        return cell;
    };
    let grid = Grid::new(outline.mtm());
    grid.show(tiles);
    Retained::autorelease_ptr(Retained::into_super(grid))
}

unsafe extern "C-unwind" fn may_select(
    this: &AnyObject,
    selector: Sel,
    outline: &NSOutlineView,
    item: &AnyObject,
) -> Bool {
    if tiles_of(item).is_some() {
        return Bool::NO;
    }
    unsafe { (THEIRS.wait().1)(this, selector, outline, item) }
}

unsafe extern "C-unwind" fn write(
    this: &AnyObject,
    selector: Sel,
    outline: &NSOutlineView,
    item: &AnyObject,
) -> *mut AnyObject {
    if tiles_of(item).is_some() {
        return std::ptr::null_mut();
    }
    unsafe { (THEIRS.wait().2)(this, selector, outline, item) }
}

define_class!(
    /// All buttons of a row.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireTiles"]
    #[ivars = RefCell<Vec<Retained<Button>>>]
    struct Grid;

    impl Grid {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        // AppKit makes it less wide than the row, as if there were text in it, but the buttons are not.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            let local = self.convertPoint_fromView(point, unsafe { self.superview() }.as_deref());
            let buttons = self.ivars().borrow();
            let hit = buttons.iter().find(|button| contains(button.face(), local));
            hit.map_or(std::ptr::null_mut(), |button| Retained::as_ptr(button).cast_mut().cast())
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.setNeedsLayout(true);
        }

        #[unsafe(method(layout))]
        fn layout(&self) {
            let _: () = unsafe { msg_send![super(self), layout] };
            self.arrange();
            self.fade();
        }
    }
);

impl Grid {
    fn new(main: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(RefCell::default());
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    fn show(&self, tiles: Vec<Tile>) {
        let mut buttons = self.ivars().borrow_mut();
        let kept = tiles.len().min(buttons.len());
        for button in buttons.drain(kept..) {
            button.removeFromSuperview();
        }
        for (index, tile) in tiles.into_iter().enumerate() {
            match buttons.get(index) {
                Some(button) => button.show(tile),
                None => {
                    let button = Button::new(tile, self.mtm());
                    self.addSubview(&button);
                    buttons.push(button);
                }
            }
        }
        self.setNeedsLayout(true);
    }

    fn arrange(&self) {
        // SAFETY: It is only asked where it is.
        let Some(row) = (unsafe { self.superview() }) else {
            return;
        };
        let buttons = self.ivars().borrow();
        let wide = buttons
            .first()
            .is_some_and(|button| button.ivars().tile.borrow().wide);
        let count = buttons.len();
        for (index, button) in buttons.iter().enumerate() {
            let place = place(index, count, wide, row.bounds().size.width);
            let place = self.convertRect_fromView(place, Some(&row));
            // The row need not count from the top as this does.
            let place = rect(
                place.origin.x,
                self::place(index, count, wide, 0.).origin.y,
                place.size.width,
                place.size.height,
            );
            button.setFrame(grown(place, RING));
        }
    }

    /// Has as much of it seen as its place in the window leaves it.
    fn fade(&self) {
        let (Some(window), Some(layer)) = (self.window(), self.layer()) else {
            return;
        };
        // Its buttons reach over its sides.
        let area = grown(self.bounds(), 2. * MARGIN);
        // From the top of the window down to the upper and the lower end of that.
        let frame = self.convertRect_toView(area, None);
        let top = window.frame().size.height - (frame.origin.y + frame.size.height);
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        if top + 2. * MARGIN >= SEEN {
            unsafe { layer.setMask(None) };
        } else {
            let mask = layer
                .mask()
                .and_then(|mask| mask.downcast::<CAGradientLayer>().ok());
            let mask = mask.unwrap_or_else(CAGradientLayer::new);
            let (clear, black) = (
                NSColor::clearColor().CGColor(),
                NSColor::blackColor().CGColor(),
            );
            let colors: [&AnyObject; 2] = [clear.as_ref(), black.as_ref()];
            unsafe { mask.setColors(Some(&NSArray::from_slice(&colors))) };
            mask.setFrame(area);
            let share = |y: f64| (y - top) / area.size.height;
            // The layer counts from the top like the view, or from the bottom.
            let point = |y| {
                NSPoint::new(
                    0.5,
                    if layer.contentsAreFlipped() {
                        share(y)
                    } else {
                        1. - share(y)
                    },
                )
            };
            mask.setStartPoint(point(GONE));
            mask.setEndPoint(point(SEEN));
            unsafe { layer.setMask(Some(&mask)) };
        }
        CATransaction::commit();
    }
}

/// Fades the buttons in all rows, to be called whenever the sidebar scrolls.
fn fade(outline: &NSOutlineView) {
    for row in 0..outline.numberOfRows() {
        if let Some(view) = outline.viewAtColumn_row_makeIfNecessary(0, row, false)
            && let Some(grid) = view.downcast_ref::<Grid>()
        {
            grid.fade();
        }
    }
}

/// Keeps them fading for as long as there is a sidebar.
fn follow_scrolling(outline: &NSOutlineView) {
    // SAFETY: It is only watched.
    let Some(clip) = (unsafe { outline.superview() }) else {
        return;
    };
    clip.setPostsBoundsChangedNotifications(true);
    let outline = Weak::from(outline);
    let moved = RcBlock::new(move |_: NonNull<NSNotification>| {
        if let Some(outline) = outline.load() {
            fade(&outline);
        }
    });
    // SAFETY: The notification comes on the main thread, where the view changes.
    let watch = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSViewBoundsDidChangeNotification),
            Some(&clip),
            None,
            &moved,
        )
    };
    TILES.with_borrow_mut(|tiles| tiles.watch = Some(watch));
}

/// Fills it with a colour that white can be read on, going from one share of white in it to another.
pub fn shine(color: &NSColor, path: &NSBezierPath, (from, to): (f64, f64), angle: f64) {
    let own = color
        .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
        .unwrap_or_else(|| color.retain());
    let blend = |own: &Retained<NSColor>, part: f64, with: &NSColor| {
        own.blendedColorWithFraction_ofColor(part, with)
            .unwrap_or_else(|| own.clone())
    };
    let bright =
        0.3 * own.redComponent() + 0.59 * own.greenComponent() + 0.11 * own.blueComponent();
    // White could hardly be read on yellow.
    let (own, less) = match bright > 0.7 {
        true => (blend(&own, 0.12, &NSColor::blackColor()), 0.2),
        false => (own, 0.),
    };
    let shade = |white: f64| blend(&own, (white - less).max(0.), &NSColor::whiteColor());
    let light = NSGradient::initWithStartingColor_endingColor(
        <NSGradient as objc2::AnyThread>::alloc(),
        &shade(from),
        &shade(to),
    );
    if let Some(light) = light {
        light.drawInBezierPath_angle(path, angle);
    }
}

fn grown(area: NSRect, by: f64) -> NSRect {
    let NSRect { origin, size } = area;
    rect(
        origin.x - by,
        origin.y - by,
        size.width + 2. * by,
        size.height + 2. * by,
    )
}

struct ButtonIvars {
    tile: RefCell<Tile>,
    pressed: Cell<bool>,
    icons: Icons,
}

define_class!(
    /// One of them, with room for the ring around it.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireTile"]
    #[ivars = ButtonIvars]
    struct Button;

    impl Button {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        // What is behind the sidebar is not to shine through its colour.
        #[unsafe(method(allowsVibrancy))]
        fn allows_vibrancy(&self) -> bool {
            false
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            self.draw();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if event.modifierFlags().contains(NSEventModifierFlags::Control) {
                return self.ask();
            }
            self.press(true);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.press(self.is_over(event));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            if self.ivars().pressed.get() && self.is_over(event) {
                self.tell(TileEvent::Open);
            }
            self.press(false);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _: &NSEvent) {
            self.ask();
        }

        #[unsafe(method(accessibilityPerformPress))]
        fn perform_press(&self) -> bool {
            self.tell(TileEvent::Open);
            true
        }

        #[unsafe(method(accessibilityPerformShowMenu))]
        fn perform_show_menu(&self) -> bool {
            self.ask();
            true
        }
    }

    unsafe impl NSObjectProtocol for Button {}
);

impl Button {
    fn new(tile: Tile, main: MainThreadMarker) -> Retained<Self> {
        let ivars = ButtonIvars {
            tile: RefCell::new(tile),
            pressed: Cell::new(false),
            icons: Icons::default(),
        };
        let this = Self::alloc(main).set_ivars(ivars);
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setAccessibilityElement(true);
        this.setAccessibilityRole(Some(unsafe { NSAccessibilityButtonRole }));
        this.describe();
        this
    }

    fn show(&self, tile: Tile) {
        if *self.ivars().tile.borrow() != tile {
            self.ivars().tile.replace(tile);
            self.describe();
            self.setNeedsDisplay(true);
        }
    }

    /// For VoiceOver, and for the pointer where there is no room for all of the title.
    fn describe(&self) {
        let tile = self.ivars().tile.borrow();
        let title = NSString::from_str(&tile.title);
        self.setAccessibilityLabel(Some(&title));
        let count = tile
            .count
            .map(|count| NSString::from_str(&count.to_string()));
        let next = tile.next.as_ref();
        let next = next.map(|next| NSString::from_str(&next.full()));
        let value = count.or(next.clone());
        // SAFETY: Text can be the value of anything.
        unsafe { self.setAccessibilityValue(value.as_deref().map(AsRef::as_ref)) };
        self.setAccessibilitySelected(tile.open);
        self.setToolTip(Some(next.as_deref().unwrap_or(&title)));
    }

    /// Where it is, without the ring.
    fn face(&self) -> NSRect {
        grown(self.frame(), -RING)
    }

    fn is_over(&self, event: &NSEvent) -> bool {
        contains(
            self.bounds(),
            self.convertPoint_fromView(event.locationInWindow(), None),
        )
    }

    fn press(&self, on: bool) {
        if self.ivars().pressed.replace(on) != on {
            self.setNeedsDisplay(true);
        }
    }

    fn tell(&self, event: TileEvent) {
        let id = self.ivars().tile.borrow().id.clone();
        if let Some((_, tell)) = TILES.with_borrow(|tiles| tiles.asked.clone()) {
            tell(&id, event);
        }
    }

    /// Opens its menu, and waits until something is picked.
    fn ask(&self) {
        let id = self.ivars().tile.borrow().id.clone();
        let asked = TILES.with_borrow(|tiles| tiles.asked.clone());
        let entries = asked.map(|(entries, _)| entries(&id)).unwrap_or_default();
        if let Some(index) = drop_down::ask_here(&entries) {
            self.tell(TileEvent::Picked(index));
        }
    }

    fn draw(&self) {
        let ButtonIvars {
            tile,
            pressed,
            icons,
        } = self.ivars();
        let tile = tile.borrow();
        let round = |area: NSRect, radius| {
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, radius, radius)
        };
        let faint = |part| NSColor::labelColor().colorWithAlphaComponent(part);
        let area = grown(self.bounds(), -RING);
        let path = round(area, RADIUS);
        let filled = tile.open || !tile.card;
        // A card says with its colour that it is open.
        if tile.open && !tile.card {
            faint(0.14).setFill();
            round(self.bounds(), RADIUS + RING).fill();
        }
        if filled {
            // Lighter towards one corner, as if there were a light above it.
            shine(&theme::deep_color(tile.color), &path, (0.4, 0.2), 35.);
        } else {
            faint(0.09).setFill();
            path.fill();
        }
        if pressed.get() {
            let shade = match filled {
                true => NSColor::blackColor().colorWithAlphaComponent(0.15),
                false => faint(0.08),
            };
            shade.setFill();
            path.fill();
        }

        let white = NSColor::whiteColor();
        let ink = match filled {
            true => white.clone(),
            false => NSColor::labelColor(),
        };
        let (left, right) = (
            area.origin.x + PADDING,
            area.origin.x + area.size.width - PADDING,
        );
        let icon = match &tile.icon {
            // Its colour is that of the button.
            Icon::Chosen(name, _) => Icon::Chosen(name.clone(), None),
            icon => icon.clone(),
        };
        let side = if tile.card { DISC } else { ICON };
        let top = area.origin.y + 8.;
        if tile.card {
            let disc = rect(left, top, DISC, DISC);
            if !matches!(icon, Icon::Picture(_)) {
                match tile.open {
                    true => white.colorWithAlphaComponent(0.25).setFill(),
                    // As it is in the menu.
                    false => theme::page_color(tile.color).setFill(),
                }
                NSBezierPath::bezierPathWithOvalInRect(disc).fill();
            }
            icons.draw_solid(&icon, disc, 13.5, &white);
        } else {
            icons.draw_solid(&icon, rect(left - 1., top, ICON, ICON), 19., &white);
        }
        if let Some(count) = tile.count {
            let count = NSString::from_str(&count.to_string());
            let look = rounded(17., &ink);
            let size = unsafe { count.sizeWithAttributes(Some(&look)) };
            let y = top + (side - size.height) / 2.;
            let at = NSPoint::new(right - size.width, y);
            unsafe { count.drawAtPoint_withAttributes(at, Some(&look)) };
        }
        let title = NSString::from_str(&tile.title);
        let look = semibold(13., &ink);
        let size = unsafe { title.sizeWithAttributes(Some(&look)) };
        let y = area.origin.y + area.size.height - 7. - size.height;
        // Closer to the edge than the number, so that “Calendar” fits in the narrowest sidebar.
        let wide = right + PADDING / 2. - left;
        unsafe {
            title.drawInRect_withAttributes(rect(left, y, wide, size.height), Some(&look));
        }
        // Across from the icon is when it is, and across from the title what.
        if let Some(next) = &tile.next {
            let quiet = match filled {
                true => white.colorWithAlphaComponent(0.85),
                false => NSColor::secondaryLabelColor(),
            };
            let write = |text: &str, look: &Look, middle: f64, from: f64| {
                let text = NSString::from_str(text);
                let size = unsafe { text.sizeWithAttributes(Some(look)) };
                let wide = size.width.ceil().min(right - from);
                let area = rect(right - wide, middle - size.height / 2., wide, size.height);
                unsafe { text.drawInRect_withAttributes(area, Some(look)) };
            };
            let from = left + side + PADDING;
            write(&next.when, &attributes(12., &quiet), top + side / 2., from);
            let from = left + size.width.ceil() + 2. * PADDING;
            write(&next.title, &attributes(12., &ink), y + size.height / 2., from);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_differ_and_the_first_stay_when_the_last_goes() {
        let ids = ["a1", "b2", "c3", "d4", "e5", "f6", "g7"];
        let all = turns(ids);
        assert!(
            (0..COLORS.len()).all(|index| !all[..index].contains(&all[index])),
            "{all:?}"
        );
        assert_eq!(turns(ids[..3].iter().copied()), all[..3]);
        assert_eq!(turns(["a1"]), all[..1]);
        assert_eq!(turns(["c3"]), turns(["c3", "zz"])[..1]);
    }

    #[test]
    fn two_go_beside_each_other_and_a_third_below() {
        let places = [0, 1, 2].map(|index| place(index, 3, false, 236.));
        assert_eq!(places[0].origin.x, MARGIN);
        assert_eq!(places[1].origin.x + places[1].size.width, 236. - MARGIN);
        assert_eq!(
            places[1].origin.x - (places[0].origin.x + places[0].size.width),
            GAP
        );
        assert_eq!(places[2].origin.x, MARGIN);
        assert_eq!(places[2].origin.y, places[0].origin.y + HEIGHT + GAP);
    }

    #[test]
    fn a_wide_one_has_the_others_below_it() {
        let places = [0, 1, 2].map(|index| place(index, 3, true, 236.));
        assert_eq!(places[0].origin.x, MARGIN);
        assert_eq!(places[0].size, NSSize::new(236. - 2. * MARGIN, HEIGHT));
        assert_eq!(places[1].origin.y, AROUND + HEIGHT + GAP);
        assert_eq!(places[2].origin.y, places[1].origin.y);
        // One alone leaves no gap beside it.
        assert_eq!(place(1, 2, true, 236.).size.width, places[0].size.width);
    }

    #[test]
    fn a_row_is_as_high_as_what_is_in_it() {
        let of = |count: usize, wide: bool| {
            let tile = |index: usize| Tile {
                id: index.to_string(),
                title: String::new(),
                icon: Icon::Letters(""),
                color: Color::Red,
                count: None,
                open: false,
                wide: wide && index == 0,
                next: None,
                card: true,
            };
            height_of(&(0..count).map(tile).collect::<Vec<_>>())
        };
        assert_eq!(of(1, false), HEIGHT + 2. * AROUND);
        assert_eq!(of(2, false), of(1, false));
        assert_eq!(of(3, false), of(4, false));
        assert_eq!(of(1, true), HEIGHT + 2. * AROUND);
        assert_eq!(of(2, true), 2. * HEIGHT + GAP + 2. * AROUND);
        assert_eq!(of(3, true), of(2, true));
    }
}
