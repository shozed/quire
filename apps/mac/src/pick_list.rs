//! A list to pick from that floats over the page: beside the caret it looks like a menu, and under a
//! field to search in it looks like Spotlight.
//!
//! An AppKit view, as it lies on glass, and GPUI can draw nothing on top of that. It never takes the
//! keys: those stay with the text that narrows the list, so it cannot be a menu of the system.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use gpui::{App, AsyncWindowContext, Bounds, IntoElement, Pixels, Point, Styled, Window, canvas, point, px, size};
use native_gpui::{Layer, NativeHost};
use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityButtonRole, NSAccessibilityElement, NSAccessibilityListRole,
    NSBezierPath, NSBox, NSBoxType, NSColor, NSEvent, NSGlassEffectView, NSScrollView,
    NSStringDrawing, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSViewBoundsDidChangeNotification,
};
use objc2_foundation::{
    NSArray, NSNotification, NSNotificationCenter, NSPoint, NSRect, NSSize, NSString,
};

use crate::glass::{SHADE, cast_shadow, panel};
use crate::ink::{Icon, Icons, attributes, contains, rect};

/// Between a line that parts two groups and the rows beside it.
const APART: f64 = 5.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dress {
    /// As the menus of the menu bar.
    Menu,
    /// The same with room above it, which the caller fills.
    Headed,
    /// As Spotlight. The caller puts the field over the top of it.
    Search {
        /// The symbol in front of the field.
        symbol: &'static str,
    },
}

/// The sizes of the system's own, measured from pictures of them.
struct Sizes {
    corner: f64,
    /// Above the list, for the field.
    head: f64,
    /// From the edge to what marks the chosen row.
    inset: f64,
    /// From there to the icon.
    pad: f64,
    row: f64,
    /// A row with a second line.
    tall: f64,
    row_corner: f64,
    icon: f64,
    gap: f64,
    text: f64,
    small: f64,
}

const MENU: Sizes = Sizes {
    corner: 13.,
    head: 0.,
    inset: 5.,
    pad: 9.,
    row: 24.,
    tall: 40.,
    row_corner: 8.,
    icon: 17.,
    gap: 7.,
    text: 13.,
    small: 13.,
};

const HEADED: Sizes = Sizes { head: 42., ..MENU };

const SEARCH: Sizes = Sizes {
    corner: 26.,
    head: 56.,
    inset: 10.,
    pad: 12.,
    row: 38.,
    tall: 52.,
    row_corner: 14.,
    icon: 20.,
    gap: 12.,
    text: 15.,
    small: 12.,
};

/// Where the field is in the head of a list to search in.
pub const FIELD_LEFT: f32 = (SEARCH.inset + SEARCH.pad + SEARCH.icon + SEARCH.gap) as f32;
pub const HEAD: f32 = SEARCH.head as f32;
/// How high the room above a menu is.
pub const ROOM: f32 = HEADED.head as f32;

impl Dress {
    fn sizes(self) -> &'static Sizes {
        match self {
            Self::Menu => &MENU,
            Self::Headed => &HEADED,
            Self::Search { .. } => &SEARCH,
        }
    }

    /// Tells it apart from the other native views of the window.
    fn key(self) -> u64 {
        u64::from_be_bytes(match self {
            Self::Menu => *b"quiremnu",
            Self::Headed => *b"quirehed",
            Self::Search { .. } => *b"quiresrc",
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub icon: Icon,
    pub title: String,
    /// At the end of the row, where a menu has its shortcuts.
    pub detail: String,
    /// On a second line.
    pub below: String,
    /// Whether a line parts it from the row before.
    pub apart: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub dress: Dress,
    pub rows: Vec<Row>,
    pub chosen: usize,
    /// What it says without any rows.
    pub none: &'static str,
}

impl List {
    /// Where each row is from the top, and how high it is.
    fn spans(&self) -> Vec<(f64, f64)> {
        let sizes = self.dress.sizes();
        let mut top = sizes.inset;
        let span = |row: &Row| {
            if row.apart {
                top += 2. * APART + 1.;
            }
            let height = if row.below.is_empty() { sizes.row } else { sizes.tall };
            top += height;
            (top - height, height)
        };
        self.rows.iter().map(span).collect()
    }

    /// How high the rows are together, with the room above and below.
    fn length(&self) -> f64 {
        let sizes = self.dress.sizes();
        let end = self.spans().last().map(|(top, height)| top + height);
        end.unwrap_or(sizes.inset + sizes.row) + sizes.inset
    }

    /// Where a row is in all of it, if nothing is scrolled.
    pub fn row_in(&self, within: Bounds<Pixels>, index: usize) -> Bounds<Pixels> {
        let head = self.dress.sizes().head;
        let (top, height) = self.spans().get(index).copied().unwrap_or_default();
        let origin = within.origin + point(px(0.), px((head + top) as f32));
        Bounds::new(origin, size(within.size.width, px(height as f32)))
    }

    /// How high all of it is, if there is room for that.
    pub fn height(&self) -> f32 {
        (self.dress.sizes().head + self.length()) as f32
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ListEvent {
    /// The pointer came to a row, which is chosen now.
    Over(usize),
    Pick(usize),
}

type Tell = Rc<dyn Fn(&ListEvent, &mut Window, &mut App)>;

/// As large as what it is in. A list that is higher than that scrolls, but as in menus no bar says so.
pub fn pick_list(
    list: List,
    tell: impl Fn(&ListEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let around = bounds.dilate(px(SHADE as f32));
            let mask = Bounds::new(Point::default(), window.viewport_size());
            let host = NativeHost::get(window, cx);
            let key = list.dress.key();
            let view = host.place(key, Layer::Above, around, mask, |mtm, _| PickList::new(mtm));
            view.ivars().tell.replace(Some((window.to_async(cx), Rc::new(tell))));
            view.show(list);
        },
    )
    .size_full()
}

struct Parts {
    /// Casts the shadow, and has a hole where the glass is.
    shade: Retained<NSView>,
    glass: Retained<NSGlassEffectView>,
    content: Retained<NSView>,
    head: Retained<Head>,
    /// Between the field and the rows.
    line: Retained<NSBox>,
    scroll: Retained<NSScrollView>,
    rows: Retained<Rows>,
}

struct Ivars {
    parts: OnceCell<Parts>,
    list: RefCell<Option<List>>,
    /// The row that was chosen with the pointer last. That is not to scroll away from under it.
    pointed: Cell<Option<usize>>,
    /// Whether it was scrolled by hand last, and not to show the chosen row. AppKit says that it has
    /// scrolled only later, so that cannot be told from when it does.
    by_hand: Cell<bool>,
    icons: Icons,
    tell: RefCell<Option<(AsyncWindowContext, Tell)>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuirePickList"]
    #[ivars = Ivars]
    struct PickList;

    impl PickList {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn moves_window(&self) -> bool {
            false
        }

        /// The shadow is not in the way of what is under it.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            let local = self.convertPoint_fromView(point, unsafe { self.superview() }.as_deref());
            if contains(panel(self), local) {
                unsafe { msg_send![super(self), hitTest: point] }
            } else {
                std::ptr::null_mut()
            }
        }

        // Clicks beside the rows end here. The page under it would take the keys on getting them.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _: &NSEvent) {}

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, _: &NSEvent) {}

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _: &NSEvent) {}

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _: &NSEvent) {}

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, _: &NSEvent) {}

        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, _: &NSEvent) {}

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, _: &NSEvent) {}

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, _: &NSEvent) {}

        /// The pointer has come to another row without having moved.
        #[unsafe(method(quireListScrolled:))]
        fn scrolled(&self, _: &NSNotification) {
            let parts = self.ivars().parts.get();
            let (Some(parts), Some(window)) = (parts, self.window()) else {
                return;
            };
            if self.ivars().by_hand.get() {
                parts.rows.point_at(window.mouseLocationOutsideOfEventStream());
            }
        }
    }
);

define_class!(
    /// The symbol in front of the field.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuirePickHead"]
    #[ivars = Weak<PickList>]
    struct Head;

    impl Head {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            if let Some(list) = self.ivars().load() {
                list.draw_head();
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuirePickRows"]
    #[ivars = Weak<PickList>]
    struct Rows;

    impl Rows {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            if let Some(list) = self.ivars().load() {
                list.draw_rows(self.bounds().size.width);
            }
        }

        // Not when it is entered, as a list that opens under the pointer was not pointed at.
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.point_at(event.locationInWindow());
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.point_at(event.locationInWindow());
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.point_at(event.locationInWindow());
        }

        // As in a menu, what counts is where the button is let go.
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            if let (Some(list), Some(row)) = (self.ivars().load(), self.row_under(event.locationInWindow())) {
                list.tell(ListEvent::Pick(row));
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            if let Some(list) = self.ivars().load() {
                list.ivars().by_hand.set(true);
            }
            unsafe { msg_send![super(self), scrollWheel: event] }
        }

        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray>> {
            Some(self.elements())
        }
    }
);

impl Rows {
    fn elements(&self) -> Retained<NSArray> {
        let Some(list) = self.ivars().load() else {
            return NSArray::new();
        };
        let shown = list.ivars().list.borrow();
        let Some(shown) = shown.as_ref() else {
            return NSArray::new();
        };
        let rows = shown.rows.iter().zip(shown.spans()).enumerate();
        let rows = rows.map(|(index, (row, (top, height)))| {
            let element = RowElement::new(self.mtm(), &list, index);
            unsafe { element.setAccessibilityParent(Some(self.as_ref())) };
            element.setAccessibilityRole(Some(unsafe { NSAccessibilityButtonRole }));
            element.setAccessibilityLabel(Some(&NSString::from_str(&row.title)));
            element.setAccessibilitySelected(index == shown.chosen);
            if let Some(window) = self.window() {
                let frame = rect(0., top, self.bounds().size.width, height);
                let frame = self.convertRect_toView(frame, None);
                element.setAccessibilityFrame(window.convertRectToScreen(frame));
            }
            Retained::into_super(Retained::into_super(Retained::into_super(element)))
        });
        let rows: Vec<Retained<AnyObject>> = rows.collect();
        NSArray::from_retained_slice(&rows)
    }

    /// The row at a place in the window.
    fn row_under(&self, place: NSPoint) -> Option<usize> {
        let place = self.convertPoint_fromView(place, None);
        if !contains(self.visibleRect(), place) {
            return None;
        }
        let list = self.ivars().load()?;
        let list = list.ivars().list.borrow();
        let within = |(top, height): &(f64, f64)| (*top..top + height).contains(&place.y);
        list.as_ref()?.spans().iter().position(within)
    }

    fn point_at(&self, place: NSPoint) {
        let (Some(list), Some(row)) = (self.ivars().load(), self.row_under(place)) else {
            return;
        };
        let chosen = list.ivars().list.borrow().as_ref().map(|list| list.chosen);
        if chosen != Some(row) {
            list.ivars().pointed.set(Some(row));
            list.tell(ListEvent::Over(row));
        }
    }
}

struct ElementIvars {
    list: Weak<PickList>,
    index: usize,
}

define_class!(
    /// A row as VoiceOver has it.
    #[unsafe(super(NSAccessibilityElement))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuirePickElement"]
    #[ivars = ElementIvars]
    struct RowElement;

    impl RowElement {
        #[unsafe(method(accessibilityPerformPress))]
        fn press(&self) -> bool {
            let list = self.ivars().list.load();
            if let Some(list) = &list {
                list.tell(ListEvent::Pick(self.ivars().index));
            }
            list.is_some()
        }
    }
);

impl RowElement {
    fn new(mtm: MainThreadMarker, list: &Retained<PickList>, index: usize) -> Retained<Self> {
        let list = Weak::from_retained(list);
        let this = Self::alloc(mtm).set_ivars(ElementIvars { list, index });
        unsafe { msg_send![super(this), init] }
    }
}

fn round(rect: NSRect, corner: f64) -> Retained<NSBezierPath> {
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, corner, corner)
}

impl PickList {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            parts: OnceCell::new(),
            list: RefCell::default(),
            pointed: Cell::default(),
            by_hand: Cell::default(),
            icons: Icons::default(),
            tell: RefCell::default(),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        let rows = Rows::alloc(mtm).set_ivars(Weak::from_retained(&this));
        let rows: Retained<Rows> = unsafe { msg_send![super(rows), initWithFrame: NSRect::ZERO] };
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::InVisibleRect
                    | NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::ActiveInKeyWindow,
                Some(rows.as_ref()),
                None,
            )
        };
        rows.addTrackingArea(&area);
        rows.setAccessibilityElement(true);
        rows.setAccessibilityRole(Some(unsafe { NSAccessibilityListRole }));
        let head = Head::alloc(mtm).set_ivars(Weak::from_retained(&this));
        let head: Retained<Head> = unsafe { msg_send![super(head), initWithFrame: NSRect::ZERO] };

        let scroll = NSScrollView::new(mtm);
        scroll.setDrawsBackground(false);
        scroll.setAutomaticallyAdjustsContentInsets(false);
        scroll.setDocumentView(Some(&rows));
        let clip = scroll.contentView();
        clip.setPostsBoundsChangedNotifications(true);
        // SAFETY: The method takes a notification, and AppKit forgets the observer once it is gone.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                this.as_ref(),
                sel!(quireListScrolled:),
                Some(NSViewBoundsDidChangeNotification),
                Some(clip.as_ref()),
            );
        }

        let line = NSBox::new(mtm);
        line.setBoxType(NSBoxType::Separator);
        // Rows that scroll are not to stick out of its corners.
        let content = NSView::new(mtm);
        content.setWantsLayer(true);
        content.setClipsToBounds(true);
        content.addSubview(&scroll);
        content.addSubview(&head);
        content.addSubview(&line);
        let glass = NSGlassEffectView::new(mtm);
        glass.setContentView(Some(&content));

        let shade = NSView::new(mtm);
        shade.setWantsLayer(true);
        this.addSubview(&shade);
        this.addSubview(&glass);
        let parts = Parts { shade, glass, content, head, line, scroll, rows };
        this.ivars().parts.set(parts).ok();
        this
    }

    fn tell(&self, event: ListEvent) {
        let Some((cx, tell)) = self.ivars().tell.borrow().clone() else {
            return;
        };
        // AppKit may be in the middle of something that the app started.
        cx.spawn(async move |cx| {
            cx.update(|window, cx| tell(&event, window, cx)).ok();
        })
        .detach();
    }

    fn show(&self, list: List) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        self.arrange(parts, &list);
        let before = self.ivars().list.replace(Some(list.clone()));
        if before.as_ref() != Some(&list) {
            parts.rows.setNeedsDisplay(true);
            parts.head.setNeedsDisplay(true);
            let other = before.is_none_or(|before| before.rows != list.rows);
            if other || self.ivars().pointed.take() != Some(list.chosen) {
                self.reveal(parts, &list);
            }
        }
    }

    /// Scrolls to the chosen row, and all the way to an end if that is there.
    fn reveal(&self, parts: &Parts, list: &List) {
        let Some((top, height)) = list.spans().get(list.chosen).copied() else {
            return;
        };
        self.ivars().by_hand.set(false);
        let from = if list.chosen == 0 { 0. } else { top };
        let last = list.chosen + 1 == list.rows.len();
        let to = if last { list.length() } else { top + height };
        let width = parts.rows.bounds().size.width;
        parts.rows.scrollRectToVisible(rect(0., from, width, to - from));
    }

    fn arrange(&self, parts: &Parts, list: &List) {
        let sizes = list.dress.sizes();
        let panel = panel(self);
        let NSSize { width, height } = panel.size;
        if parts.glass.frame() != panel {
            parts.glass.setFrame(panel);
            parts.content.setFrame(rect(0., 0., width, height));
            cast_shadow(&parts.shade, self, sizes.corner, 0.24);
        }
        if parts.glass.cornerRadius() != sizes.corner {
            parts.glass.setCornerRadius(sizes.corner);
            if let Some(layer) = parts.content.layer() {
                layer.setCornerRadius(sizes.corner);
                layer.setMasksToBounds(true);
            }
        }
        // The content counts from the bottom.
        let below = height - sizes.head;
        parts.head.setHidden(sizes.head == 0.);
        parts.line.setHidden(sizes.head == 0.);
        parts.head.setFrame(rect(0., below, width, sizes.head));
        let margin = sizes.inset + sizes.pad;
        parts.line.setFrame(rect(margin, below - 0.5, width - 2. * margin, 1.));
        parts.scroll.setFrame(rect(0., 0., width, below));
        parts.rows.setFrameSize(NSSize::new(width, list.length().max(below)));
    }

    // ------------------------------------------------------------ drawing

    fn draw_head(&self) {
        let list = self.ivars().list.borrow();
        let Some(Dress::Search { symbol }) = list.as_ref().map(|list| list.dress) else {
            return;
        };
        let side = SEARCH.icon;
        let into = rect(SEARCH.inset + SEARCH.pad, (SEARCH.head - side) / 2., side, side);
        let color = NSColor::secondaryLabelColor();
        self.ivars().icons.draw(&Icon::Symbol(symbol), into, 19., &color);
    }

    fn draw_rows(&self, width: f64) {
        let list = self.ivars().list.borrow();
        let Some(list) = list.as_ref() else {
            return;
        };
        let sizes = list.dress.sizes();
        let left = sizes.inset + sizes.pad;
        if list.rows.is_empty() {
            let look = attributes(sizes.text, &NSColor::secondaryLabelColor());
            let text = NSString::from_str(list.none);
            let line = unsafe { text.sizeWithAttributes(Some(&look)) }.height;
            let top = sizes.inset + (sizes.row - line) / 2.;
            let into = rect(left, top, width - 2. * left, line);
            return unsafe { text.drawInRect_withAttributes(into, Some(&look)) };
        }
        for (index, (row, (top, height))) in list.rows.iter().zip(list.spans()).enumerate() {
            if row.apart {
                NSColor::separatorColor().setFill();
                NSBezierPath::fillRect(rect(left, top - APART - 1., width - 2. * left, 1.));
            }
            let slot = rect(sizes.inset, top, width - 2. * sizes.inset, height);
            self.draw_row(row, slot, list.dress, index == list.chosen);
        }
    }

    fn draw_row(&self, row: &Row, slot: NSRect, dress: Dress, chosen: bool) {
        let sizes = dress.sizes();
        let NSRect { origin, size } = slot;
        let menu = !matches!(dress, Dress::Search { .. });
        if chosen {
            // Menus have the accent colour there, and Spotlight a grey.
            if menu {
                NSColor::controlAccentColor().setFill();
            } else {
                NSColor::labelColor().colorWithAlphaComponent(0.1).setFill();
            }
            round(slot, sizes.row_corner).fill();
        }
        let (strong, faint) = if menu && chosen {
            let white = NSColor::alternateSelectedControlTextColor();
            let faint = white.colorWithAlphaComponent(0.75);
            (white, faint)
        } else if menu {
            (NSColor::labelColor(), NSColor::tertiaryLabelColor())
        } else {
            (NSColor::labelColor(), NSColor::secondaryLabelColor())
        };
        let middle = origin.y + size.height / 2.;
        let icon = rect(origin.x + sizes.pad, middle - sizes.icon / 2., sizes.icon, sizes.icon);
        let points = if menu { sizes.text } else { sizes.text + 1. };
        // A colour of its own could be lost on the accent colour.
        let shown = match &row.icon {
            Icon::Chosen(name, Some(_)) if menu && chosen => Icon::Chosen(name.clone(), None),
            own => own.clone(),
        };
        self.ivars().icons.draw(&shown, icon, points, &strong);

        let left = icon.origin.x + sizes.icon + sizes.gap;
        let right = origin.x + size.width - sizes.pad;
        let (title, detail) = (attributes(sizes.text, &strong), attributes(sizes.small, &faint));
        let write = |text: &str, look, left: f64, width: f64, middle: f64| {
            let text = NSString::from_str(text);
            let height = unsafe { text.sizeWithAttributes(Some(look)) }.height;
            let into = rect(left, middle - height / 2., width, height);
            unsafe { text.drawInRect_withAttributes(into, Some(look)) };
        };
        let first = if row.below.is_empty() { middle } else { middle - 9. };
        let mut end = right;
        if !row.detail.is_empty() {
            let wide = |text: &str, look| {
                let text = NSString::from_str(text);
                unsafe { text.sizeWithAttributes(Some(look)) }.width.ceil()
            };
            let (room, between) = (right - left, 2. * sizes.gap);
            // Of two long ones, each has half of the room.
            let least = wide(&row.title, &title).min(room / 2.);
            let width = wide(&row.detail, &detail).min(room - least - between);
            write(&row.detail, &detail, right - width, width, first);
            end = right - width - between;
        }
        write(&row.title, &title, left, end - left, first);
        if !row.below.is_empty() {
            write(&row.below, &detail, left, right - left, middle + 10.);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(below: &str, apart: bool) -> Row {
        Row {
            icon: Icon::Symbol("doc"),
            title: "Title".into(),
            detail: String::new(),
            below: below.into(),
            apart,
        }
    }

    #[test]
    fn rows_follow_one_another_with_room_for_lines_and_groups() {
        let rows = vec![row("", false), row("More", false), row("", true)];
        let list = List { dress: Dress::Menu, rows, chosen: 0, none: "" };
        assert_eq!(list.spans(), [(5., 24.), (29., 40.), (80., 24.)]);
        assert_eq!(list.height(), 109.);
    }

    #[test]
    fn without_rows_there_is_room_to_say_so() {
        let dress = Dress::Search { symbol: "magnifyingglass" };
        let list = List { dress, rows: Vec::new(), chosen: 0, none: "Nothing found" };
        assert_eq!(list.height(), 56. + 10. + 38. + 10.);
    }
}
