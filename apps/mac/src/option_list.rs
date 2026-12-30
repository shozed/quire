//! Picks from the options of a property, or from the pages that one may link to, with a field to find
//! them by.
//!
//! A popover of AppKit with rows as menus have them, so it may reach out of the window it belongs to.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use gpui::{App, AsyncWindowContext, Window, px, size};
use native_gpui::{
    NativePopover, PopoverBehavior, PopoverOptions, SurfaceAnchor, SurfaceEdge, present_popover,
};
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityCheckBoxRole, NSAccessibilityElement, NSAccessibilityListRole,
    NSBezierPath, NSColor, NSControl, NSControlTextEditingDelegate, NSEvent, NSScrollView,
    NSScrollerStyle, NSSearchField, NSSearchFieldDelegate, NSStringDrawing, NSTextFieldDelegate,
    NSTextView, NSTrackingArea, NSTrackingAreaOptions, NSView, NSViewController,
};
use objc2_foundation::{NSArray, NSNotification, NSNumber, NSPoint, NSRect, NSSize, NSString};
use quire_core::Color;

use crate::ink::{Icon, Icons, attributes, contains, rect};
use crate::theme;

/// A row to pick.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub title: String,
    pub mark: Mark,
    /// Whether it is picked already.
    pub on: bool,
}

/// What a row has in front of its title.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Dot(Option<Color>),
    Icon(Icon),
    /// It does not exist yet, and is made by picking it.
    New,
}

#[derive(Clone, Copy, Debug)]
pub enum OptionEvent {
    /// Something else is to be found.
    Typed,
    Pick(usize),
    /// A right click, for what can be done with an option.
    Menu(usize),
    Tabbed(bool),
    Closed,
    /// There was a click beside it, which has its own thing to do.
    Left,
}

const WIDTH: f64 = 240.;
/// Around the field.
const MARGIN: f64 = 10.;
/// As in the menus of the system: from the edge to what marks the chosen row, and from there on.
const INSET: f64 = 5.;
const PAD: f64 = 8.;
const TICK: f64 = 12.;
const MARK: f64 = 16.;
const GAP: f64 = 6.;
const ROW: f64 = 24.;
const CORNER: f64 = 8.;
/// How many rows there are to see at once. The half says that there are more.
const DOWN: f64 = 10.5;

/// Closes with it.
pub struct OptionList {
    popover: NativePopover,
    view: Retained<List>,
}

impl Drop for OptionList {
    fn drop(&mut self) {
        self.popover.close();
    }
}

type Tell = Rc<dyn Fn(OptionEvent, &mut Window, &mut App)>;

/// Opens it beside `anchor`. Whoever asked keeps it for as long as it is to be there.
pub fn open(
    anchor: &SurfaceAnchor,
    hint: &str,
    offers: Vec<Offer>,
    window: &mut Window,
    cx: &mut App,
    tell: impl Fn(OptionEvent, &mut Window, &mut App) + 'static,
) -> Option<OptionList> {
    let tell: Tell = Rc::new(tell);
    let main = MainThreadMarker::new()?;
    let view = List::new(main, hint, (window.to_async(cx), tell.clone()));
    let height = view.show(offers);
    let options = PopoverOptions {
        size: size(px(WIDTH as f32), px(height as f32)),
        edge: SurfaceEdge::Below,
        behavior: PopoverBehavior::Transient,
        animates: true,
    };
    let content = Retained::into_super(view.clone());
    let popover = present_popover(window, cx, anchor, options, |_, _| content)?;
    let popover = popover.on_close(window, cx, move |window, cx| {
        tell(OptionEvent::Left, window, cx);
    });
    view.begin();
    Some(OptionList { popover, view })
}

impl OptionList {
    /// What is looked for.
    pub fn typed(&self, _: &App) -> String {
        self.view.typed()
    }

    pub fn show(&self, offers: Vec<Offer>, _: &mut App) {
        let height = self.view.show(offers);
        resize(&self.view, WIDTH, height);
    }

    /// Goes back to all there is, to pick another.
    pub fn clear(&self, _: &mut App) {
        self.view.clear();
    }
}

/// Makes the popover that `view` fills as large as it is to be now.
pub fn resize(view: &NSView, width: f64, height: f64) {
    let size = NSSize::new(width, height);
    // SAFETY: It is only asked what it is.
    let next = unsafe { view.nextResponder() };
    if let Some(controller) = next.and_then(|next| next.downcast::<NSViewController>().ok())
        && view.frame().size != size
    {
        controller.setPreferredContentSize(size);
    }
}

/// The row that an arrow leads to, round at both ends.
fn step(from: Option<usize>, count: usize, down: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (from, down) {
        (None, true) => 0,
        (None, false) => last,
        (Some(from), true) if from >= last => 0,
        (Some(from), true) => from + 1,
        (Some(from), false) => from.checked_sub(1).unwrap_or(last),
    })
}

fn slot(index: usize) -> NSRect {
    rect(INSET, index as f64 * ROW, WIDTH - 2. * INSET, ROW)
}

/// What a row says. One that is not there yet says that it will be.
fn title(offer: &Offer) -> String {
    match offer.mark {
        Mark::New => format!("Create “{}”", offer.title),
        _ => offer.title.clone(),
    }
}

struct Parts {
    field: Retained<NSSearchField>,
    scroll: Retained<NSScrollView>,
    rows: Retained<Rows>,
}

struct Ivars {
    parts: OnceCell<Parts>,
    offers: RefCell<Vec<Offer>>,
    /// What was looked for when they were shown last.
    sought: RefCell<String>,
    /// The row under the pointer, or the one that Return picks.
    chosen: Cell<Option<usize>>,
    /// It gets higher for more rows, but not less high for fewer, which would have it jump while
    /// something is typed.
    height: Cell<f64>,
    icons: Icons,
    tell: (AsyncWindowContext, Tell),
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireOptionList"]
    #[ivars = Ivars]
    struct List;

    impl List {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// The field was emptied with its button.
        #[unsafe(method(quireSearch:))]
        fn searched(&self, _: &NSSearchField) {
            self.tell(OptionEvent::Typed);
        }
    }

    unsafe impl NSObjectProtocol for List {}

    unsafe impl NSControlTextEditingDelegate for List {
        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, _: &NSNotification) {
            self.tell(OptionEvent::Typed);
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _: &NSControl, _: &NSTextView, command: Sel) -> bool {
            self.command(command)
        }
    }

    unsafe impl NSTextFieldDelegate for List {}

    unsafe impl NSSearchFieldDelegate for List {}
);

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireOptionRows"]
    #[ivars = Weak<List>]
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
                list.draw(self);
            }
        }

        // Not when it is entered, as a list that opens under the pointer was not pointed at.
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.point(self.row_under(event));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.point(None);
        }

        /// The pointer comes to other rows without having moved, so it points at none until it does.
        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            self.point(None);
            unsafe { msg_send![super(self), scrollWheel: event] }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.point(self.row_under(event));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.point(self.row_under(event));
        }

        // As in a menu, what counts is where the button is let go.
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            if let (Some(list), Some(row)) = (self.ivars().load(), self.row_under(event)) {
                list.tell(OptionEvent::Pick(row));
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            let row = self.row_under(event);
            self.point(row);
            if let (Some(list), Some(row)) = (self.ivars().load(), row) {
                list.tell(OptionEvent::Menu(row));
            }
        }

        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray>> {
            Some(self.elements())
        }
    }
);

impl Rows {
    fn row_under(&self, event: &NSEvent) -> Option<usize> {
        let place = self.convertPoint_fromView(event.locationInWindow(), None);
        if !contains(self.visibleRect(), place) {
            return None;
        }
        let count = self.ivars().load()?.ivars().offers.borrow().len();
        (0..count).find(|index| contains(slot(*index), place))
    }

    fn point(&self, row: Option<usize>) {
        if let Some(list) = self.ivars().load() {
            list.choose(row.or_else(|| list.first()));
        }
    }

    fn elements(&self) -> Retained<NSArray> {
        let Some(list) = self.ivars().load() else {
            return NSArray::new();
        };
        let offers = list.ivars().offers.borrow();
        let rows = offers.iter().enumerate().map(|(index, offer)| {
            let element = RowElement::new(self.mtm(), &list, index);
            unsafe { element.setAccessibilityParent(Some(self.as_ref())) };
            element.setAccessibilityRole(Some(unsafe { NSAccessibilityCheckBoxRole }));
            element.setAccessibilityLabel(Some(&NSString::from_str(&title(offer))));
            unsafe { element.setAccessibilityValue(Some(&NSNumber::new_bool(offer.on))) };
            if let Some(window) = self.window() {
                let frame = self.convertRect_toView(slot(index), None);
                element.setAccessibilityFrame(window.convertRectToScreen(frame));
            }
            Retained::into_super(Retained::into_super(Retained::into_super(element)))
        });
        let rows: Vec<Retained<AnyObject>> = rows.collect();
        NSArray::from_retained_slice(&rows)
    }
}

struct ElementIvars {
    list: Weak<List>,
    index: usize,
}

define_class!(
    /// A row as VoiceOver has it.
    #[unsafe(super(NSAccessibilityElement))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireOptionElement"]
    #[ivars = ElementIvars]
    struct RowElement;

    impl RowElement {
        #[unsafe(method(accessibilityPerformPress))]
        fn press(&self) -> bool {
            let list = self.ivars().list.load();
            if let Some(list) = &list {
                list.tell(OptionEvent::Pick(self.ivars().index));
            }
            list.is_some()
        }
    }
);

impl RowElement {
    fn new(main: MainThreadMarker, list: &Retained<List>, index: usize) -> Retained<Self> {
        let list = Weak::from_retained(list);
        let this = Self::alloc(main).set_ivars(ElementIvars { list, index });
        unsafe { msg_send![super(this), init] }
    }
}

impl List {
    fn new(main: MainThreadMarker, hint: &str, tell: (AsyncWindowContext, Tell)) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Ivars {
            parts: OnceCell::new(),
            offers: RefCell::default(),
            sought: RefCell::default(),
            chosen: Cell::default(),
            height: Cell::default(),
            icons: Icons::default(),
            tell,
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };

        let field = NSSearchField::new(main);
        field.setPlaceholderString(Some(&NSString::from_str(hint)));
        // SAFETY: The method takes the field, and both only point back weakly.
        unsafe {
            field.setDelegate(Some(ProtocolObject::from_ref(&*this)));
            field.setTarget(Some(this.as_ref()));
            field.setAction(Some(sel!(quireSearch:)));
        }
        this.addSubview(&field);

        let rows = Rows::alloc(main).set_ivars(Weak::from_retained(&this));
        let rows: Retained<Rows> = unsafe { msg_send![super(rows), initWithFrame: NSRect::ZERO] };
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::InVisibleRect
                    | NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways,
                Some(rows.as_ref()),
                None,
            )
        };
        rows.addTrackingArea(&area);
        rows.setAccessibilityElement(true);
        rows.setAccessibilityRole(Some(unsafe { NSAccessibilityListRole }));
        let scroll = NSScrollView::new(main);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        // One that is always there would take the room of the titles.
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        scroll.setDocumentView(Some(&rows));
        this.addSubview(&scroll);

        this.ivars()
            .parts
            .set(Parts {
                field,
                scroll,
                rows,
            })
            .ok();
        this
    }

    /// Now that it is in a window. What is picked is to be seen, however long the list.
    fn begin(&self) {
        let (Some(parts), Some(window)) = (self.ivars().parts.get(), self.window()) else {
            return;
        };
        window.makeFirstResponder(Some(&parts.field));
        let picked = self
            .ivars()
            .offers
            .borrow()
            .iter()
            .position(|offer| offer.on);
        if let Some(picked) = picked {
            parts.rows.scrollRectToVisible(slot(picked));
        }
    }

    fn typed(&self) -> String {
        let field = self
            .ivars()
            .parts
            .get()
            .map(|parts| parts.field.stringValue().to_string());
        field.unwrap_or_default().trim().to_owned()
    }

    fn clear(&self) {
        if let Some(parts) = self.ivars().parts.get() {
            parts.field.setStringValue(&NSString::new());
        }
    }

    /// What Return picks before anything is pointed at. It is not to be a surprise, so without
    /// something to look for there is none.
    fn first(&self) -> Option<usize> {
        (!self.typed().is_empty() && !self.ivars().offers.borrow().is_empty()).then_some(0)
    }

    /// Shows what there is to pick, and says how high that is together with the field.
    fn show(&self, offers: Vec<Offer>) -> f64 {
        let ivars = self.ivars();
        let Some(parts) = ivars.parts.get() else {
            return 0.;
        };
        // Without any, a line says so.
        let count = offers.len().max(1);
        let long = count as f64 * ROW;
        let typed = self.typed();
        let other = *ivars.sought.borrow() != typed;
        let gone = ivars
            .chosen
            .get()
            .is_some_and(|chosen| chosen >= offers.len());
        ivars.offers.replace(offers);
        ivars.sought.replace(typed);
        if other || gone {
            ivars.chosen.set(self.first());
        }

        let high = parts.field.fittingSize().height;
        parts
            .field
            .setFrame(rect(MARGIN, MARGIN, WIDTH - 2. * MARGIN, high));
        let head = MARGIN + high + INSET;
        let height = (head + long.min(DOWN * ROW) + INSET).max(ivars.height.get());
        ivars.height.set(height);
        let seen = height - head - INSET;
        parts.scroll.setFrame(rect(0., head, WIDTH, seen));
        parts.rows.setFrameSize(NSSize::new(WIDTH, long.max(seen)));
        if other {
            parts.rows.scrollPoint(NSPoint::ZERO);
        }
        parts.rows.setNeedsDisplay(true);
        height
    }

    /// Whether the field is to leave a command alone, as it was for the rows.
    fn command(&self, command: Sel) -> bool {
        if command == sel!(moveUp:) || command == sel!(moveDown:) {
            self.walk(command == sel!(moveDown:));
        } else if command == sel!(insertNewline:) {
            match self.ivars().chosen.get() {
                Some(chosen) => self.tell(OptionEvent::Pick(chosen)),
                None => self.tell(OptionEvent::Closed),
            }
        } else if command == sel!(insertTab:) {
            self.tell(OptionEvent::Tabbed(true));
        } else if command == sel!(insertBacktab:) {
            self.tell(OptionEvent::Tabbed(false));
        } else if command == sel!(cancelOperation:) {
            self.tell(OptionEvent::Closed);
        } else {
            return false;
        }
        true
    }

    fn walk(&self, down: bool) {
        let count = self.ivars().offers.borrow().len();
        let to = step(self.ivars().chosen.get(), count, down);
        self.choose(to);
        if let (Some(parts), Some(to)) = (self.ivars().parts.get(), to) {
            parts.rows.scrollRectToVisible(slot(to));
        }
    }

    fn choose(&self, row: Option<usize>) {
        let before = self.ivars().chosen.replace(row);
        if let Some(parts) = self.ivars().parts.get().filter(|_| before != row) {
            for row in [before, row].into_iter().flatten() {
                parts.rows.setNeedsDisplayInRect(slot(row));
            }
        }
    }

    fn tell(&self, event: OptionEvent) {
        let (cx, tell) = self.ivars().tell.clone();
        // AppKit is still in the middle of what led here.
        cx.spawn(async move |cx| {
            cx.update(|window, cx| tell(event, window, cx)).ok();
        })
        .detach();
    }

    // ------------------------------------------------------------ drawing

    fn draw(&self, rows: &Rows) {
        let offers = self.ivars().offers.borrow();
        if offers.is_empty() {
            let left = INSET + PAD;
            let within = rect(left, 0., WIDTH - 2. * left, ROW);
            return write(
                "Type to make the first one",
                within,
                &NSColor::secondaryLabelColor(),
            );
        }
        for (index, offer) in offers.iter().enumerate() {
            if rows.needsToDrawRect(slot(index)) {
                self.draw_row(offer, slot(index), self.ivars().chosen.get() == Some(index));
            }
        }
    }

    fn draw_row(&self, offer: &Offer, slot: NSRect, chosen: bool) {
        let NSRect { origin, size } = slot;
        let ink = if chosen {
            NSColor::controlAccentColor().setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(slot, CORNER, CORNER).fill();
            NSColor::alternateSelectedControlTextColor()
        } else {
            NSColor::labelColor()
        };
        let square =
            |left: f64, side: f64| rect(left, origin.y + (size.height - side) / 2., side, side);
        let icons = &self.ivars().icons;
        let mut left = origin.x + PAD;
        if offer.on {
            icons.draw(&Icon::Symbol("checkmark"), square(left, TICK), 12.5, &ink);
        }
        left += TICK + GAP;
        match &offer.mark {
            Mark::Dot(color) => dot(*color, square(left + 2., MARK - 4.), chosen),
            Mark::New => icons.draw(&Icon::Symbol("plus"), square(left, MARK), 13., &ink),
            // A colour of its own could be lost on the accent colour.
            Mark::Icon(Icon::Chosen(name, Some(_))) if chosen => {
                icons.draw(
                    &Icon::Chosen(name.clone(), None),
                    square(left, MARK),
                    13.,
                    &ink,
                );
            }
            Mark::Icon(icon) => icons.draw(icon, square(left, MARK), 13., &ink),
        }
        left += MARK + GAP;
        let width = origin.x + size.width - PAD - left;
        write(
            &title(offer),
            rect(left, origin.y, width, size.height),
            &ink,
        );
    }
}

/// The colour of an option. On the accent colour it has a line around it, to be seen on its own.
fn dot(color: Option<Color>, within: NSRect, chosen: bool) {
    let ink = color.map_or_else(NSColor::tertiaryLabelColor, theme::ns_color);
    let disc = NSBezierPath::bezierPathWithOvalInRect(within);
    if chosen {
        NSColor::alternateSelectedControlTextColor().set();
        disc.fill();
        let NSRect { origin, size } = within;
        let inner = rect(
            origin.x + 1.5,
            origin.y + 1.5,
            size.width - 3.,
            size.height - 3.,
        );
        ink.setFill();
        NSBezierPath::bezierPathWithOvalInRect(inner).fill();
    } else {
        ink.setFill();
        disc.fill();
    }
}

/// A line of text, in the middle from top to bottom.
fn write(text: &str, within: NSRect, color: &NSColor) {
    let (text, look) = (NSString::from_str(text), attributes(13., color));
    let height = unsafe { text.sizeWithAttributes(Some(&look)) }.height;
    let NSRect { origin, size } = within;
    let into = rect(
        origin.x,
        origin.y + (size.height - height) / 2.,
        size.width,
        height,
    );
    unsafe { text.drawInRect_withAttributes(into, Some(&look)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_go_round_and_start_at_the_end_they_come_from() {
        assert_eq!(step(None, 3, true), Some(0));
        assert_eq!(step(None, 3, false), Some(2));
        assert_eq!(step(Some(2), 3, true), Some(0));
        assert_eq!(step(Some(0), 3, false), Some(2));
        assert_eq!(step(Some(1), 3, true), Some(2));
        assert_eq!(step(None, 0, true), None);
    }

    #[test]
    fn what_is_to_be_made_says_so() {
        let offer = |mark| Offer {
            title: "Poetry".into(),
            mark,
            on: false,
        };
        assert_eq!(title(&offer(Mark::New)), "Create “Poetry”");
        assert_eq!(title(&offer(Mark::Dot(None))), "Poetry");
    }
}
